//! İzin listesi: kimler girebilir, kim kapıdan döndü.
//!
//! Açık sunucuda liste oyunun kendi `whitelist` komutlarıyla, kapalıda `whitelist.json` ve
//! `server.properties` ile değişir. Doğrusu her zaman bu dosyalardadır; ayrıca kopyası tutulmaz.

use std::{
    collections::VecDeque,
    fs,
    path::Path,
    time::{Duration, Instant},
};

use md5::{Digest, Md5};
use serde_json::{Value, json};
use slice_proto::{Reply, ServerId, State};
use tokio::sync::oneshot;

use crate::{
    Result, console, files,
    install::Web,
    oldest,
    process::{Input, Running},
    service::{Data, Service},
};

const LIST: &str = "whitelist.json";
/// 1.7.5 ve öncesi: her satırda bir ad.
const PLAIN: &str = "white-list.txt";
const KEY: &str = "white-list";
/// Oyun, adı Mojang'a sorduğu için ekleme birkaç saniye sürebilir.
const REPLY: Duration = Duration::from_secs(20);

pub fn property(folder: &Path, key: &str) -> Option<String> {
    let text = fs::read_to_string(folder.join("server.properties")).ok()?;
    let lines = text.lines().filter_map(|line| line.split_once('='));
    let mut values = lines.filter(|(k, _)| k.trim() == key);
    values.next_back().map(|(_, v)| v.trim().to_owned())
}

/// Oyuncular Mojang hesabıyla mı giriyor? Yazmıyorsa oyunun varsayılanı: evet.
pub fn online_mode(folder: &Path) -> bool {
    !property(folder, "online-mode").is_some_and(|v| v.eq_ignore_ascii_case("false"))
}

/// Yalnızca izin verilenler mi girebilir? Dosyada yazmıyorsa oyunun varsayılanı geçerlidir.
pub fn invite_only(folder: &Path, version: Option<&str>) -> bool {
    match property(folder, KEY) {
        Some(value) => value.eq_ignore_ascii_case("true"),
        None => version.is_some_and(closed_by_default),
    }
}

/// Minecraft 26.3'ten beri.
fn closed_by_default(version: &str) -> bool {
    let mut parts = version.split(['.', '-']).map(|p| p.parse().unwrap_or(0));
    let major: u32 = parts.next().unwrap_or(0);
    (major, parts.next().unwrap_or(0)) >= (26, 3)
}

pub fn set_invite_only(folder: &Path, on: bool) -> Result<()> {
    let path = folder.join("server.properties");
    let old = files::read_or_empty(&path)?;
    let new = files::set_properties(&old, &[(KEY, on.to_string())]);
    files::write_atomic(&path, new.as_bytes())
}

fn entries(folder: &Path) -> Result<Vec<Value>> {
    let text = files::read_or_empty(&folder.join(LIST))?;
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    // Bozuk dosyanın üstüne yazıp içindekileri kaybetmeyelim.
    serde_json::from_str(&text).map_err(|_| format!("{LIST} okunamıyor, dosya bozuk."))
}

fn name_of(entry: &Value) -> Option<&str> {
    entry.get("name")?.as_str()
}

fn plain_names(folder: &Path) -> Result<Vec<String>> {
    let text = files::read_or_empty(&folder.join(PLAIN))?;
    let names = text.lines().map(str::trim);
    let names = names.filter(|name| !name.is_empty() && !name.starts_with('#'));
    Ok(names.map(Into::into).collect())
}

/// Ada göre sıralı.
pub fn names(folder: &Path, version: Option<&str>) -> Result<Vec<String>> {
    let mut names: Vec<String> = if oldest::plain_whitelist(version) {
        plain_names(folder)?
    } else {
        let entries = entries(folder)?;
        entries.iter().filter_map(name_of).map(Into::into).collect()
    };
    names.sort_by_key(|name| name.to_lowercase());
    Ok(names)
}

/// Kapalı sunucunun listesini değiştirir. `player`: eklenecek (kimlik, ad) ya da `None` ise
/// `name` çıkarılır.
fn edit(
    folder: &Path,
    version: Option<&str>,
    name: &str,
    player: Option<(String, String)>,
) -> Result<()> {
    if oldest::plain_whitelist(version) {
        let mut names = plain_names(folder)?;
        names.retain(|n| !n.eq_ignore_ascii_case(name));
        // Bu sürümler adı küçük harfle arar.
        names.extend(player.map(|(_, name)| name.to_lowercase()));
        let text: String = names.iter().map(|name| format!("{name}\n")).collect();
        return files::write_atomic(&folder.join(PLAIN), text.as_bytes());
    }
    let mut entries = entries(folder)?;
    entries.retain(|entry| !name_of(entry).is_some_and(|n| n.eq_ignore_ascii_case(name)));
    if let Some((uuid, name)) = player {
        entries.push(json!({"uuid": uuid, "name": name}));
    }
    let text = serde_json::to_vec_pretty(&entries).map_err(|e| e.to_string())?;
    files::write_atomic(&folder.join(LIST), &text)
}

