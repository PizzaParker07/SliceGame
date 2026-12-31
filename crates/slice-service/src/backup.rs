//! Yedek dosyaları: listesi, zip'e yazma, denetleme ve güvenle açma.
//!
//! `backups/<sunucu>/` içinde her yedek üç dosyadır: `<kimlik>.zip`, `.json` (bilgisi) ve
//! varsa `.png` (resmi). Yedeği var eden, en son yerine taşınan zip'tir.
//! Buradaki bütün işler beklemelidir.

use std::{
    fs::{self, File},
    io::{self, BufReader, BufWriter, Read, Write},
    path::{Path, PathBuf},
};

use slice_proto::{Backup, BackupPlan, ServerId};
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

use crate::{Result, files, software::is_runtime};

const PARTIAL: &str = ".yarim-";
const PLAN: &str = "plan.json";
/// Hesaptan ayrı tutulan boşluk: zip başlıkları ve sunucunun o sırada yazdıkları.
const SPARE: u64 = 64 * 1024 * 1024;

/// Sunucu klasörünün kökünde yedeklenmeyenler: yeniden indirilen ya da üretilenler.
/// Geri dönüşte eski klasörden yenisine geçerler.
pub const REMADE: [&str; 21] = [
    crate::filetrash::FOLDER,
    ".fabric",
    "libraries",
    "versions",
    "cache",
    "logs",
    "crash-reports",
    "slice-harita",
    crate::past::FILE,
    ".console_history",
    // Rust: ortak oyun dosyalarına giden bağ.
    "Bundles",
    // Rust: Carbon'un kendisi yeniden iner; eklentiler ve ayarları yedektedir.
    "carbon/managed",
    "carbon/native",
    "carbon/libdoorstop.so",
    "carbon/temp",
    "carbon/logs",
    // Oxide'ınkiler: oyunun kopyası, derleyicisi, günlükleri.
    crate::oxide::COPY,
    crate::oxide::COMPILER[0],
    crate::oxide::COMPILER[1],
    "oxide/logs",
    // İndirilmiş resimlerin önbelleği; açıkken durmadan yazılır, yedeği durdururdu.
    "carbon/modules/ImageDatabase/data.db",
];
/// Yedekten hiçbir zaman geri yazılmayanlar.
const OWN: [&str; 5] = [
    crate::plugins::WORKSHOP,
    "eula.txt",
    "slice-calisan.json",
    "slice-kayit-kapali",
    "slice-rcon.json",
];

pub fn skipped(parts: &[&str]) -> bool {
    let Some(last) = parts.last() else {
        return true;
    };
    let remade = |path: &&str| {
        path.split('/')
            .enumerate()
            .all(|(i, p)| parts.get(i) == Some(&p))
    };
    let root = REMADE.iter().any(remade) || OWN.contains(&parts[0]) || is_runtime(parts[0]);
    // `session.lock` Windows'ta okunamaz; `.paper-remapped` eklentilerin üretilen kopyasıdır.
    root || *last == "session.lock"
        // Rust: ortak dosyalara giden öteki bağ.
        || matches!(parts, ["cfg", "ai", ..])
        || matches!(parts, ["server", name, ..] if name.starts_with(crate::rustmapsource::LINK))
        || parts.contains(&".paper-remapped")
        || last.starts_with("slice-gelen-")
        || last.ends_with(".yeni")
        || last.ends_with(".indiriliyor")
}

/// Bir sunucunun yedek klasörü.
#[derive(Clone)]
pub struct Shelf {
    dir: PathBuf,
}

