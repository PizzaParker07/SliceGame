//! Rust dünyası nereden gelsin: oyun üretsin, bir adresten insin ya da bu bilgisayardaki dosya olsun.
//!
//! Oyuna yalnızca `server.levelurl` verilir. Oyun haritayı kendi klasöründeki `server/<kimlik>/`
//! altına indirir ama çalışma dizinindeki `server/<kimlik>/` altında arar. Bu ikisi Linux'ta ve
//! oyunun kendi kopyasından açılan sunucuda ayrı yerdir, bir bağla birleştirilir (gerçek sunucuda denendi, docs/rust.md).

use std::{
    fs,
    net::IpAddr,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use slice_proto::{MapCheck, MapChoice, Reply, ServerId};
use slice_rustmap::MapFile;

use crate::{
    Result, facepunch, files, modrinth,
    rustrun::IDENTITY,
    rustset::check_link,
    service::{Instance, Record, Service},
    wine::Wine,
    wipe::Intent,
    wipefiles::Goes,
};

/// Sunucunun klasöründe, bilgisayardan seçilen haritanın durduğu yer.
pub const FOLDER: &str = "harita";
/// Hazır haritayla açılan sunucunun kimliği bununla başlar.
pub const LINK: &str = "ozel-";
/// 6000 metrelik haritalar yaklaşık 100 MB; süslüsü daha büyük olabilir.
const MOST: usize = 400 * 1024 * 1024;

/// Hazır harita; kayıtta durur.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Url(String),
    /// Kullanıcının dosyasının adı ve [`FOLDER`] içindeki kopyasının adı.
    File {
        name: String,
        copy: String,
    },
}

/// Arayüze gösterilen.
pub fn shown(record: &Record) -> MapChoice {
    match &record.map {
        Some(Source::Url(url)) => MapChoice::Url { url: url.clone() },
        Some(Source::File { name, .. }) => MapChoice::File { path: name.clone() },
        None => MapChoice::Made {
            seed: record.seed.as_deref().and_then(|seed| seed.parse().ok()),
            size: record.world_size.unwrap_or(facepunch::USUAL_SIZE),
        },
    }
}

/// Oyuna verilecek adres.
pub fn address(source: &Source, folder: &Path, wine: Option<&Wine>) -> Result<String> {
    let copy = match source {
        Source::Url(url) => return Ok(url.clone()),
        Source::File { copy, .. } => folder.join(FOLDER).join(copy),
    };
    if !copy.is_file() {
        return Err("Haritanın dosyası yok. Ayarlar'dan haritayı yeniden seçin.".into());
    }
    let path = match wine {
        Some(wine) => wine.path(&copy)?,
        None => copy.into_os_string(),
    };
    let path = path.to_str().ok_or("Haritanın yolu okunamıyor.")?;
    let path = path.replace('\\', "/");
    Ok(format!("file:///{}", path.trim_start_matches('/')))
}

/// Hazır haritayla açılacak sunucunun kimliği; iki klasördeki bağları da kurar. Sunucu oyunun
/// klasöründe çalışıyorsa gerekmez.
///
/// `game`: çalıştırılacak programın klasörü. Oyun haritayı onun altına indirir.
pub fn identity(id: &ServerId, folder: &Path, game: &Path) -> Result<String> {
    let failed = |e: std::io::Error| format!("Haritanın klasörüne bağ kurulamadı: {e}");
    let name = format!("{LINK}{}", id.0);
    let (own, shared) = (folder.join("server"), game.join("server"));
    let data = own.join(IDENTITY);
    fs::create_dir_all(&data).map_err(failed)?;
    fs::create_dir_all(&shared).map_err(failed)?;
    // Silinmiş sunuculardan kalanlar.
    for old in fs::read_dir(&shared).map_err(failed)?.flatten() {
        let ours = old.file_name().to_string_lossy().starts_with(LINK);
        if ours && old.path().is_symlink() && !old.path().exists() {
            let _ = unlink(&old.path());
        }
    }
    let target = fs::canonicalize(&data).map_err(failed)?;
    for place in [own, shared] {
        let link = place.join(&name);
        let leads = || fs::canonicalize(&link).is_ok_and(|now| now == target);
        if leads() {
            continue;
        }
        if link.is_symlink() {
            unlink(&link).map_err(failed)?;
        }
        facepunch::connect(&place, &name, &data)?;
        // `mklink` hatayı yalnızca yazıyla söyleyebilir.
        if !leads() {
            return Err("Haritanın klasörüne bağ kurulamadı.".into());
        }
    }
    Ok(name)
}

