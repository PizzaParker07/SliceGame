//! Sunucudaki eklenti dosyaları: listesi, jar'ın içinden okunan bilgisi ve değişiklikler.
//!
//! Her değişiklik önce `slice-eklenti/sira.json` sırasına yazılır, sonra uygulanır. Dosya
//! kilitliyse (Windows, açık sunucu) ya da servis o anda ölürse sırada kalır; sunucu
//! kapanınca ya da servis açılınca tamamlanır. Buradaki bütün işler beklemelidir.

use std::{
    collections::HashMap,
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError},
    time::SystemTime,
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha512};
use slice_proto::{Plugin, Software};

use crate::{Result, files};

const OFF: &str = ".kapali";
/// Yarım inenler ve bekleyen değişiklikler. Yedeğe girmez.
pub const WORKSHOP: &str = "slice-eklenti";
const QUEUE: &str = "sira.json";

/// Bundan büyük dosyanın içine bakılmaz; en büyük eklentiler 100 MB'ın altındadır.
pub(crate) const MAX_JAR: u64 = 256 * 1024 * 1024;
const MAX_MANIFEST: u64 = 256 * 1024;

/// Dosyanın değişip değişmediğini anlamaya yeten iz.
pub type Stamp = (u64, SystemTime);

/// Süreç başlarken açık olan eklentiler.
pub type Loaded = HashMap<String, Stamp>;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Info {
    name: String,
    version: String,
    about: Option<String>,
    authors: Vec<String>,
    sha512: Option<String>,
}

/// Diskte duran eklenti.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// `project`, `newer` ve `waits` henüz doldurulmamıştır.
    pub plugin: Plugin,
    pub sha512: Option<String>,
    /// Sırada bekleyen değişiklik var.
    pub queued: bool,
    stamp: Stamp,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "yap", rename_all = "snake_case")]
pub enum Change {
    Switch {
        file: String,
        on: bool,
    },
    Delete {
        file: String,
    },
    /// `staged` dosyasını `name` adıyla koyar, `old` olanları kaldırır.
    Place {
        old: Vec<String>,
        staged: String,
        name: String,
        on: bool,
        version: String,
    },
}

enum Trouble {
    /// Oyun dosyayı tutuyor.
    Locked,
    Other(String),
}

/// Bir sunucunun eklentileri.
pub struct Plugins {
    root: PathBuf,
    /// `plugins` ya da `mods`. Vanilla'da yoktur.
    folder: Option<&'static str>,
    /// Aynı anda tek değişiklik; önbellek de burada.
    infos: Mutex<HashMap<String, (Stamp, Info)>>,
    /// Dosya şu an değiştirilemez mi? Testler kilitli dosyayı bununla taklit eder.
    locked: fn(&Path) -> bool,
}

