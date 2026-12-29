//! Oyuncuların yüzleri: görünüm dosyası Mojang'dan iner, yalnızca 8×8 yüz ve şapka saklanır.
//! Mojang'a oyuncunun adı ya da kimliği gider; oyunun kendisi de aynısını yapar.

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant, SystemTime},
};

use base64::Engine;
use image::{RgbaImage, imageops};
use reqwest::StatusCode;
use serde::Deserialize;
use tokio::sync::Semaphore;

use crate::{
    Result, Service, allow, console::valid_name, files, install::web_error, modrinth::body,
};

/// Görünüm değişmiş olabilir; bu kadar sonra yeniden bakılır.
const FRESH: Duration = Duration::from_secs(24 * 3600);
/// Mojang yanıt vermiyorsa ya da sınır koyduysa her yüz için ayrı ayrı beklenmesin.
const REST: Duration = Duration::from_secs(60);
const MOST: usize = 256 * 1024;

#[derive(Default)]
struct Known {
    /// Küçük harfle ad → kimlik; `None`: böyle bir hesap yok.
    ids: HashMap<String, (Instant, Option<String>)>,
    /// Yüzü olmayan (oyunun hazır görünümünü kullanan) kimlikler.
    faceless: HashMap<String, Instant>,
    down: Option<Instant>,
}

pub struct Faces {
    client: reqwest::Client,
    sessions: String,
    skins: String,
    folder: PathBuf,
    known: Mutex<Known>,
    turns: Semaphore,
}

#[derive(Deserialize)]
struct Profile {
    #[serde(default)]
    properties: Vec<Property>,
}

#[derive(Deserialize)]
struct Property {
    name: String,
    value: String,
}

fn recent(at: Option<&Instant>, rest: Duration) -> bool {
    at.is_some_and(|at| at.elapsed() < rest)
}

/// Mojang hesabının kimliği (sürüm 4), çizgisiz. Çevrimdışı kipinki sürüm 3'tür.
fn account(uuid: &str) -> Option<String> {
    let hex = uuid.replace('-', "").to_ascii_lowercase();
    let good = hex.len() == 32 && hex.bytes().all(|b| b.is_ascii_hexdigit());
    (good && hex.as_bytes()[12] == b'4').then_some(hex)
}

impl Faces {
    pub fn new(sessions: &str, skins: &str, home: &Path) -> Result<Self> {
        let secure = [sessions, skins].iter().all(|b| b.starts_with("https://"));
        let client = reqwest::Client::builder()
            .user_agent(concat!("SliceGame/", env!("CARGO_PKG_VERSION")))
            .https_only(secure)
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .read_timeout(Duration::from_secs(15))
            .build()
            .map_err(|e| format!("Ağ istemcisi kurulamadı: {e}"))?;
        Ok(Self {
            client,
            sessions: sessions.trim_end_matches('/').into(),
            skins: skins.trim_end_matches('/').into(),
            folder: home.join("yuzler"),
            known: Mutex::default(),
            turns: Semaphore::new(2),
        })
    }

    fn known(&self) -> MutexGuard<'_, Known> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn down(&self) -> bool {
        recent(self.known().down.as_ref(), REST)
    }

    async fn face(&self, id: &str) -> Option<Vec<u8>> {
        let path = self.folder.join(format!("{id}.png"));
        if let Some(png) = fresh(&path) {
            return Some(png);
        }
        let _turn = self.turns.acquire().await.ok()?;
        // Sıra beklerken başka bir istek indirmiş olabilir.
        if let Some(png) = fresh(&path) {
            return Some(png);
        }
        if !self.down() && !recent(self.known().faceless.get(id), FRESH) {
            match self.fetch(id).await {
                Ok(Some(png)) => {
                    let _ = fs::create_dir_all(&self.folder);
                    let _ = files::write_atomic(&path, &png);
                    return Some(png);
                }
                Ok(None) => {
                    self.known().faceless.insert(id.into(), Instant::now());
                    // Hazır görünüme dönmüş; eskisini gösterme.
                    let _ = fs::remove_file(&path);
                }
                Err(_) => self.known().down = Some(Instant::now()),
            }
        }
        // Ulaşılamıyorsa eskisi hiç yoktan iyidir.
        fs::read(&path).ok()
    }

    async fn fetch(&self, id: &str) -> Result<Option<Vec<u8>>> {
        let url = format!("{}/session/minecraft/profile/{id}", self.sessions);
        let Some(text) = self.get(url).await? else {
            return Ok(None);
        };
        let Some(hash) = skin(&text) else {
            return Ok(None);
        };
        let Some(png) = self.get(format!("{}/texture/{hash}", self.skins)).await? else {
            return Ok(None);
        };
        Ok(face_of(&png))
    }

    /// 204 ve 404 `None` olur.
    async fn get(&self, url: String) -> Result<Option<Vec<u8>>> {
        let reply = self.client.get(url).send().await;
        let reply = reply.map_err(|e| web_error(&e))?;
        if [StatusCode::NOT_FOUND, StatusCode::NO_CONTENT].contains(&reply.status()) {
            return Ok(None);
        }
        let reply = reply.error_for_status().map_err(|e| web_error(&e))?;
        Ok(Some(body(reply, MOST).await?))
    }
}

