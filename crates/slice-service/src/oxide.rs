//! Oxide'ın oyuna yerleşmesi. Oxide oyunun `Managed` klasöründeki dll'lerin üstüne yazar, oyun
//! dosyaları ise bütün Rust sunucularınındır. Bu yüzden Oxide'lı sunucunun klasöründe oyunun ikinci
//! bir yüzü (`oxide-oyun/`) durur: program ve `Managed` gerçek kopyadır, gerisi ortak dosyalara
//! bağdır. Kaldırmak o klasörü silmektir. Denenenler docs/rust.md'de.

use std::{
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{Result, carbon::Version, facepunch, files, steam};

/// Sunucunun klasöründeki kopya.
pub const COPY: &str = "oxide-oyun";
/// Oxide'ın ilk açılışta kendi adresinden indirdiği derleyici; çalışma dizinine konur.
pub const COMPILER: [&str; 2] = ["Oxide.Compiler", "Oxide.Compiler.exe"];
const DATA: &str = "RustDedicated_Data";
const MANAGED: &str = "RustDedicated_Data/Managed";
/// Oyunun asıl kodu. Oxide'ınki bunun değiştirilmişidir ve asıl derlemenin kimliğini taşır.
const HEART: &str = "RustDedicated_Data/Managed/Assembly-CSharp.dll";
const CORE: &str = "RustDedicated_Data/Managed/Oxide.Core.dll";
const PACKAGE: &str = "oxide.zip";
const MARK: &str = "slice-surum.json";

const MOST_UNPACKED: u64 = 200 * 1024 * 1024;
const MOST_FILES: usize = 1000;

/// Ortak klasörde olup kopyada bulunmayacaklar. Carbon'un Windows kancası burada açılmasın;
/// `cfg` ile `server`'ı sunucu kendi klasöründe arar.
const LEFT_OUT: [&str; 11] = [
    "winhttp.dll",
    "doorstop_config.ini",
    "steamapps",
    "server",
    "cfg",
    // Canlı bağlantının ucu kopyaya ayrıca konur; öteki Carbon'un günlüğü.
    "HarmonyMods",
    "harmony_log.txt",
    // Windows sunucusunda Steam'in kendi dosyaları.
    "appcache",
    "config",
    "logs",
    DATA,
];

pub const WAITING: &str = "Oyun güncellendi, kurulu Oxide ona uymuyor. Eklentiler sayfasından Oxide'ı güncelleyin; \
     yenisi çıkmadıysa bekleyin ya da Oxide'ı kaldırıp sunucuyu sade açın.";
pub const MISFIT: &str = "Oxide'ın bu sürümü kurulu oyuna uymuyor. Oyun güncellenince Oxide'ın yenisi birkaç saat \
     gecikebilir; çıkınca yeniden deneyin.";

#[derive(Serialize, Deserialize)]
struct Mark {
    #[serde(flatten)]
    version: Version,
    /// Kopyanın çıkarıldığı oyun dosyaları.
    game: String,
}

/// Bir sunucunun kopyası.
pub struct Oxide {
    copy: PathBuf,
}

fn broken(e: impl std::fmt::Display) -> String {
    format!("Oxide paketi açılamadı: {e}")
}

fn failed(e: impl std::fmt::Display) -> String {
    format!("Oxide kurulamadı: {e}")
}

impl Oxide {
    pub fn new(server: &Path) -> Self {
        Self {
            copy: server.join(COPY),
        }
    }

    fn mark(&self) -> Option<Mark> {
        serde_json::from_slice(&fs::read(self.copy.join(MARK)).ok()?).ok()
    }

    pub fn is_installed(&self) -> bool {
        self.copy.join(MARK).is_file()
    }

    pub fn version(&self) -> Option<Version> {
        self.mark().map(|mark| mark.version)
    }

    /// Paket kurulu oyunun üstüne mi yapılmış?
    pub fn fits(package: &Path, game: &Path) -> Result<bool> {
        let mut zip = open(package)?;
        let mut entry = zip
            .by_name(HEART)
            .map_err(|_| "Oxide paketi beklenen biçimde değil, kurulmadı.")?;
        let mut theirs = Vec::new();
        let read = entry.by_ref().take(MOST_UNPACKED).read_to_end(&mut theirs);
        read.map_err(broken)?;
        let ours = fs::read(game.join(HEART)).map_err(|_| "Rust sunucusunun dosyaları eksik.")?;
        let (ours, theirs) = (module_id(&ours), module_id(&theirs));
        Ok(ours.is_some() && ours == theirs)
    }

    /// Oyun değiştiyse kurulu Oxide yenisine de uyuyor mu?
    pub fn waits(&self, game: &Path) -> bool {
        self.mark().is_some_and(|mark| {
            fingerprint(game).is_ok_and(|now| now != mark.game)
                && !Self::fits(&self.copy.join(PACKAGE), game).unwrap_or(false)
        })
    }

    /// Doğrulanmış paketi kurar. Sunucu kapalıyken çağrılır.
    pub fn install(&self, package: &Path, version: &Version, game: &Path) -> Result<()> {
        if !Self::fits(package, game)? {
            return Err(MISFIT.into());
        }
        let staged = files::Temporary(self.copy.with_extension("yeni"));
        discard(&staged.0).map_err(failed)?;
        build(&staged.0, package, version, game)?;
        // İşaret önce silinir: yarıda kesilirse Oxide kurulu sayılmaz, sunucu sade açılır.
        self.remove()?;
        fs::rename(&staged.0, &self.copy).map_err(failed)
    }

    pub fn remove(&self) -> Result<()> {
        let fail = |e| format!("Oxide kaldırılamadı: {e}");
        match fs::remove_file(self.copy.join(MARK)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(fail(e)),
            _ => {}
        }
        discard(&self.copy).map_err(fail)
    }

    /// Açılıştan önce: oyun güncellendiyse ya da klasör taşındıysa kopya yenilenir. Açılacak
    /// oyunun yeri döner.
    pub fn ready(&self, game: &Path) -> Result<PathBuf> {
        let mark = self.mark().ok_or("Oxide'ın dosyaları eksik.")?;
        let whole = self.copy.join(CORE).is_file() && steam::program(&self.copy).is_file();
        if !whole || fingerprint(game)? != mark.game {
            let package = self.copy.join(PACKAGE);
            let bytes = fs::read(&package).map_err(|_| "Oxide'ın dosyaları eksik.")?;
            if files::hex(&Sha256::digest(&bytes)) != mark.version.sha256 {
                return Err("Oxide'ın dosyaları bozulmuş. Kaldırıp yeniden kurun.".into());
            }
            if !Self::fits(&package, game)? {
                return Err(WAITING.into());
            }
            self.install(&package, &mark.version, game)?;
        }
        Ok(self.copy.clone())
    }
}

/// Klasörü siler; içindeki bağların gösterdiği yerlere dokunmaz.
fn discard(folder: &Path) -> std::io::Result<()> {
    match fs::symlink_metadata(folder) {
        Ok(data) if data.is_dir() => fs::remove_dir_all(folder),
        Ok(_) => Err(std::io::Error::other("klasörün yerinde başka bir şey var")),
        Err(_) => Ok(()),
    }
}

/// Kopyaya giren klasörlerin içindekiler: ad, boy, zaman. Bağlar eskiyen dosyayı göstermesin,
/// `Managed` eski kalmasın diye değişince kopya yenilenir.
fn fingerprint(game: &Path) -> Result<String> {
    let missing = |_| "Rust sunucusunun dosyaları eksik.".to_owned();
    let mut lines = vec![game.to_string_lossy().into_owned()];
    for inside in ["", DATA, MANAGED] {
        for entry in fs::read_dir(game.join(inside)).map_err(missing)?.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if inside.is_empty() && (LEFT_OUT.contains(&name.as_str()) || name == "slice-onar") {
                continue;
            }
            let data = entry.metadata().map_err(missing)?;
            // Klasörün kendi zamanı önemsizdir; ona bağ kurulur.
            let stamp = data.modified().ok().filter(|_| data.is_file());
            let stamp = stamp.and_then(|at| at.duration_since(UNIX_EPOCH).ok());
            let (long, at) = (data.len() * u64::from(data.is_file()), stamp);
            lines.push(format!(
                "{inside}/{name} {long} {}",
                at.unwrap_or_default().as_nanos()
            ));
        }
    }
    lines.sort();
    Ok(files::hex(&Sha256::digest(lines.join("\n"))))
}