impl Plugins {
    pub fn new(root: PathBuf, folder: Option<&'static str>, locked: fn(&Path) -> bool) -> Self {
        Self {
            root,
            folder,
            infos: Mutex::default(),
            locked,
        }
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, (Stamp, Info)>> {
        self.infos.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn folder(&self) -> PathBuf {
        self.root.join(self.folder.unwrap_or("plugins"))
    }

    fn workshop(&self) -> PathBuf {
        self.root.join(WORKSHOP)
    }

    fn path(&self, file: &str, on: bool) -> PathBuf {
        let name = if on {
            file.to_owned()
        } else {
            format!("{file}{OFF}")
        };
        self.folder().join(name)
    }

    /// Diskte duran jar'lar. Bağlar ve klasörler sayılmaz.
    fn files(&self) -> Vec<(String, bool, Stamp)> {
        if self.folder.is_none() {
            return Vec::new();
        }
        let folder = self.folder();
        // Klasörün kendisi bağ ise başka bir yerin dosyalarına dokunmayalım.
        if !fs::symlink_metadata(&folder).is_ok_and(|data| data.is_dir()) {
            return Vec::new();
        }
        let mut found = Vec::new();
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let (file, on) = match name.strip_suffix(OFF) {
                Some(file) => (file, false),
                None => (name, true),
            };
            let Ok(data) = entry.metadata() else { continue };
            if file.ends_with(".jar") && file.len() > 4 && data.is_file() {
                found.push((file.to_owned(), on, stamp(&data)));
            }
        }
        // Aynı adın hem açığı hem kapalısı varsa sunucunun gördüğü açık olandır.
        found.sort_by(|a, b| (&a.0, !a.1).cmp(&(&b.0, !b.1)));
        found.dedup_by(|later, first| later.0 == first.0);
        found
    }

    pub fn loaded(&self) -> Loaded {
        let files = self.files().into_iter();
        files
            .filter(|(_, on, _)| *on)
            .map(|(file, _, stamp)| (file, stamp))
            .collect()
    }

    /// Ada göre sıralı. Bekleyen değişiklikler olmuş gibi gösterilir. `loaded`: sunucu
    /// açıksa süreç başlarken yüklenenler.
    pub fn list(&self, loaded: Option<&Loaded>) -> Vec<Found> {
        let mut infos = self.lock();
        let files = self.files();
        infos.retain(|name, _| files.iter().any(|(file, ..)| file == name));
        let mut found: Vec<Found> = files
            .into_iter()
            .map(|(file, on, stamp)| {
                let known = infos.get(&file).filter(|(old, _)| *old == stamp);
                let info = match known {
                    Some((_, info)) => info.clone(),
                    None => {
                        let info = inspect(&self.path(&file, on), &file);
                        infos.insert(file.clone(), (stamp, info.clone()));
                        info
                    }
                };
                let waits = loaded.is_some_and(|loaded| match loaded.get(&file) {
                    Some(old) => !on || *old != stamp,
                    None => on,
                });
                Found {
                    plugin: Plugin {
                        file,
                        name: info.name,
                        version: info.version,
                        about: info.about,
                        authors: info.authors,
                        on,
                        project: None,
                        newer: None,
                        waits,
                        trouble: None,
                        settings: false,
                    },
                    sha512: info.sha512,
                    queued: false,
                    stamp,
                }
            })
            .collect();
        for change in self.queue() {
            let mut queued = |file: &str, act: &dyn Fn(&mut Plugin)| {
                if let Some(found) = found.iter_mut().find(|f| f.plugin.file == file) {
                    found.queued = true;
                    found.plugin.waits = true;
                    act(&mut found.plugin);
                }
            };
            match change {
                Change::Switch { file, on } => queued(&file, &|p| p.on = on),
                Change::Delete { file } => queued(&file, &|p| p.on = false),
                Change::Place {
                    old, on, version, ..
                } => {
                    for file in old {
                        queued(&file, &|p| {
                            p.on = on;
                            p.version.clone_from(&version);
                        });
                    }
                }
            }
        }
        found.sort_by_cached_key(|f| (f.plugin.name.to_lowercase(), f.plugin.file.clone()));
        found
    }

    /// Dosya adı dışarıdan gelir: yalnızca listedeki kabul edilir.
    pub fn find(&self, file: &str) -> Result<Found> {
        let mut list = self.list(None).into_iter();
        list.find(|f| f.plugin.file == file)
            .ok_or_else(|| "Böyle bir eklenti yok.".into())
    }

    /// İnmekte olan dosyanın yeri; `plugins/` içinde yarım jar hiç görünmez.
    pub fn draft(&self) -> Result<files::Temporary> {
        let folder = self.workshop();
        fs::create_dir_all(&folder).map_err(|e| format!("Eklenti klasörü açılamadı: {e}"))?;
        let name = format!("{}.yarim", files::random_hex(8)?);
        Ok(files::Temporary(folder.join(name)))
    }

    /// İnen dosya gerçekten eklenti ya da mod mu?
    pub fn check(path: &Path, software: Software) -> Result<()> {
        let paper = software == Software::Paper;
        let fits = |kind| (kind == Kind::Plugin) == paper;
        let what = if paper { "sunucu eklentisi" } else { "mod" };
        let found = manifest(path).filter(|(kind, _)| fits(*kind));
        found
            .map(|_| ())
            .ok_or_else(|| format!("İnen dosya bir {what} değil."))
    }

    fn queue(&self) -> Vec<Change> {
        let text = fs::read(self.workshop().join(QUEUE)).ok();
        let read = text.and_then(|text| serde_json::from_slice(&text).ok());
        read.unwrap_or_default()
    }

    fn save_queue(&self, queue: &[Change]) -> Result<()> {
        let path = self.workshop().join(QUEUE);
        if queue.is_empty() {
            let _ = fs::remove_file(path);
            // Boşsa klasör de kalksın; içinde yarım iş varsa kalkmaz.
            let _ = fs::remove_dir(self.workshop());
            return Ok(());
        }
        fs::create_dir_all(self.workshop()).map_err(|e| format!("Klasör açılamadı: {e}"))?;
        let text = serde_json::to_vec_pretty(queue).map_err(|e| e.to_string())?;
        files::write_atomic(&path, &text)
    }

    /// Değişiklikleri sıraya yazar ve uygular. `open`: sunucu açık, kilitli dosya bekleyebilir.
    /// Hata verirse bu değişikliklerin uygulanmayanları sıradan düşer.
    pub fn change(&self, changes: Vec<Change>, open: bool) -> Result<()> {
        let _one = self.lock();
        for change in &changes {
            self.allowed(change)?;
        }
        let before = self.queue();
        let mut queue = before.clone();
        for change in changes {
            self.push(&mut queue, change);
        }
        self.save_queue(&queue)?;
        let (left, error) = self.apply(queue, open, &before);
        self.save_queue(&left)?;
        error.map_or(Ok(()), Err)
    }

    /// Sunucu kapandığında ve servis açıldığında: bekleyenleri uygular, artıkları siler.
    pub fn settle(&self) -> Result<()> {
        let _one = self.lock();
        let queue = self.queue();
        let (left, error) = self.apply(queue.clone(), true, &queue);
        self.save_queue(&left)?;
        let staged = |name: &str| {
            left.iter()
                .any(|c| matches!(c, Change::Place { staged, .. } if staged == name))
        };
        for entry in fs::read_dir(self.workshop())
            .into_iter()
            .flatten()
            .flatten()
        {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name != QUEUE && !staged(&name) && entry.file_type().is_ok_and(|t| t.is_file()) {
                let _ = fs::remove_file(entry.path());
            }
        }
        if left.is_empty() {
            let _ = fs::remove_dir(self.workshop());
        }
        error.map_or(Ok(()), Err)
    }

    fn allowed(&self, change: &Change) -> Result<()> {
        if self.folder.is_none() {
            return Err("Bu sunucu türü eklenti ya da mod çalıştırmaz.".into());
        }
        let folder = self.folder();
        match fs::symlink_metadata(&folder) {
            Ok(data) if !data.is_dir() => {
                return Err("Eklenti klasörü başka bir yere bağlı, dokunulmadı.".into());
            }
            Ok(_) => {}
            Err(_) => fs::create_dir(&folder).map_err(|e| format!("Klasör açılamadı: {e}"))?,
        }
        match change {
            Change::Switch { file, on } => {
                if exists(&self.path(file, *on)) && exists(&self.path(file, !*on)) {
                    return Err(format!(
                        "\"{file}\" hem açık hem kapalı duruyor. Birini silin."
                    ));
                }
            }
            Change::Delete { .. } => {}
            Change::Place { old, name, .. } => {
                let taken = [true, false].iter().any(|on| exists(&self.path(name, *on)));
                if taken && !old.contains(name) {
                    return Err(format!("\"{name}\" adlı başka bir dosya zaten var."));
                }
            }
        }
        Ok(())
    }

    /// Aynı dosyanın bekleyen eski değişikliğinin yerini yenisi alır.
    fn push(&self, queue: &mut Vec<Change>, change: Change) {
        if let Change::Switch { file, on } = &change
            && let Some(waiting) = queue.iter_mut().find_map(|c| match c {
                Change::Place { old, on, .. } if old.contains(file) => Some(on),
                _ => None,
            })
        {
            *waiting = *on;
            return;
        }
        let touched: Vec<&String> = match &change {
            Change::Switch { file, .. } | Change::Delete { file } => vec![file],
            Change::Place { old, .. } => old.iter().collect(),
        };
        queue.retain(|c| {
            let clash = match c {
                Change::Switch { file, .. } | Change::Delete { file } => touched.contains(&file),
                Change::Place { old, .. } => old.iter().any(|file| touched.contains(&file)),
            };
            if let (true, Change::Place { staged, .. }) = (clash, c) {
                let _ = fs::remove_file(self.workshop().join(staged));
            }
            !clash
        });
        queue.push(change);
    }

    /// Kalanlar ve ilk hata. `before`: bu çağrıdan önce de bekleyenler, hata olsa da kalır.
    fn apply(
        &self,
        queue: Vec<Change>,
        open: bool,
        before: &[Change],
    ) -> (Vec<Change>, Option<String>) {
        let mut left = Vec::new();
        let mut error = None;
        for change in queue {
            match self.act(&change) {
                Ok(()) => {}
                Err(Trouble::Locked) if open => left.push(change),
                Err(trouble) => {
                    let text = match trouble {
                        Trouble::Locked => "Eklenti dosyası başka bir program tarafından \
                                            kullanılıyor."
                            .to_owned(),
                        Trouble::Other(text) => text,
                    };
                    error.get_or_insert(text);
                    if before.contains(&change) {
                        left.push(change);
                    } else if let Change::Place { staged, .. } = &change {
                        let _ = fs::remove_file(self.workshop().join(staged));
                    }
                }
            }
        }
        (left, error)
    }

    /// Yarıda kesilip yeniden çağrılsa da aynı yere varır.
    fn act(&self, change: &Change) -> Result<(), Trouble> {
        match change {
            Change::Switch { file, on } => {
                let (from, to) = (self.path(file, !*on), self.path(file, *on));
                if exists(&from) && !exists(&to) {
                    self.rename(&from, &to)?;
                }
                Ok(())
            }
            Change::Delete { file } => {
                for on in [true, false] {
                    self.remove(&self.path(file, on))?;
                }
                Ok(())
            }
            Change::Place {
                old,
                staged,
                name,
                on,
                ..
            } => {
                let staged = self.workshop().join(staged);
                let target = self.path(name, *on);
                if !exists(&staged) {
                    // Yerine konmuş, geriye eskileri kaldırmak kalmış olabilir.
                    return Ok(());
                }
                // Eskiler önce kenara: iki sürüm yan yana görünmez, sorun çıkarsa geri döner.
                let mut aside = Vec::new();
                let mut result = Ok(());
                'old: for file in old {
                    for was_on in [true, false] {
                        let from = self.path(file, was_on);
                        if !exists(&from) {
                            continue;
                        }
                        let to = staged.with_extension(format!("eski{}", aside.len()));
                        result = self.rename(&from, &to);
                        if result.is_err() {
                            break 'old;
                        }
                        aside.push((from, to));
                    }
                }
                if result.is_ok() {
                    result = self.rename(&staged, &target);
                }
                for (from, to) in aside {
                    let _ = match result {
                        Ok(()) => fs::remove_file(&to),
                        Err(_) => fs::rename(&to, &from),
                    };
                }
                result
            }
        }
    }

