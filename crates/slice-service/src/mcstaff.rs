//! Minecraft'ta yetkililer, yasaklar ve atma.
//!
//! Açık sunucuda oyunun kendi komutlarıyla, kapalıda `ops.json` ve `banned-players.json` ile
//! değişir. Doğrusu her zaman bu dosyalardadır; oyun her değişiklikte onları hemen yazar.
//!
//! `op` komutu seviye almaz, hep `op-permission-level`'ı verir. Başka seviyeyi 1.21.9'dan beri
//! yönetim protokolü verir (`manage.rs`); öncesinde istenen yetki [`WAITING`]'te bekler ve sunucu bir sonraki açılmadan önce `ops.json`'a yazılır: açıkken yazılsa
//! oyun okumaz, ilk değişiklikte de üstüne yazardı.

use std::{fs, path::Path, time::Duration};

use serde_json::{Value, json};
use slice_proto::{Ask, Ban, DeedKind, Game, Reply, Role, Software, Staff};

use crate::{
    Result,
    allow::{self, property},
    console::{self, valid_name},
    deeds,
    files::{self, now_ms},
    oldest,
    rules::{Expect, say_within},
    service::{Instance, Service},
    told,
};

const OPS: &str = "ops.json";
const BANS: &str = "banned-players.json";
/// 1.7.5 ve öncesi.
const OLD_OPS: &str = "ops.txt";
const OLD_BANS: &str = "banned-players.txt";
/// Sunucu açılmadan önce yazılacak yetkiler, `ops.json` biçiminde.
const WAITING: &str = "slice-yetkiler.json";
/// Oyun, adı Mojang'a sorduğu için birkaç saniye sürebilir.
const PATIENCE: Duration = Duration::from_secs(20);

/// `op` komutunun verdiği yetki: `op-permission-level`, yazmıyorsa 4.
pub fn op_role(folder: &Path) -> Option<Role> {
    let level = property(folder, "op-permission-level");
    role(level.and_then(|level| level.parse().ok()).unwrap_or(4))
}

/// 1 ve 2. seviyenin sözleşmede karşılığı yok.
fn role(level: u64) -> Option<Role> {
    match level {
        4 => Some(Role::Owner),
        3 => Some(Role::Moderator),
        _ => None,
    }
}

fn level(role: Role) -> u64 {
    match role {
        Role::Owner => 4,
        Role::Moderator => 3,
    }
}

// ---- Dosyalar ----

fn entries(folder: &Path, file: &str) -> Result<Vec<Value>> {
    let text = files::read_or_empty(&folder.join(file))?;
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    // Bozuk dosyanın üstüne yazıp içindekileri kaybetmeyelim.
    serde_json::from_str(&text).map_err(|_| format!("{file} okunamıyor, dosya bozuk."))
}

fn save(folder: &Path, file: &str, entries: &[Value]) -> Result<()> {
    let text = serde_json::to_vec_pretty(entries).map_err(|e| e.to_string())?;
    files::write_atomic(&folder.join(file), &text)
}

fn is(entry: &Value, name: &str) -> bool {
    (entry["name"].as_str()).is_some_and(|known| known.eq_ignore_ascii_case(name))
}

fn lines(folder: &Path, file: &str) -> Result<Vec<String>> {
    let text = files::read_or_empty(&folder.join(file))?;
    let lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
    Ok(lines.map(str::to_owned).collect())
}

fn save_lines(folder: &Path, file: &str, lines: &[String]) -> Result<()> {
    let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
    files::write_atomic(&folder.join(file), text.as_bytes())
}

/// Satırın ilk alanı addır.
fn line_is(line: &str, name: &str) -> bool {
    let first = line.split('|').next().unwrap_or_default();
    first.trim().eq_ignore_ascii_case(name)
}

/// `ops.json`'daki seviye. Eski sürümde hep 4.
fn op_level(folder: &Path, old: bool, name: &str) -> Result<Option<u64>> {
    if old {
        let listed = lines(folder, OLD_OPS)?.iter().any(|l| line_is(l, name));
        return Ok(listed.then_some(4));
    }
    let entries = entries(folder, OPS)?;
    let found = entries.iter().find(|entry| is(entry, name));
    Ok(found.map(|entry| entry["level"].as_u64().unwrap_or(0)))
}