impl Shelf {
    pub fn new(home: &Path, server: &ServerId) -> Self {
        Self {
            dir: home.join("backups").join(&server.0),
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Yarıda kalmış yedekleri siler.
    pub fn clean(&self) {
        for entry in fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            if entry.file_name().to_string_lossy().starts_with(PARTIAL) {
                // Dosya da olabilir, yana alınmış kopya klasörü de.
                drop(files::Temporary(entry.path()));
            }
        }
    }

    /// Eskiden yeniye.
    pub fn list(&self) -> Vec<Backup> {
        let entries = fs::read_dir(&self.dir).into_iter().flatten().flatten();
        let mut found: Vec<Backup> = entries
            .filter_map(|entry| {
                let name = entry.file_name();
                self.read(name.to_str()?.strip_suffix(".zip")?)
            })
            .collect();
        found.sort_by(|a, b| (a.made_ms, &a.id).cmp(&(b.made_ms, &b.id)));
        found
    }

    fn read(&self, id: &str) -> Option<Backup> {
        let zip = fs::symlink_metadata(self.file(id, "zip")?).ok()?;
        let text = fs::read(self.file(id, "json")?).ok()?;
        let mut backup: Backup = serde_json::from_slice(&text).ok()?;
        backup.bytes = zip.len();
        (zip.is_file() && backup.id == id).then_some(backup)
    }

    /// Kimlik dışarıdan gelir: kurala uymalı ve listede olmalı.
    pub fn find(&self, id: &str) -> Result<Backup> {
        self.read(id).ok_or_else(|| "Böyle bir yedek yok.".into())
    }

    /// Kurala uymayan kimlikten yol üretmez.
    pub fn file(&self, id: &str, kind: &str) -> Option<PathBuf> {
        let id = ServerId::parse(id)?;
        Some(self.dir.join(format!("{}.{kind}", id.0)))
    }

    /// Yazılmakta olan yedek. Yerine taşınmazsa düşünce silinir.
    pub fn draft(&self) -> Result<files::Temporary> {
        fs::create_dir_all(&self.dir).map_err(|e| disk("Yedek klasörü açılamadı", &e))?;
        let name = format!("{PARTIAL}{}", files::random_hex(6)?);
        Ok(files::Temporary(self.dir.join(name)))
    }

    /// Bilgi ve resim önce, zip en son: yarıda kesilirse yedek listede görünmez.
    pub fn publish(
        &self,
        draft: &files::Temporary,
        backup: &mut Backup,
        picture: Option<&[u8]>,
    ) -> Result<()> {
        let path = |kind| self.file(&backup.id, kind).ok_or("Yedek kimliği geçersiz.");
        let (zip, info, image) = (path("zip")?, path("json")?, path("png")?);
        if let Some(picture) = picture {
            // Resim yedeğin kendisi değildir, yazılamazsa eksik kalır.
            let _ = files::write_atomic(&image, picture);
        }
        let result = fs::metadata(&draft.0)
            .map_err(|e| disk("Yedek okunamadı", &e))
            .and_then(|data| {
                backup.bytes = data.len();
                let text = serde_json::to_vec_pretty(&*backup).map_err(|e| e.to_string())?;
                files::write_atomic(&info, &text)?;
                fs::rename(&draft.0, &zip).map_err(|e| disk("Yedek yerine taşınamadı", &e))
            });
        if result.is_err() {
            let _ = fs::remove_file(info);
            let _ = fs::remove_file(image);
        }
        result
    }

    pub fn remove(&self, id: &str) -> Result<()> {
        self.find(id)?;
        let path = |kind| self.file(id, kind).ok_or("Yedek kimliği geçersiz.");
        fs::remove_file(path("zip")?).map_err(|e| format!("Yedek silinemedi: {e}"))?;
        let _ = fs::remove_file(path("json")?);
        let _ = fs::remove_file(path("png")?);
        Ok(())
    }

    /// Hiç yedek yoksa klasör, sunucusu silinince kimliği boşuna tutmasın.
    pub fn remove_if_empty(&self) {
        if self.list().is_empty() {
            let _ = fs::remove_file(self.dir.join(PLAN));
            // İçinde başka bir şey varsa silmez.
            let _ = fs::remove_dir(&self.dir);
        }
    }

    pub fn plan(&self) -> BackupPlan {
        let text = fs::read(self.dir.join(PLAN)).ok();
        let plan = text.and_then(|text| serde_json::from_slice(&text).ok());
        plan.unwrap_or(BackupPlan {
            every_hours: Some(6),
            keep: 8,
        })
    }

    pub fn set_plan(&self, plan: &BackupPlan) -> Result<()> {
        if plan
            .every_hours
            .is_some_and(|h| !(1..=24 * 30).contains(&h))
        {
            return Err("Yedek aralığı 1 saat ile 30 gün arasında olmalı.".into());
        }
        if !(1..=1000).contains(&plan.keep) {
            return Err("Saklanacak yedek sayısı 1 ile 1000 arasında olmalı.".into());
        }
        fs::create_dir_all(&self.dir).map_err(|e| disk("Yedek klasörü açılamadı", &e))?;
        let text = serde_json::to_vec_pretty(plan).map_err(|e| e.to_string())?;
        files::write_atomic(&self.dir.join(PLAN), &text)
    }
}

pub fn disk(what: &str, error: &io::Error) -> String {
    match error.kind() {
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => {
            format!("{what}: diskte yer kalmadı.")
        }
        _ => format!("{what}: {error}"),
    }
}

fn zip_error(what: &str, error: zip::result::ZipError) -> String {
    match error {
        zip::result::ZipError::Io(error) => disk(what, &error),
        error => format!("{what}: {error}"),
    }
}

/// Süren işin dışarıyla bağı.
pub struct Control<'a> {
    /// `Some`: iş bu nedenle bırakılmalı.
    pub stop: &'a dyn Fn() -> Option<String>,
    pub progress: &'a dyn Fn(f32),
}