fn build(to: &Path, package: &Path, version: &Version, game: &Path) -> Result<()> {
    // Önce ölçülür: bu arada değişen dosya sonraki açılışta fark edilsin.
    let seen = fingerprint(game)?;
    fs::create_dir_all(to.join(DATA)).map_err(failed)?;
    let program = steam::program(game);
    for inside in ["", DATA] {
        for entry in fs::read_dir(game.join(inside)).map_err(failed)?.flatten() {
            let (from, name) = (entry.path(), entry.file_name());
            let name = name
                .to_str()
                .ok_or("Oyun klasöründe adı okunamayan dosya var.")?;
            let skip = match inside {
                "" => LEFT_OUT.contains(&name) || name == "slice-onar",
                _ => name == "Managed",
            };
            if skip {
                continue;
            }
            let folder = to.join(inside);
            if from == program {
                // Oyun, dosyalarını programının durduğu yerde arar; bağ onu ortak klasöre götürürdü.
                fs::copy(&from, folder.join(name)).map_err(failed)?;
            } else if from.is_dir() {
                facepunch::connect(&folder, name, &from)?;
                if !folder.join(name).is_dir() {
                    return Err(
                        "Oyun dosyalarına bağ kurulamadı. Veri klasörü NTFS biçimli bir \
                                diskte olmalı."
                            .into(),
                    );
                }
            } else {
                link_file(&from, &folder.join(name)).map_err(failed)?;
            }
        }
    }
    copy_all(&game.join(MANAGED), &to.join(MANAGED)).map_err(failed)?;
    unpack(package, to)?;
    fs::copy(package, to.join(PACKAGE)).map_err(failed)?;
    let mark = Mark {
        version: version.clone(),
        game: seen,
    };
    let text = serde_json::to_vec_pretty(&mark).map_err(|e| e.to_string())?;
    files::write_atomic(&to.join(MARK), &text)
}