    fn rename(&self, from: &Path, to: &Path) -> Result<(), Trouble> {
        if (self.locked)(from) {
            return Err(Trouble::Locked);
        }
        fs::rename(from, to).map_err(|e| trouble(from, &e))
    }

    fn remove(&self, path: &Path) -> Result<(), Trouble> {
        if !exists(path) {
            return Ok(());
        }
        if (self.locked)(path) {
            return Err(Trouble::Locked);
        }
        fs::remove_file(path).map_err(|e| trouble(path, &e))
    }
}

fn exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

fn stamp(data: &fs::Metadata) -> Stamp {
    (
        data.len(),
        data.modified().unwrap_or(SystemTime::UNIX_EPOCH),
    )
}

fn trouble(path: &Path, error: &io::Error) -> Trouble {
    // Windows: erişim yok, paylaşım ihlali, kilitli bölge.
    if cfg!(windows) && matches!(error.raw_os_error(), Some(5 | 32 | 33)) {
        return Trouble::Locked;
    }
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    Trouble::Other(format!("\"{name}\" değiştirilemedi: {error}"))
}

/// Dışarıdan gelen dosya adı: düz, görünür, her işletim sisteminde açılabilen bir `.jar`.
pub fn safe_name(name: &str) -> Result<&str> {
    let stem = name.strip_suffix(".jar").unwrap_or("");
    let device = stem.split('.').next().unwrap_or("").to_ascii_lowercase();
    let device = matches!(device.as_str(), "con" | "prn" | "aux" | "nul")
        || device.len() == 4 && (device.starts_with("com") || device.starts_with("lpt"));
    let bad = |c: char| c.is_control() || "/\\:*?\"<>|".contains(c);
    let ok = !stem.is_empty()
        && name.len() <= 150
        && !name.starts_with(['.', ' ', '-'])
        && !stem.ends_with(['.', ' '])
        && !name.contains(bad)
        && !device;
    ok.then_some(name)
        .ok_or_else(|| "Eklentinin dosya adı güvenli değil, kurulmadı.".into())
}