/// Var olan kaydın tanımadığımız alanları korunur.
fn put(entries: &mut Vec<Value>, new: &Value) {
    let name = new["name"].as_str().unwrap_or_default();
    match entries.iter_mut().find(|entry| is(entry, name)) {
        Some(old) => old["level"] = new["level"].clone(),
        None => entries.push(new.clone()),
    }
}

fn write_op(folder: &Path, old: bool, name: &str, new: Option<&Value>) -> Result<()> {
    if old {
        let mut all = lines(folder, OLD_OPS)?;
        all.retain(|line| !line_is(line, name));
        // Bu sürümler adı küçük harfle arar.
        all.extend(new.map(|_| name.to_lowercase()));
        return save_lines(folder, OLD_OPS, &all);
    }
    let mut all = entries(folder, OPS)?;
    match new {
        Some(new) => put(&mut all, new),
        None => all.retain(|entry| !is(entry, name)),
    }
    save(folder, OPS, &all)
}

/// Bekleyen yetkiyi koyar ya da kaldırır. Bekliyor muydu?
fn wait(folder: &Path, name: &str, new: Option<Value>) -> Result<bool> {
    let mut all = entries(folder, WAITING)?;
    let before = all.len();
    all.retain(|entry| !is(entry, name));
    let waited = all.len() != before;
    if new.is_none() && !waited {
        return Ok(false);
    }
    all.extend(new);
    save(folder, WAITING, &all)?;
    Ok(waited)
}

/// Sunucu açılmadan hemen önce.
pub fn settle(instance: &Instance) {
    let folder = instance.folder();
    let apply = || {
        let waiting = entries(folder, WAITING)?;
        if waiting.is_empty() {
            return Ok(());
        }
        let mut all = entries(folder, OPS)?;
        for new in &waiting {
            put(&mut all, new);
        }
        save(folder, OPS, &all)?;
        let _ = fs::remove_file(folder.join(WAITING));
        for new in &waiting {
            let name = new["name"].as_str().unwrap_or_default();
            let role = new["level"].as_u64().and_then(role);
            instance.note(slice_proto::Deed {
                role,
                ..deeds::new(DeedKind::Promote, name)
            });
        }
        Ok::<_, String>(())
    };
    if let Err(e) = apply() {
        eprintln!("{}: bekleyen yetkiler yazılamadı: {e}", instance.id.0);
    }
}

fn staff(folder: &Path, old: bool) -> Result<Vec<Staff>> {
    let one = |name: &str, role| Staff {
        player: name.to_owned(),
        name: None,
        role,
    };
    let mut all: Vec<Staff> = if old {
        let names = lines(folder, OLD_OPS)?;
        let names = names.iter().filter(|name| valid_name(name));
        names.map(|name| one(name, Role::Owner)).collect()
    } else {
        let mut all = entries(folder, OPS)?;
        for new in entries(folder, WAITING)? {
            put(&mut all, &new);
        }
        let read = |entry: &Value| {
            Some(one(
                entry["name"].as_str()?,
                role(entry["level"].as_u64()?)?,
            ))
        };
        all.iter().filter_map(read).collect()
    };
    all.sort_by_key(|staff| (staff.role != Role::Owner, staff.player.to_lowercase()));
    Ok(all)
}

fn bans(folder: &Path, old: bool) -> Result<Vec<Ban>> {
    let one = |name: &str, reason: Option<&str>| Ban {
        player: name.to_owned(),
        name: None,
        reason: reason.and_then(told::reason),
    };
    let mut all: Vec<Ban> = if old {
        let lines = lines(folder, OLD_BANS)?;
        let read = |line: &String| {
            let mut parts = line.splitn(5, '|').map(str::trim);
            let name = parts.next().filter(|name| valid_name(name))?;
            Some(one(name, parts.nth(3)))
        };
        lines.iter().filter_map(read).collect()
    } else {
        let all = entries(folder, BANS)?;
        let read = |entry: &Value| Some(one(entry["name"].as_str()?, entry["reason"].as_str()));
        all.iter().filter_map(read).collect()
    };
    all.sort_by_key(|ban| ban.player.to_lowercase());
    Ok(all)
}