impl Control<'_> {
    fn check(&self) -> Result<()> {
        (self.stop)().map_or(Ok(()), Err)
    }

    fn share(&self, done: u64, total: u64) {
        (self.progress)((done as f64 / total.max(1) as f64).min(1.0) as f32);
    }
}

pub fn check_space(free: Option<u64>, needed: u64) -> Result<()> {
    let needed = needed + SPARE;
    // Boş alan okunamıyorsa engelleme; dolarsa yazma hatası zaten söyler.
    match free {
        Some(free) if free < needed => {
            let mb = |bytes: u64| bytes.div_ceil(1024 * 1024);
            Err(format!(
                "Diskte yeterli yer yok: {} MB gerekiyor, {} MB boş.",
                mb(needed),
                mb(free)
            ))
        }
        _ => Ok(()),
    }
}

pub struct Entry {
    pub path: PathBuf,
    /// Zip'teki adı, `/` ile.
    pub name: String,
    pub folder: bool,
    pub bytes: u64,
}

/// Yedeklenecek her şey. Sembolik bağ görürse hata verir: içeriği sessizce eksik kalmasın.
pub fn entries(root: &Path) -> Result<Vec<Entry>> {
    fn walk(dir: &Path, above: &[&str], found: &mut Vec<Entry>) -> Result<()> {
        let failed = |e: io::Error| disk(&format!("{} okunamadı", dir.display()), &e);
        for entry in fs::read_dir(dir).map_err(failed)? {
            let entry = entry.map_err(failed)?;
            let name = entry.file_name();
            let name = name
                .to_str()
                .ok_or_else(|| format!("{} adı okunamıyor.", entry.path().display()))?;
            let parts = [above, &[name]].concat();
            if skipped(&parts) {
                continue;
            }
            let kind = entry.file_type().map_err(failed)?;
            let bytes = match entry.metadata() {
                Ok(data) => data.len(),
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(failed(e)),
            };
            if !kind.is_dir() && !kind.is_file() {
                return Err(format!(
                    "\"{}\" başka bir yere bağlı, yedeklenemiyor.",
                    parts.join("/")
                ));
            }
            found.push(Entry {
                path: entry.path(),
                name: parts.join("/"),
                folder: kind.is_dir(),
                bytes: if kind.is_dir() { 0 } else { bytes },
            });
            if kind.is_dir() {
                walk(&entry.path(), &parts, found)?;
            }
        }
        Ok(())
    }
    let mut found = Vec::new();
    walk(root, &[], &mut found)?;
    Ok(found)
}