#[derive(Default, Deserialize)]
struct Manifest {
    name: String,
    version: Option<String>,
    description: Option<String>,
    author: Option<String>,
    #[serde(default)]
    authors: Authors,
}

#[derive(Default, Deserialize)]
#[serde(untagged)]
enum Authors {
    Many(Vec<String>),
    One(String),
    #[default]
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Plugin,
    Mod,
}

/// Jar'ın içindeki metin dosyası. Bildirilen boyuta güvenilmez, açılırken de sınırlanır.
fn inside<R: Read + io::Seek>(jar: &mut zip::ZipArchive<R>, name: &str) -> Option<String> {
    let mut bytes = Vec::new();
    let entry = jar.by_name(name).ok()?;
    entry.take(MAX_MANIFEST).read_to_end(&mut bytes).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    Some(text.trim_start_matches('\u{feff}').to_owned())
}

/// Eklentinin ya da modun kendi bilgisi. Bozuk jar `None`.
fn manifest(path: &Path) -> Option<(Kind, Manifest)> {
    let read = || {
        let file = File::open(path).ok()?;
        if file.metadata().ok()?.len() > MAX_JAR {
            return None;
        }
        let mut jar = zip::ZipArchive::new(io::BufReader::new(file)).ok()?;
        for name in ["paper-plugin.yml", "plugin.yml"] {
            if let Some(found) = inside(&mut jar, name)
                && let Ok(found) = serde_saphyr::from_str(&found)
            {
                return Some((Kind::Plugin, found));
            }
        }
        if let Some(found) = inside(&mut jar, "fabric.mod.json").and_then(|t| fabric(&t)) {
            return Some((Kind::Mod, found));
        }
        for name in ["META-INF/neoforge.mods.toml", "META-INF/mods.toml"] {
            if let Some(mut found) = inside(&mut jar, name).and_then(|t| forge(&t)) {
                // `${file.jarVersion}`: sürüm jar'ın kendi bilgisindedir.
                if found.version.as_ref().is_none_or(|v| v.contains("${")) {
                    let about = inside(&mut jar, "META-INF/MANIFEST.MF");
                    found.version = about.and_then(|text| {
                        let mut lines = text.lines();
                        let line = lines.find_map(|l| l.strip_prefix("Implementation-Version:"));
                        line.map(|v| v.trim().to_owned())
                    });
                }
                return Some((Kind::Mod, found));
            }
        }
        // Başka modların kullandığı kütüphaneler kendini yalnızca burada tanıtabilir.
        let about = inside(&mut jar, "META-INF/MANIFEST.MF")?;
        about
            .contains("FMLModType:")
            .then(|| (Kind::Mod, Manifest::default()))
    };
    // Kütüphanenin beklemediği bir bozukluk bütün listeyi düşürmesin.
    std::panic::catch_unwind(read).ok().flatten()
}