/// Oyunun tarih biçimi: `2026-12-31 06:50:07 +0000`
fn date(ms: u64) -> String {
    let seconds = ms / 1000;
    let (days, time) = (seconds / 86_400, seconds % 86_400);
    // Yıl martta başlarsa artık gün sona düşer.
    let days = days + 719_468;
    let (era, day) = (days / 146_097, days % 146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let day = day - (153 * month + 2) / 5 + 1;
    let month = if month < 10 { month + 3 } else { month - 9 };
    let year = year + era * 400 + u64::from(month <= 2);
    let (hour, minute, second) = (time / 3600, time / 60 % 60, time % 60);
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02} +0000")
}

fn write_ban(
    folder: &Path,
    version: Option<&str>,
    name: &str,
    new: Option<(String, &str)>,
) -> Result<()> {
    if oldest::plain_whitelist(version) {
        let mut all = lines(folder, OLD_BANS)?;
        all.retain(|line| !line_is(line, name));
        all.extend(new.map(|(_, reason)| {
            let name = name.to_lowercase();
            if oldest::plain_bans(version) {
                return name;
            }
            let reason = reason.replace('|', "/");
            format!("{name}|{}|Server|Forever|{reason}", date(now_ms()))
        }));
        return save_lines(folder, OLD_BANS, &all);
    }
    let mut all = entries(folder, BANS)?;
    all.retain(|entry| !is(entry, name));
    all.extend(new.map(|(uuid, reason)| {
        json!({
            "uuid": uuid,
            "name": name,
            "created": date(now_ms()),
            "source": "Server",
            "expires": "forever",
            "reason": reason,
        })
    }));
    save(folder, BANS, &all)
}

// ---- İstekler ----

/// Komuta giren neden: tek satır. Oyun `@a` gibi seçicileri açar, `@` o yüzden değişir.
fn clean(reason: Option<&str>) -> Option<String> {
    let spaced = |c: char| match c {
        '@' => '＠',
        c if c.is_control() || c == '§' => ' ',
        c => c,
    };
    let text: String = reason?.chars().map(spaced).take(200).collect();
    Some(text.trim().to_owned()).filter(|text| !text.is_empty())
}

/// Yapılmadığını söyleyen satır mı? İçeriği kullanıcıya anlatılır.
pub fn refusal(text: &str) -> Option<&'static str> {
    let starts = |start: &str| text.starts_with(start);
    if starts("Nothing changed. The player is already banned") {
        Some("Bu oyuncu zaten yasaklı.")
    } else if starts("Nothing changed. The player isn't banned") || starts("Could not unban player")
    {
        Some("Bu oyuncu yasaklı değil.")
    } else if starts("Nothing changed. The player is already an operator")
        || starts("Nothing changed. The player already is an operator")
    {
        Some("Bu oyuncu zaten yetkili.")
    } else if starts("Nothing changed. The player is not an operator") || starts("Could not de-op")
    {
        Some("Bu oyuncu yetkili değil.")
    } else if starts("No player was found")
        || starts("That player cannot be found")
        || starts("Player not found")
        || starts("Can't find user ")
    {
        Some("Oyuncu oyunda değil.")
    } else if starts("That player does not exist")
        || starts("Could not ban player")
        || starts("Could not op")
    {
        Some("Böyle bir Minecraft oyuncusu yok. Yazımını denetleyin.")
    } else {
        None
    }
}