/// Çevrimdışı kipteki sunucuda oyunun ada verdiği kimlik (Java'nın `nameUUIDFromBytes`'ı).
fn offline_uuid(name: &str) -> String {
    let mut bytes: [u8; 16] = Md5::digest(format!("OfflinePlayer:{name}")).into();
    bytes[6] = bytes[6] & 0x0f | 0x30;
    bytes[8] = bytes[8] & 0x3f | 0x80;
    dashed(&files::hex(&bytes)).unwrap_or_default()
}

fn dashed(hex: &str) -> Option<String> {
    let hex = hex.replace('-', "");
    let ok = hex.len() == 32 && hex.bytes().all(|b| b.is_ascii_hexdigit());
    ok.then(|| {
        let parts = [
            &hex[..8],
            &hex[8..12],
            &hex[12..16],
            &hex[16..20],
            &hex[20..],
        ];
        parts.join("-")
    })
}

// ---- Açık sunucu ----

struct Want {
    command: String,
    /// `None`: listenin kendisini açma ya da kapama.
    name: Option<String>,
    on: bool,
    asked: Instant,
    reply: oneshot::Sender<Result<()>>,
}

/// Oyuna yazılan izin komutları; yanıtlar karışmasın diye tek tek.
#[derive(Default)]
pub struct Door {
    wants: VecDeque<Want>,
}

/// Listenin değiştiğini söyleyen satır, kim yaptıysa.
#[derive(Debug, PartialEq, Eq)]
pub enum News {
    InviteOnly(bool),
    List,
}

pub fn news(text: &str) -> Option<News> {
    let text = console::said(text);
    match text {
        "Whitelist is now turned on" => Some(News::InviteOnly(true)),
        "Whitelist is now turned off" => Some(News::InviteOnly(false)),
        "Reloaded the whitelist" => Some(News::List),
        _ => {
            let added = text.starts_with("Added ") && text.ends_with(" to the whitelist");
            let removed = text.starts_with("Removed ") && text.ends_with(" from the whitelist");
            (added || removed).then_some(News::List)
        }
    }
}

/// Listede olmadığı için geri çevrilen oyuncu.
pub fn knock(text: &str) -> Option<&str> {
    let line = text.strip_prefix("Disconnecting ").unwrap_or(text);
    let (who, rest) = line.split_once(" (/")?;
    let reason = rest.split_once(')')?.1;
    let reason = reason.strip_prefix(" lost connection").unwrap_or(reason);
    let reason = reason.strip_prefix(": ")?;
    let refused = reason.starts_with("You are not whitelisted on this server")
        || reason.starts_with("You are not white-listed on this server");
    // Bazı sürümler adı `GameProfile[id=..., name=Baran, ...]` içinde yazar.
    let name = match who.split_once("GameProfile") {
        Some((_, profile)) => profile.split_once("name=")?.1.split([',', ']']).next()?,
        None => who,
    };
    (refused && console::valid_name(name)).then_some(name)
}

impl Door {
    /// Yazılacak komut, sıra boşsa.
    pub fn ask(
        &mut self,
        name: Option<String>,
        on: bool,
        reply: oneshot::Sender<Result<()>>,
        now: Instant,
    ) -> Option<String> {
        let command = match (&name, on) {
            (Some(name), true) => format!("whitelist add {name}"),
            (Some(name), false) => format!("whitelist remove {name}"),
            (None, on) => format!("whitelist {}", if on { "on" } else { "off" }),
        };
        self.wants.push_back(Want {
            command: command.clone(),
            name,
            on,
            asked: now,
            reply,
        });
        (self.wants.len() == 1).then_some(command)
    }

