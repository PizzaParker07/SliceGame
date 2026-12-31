//! Rust oyuncusunun Steam profil resmi. Steam'e yalnız oyuncunun SteamID'si gider; anahtar istemeyen,
//! herkese açık profil sayfası okunur. Gizli profilin de resmi görünür.

use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};

use reqwest::{StatusCode, Url};

use crate::{
    Result, Service,
    faces::{encoded, fresh},
    files,
    install::web_error,
    modrinth::body,
    rusttrack::steam_id,
};

const PAGE: usize = 512 * 1024;
const PICTURE: usize = 512 * 1024;
/// Resmin kenarı; Steam'in büyük boyu 184'tür.
const WIDEST: u32 = 512;
/// Steam yanıt vermiyorsa ya da sınır koyduysa her oyuncu için ayrı ayrı beklenmesin.
const REST: Duration = Duration::from_secs(60);

pub struct SteamFaces {
    client: reqwest::Client,
    site: Url,
    /// Aynı anda tek istek; başarısızsa ne zaman.
    turn: tokio::sync::Mutex<Option<Instant>>,
}

/// Sayfadaki büyük resmin adresi.
fn address(page: &str) -> Option<&str> {
    let rest = page.split_once("<avatarFull>")?.1;
    let inside = rest.split_once("</avatarFull>")?.0.trim();
    let inside = inside.strip_prefix("<![CDATA[").unwrap_or(inside);
    Some(inside.strip_suffix("]]>").unwrap_or(inside).trim())
}

/// Sayfa başka bir yeri gösteremesin: yalnız Steam'in resim sunucuları.
fn trusted(url: &Url, site: &Url) -> bool {
    if site.scheme() != "https" {
        // Testlerdeki sahte site.
        return url.host_str() == site.host_str();
    }
    let host = url.host_str().unwrap_or_default();
    url.scheme() == "https" && host.ends_with(".steamstatic.com") && url.port().is_none()
}

fn picture(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(WIDEST);
    limits.max_image_height = Some(WIDEST);
    reader.limits(limits);
    encoded(&reader.decode().ok()?.into_rgba8())
}

impl SteamFaces {
    pub fn new(site: &str) -> Result<Self> {
        let site = Url::parse(site).map_err(|e| format!("Steam adresi geçersiz: {e}"))?;
        let home = site.host_str().map(str::to_owned);
        // Özel adı olan profil, aynı sitede o ada yönlendirilir.
        let policy = reqwest::redirect::Policy::custom(move |attempt| {
            let same = attempt.url().host_str() == home.as_deref();
            match same && attempt.previous().len() < 4 {
                true => attempt.follow(),
                false => attempt.stop(),
            }
        });
        let client = reqwest::Client::builder()
            .user_agent(concat!("SliceGame/", env!("CARGO_PKG_VERSION")))
            .https_only(site.scheme() == "https")
            .redirect(policy)
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(20))
            .build()
            .map_err(|e| format!("Ağ istemcisi kurulamadı: {e}"))?;
        Ok(Self {
            client,
            site,
            turn: tokio::sync::Mutex::default(),
        })
    }

    async fn get(&self, url: Url, most: usize) -> Result<Vec<u8>> {
        let reply = self.client.get(url).send().await;
        let reply = reply.map_err(|e| web_error(&e))?;
        if reply.status() != StatusCode::OK {
            return Err(format!("Steam {} yanıtını verdi.", reply.status()));
        }
        body(reply, most).await
    }

    /// `Ok(None)`: böyle bir hesap yok.
    async fn fetch(&self, id: &str) -> Result<Option<Vec<u8>>> {
        let mut page = self.site.clone();
        page.set_path(&format!("/profiles/{id}"));
        page.set_query(Some("xml=1"));
        let page = self.get(page, PAGE).await?;
        let page = String::from_utf8_lossy(&page);
        let found = address(&page).and_then(|text| Url::parse(text).ok());
        let Some(url) = found.filter(|url| trusted(url, &self.site)) else {
            return Ok(None);
        };
        Ok(picture(&self.get(url, PICTURE).await?))
    }

    async fn face(&self, id: &str, folder: &Path) -> Option<Vec<u8>> {
        let path = folder.join(format!("{id}.png"));
        if let Some(kept) = fresh(&path) {
            return Some(kept);
        }
        let mut failed = self.turn.lock().await;
        // Sıra beklerken başka bir istek indirmiş olabilir.
        if let Some(kept) = fresh(&path) {
            return Some(kept);
        }
        if failed.is_none_or(|at| at.elapsed() > REST) {
            match self.fetch(id).await {
                Ok(Some(png)) => {
                    let _ = fs::create_dir_all(folder);
                    let _ = files::write_atomic(&path, &png);
                    *failed = None;
                }
                Ok(None) => {}
                Err(_) => *failed = Some(Instant::now()),
            }
        }
        // Ulaşılamıyorsa eskisi hiç yoktan iyidir.
        fs::read(&path).ok()
    }
}

impl Service {
    /// `None`: SteamID değil, hesap yok ya da Steam'e ulaşılamıyor.
    pub(crate) async fn steam_face(&self, id: &str) -> Option<Vec<u8>> {
        if !steam_id(id) {
            return None;
        }
        let folder = self.home().join("yuzler");
        self.0.steam_faces.face(id, &folder).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Valve'ın kurucusunun herkese açık profili.
    #[tokio::test]
    #[ignore = "Steam'e bağlanır"]
    async fn a_real_picture_arrives() {
        let faces = SteamFaces::new("https://steamcommunity.com").unwrap();
        let png = faces.fetch("76561197960287930").await.unwrap().unwrap();
        let picture = image::load_from_memory(&png).unwrap();
        assert_eq!((picture.width(), picture.height()), (184, 184));
        assert_eq!(faces.fetch("76561197960265728").await, Ok(None));
    }

    #[test]
    fn only_steams_own_pictures_are_fetched() {
        // 31 Aralık 2026'daki gerçek yanıttan.
        let page = "<profile>\n\t<avatarMedium><![CDATA[https://avatars.akamai.steamstatic.com/c5_medium.jpg]]></avatarMedium>\n\t<avatarFull><![CDATA[https://avatars.akamai.steamstatic.com/c5_full.jpg]]></avatarFull>";
        let found = address(page).unwrap();
        assert_eq!(found, "https://avatars.akamai.steamstatic.com/c5_full.jpg");
        assert_eq!(address("<html>hata</html>"), None);
        let site = Url::parse("https://steamcommunity.com").unwrap();
        let ok = |url: &str| trusted(&Url::parse(url).unwrap(), &site);
        assert!(ok(found));
        for bad in [
            "http://avatars.steamstatic.com/a.jpg",
            "https://steamstatic.com.kotu.org/a.jpg",
            "https://127.0.0.1/a.jpg",
            "https://avatars.steamstatic.com:8443/a.jpg",
        ] {
            assert!(!ok(bad), "{bad}");
        }
    }
}