impl Service {
    /// Komutu yazar, oyun yaptığını söyleyene dek bekler. Geçmişe, satırı gören döngü yazar.
    async fn command(
        &self,
        instance: &Instance,
        kind: DeedKind,
        name: &str,
        rest: &str,
    ) -> Result<()> {
        let word = match kind {
            DeedKind::Kick => "kick",
            DeedKind::Ban => "ban",
            DeedKind::Unban => "pardon",
            DeedKind::Promote => "op",
            DeedKind::Demote => "deop",
            DeedKind::Give => return Err("Bu istek karşılanamadı.".into()),
        };
        // Eklentiler aynı adlı komutu ele geçirip başka yanıt verebilir.
        let paper = instance.lock().record.software == Software::Paper;
        let own = if paper { "minecraft:" } else { "" };
        let command = format!("{own}{word} {name} {rest}");
        let expect = Expect::Deed(kind, name.to_owned());
        let input = self.input(&instance.id)?;
        let answer = say_within(&input, command.trim().to_owned(), expect, true, PATIENCE).await?;
        let answer = answer.ok_or("Sunucu bu komutu tanımadı.")?;
        refusal(&answer).map_or(Ok(()), |why| Err(why.into()))
    }

    async fn set_op(&self, instance: &Instance, name: &str, wanted: Option<Role>) -> Result<()> {
        let folder = instance.folder();
        let version = instance.version();
        let old = oldest::plain_whitelist(version.as_deref());
        if old && wanted == Some(Role::Moderator) {
            return Err(
                "Minecraft 1.7.5 ve öncesinde yetkinin seviyesi yok; herkes tam yetkili \
                 olur. Moderatör için sunucuyu daha yeni bir sürüme geçirin."
                    .into(),
            );
        }
        let entry = |(uuid, name): (String, String), role| json!({"uuid": uuid, "name": name, "level": level(role), "bypassesPlayerLimit": false});
        let note = |kind, role| {
            instance.note(slice_proto::Deed {
                role,
                ..deeds::new(kind, name)
            })
        };
        if !Self::is_open(instance)? {
            let new = match wanted {
                Some(role) if old => Some(entry((String::new(), name.into()), role)),
                Some(role) => Some(entry(self.who(instance, name).await?, role)),
                None => None,
            };
            // Sorarken açılmış olabilir.
            if Self::is_open(instance)? {
                return Err("Sunucu bu sırada açıldı. Yeniden deneyin.".into());
            }
            let had = op_level(folder, old, name)?;
            write_op(folder, old, name, new.as_ref())?;
            let waited = wait(folder, name, None)?;
            match wanted {
                Some(_) => note(DeedKind::Promote, wanted),
                None if had.is_some() || waited => note(DeedKind::Demote, None),
                None => return Err("Bu oyuncu yetkili değil.".into()),
            }
            return Ok(());
        }
        let has = op_level(folder, old, name)?;
        let Some(role) = wanted else {
            let waited = wait(folder, name, None)?;
            return match has {
                None if waited => Ok(()),
                _ => self.command(instance, DeedKind::Demote, name, "").await,
            };
        };
        if has == Some(level(role)) {
            wait(folder, name, None)?;
            return Ok(());
        }
        // Dosyadaki ayar açılıştan sonra değişmiş olabilir; verilen seviyeye de bakılır.
        let direct = old || op_role(folder) == Some(role);
        // Seviyeyi komut veremez, yönetim protokolü verir.
        if !direct && instance.give_level(name, level(role)).await.is_some() {
            let given = op_level(folder, old, name)?;
            if given == Some(level(role)) {
                wait(folder, name, None)?;
                note(DeedKind::Promote, wanted);
                return Ok(());
            }
            if given.is_none() {
                return Err("Böyle bir Minecraft oyuncusu yok. Yazımını denetleyin.".into());
            }
        }
        // Bulunamayan oyuncunun var olan yetkisi alınmasın.
        let later = if direct {
            None
        } else {
            Some(self.who(instance, name).await?)
        };
        if has.is_some() {
            self.command(instance, DeedKind::Demote, name, "").await?;
        }
        if direct {
            self.command(instance, DeedKind::Promote, name, "").await?;
            if op_level(folder, old, name)? == Some(level(role)) {
                wait(folder, name, None)?;
                return Ok(());
            }
            self.command(instance, DeedKind::Demote, name, "").await?;
        }
        let who = match later {
            Some(who) => who,
            None => self.who(instance, name).await?,
        };
        wait(folder, name, Some(entry(who, role)))?;
        // Sözleşmede "sonra geçerli olacak" diyen bir yanıt yok; susmak yanıltırdı.
        let what = match role {
            Role::Owner => "sahip",
            Role::Moderator => "moderatör",
        };
        Err(format!(
            "Kaydedildi: {name}, sunucu yeniden başlayınca {what} olacak. Minecraft bu yetkiyi \
             açıkken veremiyor; o zamana dek yetkisi yok."
        ))
    }

