//! Rust oyununun sunucusu: kurulum, ortak dosyalar ve bu oyunda henüz olmayan istekler.
//!
//! Oyun dosyaları tek kopyadır ([`steam::game_folder`]). Sunucu kendi klasöründe çalışır, verisini
//! `server/dunya/` altına yazar. Çalışma dizininden okuduğu oyun dosyaları `Bundles` ve `cfg/ai`'dir;
//! klasöre yalnızca onlara giden bağlar konur. Gerekçesi ve denenenler docs/rust.md'de.

use std::{fs, path::Path, sync::Arc, time::Duration};

use serde::{Deserialize, Serialize};
use slice_proto::{
    Ask, DeedKind, Game, GameSettings, Place, Reply, ServerId, State, Textures, World,
};

use tokio::sync::oneshot;

use crate::{
    Result, files,
    process::Input,
    rustmaps::{data_folder, map_name},
    rusttrack::{self, quoted, steam_id},
    service::{Installed, Instance, Service},
    steam,
    wine::{self, Wine},
};

const PLACES: &str = "slice-yerler.json";
const SHARED: &str = "Bundles";
const DESIGNS: &str = "cfg/ai";
const SIZES: std::ops::RangeInclusive<u32> = 1000..=6000;
/// Mac'te sunucu bir iki kişiyle eklenti denemek içindir; küçük harita çabuk açılır, az bellek ister.
const USUAL_SIZE: u32 = if cfg!(target_os = "macos") {
    1000
} else {
    3000
};

/// Haritanın tohumu ve kenarı. Tohum boşsa rastgele seçilir: oyun kendisi seçmez, hep 1337 kullanır.
pub fn land(seed: Option<&str>, size: Option<u32>) -> Result<(i32, u32)> {
    let size = size.unwrap_or(USUAL_SIZE);
    if !SIZES.contains(&size) {
        return Err("Harita kenarı 1000 ile 6000 metre arasında olmalı.".into());
    }
    let seed = match seed {
        Some(text) => (text.parse::<i32>().ok())
            .filter(|seed| *seed >= 0)
            .ok_or("Tohum 0 ile 2147483647 arasında bir sayı olmalı.")?,
        None => {
            let mut bytes = [0; 4];
            getrandom::fill(&mut bytes).map_err(|e| format!("Rastgele sayı üretilemedi: {e}"))?;
            i32::from_le_bytes(bytes) & i32::MAX
        }
    };
    Ok((seed, size))
}

/// Sunucu klasöründeki bağları kurar; veri klasörü taşındıysa yeniler.
pub fn link(folder: &Path, game: &Path) -> Result<()> {
    link_one(folder, game, SHARED)?;
    // Botların davranışı. Oyunun sonraki sürümünde olmayabilir, o zaman bağ da gerekmez.
    if game.join(DESIGNS).is_dir() {
        // `cfg`'nin kendisi bağlanmaz: içine sunucunun dosyası yazılabilir.
        fs::create_dir_all(folder.join("cfg")).map_err(|e| format!("cfg açılamadı: {e}"))?;
        link_one(folder, game, DESIGNS)?;
    }
    Ok(())
}

fn link_one(folder: &Path, game: &Path, name: &str) -> Result<()> {
    let (from, to) = (folder.join(name), game.join(name));
    let target = fs::canonicalize(&to).map_err(|_| "Rust sunucusunun dosyaları eksik.")?;
    if let Ok(kind) = fs::symlink_metadata(&from).map(|data| data.file_type()) {
        // Windows'ta klasör kavşağı da burada bağ sayılır.
        if !kind.is_symlink() {
            return Err(format!(
                "{} bir bağ değil, dokunulmadı. Klasörü başka yere taşıyıp yeniden deneyin.",
                from.display()
            ));
        }
        if fs::canonicalize(&from).is_ok_and(|now| now == target) {
            return Ok(());
        }
        let removed = if cfg!(windows) {
            fs::remove_dir(&from)
        } else {
            fs::remove_file(&from)
        };
        removed.map_err(|e| format!("Eski bağ kaldırılamadı: {e}"))?;
    }
    connect(folder, name, &to)?;
    // `mklink` hatayı yalnızca yazıyla söyleyebilir.
    if fs::canonicalize(&from).is_ok_and(|now| now == target) {
        return Ok(());
    }
    Err("Oyun dosyalarına bağ kurulamadı. Veri klasörü NTFS biçimli bir diskte olmalı.".into())
}