/// Yedeğin en çok tutacağı yer.
pub fn size(root: &Path) -> Result<u64> {
    Ok(entries(root)?.iter().map(|e| e.bytes).sum())
}

/// Klasörü tek zip'e yazar.
pub fn pack(root: &Path, target: &Path, control: &Control) -> Result<()> {
    const FAILED: &str = "Yedek yazılamadı";
    let entries = entries(root)?;
    let total = entries.iter().map(|e| e.bytes).sum();
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let file = options.open(target).map_err(|e| disk(FAILED, &e))?;
    let mut zip = ZipWriter::new(BufWriter::with_capacity(1 << 20, file));
    let mut buffer = vec![0; 1 << 18];
    let mut done = 0;
    for entry in entries {
        control.check()?;
        let options = SimpleFileOptions::default().large_file(true);
        if entry.folder {
            zip.add_directory(&entry.name, options)
                .map_err(|e| zip_error(FAILED, e))?;
            continue;
        }
        let failed = |e: io::Error| disk(&format!("\"{}\" okunamadı", entry.name), &e);
        let mut from = match File::open(&entry.path) {
            Ok(file) => file,
            // Açık sunucuda bir eklenti dosyasını listeden sonra silmiş.
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(failed(e)),
        };
        #[cfg(unix)]
        let options = {
            use std::os::unix::fs::PermissionsExt;
            let mode = from.metadata().map_err(failed)?.permissions().mode();
            options.unix_permissions(mode & 0o777)
        };
        zip.start_file(&entry.name, options.compression_method(method(&entry.name)))
            .map_err(|e| zip_error(FAILED, e))?;
        loop {
            control.check()?;
            let read = from.read(&mut buffer).map_err(failed)?;
            if read == 0 {
                break;
            }
            zip.write_all(&buffer[..read])
                .map_err(|e| disk(FAILED, &e))?;
            done += read as u64;
            control.share(done, total);
        }
    }
    let out = zip.finish().map_err(|e| zip_error(FAILED, e))?;
    let file = out.into_inner().map_err(|e| disk(FAILED, e.error()))?;
    file.sync_all().map_err(|e| disk(FAILED, &e))
}

/// Bölge dosyaları ve benzerleri zaten sıkışıktır.
fn method(name: &str) -> CompressionMethod {
    const PACKED: [&str; 9] = [
        "mca", "mcc", "dat", "dat_old", "jar", "zip", "gz", "png", "jpg",
    ];
    let kind = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    if PACKED.contains(&kind.as_str()) {
        CompressionMethod::Stored
    } else {
        CompressionMethod::Deflated
    }
}

const BROKEN: &str = "Yedek dosyası bozuk";

fn open(path: &Path) -> Result<ZipArchive<BufReader<File>>> {
    let file = File::open(path).map_err(|e| disk("Yedek açılamadı", &e))?;
    ZipArchive::new(BufReader::with_capacity(1 << 20, file)).map_err(|e| zip_error(BROKEN, e))
}

/// Açılınca kaplayacağı yer.
pub fn unpacked_size(path: &Path) -> Result<u64> {
    let mut zip = open(path)?;
    let mut total = 0u64;
    for i in 0..zip.len() {
        let entry = zip.by_index_raw(i).map_err(|e| zip_error(BROKEN, e))?;
        total = total.saturating_add(entry.size());
    }
    Ok(total)
}

/// Her dosyayı sonuna kadar okur; zip kütüphanesi sonda CRC'yi karşılaştırır.
pub fn verify(path: &Path, control: &Control) -> Result<()> {
    each(path, control, |_, entry, copy| copy(entry, &mut io::sink()))
}