#[cfg(unix)]
fn link_file(from: &Path, to: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(from, to)
}

/// Sembolik bağ yönetici izni ister, sabit bağ istemez.
#[cfg(windows)]
fn link_file(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::hard_link(from, to).or_else(|_| fs::copy(from, to).map(|_| ()))
}

fn copy_all(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let to = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_all(&entry.path(), &to)?;
        } else {
            fs::copy(entry.path(), to)?;
        }
    }
    Ok(())
}

fn open(package: &Path) -> Result<zip::ZipArchive<File>> {
    zip::ZipArchive::new(File::open(package).map_err(broken)?).map_err(broken)
}

/// Yalnız `Managed`'a giden dosyalar alınır.
fn unpack(package: &Path, to: &Path) -> Result<()> {
    let mut zip = open(package)?;
    if zip.len() > MOST_FILES {
        return Err("Oxide paketi beklenenden büyük, kurulmadı.".into());
    }
    let mut left = MOST_UNPACKED;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(broken)?;
        let name = entry.name().replace('\\', "/");
        let plain = |part: &str| {
            !part.is_empty() && part != "." && part != ".." && !part.contains([':', '\0'])
        };
        let inside = name
            .strip_prefix(MANAGED)
            .is_some_and(|r| r.starts_with('/'));
        if !entry.is_file() || !inside || !name.split('/').all(plain) {
            continue;
        }
        let path = to.join(&name);
        fs::create_dir_all(path.parent().unwrap_or(to)).map_err(failed)?;
        let mut file = File::create(&path).map_err(failed)?;
        let size = std::io::copy(&mut entry.by_ref().take(left + 1), &mut file).map_err(broken)?;
        if size > left {
            return Err("Oxide paketi beklenenden büyük, kurulmadı.".into());
        }
        left -= size;
    }
    if !to.join(CORE).is_file() {
        return Err("Oxide paketi beklenen biçimde değil, kurulmadı.".into());
    }
    Ok(())
}