    async fn set_ban(
        &self,
        instance: &Instance,
        name: &str,
        reason: Option<Option<String>>,
    ) -> Result<()> {
        let kind = if reason.is_some() {
            DeedKind::Ban
        } else {
            DeedKind::Unban
        };
        let given = reason.clone().flatten();
        if Self::is_open(instance)? {
            return self
                .command(instance, kind, name, given.as_deref().unwrap_or(""))
                .await;
        }
        let version = instance.version();
        let version = version.as_deref();
        let old = oldest::plain_whitelist(version);
        let listed = |all: Vec<Ban>| all.iter().any(|ban| ban.player.eq_ignore_ascii_case(name));
        let banned = listed(bans(instance.folder(), old)?);
        if banned == reason.is_some() {
            let why = if banned {
                "Bu oyuncu zaten yasaklı."
            } else {
                "Bu oyuncu yasaklı değil."
            };
            return Err(why.into());
        }
        let (uuid, name) = if reason.is_some() && !old {
            self.who(instance, name).await?
        } else {
            (String::new(), name.to_owned())
        };
        if Self::is_open(instance)? {
            return Err("Sunucu bu sırada açıldı. Yeniden deneyin.".into());
        }
        let text = given.as_deref().unwrap_or("Banned by an operator.");
        let new = reason.is_some().then_some((uuid, text));
        write_ban(instance.folder(), version, &name, new)?;
        instance.note(slice_proto::Deed {
            note: given,
            ..deeds::new(kind, name)
        });
        Ok(())
    }

    /// Oyuncunun (kimlik, doğru yazılmış ad)ı; oyunun ona vereceğiyle aynı.
    async fn who(&self, instance: &Instance, name: &str) -> Result<(String, String)> {
        allow::who(self.web(), instance.folder(), name).await
    }

    /// Minecraft'ın oyuncu işleri. `None`: bu istek onlardan değil ya da sunucu Rust'ın.
    pub(crate) async fn staff_answer(&self, ask: &Ask) -> Option<Result<Reply>> {
        let (server, player) = match ask {
            Ask::Kick { server, player, .. }
            | Ask::Ban { server, player, .. }
            | Ask::Unban { server, player }
            | Ask::SetStaff { server, player, .. } => (server, Some(player)),
            Ask::Bans { server } | Ask::Staff { server } => (server, None),
            _ => return None,
        };
        let instance = self.instance(server).ok()?;
        if instance.game != Game::Minecraft {
            return None;
        }
        if player.is_some_and(|name| !console::valid_name(name)) {
            return Some(Err(
                "Oyuncu adı 1 ile 16 harf, rakam ya da alt çizgi olmalı.".into(),
            ));
        }
        Some(self.staff_reply(&instance, ask).await)
    }

