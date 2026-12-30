//! Özgün blok dokuları: kullanıcı isteyince sürümün `client.jar`'ı Mojang'dan iner,
//! yalnızca haritaya gerekenler çıkarılır, jar silinir. Dokular Mojang'ındır; hiçbir yere
//! yüklenmez, repoya ve kurulum paketine konmaz.

use std::{
    collections::HashMap,
    fs,
    io::{BufReader, Read},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use slice_proto::{Event, ServerId, Textures};

use crate::{Result, Service, backup, files, service::Instance, software::numbers};

/// Alınan klasörler ve uzantılar. 1.13'e kadar adı `blocks`'tur; blok modelleri 1.8'de geldi.
/// 1.5'te `assets` yoktur, dosyalar jar'ın kökündedir. Klasör düzeni aynen korunur.
const WANTED: [(&str, &[&str]); 7] = [
    ("assets/minecraft/textures/block/", &[".png", ".png.mcmeta"]),
    (
        "assets/minecraft/textures/blocks/",
        &[".png", ".png.mcmeta"],
    ),
    ("assets/minecraft/textures/colormap/", &[".png"]),
    ("assets/minecraft/models/block/", &[".json"]),
    ("assets/minecraft/blockstates/", &[".json"]),
    ("textures/blocks/", &[".png", ".txt"]),
    ("misc/", &["grasscolor.png", "foliagecolor.png"]),
];
/// 26.3'te en büyük dosya 15 KB, hepsi 5600 dosya ve 3 MB.
const LARGEST: u64 = 1 << 20;
const MOST_BYTES: u64 = 64 << 20;
const MOST_FILES: usize = 50_000;
/// İndirmenin ilerlemedeki payı; gerisi çıkarmadır.
const FETCHED: f32 = 0.95;

/// Sürüm başına önbellek.
pub struct Shelf {
    folder: PathBuf,
    /// Yalnızca süren ve başarısız indirmeler; hazır olan klasöründen bellidir.
    busy: Mutex<HashMap<String, Textures>>,
}

impl Shelf {
    /// Yarıda kesilmiş indirmeleri siler.
    pub fn new(home: &Path) -> Self {
        let folder = home.join("dokular");
        for entry in fs::read_dir(&folder).into_iter().flatten().flatten() {
            let ours = entry.file_name().to_string_lossy().starts_with('.');
            if ours && entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
        Self {
            folder,
            busy: Mutex::default(),
        }
    }

    fn busy(&self) -> MutexGuard<'_, HashMap<String, Textures>> {
        self.busy.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// İçinde `assets/minecraft` olan klasör; dokular inmişse.
    pub fn ready(&self, version: &str) -> Option<PathBuf> {
        let folder = valid(version).then(|| self.folder.join(version))?;
        folder.is_dir().then_some(folder)
    }

    pub fn state(&self, version: &str) -> Textures {
        if !separate(version) {
            return Textures::Failed {
                reason: ONE_PICTURE.into(),
            };
        }
        if let Some(state) = self.busy().get(version) {
            return state.clone();
        }
        match self.ready(version) {
            Some(_) => Textures::Ready,
            None => Textures::Missing,
        }
    }
}

const ONE_PICTURE: &str = "Minecraft 1.5'ten önceki sürümlerin özgün dokuları kullanılamıyor. \
                           Harita kendi renklerimizle çizilir.";

/// 1.5'ten önce bütün dokular tek resimdedir (`terrain.png`), harita onu okumaz.
fn separate(version: &str) -> bool {
    numbers(version).is_none_or(|v| v >= [1, 5, 0])
}

/// Sürüm klasör adı olur.
fn valid(version: &str) -> bool {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b == b'.' || b == b'-' || b == b'_';
    let edge = |b: Option<&u8>| b.is_some_and(u8::is_ascii_alphanumeric);
    let bytes = version.as_bytes();
    bytes.len() <= 64
        && edge(bytes.first())
        && edge(bytes.last())
        && bytes.iter().all(|b| plain(*b))
}

impl Service {
    /// Sunucu kurulu değilse `None`.
    fn game_of(&self, id: &ServerId) -> Result<Option<String>> {
        let instance = self.instance(id)?;
        let data = instance.lock();
        Ok(data.record.installed.as_ref().map(|i| i.version.clone()))
    }

    pub(crate) fn textures(&self, id: &ServerId) -> Result<Textures> {
        let version = self.game_of(id)?;
        Ok(version.map_or(Textures::Missing, |v| self.texture_shelf().state(&v)))
    }

    /// Hemen döner; gidişi `Event::Textures` anlatır.
    pub(crate) fn get_textures(&self, id: &ServerId) -> Result<()> {
        let version = self.game_of(id)?.ok_or("Önce sunucu kurulmalı.")?;
        if !valid(&version) {
            return Err("Sürüm adı geçersiz.".into());
        }
        if !separate(&version) {
            return Err(ONE_PICTURE.into());
        }
        let shelf = self.texture_shelf();
        {
            let mut busy = shelf.busy();
            if matches!(busy.get(&version), Some(Textures::Loading { .. })) {
                return Ok(());
            }
            if shelf.ready(&version).is_none() {
                busy.insert(version.clone(), Textures::Loading { done: 0.0 });
            }
        }
        self.tell_textures(&version);
        if shelf.state(&version) == Textures::Ready {
            return Ok(());
        }
        let service = self.clone();
        tokio::spawn(async move {
            let result = service.fetch_textures(&version).await;
            if result.is_ok() {
                service.dress_all(&version).await;
            }
            {
                let mut busy = service.texture_shelf().busy();
                match result {
                    Ok(()) => busy.remove(&version),
                    Err(reason) => busy.insert(version.clone(), Textures::Failed { reason }),
                };
            }
            service.tell_textures(&version);
        });
        Ok(())
    }

    /// Haritası, sürümünün inmiş dokularıyla çizilsin.
    pub(crate) fn dress(&self, instance: &Instance) {
        if instance.game != slice_proto::Game::Minecraft {
            return;
        }
        let version = (instance.lock().record.installed.as_ref()).map(|i| i.version.clone());
        let folder = version.and_then(|v| self.texture_shelf().ready(&v));
        self.maps().use_textures(&instance.id, folder);
    }

    /// Yeni inen dokuları açık haritalara giydirir, karoların değiştiğini duyurur.
    async fn dress_all(&self, version: &str) {
        for instance in self.using(version) {
            self.dress(&instance);
            let maps = self.maps();
            let look = move || maps.refresh(&instance.id, instance.folder());
            let _ = tokio::task::spawn_blocking(look).await;
        }
    }

    fn using(&self, version: &str) -> Vec<Arc<Instance>> {
        let mut all = self.all();
        all.retain(|i| (i.lock().record.installed.as_ref()).is_some_and(|i| i.version == version));
        all
    }

    /// Aynı sürümü kullanan bütün sunucular aynı dokuları paylaşır.
    fn tell_textures(&self, version: &str) {
        let textures = self.texture_shelf().state(version);
        for instance in self.using(version) {
            self.publish(Event::Textures {
                server: instance.id.clone(),
                textures: textures.clone(),
            });
        }
    }

    async fn fetch_textures(&self, version: &str) -> Result<()> {
        let jar = self.web().client_jar(version).await?;
        let shelf = self.texture_shelf();
        let free = self.config().free_space;
        backup::check_space(free(self.home()), jar.size.unwrap_or(0) + MOST_BYTES)?;
        let work = files::Temporary(shelf.folder.join(format!(".{}", files::random_hex(8)?)));
        fs::create_dir_all(&work.0).map_err(|e| disk(&e))?;
        let file = work.0.join("client.jar");
        let mut told = 0.0;
        let show = |part: f32| {
            let done = part * FETCHED;
            if done - told >= 0.01 {
                told = done;
                let loading = Textures::Loading { done };
                shelf.busy().insert(version.to_owned(), loading);
                self.tell_textures(version);
            }
        };
        self.web().download(&jar, &file, show).await?;
        let target = shelf.folder.join(version);
        let unpack = move || {
            let out = work.0.join("icerik");
            unpack(&file, &out)?;
            fs::rename(&out, &target).map_err(|e| disk(&e))
        };
        tokio::task::spawn_blocking(unpack)
            .await
            .map_err(|_| "Dokular açılamadı.")?
    }
}

fn disk(error: &std::io::Error) -> String {
    format!("Dokular yazılamadı: {error}")
}

/// Jar'daki yol gerekenlerden biriyse kendisi. Alt klasör ve garip ad kabul edilmez; bu
/// yüzden hedef klasörün dışına çıkılamaz.
fn wanted(name: &str) -> Option<&str> {
    let (file, endings) = (WANTED.iter())
        .find_map(|(folder, endings)| Some((name.strip_prefix(folder)?, endings)))?;
    let stem = endings.iter().find_map(|end| file.strip_suffix(end))?;
    if name.starts_with("misc/") {
        return stem.is_empty().then_some(name);
    }
    // 1.5'in dosya adlarında büyük harf vardır.
    let plain = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'-';
    ((1..=100).contains(&stem.len()) && stem.bytes().all(plain)).then_some(name)
}

fn unpack(jar: &Path, out: &Path) -> Result<()> {
    let broken = |_| "İnen oyun dosyası açılamadı.".to_owned();
    let file = fs::File::open(jar).map_err(|e| disk(&e))?;
    let mut jar = zip::ZipArchive::new(BufReader::new(file)).map_err(broken)?;
    let names: Vec<String> = jar
        .file_names()
        .filter_map(wanted)
        .map(Into::into)
        .collect();
    let has = |part: &str| names.iter().any(|name| name.contains(part));
    if !has("textures/block") || !(has("textures/colormap/") || has("misc/")) {
        return Err("Bu sürümün dokuları beklenen yerde değil.".into());
    }
    if names.len() > MOST_FILES {
        return Err("Oyun dosyasında beklenenden çok doku var.".into());
    }
    let mut total = 0;
    for name in names {
        let entry = jar.by_name(&name).map_err(broken)?;
        // Başlıktaki boyuta güvenilmez, okurken sayılır.
        let mut bytes = Vec::new();
        (entry.take(LARGEST + 1).read_to_end(&mut bytes))
            .map_err(|_| "İnen oyun dosyası açılamadı.")?;
        total += bytes.len() as u64;
        if bytes.len() as u64 > LARGEST || total > MOST_BYTES {
            return Err("Oyun dosyasındaki dokular beklenenden büyük.".into());
        }
        let path = out.join(&name);
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder).map_err(|e| disk(&e))?;
        }
        fs::write(path, bytes).map_err(|e| disk(&e))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    #[test]
    fn only_plain_block_files_are_wanted() {
        for good in [
            "assets/minecraft/textures/block/stone.png",
            "assets/minecraft/textures/block/lava_flow.png.mcmeta",
            "assets/minecraft/textures/colormap/grass.png",
            "assets/minecraft/models/block/stone.json",
            "assets/minecraft/blockstates/stone.json",
            "assets/minecraft/textures/blocks/stone.png",
            "textures/blocks/activatorRail_powered.png",
            "textures/blocks/water.txt",
            "misc/grasscolor.png",
        ] {
            assert_eq!(wanted(good), Some(good));
        }
        for bad in [
            "assets/minecraft/textures/item/apple.png",
            "assets/minecraft/textures/block/",
            "assets/minecraft/textures/block/.png",
            "assets/minecraft/textures/block/../../../../x.png",
            "assets/minecraft/textures/block/a/b.png",
            "assets/minecraft/textures/block/a\\b.png",
            "assets/minecraft/textures/block/c:x.png",
            "assets/minecraft/blockstates/a.png",
            "/assets/minecraft/blockstates/a.json",
            "net/minecraft/Main.class",
            "misc/pumpkinblur.png",
            "misc/a/grasscolor.png",
            "misc/xgrasscolor.png",
            "terrain.png",
        ] {
            assert_eq!(wanted(bad), None, "{bad}");
        }
        assert!(["26.3", "1.21.11", "26.4-rc-1"].into_iter().all(valid));
        assert!(
            !["", ".", "..", ".x", "a/b", "a\\b", "26.", "c:"]
                .into_iter()
                .any(valid)
        );
    }

    #[test]
    fn versions_with_a_single_picture_say_so() {
        let shelf = Shelf::new(Path::new("/yok"));
        assert!(matches!(shelf.state("1.4.7"), Textures::Failed { .. }));
        assert_eq!(shelf.state("1.5"), Textures::Missing);
        assert_eq!(shelf.state("26.3"), Textures::Missing);
    }

    #[test]
    fn huge_files_are_refused() {
        let home = std::env::temp_dir().join(format!("slice-doku-{}", std::process::id()));
        let home = files::Temporary(home);
        fs::create_dir_all(&home.0).unwrap();
        let jar = home.0.join("a.jar");
        let pack = |size: usize| {
            let mut zip = zip::ZipWriter::new(fs::File::create(&jar).unwrap());
            let options = zip::write::SimpleFileOptions::default();
            for folder in ["block", "colormap"] {
                let name = format!("assets/minecraft/textures/{folder}/a.png");
                zip.start_file(name, options).unwrap();
                zip.write_all(&vec![0; size]).unwrap();
            }
            zip.finish().unwrap();
        };
        pack(LARGEST as usize);
        unpack(&jar, &home.0.join("iyi")).unwrap();
        pack(LARGEST as usize + 1);
        let error = unpack(&jar, &home.0.join("kotu")).unwrap_err();
        assert!(error.contains("beklenenden büyük"), "{error}");
        fs::write(&jar, "zip değil").unwrap();
        assert!(unpack(&jar, &home.0.join("bozuk")).is_err());
    }
}