/// .NET derlemesinin kimliği (MVID). Derleyici her derlemede yenisini verir; Oxide'ın yamacı
/// değiştirdiği dosyada aslınınkini bırakır.
fn module_id(file: &[u8]) -> Option<[u8; 16]> {
    let u16_at = |at: usize| Some(u16::from_le_bytes(file.get(at..at + 2)?.try_into().ok()?));
    let u32_at = |at: usize| {
        let bytes = file.get(at..at.checked_add(4)?)?;
        Some(u32::from_le_bytes(bytes.try_into().ok()?) as usize)
    };
    let pe = u32_at(0x3c)?;
    if file.get(pe..pe.checked_add(4)?)? != b"PE\0\0" {
        return None;
    }
    let (sections, optional) = (u16_at(pe + 6)?, usize::from(u16_at(pe + 20)?));
    let header = pe + 24;
    let folders = header + if u16_at(header)? == 0x10b { 96 } else { 112 };
    let place = |rva: usize| {
        (0..usize::from(sections)).find_map(|i| {
            let at = header + optional + 40 * i;
            let (long, start) = (u32_at(at + 8)?, u32_at(at + 12)?);
            let (raw, from) = (u32_at(at + 16)?, u32_at(at + 20)?);
            let inside = rva.checked_sub(start).filter(|n| *n < long.max(raw))?;
            inside.checked_add(from)
        })
    };
    let cli = place(u32_at(folders + 14 * 8)?)?;
    let root = place(u32_at(cli + 8)?)?;
    let named = root + 16 + u32_at(root + 12)?;
    let mut at = named + 4;
    for _ in 0..u16_at(named + 2)? {
        let start = root.checked_add(u32_at(at)?)?;
        let name = file.get(at + 8..)?;
        let long = name.iter().take(32).position(|b| *b == 0)?;
        if &name[..long] == b"#GUID" {
            return file.get(start..start.checked_add(16)?)?.try_into().ok();
        }
        at += 8 + (long / 4 + 1) * 4;
    }
    None
}

#[cfg(test)]
#[path = "../tests/ortak/derleme.rs"]
mod derleme;

#[cfg(test)]
mod tests {
    use super::{derleme::assembly, *};
    use std::io::Write;