/// Yalnız bağın kendisini siler.
fn unlink(link: &Path) -> std::io::Result<()> {
    if cfg!(windows) {
        fs::remove_dir(link)
    } else {
        fs::remove_file(link)
    }
}

/// Oyuncuların bilgisayarı bu adrese ulaşabilir mi? Ad sorulmaz, yalnız yazılışına bakılır.
fn is_private(url: &str) -> bool {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
    let host = match host.strip_prefix('[') {
        Some(six) => six.split(']').next().unwrap_or(""),
        None => host.split(':').next().unwrap_or(""),
    };
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(at)) => {
            at.is_private() || at.is_loopback() || at.is_link_local() || at.is_unspecified()
        }
        Ok(IpAddr::V6(at)) => at.is_loopback() || at.is_unspecified(),
        Err(_) => !host.contains('.') || host.ends_with(".local"),
    }
}

/// Adresin yazılışı; indirilmez.
pub fn check_address(url: &str) -> Result<()> {
    check_link(url)?;
    if is_private(url) {
        return Err(
            "Bu adres yalnız sizin ağınızda açılır. Oyuncular haritayı buradan indirecek, \
             herkese açık olmalı."
                .into(),
        );
    }
    Ok(())
}

/// Dosya gerçekten harita mı ve kaç metre?
fn inspect(name: String, bytes: &[u8]) -> Result<MapCheck> {
    let page = bytes.trim_ascii_start().starts_with(b"<");
    let map = MapFile::read(bytes).map_err(|e| {
        if page {
            "Bu adres dosyanın kendisini değil bir sayfayı açıyor. Doğrudan indirme adresi gerekir."
                .to_owned()
        } else {
            format!("Bu dosya Rust haritası değil ya da bozuk: {e}")
        }
    })?;
    Ok(MapCheck {
        name,
        bytes: bytes.len() as u64,
        size: map.size,
    })
}

/// Adresin gösterilecek dosya adı.
fn file_name(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let name = path.rsplit('/').next().unwrap_or("");
    if name.is_empty() { "harita" } else { name }.to_owned()
}

impl Service {
    async fn load_map(&self, map: &MapChoice) -> Result<(MapCheck, Vec<u8>)> {
        let (name, bytes) = match map {
            MapChoice::Made { .. } => return Err("Üretilecek harita incelenemez.".into()),
            MapChoice::Url { url } => {
                let url = url.trim();
                if url.is_empty() {
                    return Err("Haritanın adresini yazın.".into());
                }
                check_address(url)?;
                let reply = self.web().open(url).await?;
                let big = "Harita dosyası beklenenden büyük (en çok 400 MB).";
                (file_name(url), modrinth::take(reply, MOST, big).await?)
            }
            MapChoice::File { path } => {
                let path = PathBuf::from(path.trim());
                let name = path.file_name().and_then(|name| name.to_str());
                let name = name.ok_or("Dosyanın adı okunamıyor.")?.to_owned();
                if !name.to_lowercase().ends_with(".map") {
                    return Err("Harita dosyasının adı .map ile bitmeli.".into());
                }
                let read = move || -> Result<Vec<u8>> {
                    let failed = |e: std::io::Error| format!("Harita okunamadı: {e}");
                    let data = fs::metadata(&path).map_err(failed)?;
                    if !data.is_file() || data.len() > MOST as u64 {
                        return Err("Harita dosyası beklenenden büyük (en çok 400 MB).".into());
                    }
                    fs::read(&path).map_err(failed)
                };
                let bytes = tokio::task::spawn_blocking(read).await;
                (name, bytes.map_err(|_| "Harita okunamadı.")??)
            }
        };
        let look = move || inspect(name, &bytes).map(|check| (check, bytes));
        (tokio::task::spawn_blocking(look).await).map_err(|_| "Harita dosyası bozuk.")?
    }

    pub(crate) async fn check_map(&self, map: &MapChoice) -> Result<Reply> {
        let (check, _) = self.load_map(map).await?;
        Ok(Reply::MapCheck { check })
    }