    async fn staff_reply(&self, instance: &Instance, ask: &Ask) -> Result<Reply> {
        let old = oldest::plain_whitelist(instance.version().as_deref());
        match ask {
            Ask::Staff { .. } => {
                let staff = staff(instance.folder(), old)?;
                return Ok(Reply::Staff { staff });
            }
            Ask::Bans { .. } => {
                let bans = bans(instance.folder(), old)?;
                return Ok(Reply::Bans { bans });
            }
            _ => {}
        }
        // Aynı oyuncuya iki değişiklik birbirine karışmasın.
        let _one = instance.people.lock().await;
        match ask {
            Ask::Kick { player, reason, .. } => {
                if !Self::is_open(instance)? {
                    return Err("Sunucu kapalı.".into());
                }
                let reason = clean(reason.as_deref()).unwrap_or_default();
                self.command(instance, DeedKind::Kick, player, &reason)
                    .await?;
            }
            Ask::Ban { player, reason, .. } => {
                let reason = Some(clean(reason.as_deref()));
                self.set_ban(instance, player, reason).await?;
            }
            Ask::Unban { player, .. } => self.set_ban(instance, player, None).await?,
            Ask::SetStaff { player, role, .. } => self.set_op(instance, player, *role).await?,
            _ => return Err("Bu istek karşılanamadı.".into()),
        }
        Ok(Reply::Done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place() -> files::Temporary {
        let name = format!("slice-yetki-{}", files::random_hex(8).unwrap());
        let dir = files::Temporary(std::env::temp_dir().join(name));
        fs::create_dir(&dir.0).unwrap();
        dir
    }

    #[test]
    fn dates_are_the_games() {
        assert_eq!(date(0), "1970-01-01 00:00:00 +0000");
        assert_eq!(date(1_709_210_096_000), "2024-02-29 12:34:56 +0000");
        assert_eq!(date(1_798_699_807_000), "2026-12-31 06:50:07 +0000");
    }

    #[test]
    fn levels_are_kept_and_unknown_fields_too() {
        let dir = place();
        let folder = &dir.0;
        let ops = r#"[{"uuid":"1","name":"Ali","level":4,"bypassesPlayerLimit":true},
            {"uuid":"2","name":"Can","level":2}]"#;
        fs::write(folder.join(OPS), ops).unwrap();
        let found = staff(folder, false).unwrap();
        assert_eq!(found.len(), 1, "2. seviyenin karşılığı yok");
        write_op(
            folder,
            false,
            "ali",
            Some(&json!({"name": "Ali", "level": 3})),
        )
        .unwrap();
        let text = fs::read_to_string(folder.join(OPS)).unwrap();
        assert!(text.contains("\"bypassesPlayerLimit\": true"), "{text}");
        assert_eq!(op_level(folder, false, "ALI").unwrap(), Some(3));
        // Bekleyen yetki listede görünür, geri alınınca gider.
        let new = json!({"uuid": "3", "name": "Veli", "level": 3});
        assert!(!wait(folder, "Veli", Some(new)).unwrap());
        assert_eq!(staff(folder, false).unwrap().len(), 2);
        assert!(wait(folder, "veli", None).unwrap());
        assert_eq!(staff(folder, false).unwrap().len(), 1);
        fs::write(folder.join(OPS), "[{").unwrap();
        assert!(write_op(folder, false, "Ali", None).is_err());
    }

    #[test]
    fn old_files_have_their_own_shape() {
        let dir = place();
        let folder = &dir.0;
        fs::write(
            folder.join(OLD_BANS),
            "# Updated 1/1/13 by Minecraft 1.4.7\n# victim name | ban date | banned by | banned until | reason\n\nveli|2013-01-01 10:00:00 +0000|Ali|Forever|hile\n",
        )
        .unwrap();
        let v = Some("1.4.7");
        write_ban(folder, v, "Can", Some((String::new(), "a|b"))).unwrap();
        let found = bans(folder, true).unwrap();
        let found: Vec<_> = found
            .iter()
            .map(|b| (b.player.as_str(), b.reason.as_deref()))
            .collect();
        assert_eq!(found, [("can", Some("a/b")), ("veli", Some("hile"))]);
        write_ban(folder, v, "VELI", None).unwrap();
        write_ban(folder, Some("1.2.5"), "Ece", Some((String::new(), "x"))).unwrap();
        let text = fs::read_to_string(folder.join(OLD_BANS)).unwrap();
        assert!(
            text.ends_with("\nece\n") && !text.contains("veli"),
            "{text}"
        );
        write_op(folder, true, "Ali", Some(&Value::Null)).unwrap();
        assert_eq!(fs::read_to_string(folder.join(OLD_OPS)).unwrap(), "ali\n");
        assert_eq!(staff(folder, true).unwrap()[0].role, Role::Owner);
    }

    #[test]
    fn reasons_cannot_become_commands() {
        assert_eq!(clean(Some(" a\nstop @a ")).as_deref(), Some("a stop ＠a"));
        assert_eq!(clean(Some(" \n ")), None);
    }
}