/// Jar'ın getirdiği modların kimlikleri. Yükleyicinin kendisi ve öteki jar'lar sayılmaz.
pub(crate) fn mod_ids<R: Read + io::Seek>(jar: &mut zip::ZipArchive<R>) -> Vec<String> {
    let mut found = Vec::new();
    if let Some(text) = inside(jar, "fabric.mod.json")
        && let Ok(about) = serde_json::from_str::<serde_json::Value>(&text)
    {
        let also = about.get("provides").and_then(|list| list.as_array());
        let all = about
            .get("id")
            .into_iter()
            .chain(also.into_iter().flatten());
        found.extend(all.filter_map(|id| id.as_str()).map(str::to_owned));
    }
    for name in ["META-INF/neoforge.mods.toml", "META-INF/mods.toml"] {
        let about = inside(jar, name).and_then(|text| text.parse::<toml::Table>().ok());
        let mods = about
            .as_ref()
            .and_then(|about| about.get("mods")?.as_array());
        let ids = mods.into_iter().flatten().filter_map(|m| m.get("modId"));
        found.extend(ids.filter_map(|id| id.as_str()).map(str::to_owned));
    }
    found
}

fn fabric(text: &str) -> Option<Manifest> {
    let found: serde_json::Value = serde_json::from_str(text).ok()?;
    let word = |key: &str| Some(found.get(key)?.as_str()?.to_owned());
    let people = found.get("authors").and_then(|a| a.as_array());
    // Kişi düz ad ya da `{"name": ...}` olabilir.
    let name = |p: &serde_json::Value| Some(p.as_str().or(p.get("name")?.as_str())?.to_owned());
    let name = |p: &serde_json::Value| p.as_str().map(str::to_owned).or_else(|| name(p));
    Some(Manifest {
        name: word("name").or_else(|| word("id"))?,
        version: word("version"),
        description: word("description"),
        author: None,
        authors: Authors::Many(people.into_iter().flatten().filter_map(name).collect()),
    })
}

fn forge(text: &str) -> Option<Manifest> {
    let found: toml::Table = text.parse().ok()?;
    let first = found.get("mods")?.as_array()?.first()?.as_table()?;
    let word = |key: &str| Some(first.get(key)?.as_str()?.to_owned());
    let people = match first.get("authors").or_else(|| found.get("authors")) {
        Some(toml::Value::String(name)) => name.split(',').map(|n| n.trim().to_owned()).collect(),
        Some(toml::Value::Array(list)) => {
            let names = list.iter().filter_map(|n| n.as_str());
            names.map(str::to_owned).collect()
        }
        _ => Vec::new(),
    };
    Some(Manifest {
        name: word("displayName").or_else(|| word("modId"))?,
        version: word("version"),
        description: word("description"),
        author: None,
        authors: Authors::Many(people),
    })
}

/// Bilgisayardan seçilen jar. Bu sunucuda çalışmayacaksa nedenini söyler.
pub(crate) fn read_jar(
    path: &Path,
    file: &str,
    software: Software,
    minecraft: &str,
) -> Result<Plugin> {
    let open = || {
        let file = File::open(path).ok()?;
        let mut jar = zip::ZipArchive::new(io::BufReader::new(file)).ok()?;
        let names: Vec<String> = jar.file_names().map(str::to_owned).collect();
        Some((names, inside(&mut jar, "fabric.mod.json")))
    };
    let read = std::panic::catch_unwind(open).ok().flatten();
    let (names, fabric) = read.ok_or("Bu .jar dosyası bozuk ya da yarım inmiş.")?;
    let has = |name: &str| names.iter().any(|n| n == name);
    let old = crate::software::numbers(minecraft).is_some_and(|v| v < [1, 20, 5]);
    if let Some(reason) = crate::plugfile::misfit(&has, software, old) {
        return Err(reason);
    }
    let fabric: Option<serde_json::Value> = fabric.and_then(|t| serde_json::from_str(&t).ok());
    let side = fabric.as_ref().and_then(|f| f.get("environment")?.as_str());
    if software == Software::Fabric && side == Some("client") {
        return Err("Bu mod yalnız oyuncunun bilgisayarında çalışır, sunucuya konmaz.".into());
    }
    let (kind, _) = manifest(path).ok_or("Bu .jar dosyası bir eklenti değil.")?;
    if kind == Kind::Mod && software == Software::Paper {
        return Err("Bu dosya bir mod kütüphanesi, Paper eklentisi değil.".into());
    }
    let info = inspect(path, file);
    Ok(Plugin {
        file: file.to_owned(),
        name: info.name,
        version: info.version,
        about: info.about,
        authors: info.authors,
        on: true,
        project: None,
        newer: None,
        waits: false,
        trouble: None,
        settings: false,
    })
}