#[cfg(unix)]
pub fn connect(folder: &Path, name: &str, to: &Path) -> Result<()> {
    std::os::unix::fs::symlink(to, folder.join(name))
        .map_err(|e| format!("Klasöre bağ kurulamadı: {e}"))
}

/// Klasör kavşağı: sembolik bağın tersine yönetici izni istemez. Yol, `%` ve `&` gibi işaretler
/// komut sanılmasın diye ortam değişkeniyle verilir.
#[cfg(windows)]
pub fn connect(folder: &Path, name: &str, to: &Path) -> Result<()> {
    use std::os::windows::process::CommandExt;
    std::process::Command::new("cmd")
        .raw_arg(format!(
            "/d /c mklink /J {} \"%SLICE_HEDEF%\"",
            name.replace('/', "\\")
        ))
        .env("SLICE_HEDEF", to)
        .current_dir(folder)
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .output()
        .map(|_| ())
        .map_err(|e| format!("Klasöre bağ kurulamadı: {e}"))
}

/// Sunucunun söylediği önemli yerler ve ait oldukları harita; kapalıyken de bilinsin.
#[derive(Serialize, Deserialize)]
struct Places {
    map: String,
    places: Vec<Place>,
}

pub fn keep_places(folder: &Path, places: Vec<Place>) -> Result<()> {
    let map = map_name(folder).ok_or("Harita dosyası yok, önemli yerler saklanmadı.")?;
    let text = serde_json::to_vec(&Places { map, places }).map_err(|e| e.to_string())?;
    files::write_atomic(&folder.join(PLACES), &text)
}

/// Son bilinen liste. Harita değiştiyse boş: eski yerler yeni haritada yanlış olur.
fn known_places(folder: &Path) -> Vec<Place> {
    let text = fs::read(folder.join(PLACES)).ok();
    let kept = text.and_then(|text| serde_json::from_slice::<Places>(&text).ok());
    kept.filter(|kept| map_name(folder).as_ref() == Some(&kept.map))
        .map_or_else(Vec::new, |kept| kept.places)
}

pub fn check_player(player: &str) -> Result<()> {
    if steam_id(player) {
        return Ok(());
    }
    Err("Oyuncunun Steam kimliği geçersiz.".into())
}

impl Service {
    pub(crate) async fn install_rust(
        &self,
        instance: &Arc<Instance>,
        report: &mut (dyn FnMut(&str, f32) + Send),
    ) -> Result<()> {
        steam::supported(std::env::consts::OS, std::env::consts::ARCH)?;
        let turn = match self.0.steam.try_lock() {
            Ok(turn) => turn,
            Err(_) => {
                report("Başka bir Rust sunucusu kuruluyor, sıra bekleniyor", 0.0);
                self.0.steam.lock().await
            }
        };
        let refresh = std::mem::take(&mut instance.lock().refresh);
        let build = match steam::installed(self.home()).filter(|_| !refresh) {
            Some(build) => build,
            None => {
                self.shared_files_free()?;
                let free = self.config().free_space;
                let wine = self.wine();
                if let Some(wine) = &wine {
                    crate::backup::check_space(free(self.home()), wine::NEEDED)?;
                    let _one = self.0.wine.lock().await;
                    wine.prepare(self.web(), &mut *report).await?;
                }
                let foreign = wine.is_some();
                steam::install(self.web(), self.home(), free, foreign, &mut *report).await?
            }
        };
        drop(turn);
        report("Ayarlar yazılıyor", 0.98);
        link(instance.folder(), &steam::game_folder(self.home()))?;
        let mut data = instance.lock();
        // Yapı değiştiyse eski sürüm numarası artık doğru değil.
        let old = data
            .record
            .installed
            .take()
            .filter(|old| old.build == build);
        data.record.installed = Some(old.unwrap_or(Installed {
            version: String::new(),
            build,
            java: 0,
            loader: None,
        }));
        instance.save(&data.record)?;
        drop(data);
        if refresh {
            self.forget_versions(build);
        }
        self.mark_outdated();
        Ok(())
    }