/// Boş `target` klasörüne açar. Klasör dışına çıkan yol, bağ ya da bozuk dosya görürse
/// tümünden vazgeçer.
pub fn unpack(path: &Path, target: &Path, control: &Control) -> Result<()> {
    const FAILED: &str = "Yedek açılamadı";
    each(path, control, |parts, entry, copy| {
        if skipped(parts) {
            return Ok(());
        }
        let place = parts.iter().fold(target.to_owned(), |p, part| p.join(part));
        if entry.is_dir() {
            return fs::create_dir_all(&place).map_err(|e| disk(FAILED, &e));
        }
        if let Some(above) = place.parent() {
            fs::create_dir_all(above).map_err(|e| disk(FAILED, &e))?;
        }
        // Aynı ad ikinci kez gelirse (Windows'ta büyük küçük harf farkıyla da) hata verir.
        let mut file = File::create_new(&place).map_err(|e| disk(FAILED, &e))?;
        #[cfg(unix)]
        if let Some(mode) = entry.unix_mode() {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::Permissions::from_mode(mode & 0o777 | 0o600);
            let _ = file.set_permissions(mode);
        }
        copy(entry, &mut file)
    })
}

type Read1<'a> = zip::read::ZipFile<'a, BufReader<File>>;
type Copy1<'a> = &'a mut dyn FnMut(&mut Read1<'_>, &mut dyn Write) -> Result<()>;

fn each(
    path: &Path,
    control: &Control,
    mut act: impl FnMut(&[&str], &mut Read1<'_>, Copy1<'_>) -> Result<()>,
) -> Result<()> {
    let total = unpacked_size(path)?;
    let mut zip = open(path)?;
    let mut buffer = vec![0; 1 << 18];
    let mut done = 0;
    for i in 0..zip.len() {
        control.check()?;
        let mut entry = zip.by_index(i).map_err(|e| zip_error(BROKEN, e))?;
        let name = entry.name().to_owned();
        let parts = safe_parts(&name)
            .filter(|_| !entry.is_symlink())
            .ok_or("Yedekte klasör dışına çıkan bir yol var, açılmadı.")?;
        let mut copy = |entry: &mut Read1<'_>, to: &mut dyn Write| {
            let size = entry.size();
            let mut written = 0;
            loop {
                control.check()?;
                let read = (entry.read(&mut buffer)).map_err(|e| disk(BROKEN, &e))?;
                if read == 0 {
                    break;
                }
                written += read as u64;
                if written > size {
                    return Err(format!("{BROKEN}: boyutu tutmuyor."));
                }
                to.write_all(&buffer[..read])
                    .map_err(|e| disk("Yedek açılamadı", &e))?;
                done += read as u64;
                control.share(done, total);
            }
            if written == size {
                Ok(())
            } else {
                Err(format!("{BROKEN}: eksik."))
            }
        };
        act(&parts, &mut entry, &mut copy)?;
    }
    Ok(())
}