    fn package(path: &Path, id: u8) -> Version {
        let mut zip = zip::ZipWriter::new(File::create(path).unwrap());
        let plain = zip::write::SimpleFileOptions::default();
        let mut heart = assembly(id);
        heart.extend_from_slice(b"oxide");
        for (name, bytes) in [
            (HEART, heart.as_slice()),
            (CORE, b"core"),
            ("../kacak.dll", b"x"),
            ("RustDedicated_Data/Managed/../../kacak.dll", b"x"),
            ("baslat.sh", b"x"),
        ] {
            zip.start_file(name, plain).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap();
        Version {
            version: format!("2.0.{id}"),
            sha256: files::hex(&Sha256::digest(fs::read(path).unwrap())),
        }
    }

    struct Place(PathBuf);

    impl Place {
        fn new() -> Self {
            let name = format!("slice-oxide-{}", files::random_hex(8).unwrap());
            let root = std::env::temp_dir().join(name);
            let game = root.join("rust");
            fs::create_dir_all(game.join(MANAGED)).unwrap();
            fs::create_dir_all(game.join("Bundles")).unwrap();
            fs::create_dir_all(root.join("sunucu")).unwrap();
            for (name, bytes) in [
                (HEART, assembly(1)),
                ("RustDedicated_Data/Managed/Diger.dll", b"asil".to_vec()),
                ("RustDedicated_Data/level0", b"sahne".to_vec()),
                ("RustDedicated", b"program".to_vec()),
                ("RustDedicated.exe", b"program".to_vec()),
                ("UnityPlayer.so", b"motor".to_vec()),
                ("winhttp.dll", b"kanca".to_vec()),
            ] {
                fs::write(game.join(name), bytes).unwrap();
            }
            Self(root)
        }
        fn game(&self) -> PathBuf {
            self.0.join("rust")
        }
    }

    impl Drop for Place {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_shared_game_is_never_written() {
        let place = Place::new();
        let (game, zip) = (place.game(), place.0.join("p.zip"));
        let before = fingerprint(&game).unwrap();
        let oxide = Oxide::new(&place.0.join("sunucu"));
        let version = package(&zip, 1);
        oxide.install(&zip, &version, &game).unwrap();
        let copy = oxide.ready(&game).unwrap();
        assert_eq!(oxide.version(), Some(version));
        let read = |path: PathBuf| fs::read(path).unwrap();
        assert!(read(copy.join(HEART)).ends_with(b"oxide"));
        assert_eq!(read(game.join(HEART)), assembly(1));
        assert_eq!(read(copy.join(DATA).join("level0")), b"sahne");
        assert!(copy.join("Bundles").is_dir() && !copy.join("winhttp.dll").exists());
        assert!(!place.0.join("kacak.dll").exists() && !copy.join("baslat.sh").exists());
        // Kaldırmak bağların gösterdiği yere dokunmaz.
        oxide.remove().unwrap();
        assert!(!copy.exists() && game.join("Bundles").is_dir());
        assert_eq!(fingerprint(&game).unwrap(), before);
    }

    #[test]
    fn an_updated_game_waits_for_a_fitting_oxide() {
        let place = Place::new();
        let (game, zip) = (place.game(), place.0.join("p.zip"));
        let oxide = Oxide::new(&place.0.join("sunucu"));
        let old = package(&zip, 1);
        oxide.install(&zip, &old, &game).unwrap();
        // Kodu değişmeyen güncelleme: kopya yenilenir, Oxide durur.
        let other = "RustDedicated_Data/Managed/Diger.dll";
        fs::write(game.join(other), "yenisi").unwrap();
        assert!(!oxide.waits(&game));
        let copy = oxide.ready(&game).unwrap();
        assert_eq!(fs::read(copy.join(other)).unwrap(), b"yenisi");
        // Kodu değişti: bekler, eldeki kopya bozulmaz.
        fs::write(game.join(HEART), [assembly(2), b"uzun".to_vec()].concat()).unwrap();
        assert!(oxide.waits(&game));
        assert_eq!(oxide.ready(&game).unwrap_err(), WAITING);
        assert_eq!(oxide.install(&zip, &old, &game).unwrap_err(), MISFIT);
        assert!(oxide.is_installed());
        let new = package(&zip, 2);
        oxide.install(&zip, &new, &game).unwrap();
        assert!(!oxide.waits(&game) && oxide.ready(&game).is_ok());
    }

    #[test]
    fn nonsense_has_no_identity() {
        assert_eq!(module_id(&assembly(7)), Some([7; 16]));
        for cut in [0, 0x3e, 0x100, 0x169, 0x1a0, 0x1b8] {
            assert_eq!(module_id(&assembly(7)[..cut]), None, "{cut}");
        }
        assert_eq!(module_id(&[0xff; 600]), None);
    }
}