    /// Ortak dosyalar yenilendi: öteki sunucuların bildiği sürüm eskidi, açılınca öğrenirler.
    fn forget_versions(&self, build: u32) {
        for other in self.all() {
            let mut data = other.lock();
            let Some(installed) = &mut data.record.installed else {
                continue;
            };
            if other.game != Game::Rust || installed.build == build {
                continue;
            }
            (installed.build, installed.version) = (build, String::new());
            if let Err(e) = other.save(&data.record) {
                eprintln!("{e}");
            }
            let state = data.state.clone();
            other.set(&mut data, state);
        }
    }

    /// Başka bir Rust sunucusu ortak dosyaları kuruyor mu?
    pub(crate) fn game_files_busy(&self, own: &ServerId) -> bool {
        let installing = |other: &Arc<Instance>| {
            other.game == Game::Rust
                && other.id != *own
                && matches!(other.lock().state, State::Installing { .. })
        };
        self.all().iter().any(installing)
    }

    /// Sunucuyu açan Wine; gerekmiyorsa `None`.
    pub(crate) fn wine(&self) -> Option<Wine> {
        Wine::of(self.home(), self.config().rust_wine.as_deref())
    }

    /// Oyun dosyaları Windows'un mu? Carbon'un paketi de ona göredir.
    pub(crate) fn rust_is_windows(&self) -> bool {
        self.wine().is_some() || steam::is_windows_game(&steam::game_folder(self.home()))
    }

    /// Ortak dosyalar değişirken hiçbir Rust sunucusu onları kullanıyor olmasın.
    fn shared_files_free(&self) -> Result<()> {
        for other in self.all() {
            if other.game != Game::Rust {
                continue;
            }
            let data = other.lock();
            let open = matches!(
                data.state,
                State::Starting { .. } | State::Running { .. } | State::Stopping
            ) || data.orphan.is_some_and(|orphan| orphan.alive());
            if open {
                return Err(format!(
                    "Oyun dosyaları ortak: önce \"{}\" sunucusunu durdurun.",
                    data.record.name
                ));
            }
        }
        Ok(())
    }

    pub(crate) fn is_rust(&self, server: &ServerId) -> bool {
        self.instance(server).is_ok_and(|i| i.game == Game::Rust)
    }

    pub(crate) fn rust_only(&self, server: &ServerId) -> Result<Arc<Instance>> {
        let instance = self.instance(server)?;
        if instance.game != Game::Rust {
            return Err("Bu, yalnızca Rust sunucularında var.".into());
        }
        Ok(instance)
    }

    /// Komutun ilk yanıtı.
    pub(crate) async fn ask_rust(&self, server: &ServerId, command: String) -> Result<String> {
        let (reply, answer) = oneshot::channel();
        self.input(server)?
            .try_send(Input::Ask { command, reply })
            .map_err(|_| "Sunucu komutları okumuyor.")?;
        // Yanıt gelmezse gönderici birkaç saniyede düşer.
        let answer = answer.await;
        answer.map_err(|_| {
            "Sunucu yanıt vermedi. Açılışın bitmesini bekleyip yeniden deneyin.".into()
        })
    }

    pub(crate) async fn kick(
        &self,
        server: &ServerId,
        player: &str,
        reason: Option<&str>,
    ) -> Result<Reply> {
        let instance = self.rust_only(server)?;
        check_player(player)?;
        let command = format!("kick {player} {}", quoted(reason.unwrap_or("")));
        let answer = self.ask_rust(server, command).await?;
        if answer.starts_with("Player not found") {
            return Err("Oyuncu oyunda değil.".into());
        }
        instance.note_rust(DeedKind::Kick, player, "", None, reason);
        Ok(Reply::Done)
    }