    /// Satır bizim komutumuzun yanıtıysa `true` ve varsa sıradaki komut.
    pub fn line(&mut self, text: &str, now: Instant) -> (bool, Option<String>) {
        let Some(want) = self.wants.front() else {
            return (false, None);
        };
        let result = match &want.name {
            Some(name) => {
                let (start, end) = if want.on {
                    ("Added ", " to the whitelist")
                } else {
                    ("Removed ", " from the whitelist")
                };
                let said = text.strip_prefix(start).and_then(|t| t.strip_suffix(end));
                let already = if want.on {
                    "Player is already whitelisted"
                } else {
                    "Player is not whitelisted"
                };
                if said.is_some_and(|said| said.eq_ignore_ascii_case(name)) || text == already {
                    Ok(())
                } else if text == "That player does not exist" {
                    Err(unknown(name))
                } else {
                    return (false, None);
                }
            }
            None => {
                let word = if want.on { "on" } else { "off" };
                let now = format!("Whitelist is now turned {word}");
                if text != now && text != format!("Whitelist is already turned {word}") {
                    return (false, None);
                }
                Ok(())
            }
        };
        (true, self.finish(result, now))
    }

    pub fn tick(&mut self, now: Instant) -> Option<String> {
        let late = |w: &Want| now.duration_since(w.asked) > REPLY;
        if !self.wants.front().is_some_and(late) {
            return None;
        }
        self.finish(Err("Sunucu izin komutuna yanıt vermedi.".into()), now)
    }

    fn finish(&mut self, result: Result<()>, now: Instant) -> Option<String> {
        if let Some(want) = self.wants.pop_front() {
            let _ = want.reply.send(result);
        }
        let next = self.wants.front_mut()?;
        next.asked = now;
        Some(next.command.clone())
    }
}

fn unknown(name: &str) -> String {
    format!("\"{name}\" adlı bir Minecraft oyuncusu yok. Yazımını denetleyin.")
}

/// Oyuncunun (kimlik, doğru yazılmış ad)ı; oyunun ona vereceğiyle aynı.
pub async fn who(web: &Web, folder: &Path, name: &str) -> Result<(String, String)> {
    if !online_mode(folder) {
        return Ok((offline_uuid(name), name.to_owned()));
    }
    let (uuid, name) = web.profile(name).await?.ok_or_else(|| unknown(name))?;
    Ok((dashed(&uuid).ok_or("Mojang'ın yanıtı anlaşılamadı.")?, name))
}

/// Liste komutla mı (`true`) dosyayla mı değişmeli?
pub fn by_command(data: &Data) -> Result<bool> {
    match data.state {
        State::Running { .. } => Ok(true),
        State::Starting { .. } => Err("Sunucu açılıyor. Açılınca yeniden deneyin.".into()),
        State::Stopping => Err("Sunucu kapanıyor. Kapanınca yeniden deneyin.".into()),
        _ if data.orphan.is_some_and(Running::alive) => {
            Err("Sunucu arkada denetimsiz açık. Önce yeniden başlatın.".into())
        }
        _ => Ok(false),
    }
}

impl Service {
    pub(crate) fn allowed(&self, server: &ServerId) -> Result<Reply> {
        let instance = self.instance(server)?;
        Ok(Reply::Allowed {
            names: names(instance.folder(), instance.version().as_deref())?,
        })
    }