    pub(crate) async fn set_map(
        &self,
        server: &ServerId,
        map: MapChoice,
        blueprints: bool,
    ) -> Result<Reply> {
        self.not_closing()?;
        let instance = self.rust_only(server)?;
        let intent = self.map_intent(&instance, map, blueprints).await?;
        self.begin_wipe(&instance, intent)?;
        Ok(Reply::Done)
    }

    /// Bu haritayla yapılacak sıfırlama. Hazır haritayı indirir ve denetler; dünyaya dokunmaz.
    pub(crate) async fn map_intent(
        &self,
        instance: &Instance,
        map: MapChoice,
        blueprints: bool,
    ) -> Result<Intent> {
        let made = |seed, world_size, map| Intent {
            goes: Goes {
                world: true,
                blueprints,
                ..Goes::default()
            },
            seed,
            world_size,
            map,
            plans: Vec::new(),
            due: None,
        };
        if let MapChoice::Made { seed, size } = map {
            let seed = seed.map(|seed| seed.to_string());
            let (seed, size) = facepunch::land(seed.as_deref(), Some(size))?;
            return Ok(made(seed.to_string(), size, None));
        }
        let (check, bytes) = self.load_map(&map).await?;
        let source = match map {
            MapChoice::Url { url } => Source::Url(url.trim().to_owned()),
            _ => {
                let copy = format!("{}.map", files::hex(&Sha256::digest(&bytes)[..8]));
                let folder = instance.folder().join(FOLDER);
                fs::create_dir_all(&folder).map_err(|e| format!("Haritaya yer açılamadı: {e}"))?;
                files::write_atomic(&folder.join(&copy), &bytes)?;
                let name = check.name;
                Source::File { name, copy }
            }
        };
        // Hazır haritadan üretilene dönülürse eski tohum hatırlansın.
        let seed = instance.lock().record.seed.clone().unwrap_or_default();
        Ok(made(seed, check.size, Some(source)))
    }
}

/// Artık kullanılmayan kopyalar.
pub fn tidy(folder: &Path, now: Option<&Source>) {
    let kept = match now {
        Some(Source::File { copy, .. }) => Some(copy.as_str()),
        _ => None,
    };
    for old in fs::read_dir(folder.join(FOLDER))
        .into_iter()
        .flatten()
        .flatten()
    {
        if old.file_name().to_str() != kept {
            let _ = fs::remove_file(old.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_public_addresses_reach_the_players() {
        for home in [
            "http://localhost/a.map",
            "http://192.168.1.5:8080/a.map",
            "https://127.0.0.1/a.map",
            "http://[::1]/a.map",
            "http://bilgisayar/a.map",
            "http://ev.local/a.map",
            "https://ben@10.0.0.2/a.map",
        ] {
            assert!(is_private(home), "{home}");
        }
        for open in [
            "https://example.com/a.map?dl=1",
            "http://93.184.216.34/a.map",
            "https://example.com:8443/a.map",
        ] {
            assert!(!is_private(open), "{open}");
        }
    }

    #[test]
    fn a_page_is_not_mistaken_for_a_map() {
        let said = inspect("a.map".into(), b"\n<!doctype html>").unwrap_err();
        assert!(said.contains("sayfa"), "{said}");
        let said = inspect("a.map".into(), b"xx").unwrap_err();
        assert!(said.contains("haritası değil"), "{said}");
        assert_eq!(file_name("https://a.b/x/Koy.map?dl=1"), "Koy.map");
        assert_eq!(file_name("https://a.b/"), "harita");
    }

    #[test]
    fn both_folders_lead_to_the_same_world() {
        let root =
            std::env::temp_dir().join(format!("slice-hrt-{}", files::random_hex(4).unwrap()));
        let root = files::Temporary(root);
        let (folder, game) = (root.0.join("servers/koy"), root.0.join("rust"));
        fs::create_dir_all(&folder).unwrap();
        let id = ServerId("koy".into());
        for _ in 0..2 {
            let name = identity(&id, &folder, &game).unwrap();
            assert_eq!(name, "ozel-koy");
            fs::write(game.join("server/ozel-koy/a.map"), "x").unwrap();
            assert!(folder.join("server/ozel-koy/a.map").is_file());
            assert!(folder.join("server/dunya/a.map").is_file());
        }
    }
}