    /// Oyuncu oyunda değilken de yasaklanabilir.
    pub(crate) async fn ban(
        &self,
        server: &ServerId,
        player: &str,
        reason: Option<&str>,
    ) -> Result<Reply> {
        let instance = self.rust_only(server)?;
        check_player(player)?;
        let name = {
            let data = instance.lock();
            let known = (data.players.iter()).find(|p| p.uuid.as_deref() == Some(player));
            known.map(|p| p.name.clone()).unwrap_or_default()
        };
        let note = reason;
        let reason = quoted(reason.unwrap_or(""));
        let command = format!("banid {player} {} {reason}", quoted(&name));
        let answer = self.ask_rust(server, command).await?;
        if answer.contains("already banned") {
            return Err("Bu oyuncu zaten yasaklı.".into());
        }
        if !answer.starts_with("Banned User") {
            return Err(format!("Yasaklanamadı. Sunucunun yanıtı: {answer}"));
        }
        instance.note_rust(DeedKind::Ban, player, "", None, note);
        // Yasak içerideki oyuncuyu çıkarmıyor olabilir; dışarıdaysa yanıtı önemsizdir.
        let _ = self
            .ask_rust(server, format!("kick {player} {reason}"))
            .await;
        self.keep_bans(server).await
    }

    pub(crate) async fn unban(&self, server: &ServerId, player: &str) -> Result<Reply> {
        let instance = self.rust_only(server)?;
        check_player(player)?;
        let answer = self.ask_rust(server, format!("unban {player}")).await?;
        if !answer.starts_with("Unbanned User") {
            return Err("Bu oyuncu yasaklı değil.".into());
        }
        instance.note_rust(DeedKind::Unban, player, "", None, None);
        self.keep_bans(server).await
    }

    /// Oyun yasakları yalnızca kapanırken yazar; çökerse unutulmasın.
    async fn keep_bans(&self, server: &ServerId) -> Result<Reply> {
        let _ = self.ask_rust(server, "server.writecfg".into()).await;
        Ok(Reply::Done)
    }

    /// Sunucu açık değilse boş. İlk istek birkaç saniye sürebilir.
    pub(crate) async fn things(&self, server: &ServerId) -> Result<Reply> {
        let instance = self.instance(server)?;
        let open = matches!(instance.lock().state, State::Running { .. });
        if instance.game != Game::Rust || !open {
            return Ok(Reply::Things { things: Vec::new() });
        }
        let (reply, things) = oneshot::channel();
        self.input(server)?
            .try_send(Input::Things { reply })
            .map_err(|_| "Sunucu komutları okumuyor.")?;
        match tokio::time::timeout(Duration::from_secs(20), things).await {
            Ok(Ok(things)) => Ok(Reply::Things { things }),
            _ => Err("Sunucu yanıt vermedi.".into()),
        }
    }

    pub(crate) async fn bans(&self, server: &ServerId) -> Result<Reply> {
        let instance = self.rust_only(server)?;
        if matches!(instance.lock().state, State::Running { .. }) {
            let answer = self.ask_rust(server, "bans".into()).await?;
            let bans = rusttrack::bans(&answer).ok_or("Yasak listesi okunamadı.")?;
            return Ok(Reply::Bans { bans });
        }
        let file = data_folder(instance.folder()).join("cfg/bans.cfg");
        Ok(Reply::Bans {
            bans: rusttrack::saved_bans(&files::read_or_empty(&file)?),
        })
    }

