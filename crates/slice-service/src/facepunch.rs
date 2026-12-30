//! Rust oyununun sunucusu: kurulum, ortak dosyalar ve bu oyunda henüz olmayan istekler.
//!
//! Oyun dosyaları tek kopyadır ([`steam::game_folder`]). Sunucu kendi klasöründe çalışır, verisini
//! `server/dunya/` altına yazar. Çalışma dizininden okuduğu tek oyun dosyası `Bundles`'tır; o
//! yüzden klasöre yalnızca ona giden bir bağ konur. Gerekçesi ve denenenler docs/rust.md'de.

use std::{fs, path::Path, sync::Arc};

use slice_proto::{Ask, Game, GameSettings, MapInfo, Reply, ServerId, State, Textures};

use crate::{
    Result,
    service::{Installed, Instance, Service},
    steam,
};

const SHARED: &str = "Bundles";
const SIZES: std::ops::RangeInclusive<u32> = 1000..=6000;
const USUAL_SIZE: u32 = 3000;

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

/// Sunucu klasöründeki bağı kurar; veri klasörü taşındıysa yeniler.
pub fn link(folder: &Path, game: &Path) -> Result<()> {
    let (from, to) = (folder.join(SHARED), game.join(SHARED));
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
    connect(folder, &to)?;
    // `mklink` hatayı yalnızca yazıyla söyleyebilir.
    if fs::canonicalize(&from).is_ok_and(|now| now == target) {
        return Ok(());
    }
    Err("Oyun dosyalarına bağ kurulamadı. Veri klasörü NTFS biçimli bir diskte olmalı.".into())
}

#[cfg(unix)]
fn connect(folder: &Path, to: &Path) -> Result<()> {
    std::os::unix::fs::symlink(to, folder.join(SHARED))
        .map_err(|e| format!("Oyun dosyalarına bağ kurulamadı: {e}"))
}

/// Klasör kavşağı: sembolik bağın tersine yönetici izni istemez. Yol, `%` ve `&` gibi işaretler
/// komut sanılmasın diye ortam değişkeniyle verilir.
#[cfg(windows)]
fn connect(folder: &Path, to: &Path) -> Result<()> {
    use std::os::windows::process::CommandExt;
    std::process::Command::new("cmd")
        .raw_arg(format!("/d /c mklink /J {SHARED} \"%SLICE_HEDEF%\""))
        .env("SLICE_HEDEF", to)
        .current_dir(folder)
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .output()
        .map(|_| ())
        .map_err(|e| format!("Oyun dosyalarına bağ kurulamadı: {e}"))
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
        let build = match steam::installed(self.home()) {
            Some(build) => build,
            None => {
                self.shared_files_free()?;
                let free = self.config().free_space;
                steam::install(self.web(), self.home(), free, &mut *report).await?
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
        instance.save(&data.record)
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
            Ask::BackUp { server }
            | Ask::Restore { server, .. }
            | Ask::PlanBackups { server, .. }
                if rust(server) =>
            {
                no("Rust sunucularında yedek henüz yok.")
            }
            // Sözleşme güncellemeden önce yedek istiyor.
            Ask::Update { server, .. } if rust(server) => {
                no("Rust sunucuları henüz güncellenemiyor.")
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
            // Rust haritası ayrı yazılıyor.
            Ask::Map { server, .. } if rust(server) => Some(Ok(Reply::Map {
                map: MapInfo {
                    max_zoom: 0,
                    area: None,
                    spawn: None,
                    seeded: false,
                },
            })),
            Ask::Places { server, .. } if rust(server) => {
                Some(Ok(Reply::Places { places: Vec::new() }))
            }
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
        assert_eq!(land(Some("2147483647"), None), Ok((i32::MAX, 3000)));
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
            for _ in 0..2 {
                link(&server, &game).unwrap();
            }
            let read = fs::read_to_string(server.join(SHARED).join("a")).unwrap();
            assert_eq!(read, game.to_str().unwrap());
        }
        fs::remove_dir_all(&server).unwrap();
        assert!(root.0.join("yeni").join(SHARED).join("a").is_file());

        // Kullanıcının gerçek klasörüne dokunulmaz.
        fs::create_dir_all(server.join(SHARED)).unwrap();
        fs::write(server.join(SHARED).join("benim"), "").unwrap();
        assert!(link(&server, &root.0.join("yeni")).is_err());
        assert!(server.join(SHARED).join("benim").is_file());
    }
}