fn inspect(path: &Path, file: &str) -> Info {
    let plain = |text: String, most: usize| {
        let text: String = text
            .chars()
            .filter(|c| !c.is_control())
            .take(most)
            .collect();
        Some(text.trim().to_owned()).filter(|t| !t.is_empty())
    };
    let found = manifest(path).map(|(_, m)| m).unwrap_or_default();
    let (stem, tail) = split_name(file);
    let mut authors = match found.authors {
        Authors::Many(list) => list,
        Authors::One(name) => vec![name],
        Authors::None => Vec::new(),
    };
    if let Some(author) = found.author.filter(|a| !authors.contains(a)) {
        authors.insert(0, author);
    }
    Info {
        name: plain(found.name, 80).unwrap_or(stem),
        version: found.version.and_then(|v| plain(v, 60)).unwrap_or(tail),
        about: found.description.and_then(|t| plain(t, 500)),
        authors: (authors.into_iter())
            .filter_map(|a| plain(a, 60))
            .take(20)
            .collect(),
        sha512: hash(path),
    }
}

/// "Chunky-1.4.jar" → ("Chunky", "1.4"). Sürüm yoksa boş kalır.
fn split_name(file: &str) -> (String, String) {
    let stem = file.strip_suffix(".jar").unwrap_or(file);
    let at = stem.char_indices().find_map(|(i, c)| {
        let next = stem[i + c.len_utf8()..].trim_start_matches('v');
        (matches!(c, '-' | '_' | ' ') && next.starts_with(|c: char| c.is_ascii_digit()))
            .then_some(i)
    });
    match at {
        Some(at) if at > 0 => (stem[..at].into(), stem[at + 1..].into()),
        _ => (stem.into(), String::new()),
    }
}