    /// Bu oyunda karşılığı olmayan istekler. `None`: genel yoldan yanıtlanır.
    pub(crate) fn rust_answer(&self, ask: &Ask) -> Option<Result<Reply>> {
        let rust = |id: &ServerId| {
            self.instance(id)
                .is_ok_and(|instance| instance.game == Game::Rust)
        };
        let no = |text: &str| Some(Err(text.to_owned()));
        match ask {
            Ask::GameSettings { server } if rust(server) => Some(Ok(Reply::GameSettings {
                settings: GameSettings::default(),
                restart: false,
            })),
            Ask::SetGame { server, .. } if rust(server) => {
                no("Rust sunucusunun oyun ayarları henüz değiştirilemiyor.")
            }
            Ask::Allowed { server } if rust(server) => {
                Some(Ok(Reply::Allowed { names: Vec::new() }))
            }
            Ask::Allow { server, .. } if rust(server) => no("Rust sunucusunda izin listesi yok."),
            Ask::Inventory { server, .. } if rust(server) => {
                no("Rust sunucusu oyuncunun eşyalarını söylemiyor.")
            }
            Ask::Textures { server } if rust(server) => Some(Ok(Reply::Textures {
                textures: Textures::Missing,
            })),
            Ask::GetTextures { server } if rust(server) => {
                no("Özgün dokular yalnızca Minecraft içindir.")
            }
            Ask::Places {
                server,
                world,
                area: [x0, z0, x1, z1],
            } if rust(server) => Some(self.folder(server).map_or_else(
                || Err("Böyle bir sunucu yok.".into()),
                |folder| {
                    let mut places = match world {
                        World::Overworld => known_places(&folder),
                        World::Nether | World::End => Vec::new(),
                    };
                    places.retain(|p| (*x0..*x1).contains(&p.x) && (*z0..*z1).contains(&p.z));
                    Ok(Reply::Places { places })
                },
            )),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::{Temporary, random_hex};

    #[test]
    fn seeds_and_sizes_are_checked() {
        assert_eq!(land(Some("12345"), Some(1500)), Ok((12345, 1500)));
        assert_eq!(land(Some("2147483647"), None), Ok((i32::MAX, USUAL_SIZE)));
        for bad in ["-1", "2147483648", "köy", "1.5"] {
            assert!(land(Some(bad), None).is_err(), "{bad}");
        }
        assert!(land(None, Some(999)).is_err() && land(None, Some(6001)).is_err());
        let first = land(None, None).unwrap().0;
        assert!(first >= 0);
        assert!((0..4).any(|_| land(None, None).unwrap().0 != first));
    }

    /// Bağ kurulur, veri klasörü taşınınca yenilenir, silerken oyun dosyaları yerinde kalır.
    #[test]
    fn the_link_follows_the_game_and_never_harms_it() {
        let name = format!("slice rust & bağ {}", random_hex(8).unwrap());
        let root = Temporary(std::env::temp_dir().join(name));
        let server = root.0.join("koy");
        fs::create_dir_all(&server).unwrap();
        for game in ["eski", "yeni"] {
            let game = root.0.join(game);
            fs::create_dir_all(game.join(SHARED)).unwrap();
            fs::write(game.join(SHARED).join("a"), game.to_str().unwrap()).unwrap();
            fs::create_dir_all(game.join(DESIGNS)).unwrap();
            fs::write(game.join(DESIGNS).join("bot"), game.to_str().unwrap()).unwrap();
            for _ in 0..2 {
                link(&server, &game).unwrap();
            }
            let read = fs::read_to_string(server.join(SHARED).join("a")).unwrap();
            assert_eq!(read, game.to_str().unwrap());
            let read = fs::read_to_string(server.join(DESIGNS).join("bot")).unwrap();
            assert_eq!(read, game.to_str().unwrap());
        }
        fs::remove_dir_all(&server).unwrap();
        assert!(root.0.join("yeni").join(SHARED).join("a").is_file());
        assert!(root.0.join("yeni").join(DESIGNS).join("bot").is_file());

        // Kullanıcının gerçek klasörüne dokunulmaz.
        fs::create_dir_all(server.join(SHARED)).unwrap();
        fs::write(server.join(SHARED).join("benim"), "").unwrap();
        assert!(link(&server, &root.0.join("yeni")).is_err());
        assert!(server.join(SHARED).join("benim").is_file());
    }
}