fn fresh(path: &Path) -> Option<Vec<u8>> {
    let age = SystemTime::now().duration_since(fs::metadata(path).ok()?.modified().ok()?);
    // Saat geri alınmışsa da eldeki kullanılır.
    (age.unwrap_or_default() < FRESH)
        .then(|| fs::read(path).ok())
        .flatten()
}

/// Profildeki görünümün adresinin son parçası. Adresin kendisi kullanılmaz: şifresizdir ve
/// başka yere yönlendirebilir.
fn skin(profile: &[u8]) -> Option<String> {
    let profile: Profile = serde_json::from_slice(profile).ok()?;
    let textures = profile.properties.iter().find(|p| p.name == "textures")?;
    let text = base64::engine::general_purpose::STANDARD
        .decode(&textures.value)
        .ok()?;
    let found: serde_json::Value = serde_json::from_slice(&text).ok()?;
    let url = found["textures"]["SKIN"]["url"].as_str()?;
    let hash = url.rsplit('/').next()?;
    let good = (16..=128).contains(&hash.len()) && hash.bytes().all(|b| b.is_ascii_hexdigit());
    good.then(|| hash.to_owned())
}

/// Görünüm dosyasından yüz ve üstüne şapka, 8×8 PNG.
fn face_of(png: &[u8]) -> Option<Vec<u8>> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(png));
    reader.set_format(image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(64);
    limits.max_image_height = Some(64);
    reader.limits(limits);
    let skin = reader.decode().ok()?.into_rgba8();
    if !matches!(skin.dimensions(), (64, 32 | 64)) {
        return None;
    }
    let mut face = part(&skin, 8);
    // Oyun yüzün saydamlığını yok sayar.
    face.pixels_mut().for_each(|p| p.0[3] = 255);
    // Eski biçimde saydam piksel yoksa şapka bölümü boş bırakılmış dolgudur, oyun da çizmez.
    let filled = || {
        let mut right = (0..32).flat_map(|y| (32..64).map(move |x| (x, y)));
        right.all(|(x, y)| skin.get_pixel(x, y).0[3] >= 128)
    };
    if skin.height() == 64 || !filled() {
        imageops::overlay(&mut face, &part(&skin, 40), 0, 0);
    }
    let mut out = std::io::Cursor::new(Vec::new());
    face.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

fn part(skin: &RgbaImage, x: u32) -> RgbaImage {
    imageops::crop_imm(skin, x, 8, 8, 8).to_image()
}

impl Service {
    /// `None`: hesap yok, sunucu çevrimdışı kipte ya da Mojang'a ulaşılamıyor.
    pub async fn face(&self, name: &str) -> Option<Vec<u8>> {
        if !valid_name(name) {
            return None;
        }
        let faces = self.faces();
        let id = match self.seen_id(name) {
            Some(uuid) => account(&uuid)?,
            None => self.looked_up(name).await?,
        };
        faces.face(&id).await
    }

    /// Şu an oyunda olan oyuncunun kimliği.
    fn seen_id(&self, name: &str) -> Option<String> {
        self.all().iter().find_map(|instance| {
            let data = instance.lock();
            let mut players = data.players.iter();
            players
                .find(|p| p.name.eq_ignore_ascii_case(name))?
                .uuid
                .clone()
        })
    }

    async fn looked_up(&self, name: &str) -> Option<String> {
        // Bütün sunucular çevrimdışı kipteyse bu ad bir Mojang hesabı değildir.
        if self.all().iter().all(|i| !allow::online_mode(i.folder())) {
            return None;
        }
        let faces = self.faces();
        let key = name.to_ascii_lowercase();
        let known = |faces: &Faces| {
            let known = faces.known();
            let (at, id) = known.ids.get(&key)?;
            (at.elapsed() < FRESH).then(|| id.clone())
        };
        if let Some(id) = known(faces) {
            return id;
        }
        let _turn = faces.turns.acquire().await.ok()?;
        if let Some(id) = known(faces) {
            return id;
        }
        if faces.down() {
            return None;
        }
        match self.web().profile(name).await {
            Ok(found) => {
                let id = found.and_then(|(id, _)| account(&id));
                let mut known = faces.known();
                // Uydurma adlarla bellek dolmasın.
                if known.ids.len() > 5000 {
                    known.ids.clear();
                }
                known.ids.insert(key, (Instant::now(), id.clone()));
                id
            }
            Err(_) => {
                faces.known().down = Some(Instant::now());
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use image::Rgba;

    use super::*;

    const RED: Rgba<u8> = Rgba([200, 0, 0, 255]);
    const BLUE: Rgba<u8> = Rgba([0, 0, 200, 255]);

    fn png(image: &RgbaImage) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        image.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn the_hat_goes_over_the_face() {
        let mut skin = RgbaImage::new(64, 64);
        for (x, y) in (8..16).flat_map(|x| (8..16).map(move |y| (x, y))) {
            skin.put_pixel(x, y, RED);
        }
        skin.put_pixel(40, 8, BLUE);
        let face = |skin: &RgbaImage| {
            let png = face_of(&png(skin)).unwrap();
            image::load_from_memory(&png).unwrap().into_rgba8()
        };
        let new = face(&skin);
        assert_eq!(new.dimensions(), (8, 8));
        assert_eq!((new.get_pixel(0, 0), new.get_pixel(1, 0)), (&BLUE, &RED));
        // Eski biçim: saydam yer varsa şapkadır, her yer doluysa dolgudur.
        let mut old = imageops::crop_imm(&skin, 0, 0, 64, 32).to_image();
        assert_eq!(face(&old).get_pixel(0, 0), &BLUE);
        for (x, y) in (32..64).flat_map(|x| (0..32).map(move |y| (x, y))) {
            old.put_pixel(x, y, BLUE);
        }
        assert_eq!(face(&old).get_pixel(0, 0), &RED);
        assert_eq!(face_of(&png(&RgbaImage::new(32, 32))), None);
        assert_eq!(face_of(&png(&RgbaImage::new(128, 128))), None);
        assert_eq!(face_of(b"<html>"), None);
    }

    #[test]
    fn only_the_hash_of_the_address_is_used() {
        let profile = |url: &str| {
            let inner = serde_json::json!({"textures": {"SKIN": {"url": url}}}).to_string();
            let value = base64::engine::general_purpose::STANDARD.encode(inner);
            serde_json::json!({"properties": [{"name": "textures", "value": value}]}).to_string()
        };
        let hash = "292009a4925b58f02c77dadc3ecef07e";
        let good = profile(&format!("http://textures.minecraft.net/texture/{hash}"));
        assert_eq!(skin(good.as_bytes()).as_deref(), Some(hash));
        for bad in ["http://x/..", "http://x/a?b", "http://x/", "abc"] {
            assert_eq!(skin(profile(bad).as_bytes()), None);
        }
        assert_eq!(skin(br#"{"properties": []}"#), None);
        assert_eq!(skin(b"x"), None);
    }

    #[test]
    fn offline_ids_are_not_accounts() {
        let id = "069a79f4-44e9-4726-a5be-fca90e38aaf5";
        assert_eq!(account(id).unwrap(), id.replace('-', ""));
        assert_eq!(account("b50ad385-829d-3141-a216-7e7d7539ba7f"), None);
        assert_eq!(account("../../a"), None);
    }
}
