//! Oyuncuların görünümü: dosya Mojang'dan iner; 3B gövde için bütünü, listeler için 8×8 yüzü saklanır.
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

/// Oyuncunun görünümü: yeni düzende 64×64 PNG.
#[derive(Clone, Debug, PartialEq)]
pub struct Skin {
    pub png: Vec<u8>,
    /// Kollar 3 piksel (Alex'in gövdesi), değilse 4.
    pub slim: bool,
}

/// Bir indirmeden çıkanlar.
struct Look {
    face: Vec<u8>,
    skin: Skin,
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
        self.renewed(id, || fresh(&path)).await;
        // Ulaşılamıyorsa eskisi hiç yoktan iyidir.
        fs::read(&path).ok()
    }

    async fn skin(&self, id: &str) -> Option<Skin> {
        let read = |slim: bool, get: fn(&Path) -> Option<Vec<u8>>| {
            get(&self.body(id, slim)).map(|png| Skin { png, slim })
        };
        let either = |get| read(false, get).or_else(|| read(true, get));
        self.renewed(id, || either(fresh)).await;
        either(|path| fs::read(path).ok())
    }

    /// Kolun kalınlığı dosyanın adındadır.
    fn body(&self, id: &str, slim: bool) -> PathBuf {
        let arm = if slim { "ince" } else { "genis" };
        self.folder.join(format!("{id}.{arm}.png"))
    }

    /// `kept` boşsa görünümü bir kez indirir; yüz ve gövde aynı indirmeden çıkar.
    async fn renewed<T>(&self, id: &str, kept: impl Fn() -> Option<T>) {
        if kept().is_some() {
            return;
        }
        let Ok(_turn) = self.turns.acquire().await else {
            return;
        };
        // Sıra beklerken başka bir istek indirmiş olabilir.
        if kept().is_some() {
            return;
        }
        if !self.down() && !recent(self.known().faceless.get(id), FRESH) {
            match self.fetch(id).await {
                Ok(Some(look)) => {
                    let _ = fs::create_dir_all(&self.folder);
                    let slim = look.skin.slim;
                    let _ = files::write_atomic(&self.body(id, slim), &look.skin.png);
                    let _ = fs::remove_file(self.body(id, !slim));
                    let _ = files::write_atomic(&self.folder.join(format!("{id}.png")), &look.face);
                }
                Ok(None) => {
                    self.known().faceless.insert(id.into(), Instant::now());
                    // Hazır görünüme dönmüş; eskisini gösterme.
                    let _ = fs::remove_file(self.folder.join(format!("{id}.png")));
                    let _ = fs::remove_file(self.body(id, false));
                    let _ = fs::remove_file(self.body(id, true));
                }
                Err(_) => self.known().down = Some(Instant::now()),
            }
        }
    }

    async fn fetch(&self, id: &str) -> Result<Option<Look>> {
        let url = format!("{}/session/minecraft/profile/{id}", self.sessions);
        let Some(text) = self.get(url).await? else {
            return Ok(None);
        };
        let Some((hash, slim)) = skin(&text) else {
            return Ok(None);
        };
        let Some(png) = self.get(format!("{}/texture/{hash}", self.skins)).await? else {
            return Ok(None);
        };
        Ok(look_of(&png, slim))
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

pub(crate) fn fresh(path: &Path) -> Option<Vec<u8>> {
    let age = SystemTime::now().duration_since(fs::metadata(path).ok()?.modified().ok()?);
    // Saat geri alınmışsa da eldeki kullanılır.
    (age.unwrap_or_default() < FRESH)
        .then(|| fs::read(path).ok())
        .flatten()
}

/// Profildeki görünümün adresinin son parçası. Adresin kendisi kullanılmaz: şifresizdir ve
/// başka yere yönlendirebilir. Yanında kolların ince olup olmadığı.
fn skin(profile: &[u8]) -> Option<(String, bool)> {
    let profile: Profile = serde_json::from_slice(profile).ok()?;
    let textures = profile.properties.iter().find(|p| p.name == "textures")?;
    let text = base64::engine::general_purpose::STANDARD
        .decode(&textures.value)
        .ok()?;
    let found: serde_json::Value = serde_json::from_slice(&text).ok()?;
    let skin = &found["textures"]["SKIN"];
    let slim = skin["metadata"]["model"].as_str() == Some("slim");
    let url = skin["url"].as_str()?;
    let hash = url.rsplit('/').next()?;
    let good = (16..=128).contains(&hash.len()) && hash.bytes().all(|b| b.is_ascii_hexdigit());
    good.then(|| (hash.to_owned(), slim))
}

/// Görünüm dosyasından gövde ve yüz (üstünde şapka, 8×8).
fn look_of(png: &[u8], slim: bool) -> Option<Look> {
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
    let skin = modern(skin);
    let mut face = part(&skin, 8);
    imageops::overlay(&mut face, &part(&skin, 40), 0, 0);
    Some(Look {
        face: encoded(&face)?,
        skin: Skin {
            png: encoded(&skin)?,
            // Eski düzende ince kol yoktu.
            slim,
        },
    })
}

pub(crate) fn encoded(image: &RgbaImage) -> Option<Vec<u8>> {
    let mut out = std::io::Cursor::new(Vec::new());
    image.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

/// Oyunun yaptığı düzeltmeler: 64×32'lik eski görünüm yeni düzene açılır (sol kol ve bacak sağın
/// aynadaki eşidir), gövdenin kendisi saydam olamaz.
fn modern(old: RgbaImage) -> RgbaImage {
    let mut skin = RgbaImage::new(64, 64);
    imageops::replace(&mut skin, &old, 0, 0);
    if old.height() == 32 {
        // Bacak ve kolun altışar yüzü: soldan, üstten, genişlik, yükseklik, sağa kayma.
        for (x, y, tall, shift) in [
            (4, 16, 4, 16),
            (8, 16, 4, 16),
            (0, 20, 12, 24),
            (4, 20, 12, 16),
            (8, 20, 12, 8),
            (12, 20, 12, 16),
            (44, 16, 4, -8),
            (48, 16, 4, -8),
            (40, 20, 12, 0),
            (44, 20, 12, -8),
            (48, 20, 12, -16),
            (52, 20, 12, -8),
        ] {
            let mut side = imageops::crop_imm(&skin, x, y, 4, tall).to_image();
            imageops::flip_horizontal_in_place(&mut side);
            let to = i64::from(x) + shift;
            imageops::replace(&mut skin, &side, to, i64::from(y) + 32);
        }
        // Eski biçimde saydam piksel yoksa şapka bölümü boş bırakılmış dolgudur, oyun da çizmez.
        let hat = || (0..16).flat_map(|y| (32..64).map(move |x| (x, y)));
        let mut right = (0..32).flat_map(|y| (32..64).map(move |x| (x, y)));
        if right.all(|(x, y)| skin.get_pixel(x, y).0[3] >= 128) {
            hat().for_each(|(x, y)| skin.get_pixel_mut(x, y).0[3] = 0);
        }
    }
    for (x, y, wide, tall) in [(0, 0, 32, 16), (0, 16, 64, 16), (16, 48, 32, 16)] {
        for (x, y) in (y..y + tall).flat_map(|y| (x..x + wide).map(move |x| (x, y))) {
            skin.get_pixel_mut(x, y).0[3] = 255;
        }
    }
    skin
}

fn part(skin: &RgbaImage, x: u32) -> RgbaImage {
    imageops::crop_imm(skin, x, 8, 8, 8).to_image()
}

impl Service {
    /// Rust'ta `name` SteamID'dir, Steam'deki resim gelir.
    ///
    /// `None`: hesap yok, sunucu çevrimdışı kipte ya da Mojang'a ulaşılamıyor.
    pub async fn face(&self, name: &str) -> Option<Vec<u8>> {
        if let Some(steam) = self.steam_face(name).await {
            return Some(steam);
        }
        let id = self.account_of(name).await?;
        self.faces().face(&id).await
    }

    /// Oyuncunun bütün görünümü. `None`: [`Service::face`] ile aynı.
    pub async fn skin(&self, name: &str) -> Option<Skin> {
        let id = self.account_of(name).await?;
        self.faces().skin(&id).await
    }

    async fn account_of(&self, name: &str) -> Option<String> {
        if !valid_name(name) {
            return None;
        }
        match self.seen_id(name) {
            Some(uuid) => account(&uuid),
            None => self.looked_up(name).await,
        }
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
            let png = look_of(&png(skin), false).unwrap().face;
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
        assert!(look_of(&png(&RgbaImage::new(32, 32)), false).is_none());
        assert!(look_of(&png(&RgbaImage::new(128, 128)), false).is_none());
        assert!(look_of(b"<html>", false).is_none());
    }

    #[test]
    fn old_skins_open_into_the_new_layout() {
        // Eski dosyada sağ bacağın dışı (0..4) kırmızı, içi (8..12) mavi; sağ kolun dışı mavi.
        let mut old = RgbaImage::new(64, 32);
        for (x, y) in (20..32).flat_map(|y| (0..4).map(move |x| (x, y))) {
            old.put_pixel(x, y, RED);
            old.put_pixel(x + 8, y, BLUE);
            old.put_pixel(x + 40, y, BLUE);
        }
        old.put_pixel(4, 20, RED);
        let look = look_of(&png(&old), false).unwrap();
        let new = image::load_from_memory(&look.skin.png)
            .unwrap()
            .into_rgba8();
        assert_eq!(new.dimensions(), (64, 64));
        // Sol bacakta dış yüz (24..28) yine dışarıda, iç yüz (16..20) içeridedir.
        assert_eq!(
            (new.get_pixel(25, 60), new.get_pixel(17, 60)),
            (&RED, &BLUE)
        );
        assert_eq!(new.get_pixel(41, 60), &BLUE, "sol kolun dışı");
        // Önün sağ kenarındaki piksel aynada sol kenara geçer.
        assert_eq!(new.get_pixel(23, 52), &RED);
        // Gövde saydam olamaz, dış katman olabilir.
        assert_eq!(
            (new.get_pixel(20, 22).0[3], new.get_pixel(20, 38).0[3]),
            (255, 0)
        );
    }

    #[test]
    fn thin_arms_come_from_the_profile() {
        let inner = serde_json::json!({"textures": {"SKIN": {
            "url": "http://x/0123456789abcdef", "metadata": {"model": "slim"}}}});
        let value = base64::engine::general_purpose::STANDARD.encode(inner.to_string());
        let profile = serde_json::json!({"properties": [{"name": "textures", "value": value}]});
        let found = skin(profile.to_string().as_bytes());
        assert_eq!(found, Some(("0123456789abcdef".into(), true)));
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
        assert_eq!(skin(good.as_bytes()), Some((hash.into(), false)));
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