    pub(crate) async fn allow(&self, server: &ServerId, name: String, on: bool) -> Result<Reply> {
        if !console::valid_name(&name) {
            return Err("Oyuncu adı 1 ile 16 harf, rakam ya da alt çizgi olmalı.".into());
        }
        let instance = self.instance(server)?;
        let input = {
            let data = instance.lock();
            crate::service::not_restoring(&data)?;
            by_command(&data)?.then(|| data.input.clone())
        };
        if let Some(input) = input {
            let (reply, answer) = oneshot::channel();
            let ask = Input::Allow {
                name: Some(name),
                on,
                reply,
            };
            let sent = input.ok_or("Sunucu kapalı.")?.try_send(ask);
            sent.map_err(|_| "Sunucu komutları okumuyor.")?;
            answer.await.map_err(|_| "Sunucu kapandı.")??;
            // Haberi, oyunun yanıtını gören döngü yaydı.
            return Ok(Reply::Done);
        }
        let version = instance.version();
        let folder = instance.folder();
        let player = match on {
            true => Some(who(self.web(), folder, &name).await?),
            false => None,
        };
        {
            // Sorarken sunucu açılmış olabilir; oyun dosyayı artık okumaz.
            let data = instance.lock();
            crate::service::not_restoring(&data)?;
            if by_command(&data)? {
                return Err("Sunucu bu sırada açıldı. Yeniden deneyin.".into());
            }
            edit(folder, version.as_deref(), &name, player)?;
        }
        instance.publish_allowed();
        Ok(Reply::Done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_setting_follows_the_game() {
        let name = format!("slice-izin-test-{}", files::random_hex(8).unwrap());
        let dir = files::Temporary(std::env::temp_dir().join(name));
        fs::create_dir(&dir.0).unwrap();
        for (version, closed) in [
            ("26.3", true),
            ("26.4.1", true),
            ("27.1", true),
            ("26.2", false),
            ("1.21.11", false),
        ] {
            assert_eq!(invite_only(&dir.0, Some(version)), closed, "{version}");
        }
        set_invite_only(&dir.0, false).unwrap();
        assert!(!invite_only(&dir.0, Some("26.3")));
        set_invite_only(&dir.0, true).unwrap();
        assert!(invite_only(&dir.0, Some("1.21")));

        // Bozuk liste ezilmez, tanımadığımız alanlar korunur.
        fs::write(dir.0.join(LIST), "[{").unwrap();
        assert!(edit(&dir.0, None, "Ali", None).is_err());
        fs::write(
            dir.0.join(LIST),
            r#"[{"uuid":"1","name":"Veli","ek":7},{"uuid":"2","name":"ali"}]"#,
        )
        .unwrap();
        edit(&dir.0, None, "ALI", Some(("3".into(), "Ali".into()))).unwrap();
        assert_eq!(names(&dir.0, None).unwrap(), ["Ali", "Veli"]);
        // Eski sürüm kendi dosyasına bakar.
        let old = Some("1.7.5");
        fs::write(dir.0.join(PLAIN), "veli\n\n").unwrap();
        edit(&dir.0, old, "Ali", Some(("3".into(), "Ali".into()))).unwrap();
        assert_eq!(names(&dir.0, old).unwrap(), ["ali", "veli"]);
        edit(&dir.0, old, "VELI", None).unwrap();
        assert_eq!(fs::read_to_string(dir.0.join(PLAIN)).unwrap(), "ali\n");
        assert!(
            fs::read_to_string(dir.0.join(LIST))
                .unwrap()
                .contains("\"ek\": 7")
        );
    }

    #[test]
    fn offline_ids_match_the_game() {
        assert_eq!(
            offline_uuid("Notch"),
            "b50ad385-829d-3141-a216-7e7d7539ba7f"
        );
    }

    #[test]
    fn refusals_are_heard_and_not_faked() {
        let real =
            "Disconnecting Baran (/127.0.0.1:41974): You are not whitelisted on this server!";
        assert_eq!(knock(real), Some("Baran"));
        for other in [
            "Disconnecting Baran (/127.0.0.1:1): You are not white-listed on this server!",
            "Disconnecting com.mojang.authlib.GameProfile@5[id=1,name=Baran,properties={}] (/127.0.0.1:1): You are not white-listed on this server!",
            "GameProfile[id=1, name=Baran, properties={}] (/127.0.0.1:1) lost connection: You are not white-listed on this server!",
        ] {
            assert_eq!(knock(other), Some("Baran"), "{other}");
        }
        for other in [
            "Disconnecting Baran (/127.0.0.1:41974): You are banned from this server!",
            "Disconnecting com.a.B@1 (/127.0.0.1:1): You are not whitelisted on this server!",
            "Baran: You are not whitelisted on this server!",
        ] {
            assert_eq!(knock(other), None, "{other}");
        }
        assert_eq!(news("[Ali: Added Veli to the whitelist]"), Some(News::List));
        assert_eq!(
            news("[Ali: Whitelist is now turned off]"),
            Some(News::InviteOnly(false))
        );
        assert_eq!(news("There are no whitelisted players"), None);
    }

    #[test]
    fn answers_go_to_the_right_request() {
        let mut door = Door::default();
        let now = Instant::now();
        let (send, mut first) = oneshot::channel();
        let (send2, mut second) = oneshot::channel();
        let (send3, mut third) = oneshot::channel();
        assert_eq!(
            door.ask(Some("notch".into()), true, send, now).as_deref(),
            Some("whitelist add notch")
        );
        assert_eq!(door.ask(Some("yok".into()), true, send2, now), None);
        assert_eq!(door.ask(None, false, send3, now), None);
        assert_eq!(
            door.line("Added Baska to the whitelist", now),
            (false, None)
        );
        let next = door.line("Added Notch to the whitelist", now);
        assert_eq!(next, (true, Some("whitelist add yok".into())));
        assert_eq!(first.try_recv().unwrap(), Ok(()));
        let next = door.line("That player does not exist", now);
        assert_eq!(next, (true, Some("whitelist off".into())));
        assert!(second.try_recv().unwrap().unwrap_err().contains("yok"));
        assert_eq!(door.tick(now + REPLY * 2), None);
        assert!(third.try_recv().unwrap().is_err());
    }
}
