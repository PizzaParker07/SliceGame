//! Eşya simgeleri: Minecraft Item Gallery'den gerektikçe iner, bilgisayarda saklanır.
//! Resimler Mojang'ındır; repoya ve kurulum paketine konmaz. Yalnızca eşya adı gönderilir.

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use image::ImageFormat;
use reqwest::StatusCode;
use serde::Deserialize;
use tokio::sync::Semaphore;

use crate::{Result, files, install::web_error, modrinth::body};

/// Bir resim için fazlasıyla yeter.
const MOST: usize = 8 * 1024 * 1024;
/// Kurulu Rust oyununun resimleri 512 piksel dolayında, birkaçı daha büyük.
const WIDEST: u32 = 2048;
/// Bulunamayan ad bu kadar süre yeniden sorulmaz.
const FORGET: Duration = Duration::from_secs(24 * 3600);
/// Rust'ın adresi bizimdir; yeni eklenen eşya bir gün beklemesin.
const FORGET_RUST: Duration = Duration::from_secs(3600);
/// Site yanıt vermiyorsa her simge için ayrı ayrı beklenmesin.
const REST: Duration = Duration::from_secs(60);

#[derive(Default)]
struct Known {
    /// Bakılacak sürümler, en yeniden tabana.
    versions: Option<(Instant, Vec<String>)>,
    missing: HashMap<String, Instant>,
    down: Option<Instant>,
}

/// Resimler nereden?
#[derive(Clone, Copy, PartialEq, Eq)]
enum Site {
    /// Minecraft Item Gallery: sürüm sürüm.
    Gallery,
    /// `<adres>/<kısa ad>.webp`; 128 piksel gelir, küçültülüp PNG olarak saklanır.
    Rust,
}

pub struct Items {
    site: Site,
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
        Self::of(Site::Gallery, base, home.join("esyalar"))
    }

    /// Rust'ın eşyaları.
    pub fn rust(base: &str, home: &Path) -> Result<Self> {
        Self::of(Site::Rust, base, home.join("rust-esyalar"))
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// Çözülebilen, makul boyutta bir resim; en çok [`crate::rusticons::SIDE`] piksel.
    pub fn picture(bytes: &[u8]) -> Option<image::RgbaImage> {
        let format = match bytes {
            [b'R', b'I', b'F', b'F', ..] => ImageFormat::WebP,
            _ => ImageFormat::Png,
        };
        let image = decode(bytes, format)?;
        let side = crate::rusticons::SIDE;
        let large = image.width() > side || image.height() > side;
        Some(if large {
            image.thumbnail(side, side).into_rgba8()
        } else {
            image.into_rgba8()
        })
    }

    fn valid(&self, name: &str) -> bool {
        match self.site {
            Site::Gallery => valid(name),
            // Kısa adda nokta olur; klasör dışına çıkaracak bir şey olmaz.
            Site::Rust => crate::itemlist::valid_short(name) && !name.starts_with('.'),
        }
    }

    fn of(site: Site, base: &str, folder: PathBuf) -> Result<Self> {
        let client = reqwest::Client::builder()
            .user_agent(concat!("SliceGame/", env!("CARGO_PKG_VERSION")))
            .https_only(base.starts_with("https://"))
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .read_timeout(Duration::from_secs(15))
            .build()
            .map_err(|e| format!("Ağ istemcisi kurulamadı: {e}"))?;
        Ok(Self {
            site,
            client,
            base: base.trim_end_matches('/').into(),
            folder,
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
        if !self.valid(name) {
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
            let forget = match self.site {
                Site::Gallery => FORGET,
                Site::Rust => FORGET_RUST,
            };
            if recent(known.missing.get(name), forget) {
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
        if self.site == Site::Rust {
            let webp = self.get(format!("{}/{name}.webp", self.base)).await?;
            let small = webp.and_then(|webp| {
                let mut out = std::io::Cursor::new(Vec::new());
                let image = Self::picture(&webp)?;
                image.write_to(&mut out, ImageFormat::Png).ok()?;
                Some(out.into_inner())
            });
            return Ok(small);
        }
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
    decode(bytes, ImageFormat::Png).is_some()
}

fn decode(bytes: &[u8], format: ImageFormat) -> Option<image::DynamicImage> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes));
    reader.set_format(format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(WIDEST);
    limits.max_image_height = Some(WIDEST);
    limits.max_alloc = Some(32 * 1024 * 1024);
    reader.limits(limits);
    reader.decode().ok()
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