/// Yalnızca düz, göreli yol. Windows'ta sürücü (`C:`) ve akış (`a:b`) adları da reddedilir.
fn safe_parts(name: &str) -> Option<Vec<&str>> {
    let name = name.strip_suffix('/').unwrap_or(name);
    let parts: Vec<_> = name.split('/').collect();
    let bad = |part: &&str| {
        matches!(*part, "" | "." | "..")
            || part.contains(['\\', '\0'])
            || cfg!(windows) && (part.contains(':') || part.ends_with(['.', ' ']))
    };
    (!parts.iter().any(bad)).then_some(parts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use slice_proto::BackupReason;
    use std::cell::Cell;

    struct Place(files::Temporary);

    impl Place {
        fn new() -> Self {
            let name = format!("slice-yedek-test-{}", files::random_hex(8).unwrap());
            let dir = std::env::temp_dir().join(name);
            fs::create_dir_all(&dir).unwrap();
            Self(files::Temporary(dir))
        }

        fn at(&self, path: &str) -> PathBuf {
            self.0.0.join(path)
        }

        fn write(&self, path: &str, bytes: &[u8]) {
            let path = self.at(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }
    }

    const FREE: Control = Control {
        stop: &|| None,
        progress: &|_| {},
    };

    fn sample() -> Place {
        let place = Place::new();
        let noise: Vec<u8> = (0..300_000u32)
            .map(|i| (i.wrapping_mul(i) >> 7) as u8)
            .collect();
        place.write("s/world/region/r.0.0.mca", &noise);
        place.write("s/world/session.lock", b"x");
        place.write("s/server.properties", b"pvp=true\n");
        place.write("s/eula.txt", b"eula=true\n");
        place.write("s/server.jar", b"jar");
        place.write("s/libraries/a.jar", b"jar");
        // Kökte atlanan ad, başka yerde sıradan bir klasör olabilir.
        place.write("s/plugins/X/logs/a.txt", b"kalsin");
        fs::create_dir_all(place.at("s/world/bos")).unwrap();
        place
    }

    #[test]
    fn a_backup_comes_back_as_it_was() {
        let place = sample();
        let zip = place.at("a.zip");
        pack(&place.at("s"), &zip, &FREE).unwrap();
        verify(&zip, &FREE).unwrap();
        unpack(&zip, &place.at("geri"), &FREE).unwrap();
        for same in [
            "world/region/r.0.0.mca",
            "server.properties",
            "plugins/X/logs/a.txt",
        ] {
            let read = |root: &str| fs::read(place.at(root).join(same)).unwrap();
            assert_eq!(read("s"), read("geri"), "{same}");
        }
        assert!(place.at("geri/world/bos").is_dir());
        for gone in ["eula.txt", "server.jar", "libraries", "world/session.lock"] {
            assert!(!place.at("geri").join(gone).exists(), "{gone}");
        }
        let mut zip = open(&zip).unwrap();
        let region = zip.by_name("world/region/r.0.0.mca").unwrap();
        assert_eq!(region.compression(), CompressionMethod::Stored);
    }

    #[test]
    fn damage_is_noticed() {
        let place = sample();
        let zip = place.at("a.zip");
        pack(&place.at("s"), &zip, &FREE).unwrap();
        let good = fs::read(&zip).unwrap();
        // Sıkıştırılmamış bölge dosyasının ortası.
        let mut bad = good.clone();
        let middle = bad.len() / 2;
        bad[middle] ^= 1;
        fs::write(&zip, &bad).unwrap();
        assert!(verify(&zip, &FREE).unwrap_err().contains("bozuk"));
        assert!(unpack(&zip, &place.at("geri"), &FREE).is_err());
        fs::write(&zip, &good[..good.len() / 2]).unwrap();
        assert!(verify(&zip, &FREE).unwrap_err().contains("bozuk"));
    }

    fn foreign(place: &Place, name: &str, link: bool) -> PathBuf {
        let path = place.at("kotu.zip");
        let mut zip = ZipWriter::new(File::create(&path).unwrap());
        let options = SimpleFileOptions::default();
        if link {
            zip.add_symlink(name, "/etc", options).unwrap();
        } else {
            zip.start_file(name, options).unwrap();
            zip.write_all(b"kotu").unwrap();
        }
        zip.finish().unwrap();
        path
    }

    #[test]
    fn nothing_is_written_outside() {
        let place = Place::new();
        for name in ["../kacti", "a/../../kacti", "/kacti", "a//b", "..\\kacti"] {
            // Kütüphane yazarken düzeltiyorsa ad kuralı yine de ayrıca sınanır.
            assert!(safe_parts(name).is_none(), "{name}");
            let zip = foreign(&place, name, false);
            if open(&zip).unwrap().by_index(0).unwrap().name() == name {
                let error = unpack(&zip, &place.at("geri"), &FREE).unwrap_err();
                assert!(error.contains("dışına"), "{name}: {error}");
            }
            assert!(!place.at("kacti").exists());
        }
        let zip = foreign(&place, "world", true);
        assert!(
            unpack(&zip, &place.at("geri"), &FREE)
                .unwrap_err()
                .contains("dışına")
        );
        assert!(!place.at("geri/world").exists());

        let zip = foreign(&place, "eula.txt", false);
        unpack(&zip, &place.at("geri"), &FREE).unwrap();
        assert!(!place.at("geri/eula.txt").exists());
    }

    #[cfg(unix)]
    #[test]
    fn links_are_refused_not_forgotten() {
        let place = sample();
        std::os::unix::fs::symlink("/etc", place.at("s/world_nether")).unwrap();
        let error = pack(&place.at("s"), &place.at("a.zip"), &FREE).unwrap_err();
        assert!(error.contains("world_nether"), "{error}");
    }

    #[test]
    fn an_interrupted_backup_leaves_nothing() {
        let place = sample();
        let shelf = Shelf::new(&place.0.0, &ServerId("koy".into()));
        let checks = Cell::new(0);
        let stop = || {
            checks.set(checks.get() + 1);
            (checks.get() > 3).then(|| "iptal".into())
        };
        let control = Control {
            stop: &stop,
            progress: &|_| {},
        };
        let draft = shelf.draft().unwrap();
        assert_eq!(
            pack(&place.at("s"), &draft.0, &control),
            Err("iptal".into())
        );
        assert!(draft.0.exists());
        drop(draft);
        assert_eq!(fs::read_dir(shelf.dir()).unwrap().count(), 0);

        // Elektrik kesilmiş gibi: geride kalan taslak açılışta silinir.
        fs::write(shelf.dir().join(format!("{PARTIAL}x")), "x").unwrap();
        fs::write(shelf.dir().join("kullanicinin.txt"), "x").unwrap();
        assert!(shelf.list().is_empty());
        shelf.clean();
        assert_eq!(fs::read_dir(shelf.dir()).unwrap().count(), 1);
    }

    #[test]
    fn only_listed_backups_are_reachable() {
        let place = sample();
        let shelf = Shelf::new(&place.0.0, &ServerId("koy".into()));
        let mut backup = Backup {
            id: "1-a".into(),
            made_ms: 1,
            reason: BackupReason::Manual,
            bytes: 0,
            version: "Paper 26.3".into(),
            players: 0,
        };
        let draft = shelf.draft().unwrap();
        pack(&place.at("s"), &draft.0, &FREE).unwrap();
        shelf.publish(&draft, &mut backup, Some(b"resim")).unwrap();
        drop(draft);
        assert_eq!(shelf.list(), [backup.clone()]);
        assert!(backup.bytes > 300_000);
        for bad in ["", "..", "../koy/1-a", "1-b", "plan"] {
            assert!(
                shelf.find(bad).is_err() && shelf.remove(bad).is_err(),
                "{bad}"
            );
        }
        // Bilgisi olmayan zip listeye girmez.
        fs::write(shelf.dir().join("2-b.zip"), "x").unwrap();
        assert_eq!(shelf.list().len(), 1);
        shelf.remove("1-a").unwrap();
        assert!(shelf.list().is_empty());
        assert!(!shelf.file("1-a", "png").unwrap().exists());
    }

    #[test]
    fn a_full_disk_is_explained() {
        assert!(check_space(Some(SPARE + 10), 10).is_ok());
        assert!(check_space(None, u64::MAX / 2).is_ok());
        let error = check_space(Some(1024 * 1024), 10).unwrap_err();
        assert!(error.contains("1 MB boş"), "{error}");
        let full = io::Error::from(io::ErrorKind::StorageFull);
        assert!(disk("Yedek yazılamadı", &full).contains("yer kalmadı"));
    }
}
