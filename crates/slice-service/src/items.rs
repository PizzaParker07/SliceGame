//! Eşya simgeleri: Minecraft Item Gallery'den gerektikçe iner, bilgisayarda saklanır.
//! Resimler Mojang'ındır; repoya ve kurulum paketine konmaz. Yalnızca eşya adı gönderilir.

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use reqwest::StatusCode;
use serde::Deserialize;
use tokio::sync::Semaphore;

use crate::{Result, files, install::web_error, modrinth::body};

const MOST: usize = 256 * 1024;
const WIDEST: u32 = 512;
/// Bulunamayan ad bu kadar süre yeniden sorulmaz.
const FORGET: Duration = Duration::from_secs(24 * 3600);
/// Site yanıt vermiyorsa her simge için ayrı ayrı beklenmesin.
const REST: Duration = Duration::from_secs(60);

#[derive(Default)]
struct Known {
    /// Bakılacak sürümler, en yeniden tabana.
    versions: Option<(Instant, Vec<String>)>,
    missing: HashMap<String, Instant>,
    down: Option<Instant>,
}

pub struct Items {
    client: reqwest::Client,
    base: String,
    folder: PathBuf,
    known: Mutex<Known>,
    turns: Semaphore,
}

#[derive(Deserialize)]
struct Versions {
    versions: Vec<String>,
    base: Option<String>,
}

fn valid(name: &str) -> bool {
    let plain = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_';
    (1..=64).contains(&name.len()) && name.bytes().all(plain)
}

impl Items {
    pub fn new(base: &str, home: &Path) -> Result<Self> {
        let client = reqwest::Client::builder()
            .user_agent(concat!("SliceGame/", env!("CARGO_PKG_VERSION")))
            .https_only(base.starts_with("https://"))
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .read_timeout(Duration::from_secs(15))
            .build()
            .map_err(|e| format!("Ağ istemcisi kurulamadı: {e}"))?;
        Ok(Self {
            client,
            base: base.trim_end_matches('/').into(),
            folder: home.join("esyalar"),
            known: Mutex::default(),
            turns: Semaphore::new(6),
        })
    }

    fn known(&self) -> MutexGuard<'_, Known> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `None`: böyle bir simge yok ya da şu an alınamıyor.
    pub async fn icon(&self, name: &str) -> Option<Vec<u8>> {
        self.find(name).await.ok().flatten()
    }

    /// `Ok(None)`: böyle bir simge yok. `Err`: şu an alınamıyor.
    pub async fn find(&self, name: &str) -> Result<Option<Vec<u8>>> {
        if !valid(name) {
            return Ok(None);
        }
        let path = self.folder.join(format!("{name}.png"));
        if let Ok(png) = tokio::fs::read(&path).await {
            return Ok(Some(png));
        }
        let _turn = self.turns.acquire().await.map_err(|e| e.to_string())?;
        {
            let known = self.known();
            let recent = |at: Option<&Instant>, rest| at.is_some_and(|at| at.elapsed() < rest);
            if recent(known.missing.get(name), FORGET) {
                return Ok(None);
            }
            if recent(known.down.as_ref(), REST) {
                return Err("Simge sitesi yanıt vermiyor.".into());
            }
        }
        match self.fetch(name).await {
            Ok(Some(png)) => {
                let _ = fs::create_dir_all(&self.folder);
                let _ = files::write_atomic(&path, &png);
                Ok(Some(png))
            }
            Ok(None) => {
                let mut known = self.known();
                // Uydurma adlarla bellek dolmasın.
                if known.missing.len() > 5000 {
                    known.missing.clear();
                }
                known.missing.insert(name.into(), Instant::now());
                Ok(None)
            }
            Err(e) => {
                self.known().down = Some(Instant::now());
                Err(e)
            }
        }
    }

    async fn versions(&self) -> Result<Vec<String>> {
        if let Some((at, versions)) = &self.known().versions
            && at.elapsed() < FORGET
        {
            return Ok(versions.clone());
        }
        let url = format!("{}/images-v2/versions.json", self.base);
        let bytes = self.get(url).await?.ok_or("Sürüm listesi yok.")?;
        let found: Versions =
            serde_json::from_slice(&bytes).map_err(|_| "Sürüm listesi anlaşılamadı.")?;
        let plain = |v: &String| {
            let ok = |b: u8| b.is_ascii_alphanumeric() || b == b'.' || b == b'-';
            !v.is_empty() && v.len() <= 32 && !v.contains("..") && v.bytes().all(ok)
        };
        let mut versions = found.versions;
        versions.extend(found.base.filter(|base| !versions.contains(base)));
        versions.retain(plain);
        versions.truncate(8);
        self.known().versions = Some((Instant::now(), versions.clone()));
        Ok(versions)
    }

    async fn fetch(&self, name: &str) -> Result<Option<Vec<u8>>> {
        for version in self.versions().await? {
            let url = format!("{}/images-v2/{version}/{name}.png", self.base);
            if let Some(png) = self.get(url).await?.filter(|png| is_png(png)) {
                return Ok(Some(png));
            }
        }
        Ok(None)
    }

    /// 404 `None` olur.
    async fn get(&self, url: String) -> Result<Option<Vec<u8>>> {
        let reply = self
            .client
            .get(url)
            .send()
            .await
            .map_err(|e| web_error(&e))?;
        if reply.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        let reply = reply.error_for_status().map_err(|e| web_error(&e))?;
        Ok(Some(body(reply, MOST).await?))
    }
}

/// Gerçekten çözülebilen, makul boyutta bir PNG mi?
fn is_png(bytes: &[u8]) -> bool {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes));
    reader.set_format(image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(WIDEST);
    limits.max_image_height = Some(WIDEST);
    limits.max_alloc = Some(8 * 1024 * 1024);
    reader.limits(limits);
    reader.decode().is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_pictures_are_checked() {
        for bad in [
            "",
            "a/b",
            "..",
            "Diamond",
            "a.png",
            "minecraft:bread",
            &"a".repeat(65),
        ] {
            assert!(!valid(bad), "{bad}");
        }
        assert!(valid("diamond_sword"));
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::new(32, 32)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        assert!(is_png(png.get_ref()));
        assert!(!is_png(&png.get_ref()[..40]));
        assert!(!is_png(b"<html>"));
    }
}