fn hash(path: &Path) -> Option<String> {
    let mut file = File::open(path).ok()?;
    if file.metadata().ok()?.len() > MAX_JAR {
        return None;
    }
    let mut hash = Sha512::new();
    let mut buffer = vec![0; 1 << 18];
    loop {
        let read = file.read(&mut buffer).ok()?;
        if read == 0 {
            return Some(files::hex(&hash.finalize()));
        }
        hash.update(&buffer[..read]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::{ZipWriter, write::SimpleFileOptions};

    pub fn jar(manifest: &str, yaml: &[u8]) -> Vec<u8> {
        let mut zip = ZipWriter::new(io::Cursor::new(Vec::new()));
        zip.start_file(manifest, SimpleFileOptions::default())
            .unwrap();
        zip.write_all(yaml).unwrap();
        zip.finish().unwrap().into_inner()
    }

    struct Place(files::Temporary);

    fn place() -> Place {
        let name = format!("slice-eklenti-test-{}", files::random_hex(8).unwrap());
        let dir = std::env::temp_dir().join(name);
        fs::create_dir_all(dir.join("plugins")).unwrap();
        Place(files::Temporary(dir))
    }

    impl Place {
        fn plugins(&self) -> Plugins {
            Plugins::new(self.0.0.clone(), Some("plugins"), |_| false)
        }

        fn put(&self, name: &str, bytes: &[u8]) {
            fs::write(self.0.0.join("plugins").join(name), bytes).unwrap();
        }

        fn names(&self) -> Vec<String> {
            let entries = fs::read_dir(self.0.0.join("plugins")).unwrap();
            let mut names: Vec<_> = entries
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            names
        }

        fn stage(&self, plugins: &Plugins, bytes: &[u8]) -> String {
            let draft = plugins.draft().unwrap();
            fs::write(&draft.0, bytes).unwrap();
            let name = draft.0.file_name().unwrap().to_str().unwrap().to_owned();
            std::mem::forget(draft);
            name
        }
    }

    fn update(old: &str, staged: String, name: &str) -> Change {
        Change::Place {
            old: vec![old.into()],
            staged,
            name: name.into(),
            on: true,
            version: "2".into(),
        }
    }

    #[test]
    fn reads_what_the_jar_says() {
        let p = place();
        let yaml = "name: Chunky\nversion: 1.10\nmain: a.B\ndescription: >\n  Dünyayı\n  üretir\nauthor: pop4959\nauthors: [pop4959, 'x: y']\napi-version: 1.13\n";
        p.put("a.jar", &jar("plugin.yml", yaml.as_bytes()));
        p.put(
            "b.jar.kapali",
            &jar("paper-plugin.yml", b"name: Bir\nversion: '2'\n"),
        );
        p.put("Elle-konan-3.1.jar", b"bozuk jar");
        p.put("bomba-1.jar", &jar("plugin.yml", &vec![b' '; 50_000_000]));
        p.put("not.txt", b"x");
        fs::create_dir(p.0.0.join("plugins/klasor.jar")).unwrap();
        let list = p.plugins().list(None);
        let brief: Vec<_> = (list.iter().map(|f| &f.plugin))
            .map(|p| (p.file.as_str(), p.name.as_str(), p.version.as_str(), p.on))
            .collect();
        assert_eq!(
            brief,
            [
                ("b.jar", "Bir", "2", false),
                ("bomba-1.jar", "bomba", "1", true),
                ("a.jar", "Chunky", "1.10", true),
                ("Elle-konan-3.1.jar", "Elle-konan", "3.1", true),
            ]
        );
        let chunky = &list[2].plugin;
        assert_eq!(chunky.about.as_deref(), Some("Dünyayı üretir"));
        assert_eq!(chunky.authors, ["pop4959", "x: y"]);
        assert_eq!(list[3].sha512.as_ref().unwrap().len(), 128);
    }

    #[test]
    fn mods_say_who_they_are() {
        let p = place();
        let fabric = r#"{"schemaVersion":1,"id":"lithium","version":"0.15.0","name":"Lithium","authors":["Ali",{"name":"Veli"}]}"#;
        p.put("f.jar", &jar("fabric.mod.json", fabric.as_bytes()));
        let toml = "modLoader=\"javafml\"\n[[mods]]\nmodId=\"jei\"\nversion=\"${file.jarVersion}\"\ndisplayName=\"JEI\"\nauthors=\"mezz, x\"\n";
        let mut zip = ZipWriter::new(io::Cursor::new(Vec::new()));
        for (name, text) in [
            ("META-INF/neoforge.mods.toml", toml),
            (
                "META-INF/MANIFEST.MF",
                "Manifest-Version: 1.0\r\nImplementation-Version: 19.2\r\n",
            ),
        ] {
            zip.start_file(name, SimpleFileOptions::default()).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
        p.put("n.jar", &zip.finish().unwrap().into_inner());
        let list = p.plugins().list(None);
        let brief: Vec<_> = list
            .iter()
            .map(|f| {
                (
                    f.plugin.name.as_str(),
                    f.plugin.version.as_str(),
                    f.plugin.authors.len(),
                )
            })
            .collect();
        assert_eq!(brief, [("JEI", "19.2", 2), ("Lithium", "0.15.0", 2)]);
        let path = p.0.0.join("plugins/f.jar");
        assert!(Plugins::check(&path, Software::Fabric).is_ok());
        assert!(Plugins::check(&path, Software::Paper).is_err());
        let vanilla = Plugins::new(p.0.0.clone(), None, |_| false);
        assert!(vanilla.list(None).is_empty());
        assert!(
            vanilla
                .change(
                    vec![Change::Delete {
                        file: "f.jar".into()
                    }],
                    false
                )
                .is_err()
        );
    }

    #[cfg(unix)]
    #[test]
    fn links_are_not_followed() {
        let p = place();
        let outside = p.0.0.join("disarida.jar");
        fs::write(&outside, b"x").unwrap();
        std::os::unix::fs::symlink(&outside, p.0.0.join("plugins/bag.jar")).unwrap();
        assert!(p.plugins().list(None).is_empty());
        assert!(p.plugins().find("bag.jar").is_err());

        fs::remove_dir_all(p.0.0.join("plugins")).unwrap();
        std::os::unix::fs::symlink("/tmp", p.0.0.join("plugins")).unwrap();
        let change = Change::Delete {
            file: "x.jar".into(),
        };
        assert!(p.plugins().change(vec![change], false).is_err());
    }

    #[test]
    fn file_names_from_outside_are_checked() {
        for good in [
            "Chunky-1.4.jar",
            "tps-hud-2.0.0+26.2.jar",
            "Köy [Paper].jar",
        ] {
            assert!(safe_name(good).is_ok(), "{good}");
        }
        for bad in [
            "",
            ".jar",
            "a.zip",
            "../a.jar",
            "a/b.jar",
            "a\\b.jar",
            "C:a.jar",
            ".gizli.jar",
            "a.jar.exe",
            "a\n.jar",
            "con.jar",
            "COM1.x.jar",
            "a .jar",
            "-a.jar",
            "a.jar ",
            &format!("{}.jar", "a".repeat(200)),
        ] {
            assert!(safe_name(bad).is_err(), "{bad:?}");
        }
        assert!(place().plugins().find("../server.jar").is_err());
    }

    #[test]
    fn switching_replacing_and_deleting() {
        let p = place();
        let plugins = p.plugins();
        p.put("a-1.jar", b"1");
        fs::create_dir(p.0.0.join("plugins/a")).unwrap();
        let loaded = plugins.loaded();
        let waits = || {
            plugins
                .list(Some(&loaded))
                .iter()
                .map(|f| f.plugin.waits)
                .collect::<Vec<_>>()
        };
        assert_eq!(waits(), [false]);

        let switch = |on| Change::Switch {
            file: "a-1.jar".into(),
            on,
        };
        plugins.change(vec![switch(false)], true).unwrap();
        assert_eq!(p.names(), ["a", "a-1.jar.kapali"]);
        assert_eq!(waits(), [true]);
        plugins.change(vec![switch(true)], true).unwrap();
        assert_eq!(waits(), [false], "eski hâline dönen eklenti beklemez");

        let staged = p.stage(&plugins, b"2");
        plugins
            .change(vec![update("a-1.jar", staged, "a-2.jar")], true)
            .unwrap();
        assert_eq!(p.names(), ["a", "a-2.jar"]);
        assert_eq!(waits(), [true]);

        // Başka bir eklentinin adını taşıyan dosya onu ezmez.
        p.put("b.jar", b"b");
        let staged = p.stage(&plugins, b"3");
        assert!(
            plugins
                .change(vec![update("a-2.jar", staged, "b.jar")], true)
                .is_err()
        );
        assert_eq!(p.names(), ["a", "a-2.jar", "b.jar"]);

        plugins
            .change(
                vec![Change::Delete {
                    file: "a-2.jar".into(),
                }],
                true,
            )
            .unwrap();
        assert_eq!(p.names(), ["a", "b.jar"], "ayar klasörü durur");
        plugins.settle().unwrap();
        assert!(!p.0.0.join(WORKSHOP).exists());
    }

    #[test]
    fn locked_files_wait_until_the_server_closes() {
        let p = place();
        p.put("a-1.jar", b"1");
        p.put("b.jar", b"b");
        let running = Plugins::new(p.0.0.clone(), Some("plugins"), |path| {
            path.ends_with("a-1.jar") || path.ends_with("b.jar")
        });
        let staged = p.stage(&running, b"2");
        running
            .change(vec![update("a-1.jar", staged, "a-2.jar")], true)
            .unwrap();
        running
            .change(
                vec![Change::Delete {
                    file: "b.jar".into(),
                }],
                true,
            )
            .unwrap();
        assert_eq!(p.names(), ["a-1.jar", "b.jar"]);
        let list = running.list(Some(&running.loaded()));
        let brief: Vec<_> = list
            .iter()
            .map(|f| (f.plugin.version.as_str(), f.plugin.on, f.plugin.waits))
            .collect();
        assert_eq!(brief, [("2", true, true), ("", false, true)]);

        // Bekleyen güncelleme kapatılabilir, bekleyen silmeden vazgeçilebilir.
        running
            .change(
                vec![Change::Switch {
                    file: "a-1.jar".into(),
                    on: false,
                }],
                true,
            )
            .unwrap();
        running
            .change(
                vec![Change::Switch {
                    file: "b.jar".into(),
                    on: true,
                }],
                true,
            )
            .unwrap();

        // Servis bu arada yeniden açılmış olsa da sıra durur.
        p.plugins().settle().unwrap();
        assert_eq!(p.names(), ["a-2.jar.kapali", "b.jar"]);
        assert!(!p.0.0.join(WORKSHOP).exists());
    }

    #[test]
    fn a_locked_file_of_a_closed_server_is_an_error() {
        let p = place();
        p.put("a.jar", b"1");
        let held = Plugins::new(p.0.0.clone(), Some("plugins"), |path| {
            path.ends_with("a.jar")
        });
        let staged = p.stage(&held, b"2");
        let error = held
            .change(vec![update("a.jar", staged, "a.jar")], false)
            .unwrap_err();
        assert!(error.contains("kullanılıyor"), "{error}");
        assert_eq!(fs::read(p.0.0.join("plugins/a.jar")).unwrap(), b"1");
        assert!(held.queue().is_empty());
    }

    #[test]
    fn interrupted_work_is_finished_or_swept() {
        let p = place();
        let plugins = p.plugins();
        p.put("a-1.jar", b"1");
        // Sıra yazıldı, süreç öldü.
        let staged = p.stage(&plugins, b"2");
        plugins
            .save_queue(&[update("a-1.jar", staged, "a-2.jar")])
            .unwrap();
        // Yarım kalmış başka bir indirme.
        p.stage(&plugins, b"yar");
        plugins.settle().unwrap();
        assert_eq!(p.names(), ["a-2.jar"]);
        assert!(!p.0.0.join(WORKSHOP).exists());
    }
}
