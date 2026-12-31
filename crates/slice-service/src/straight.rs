//! Windows'ta veri klasörünün düz harfli yolu.
//!
//! Kullanıcı klasörü `Şükrü` olabilir. Java, yolunda sistemin kod sayfasında olmayan bir harf
//! (İngilizce Windows'ta `ş`) görünce hiç açılmıyor; SteamCMD her İngilizce olmayan harfte
//! açılmıyor, oyunu da başka klasöre kuruyor. Bu yüzden servis veri klasörüne `%ProgramData%`
//! içindeki bir kavşaktan ulaşır ve her şeyi o yoldan çalıştırır. Dosyalar yerinde kalır, yolu zaten
//! düz olan bilgisayarda hiçbir şey değişmez. Ne denendiği docs/rust.md ve docs/mimari.md'de.

use std::{
    fs,
    path::{Path, PathBuf},
};

use crate::{Result, facepunch, files};

/// Veri klasöründe, kavşağın yolu. Açık kalan sunucular eski yolu kullandığı için her açılışta
/// aynı kavşak kullanılır.
const NOTE: &str = "slice-yol.txt";
const LINK: &str = "ev";

/// Servisin kullanacağı veri klasörü. Kavşak kurulamazsa `home`'un kendisi: Türkçe Windows'ta
/// Minecraft onunla da çalışır.
pub fn path(home: &Path) -> PathBuf {
    if !cfg!(windows) || is_plain(home) {
        return home.to_owned();
    }
    let place = std::env::var_os("ProgramData").map(PathBuf::from);
    let place = place.unwrap_or_else(|| r"C:\ProgramData".into());
    through(home, &place).unwrap_or_else(|e| {
        eprintln!("Düz yol kurulamadı, sunucular açılmayabilir: {e}");
        home.to_owned()
    })
}

fn is_plain(path: &Path) -> bool {
    path.to_str().is_some_and(str::is_ascii)
}

fn through(home: &Path, place: &Path) -> Result<PathBuf> {
    let note = home.join(NOTE);
    let target = fs::canonicalize(home).map_err(|e| format!("{}: {e}", home.display()))?;
    let leads = |path: &Path| fs::canonicalize(path).is_ok_and(|now| now == target);
    // Notu yalnız biz yazarız; başkasının koyduğu bir kavşağa bakılmaz.
    if let Ok(old) = fs::read_to_string(&note)
        && is_plain(Path::new(&old))
        && leads(Path::new(&old))
    {
        return Ok(old.into());
    }
    let folder = place.join(format!("SliceGame-{}", files::random_hex(8)?));
    let link = folder.join(LINK);
    if !is_plain(&link) {
        return Err(format!("{} düz harfli değil", place.display()));
    }
    fs::create_dir(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let made = lock(&folder)
        .and_then(|()| facepunch::connect(&folder, LINK, home))
        .and_then(|()| {
            // `mklink` hatayı yalnızca yazıyla söyleyebilir.
            let text = link.to_str().filter(|_| leads(&link));
            files::write_atomic(&note, text.ok_or("kavşak kurulamadı")?.as_bytes())
        });
    if let Err(e) = made {
        // Yalnız kavşağın ve boş klasörün kendisi silinir, gösterdiği yere dokunulmaz.
        let _ = if cfg!(windows) {
            fs::remove_dir(&link)
        } else {
            fs::remove_file(&link)
        };
        let _ = fs::remove_dir(&folder);
        return Err(e);
    }
    Ok(link)
}

/// `%ProgramData%` ortaktır ve içindeki klasörlere herkes yazabilir. Kavşağı başka bir kullanıcı
/// çevirip bize kendi programını çalıştırtamasın diye klasör yalnız sahibine açık olur.
#[cfg(windows)]
fn lock(folder: &Path) -> Result<()> {
    use std::os::windows::process::CommandExt;
    let done = std::process::Command::new("icacls")
        .arg(folder)
        // S-1-3-4: klasörün sahibi. S-1-5-18: sistem. S-1-5-32-544: yöneticiler.
        .args(["/inheritance:r", "/grant:r"])
        .args(["*S-1-3-4:(OI)(CI)F", "*S-1-5-18:(OI)(CI)F"])
        .arg("*S-1-5-32-544:(OI)(CI)F")
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .output()
        .map_err(|e| format!("icacls açılamadı: {e}"))?;
    if done.status.success() {
        return Ok(());
    }
    Err(format!("{} kilitlenemedi", folder.display()))
}

#[cfg(not(windows))]
fn lock(_: &Path) -> Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::Temporary;

    #[test]
    fn a_turkish_folder_gets_one_lasting_plain_path() {
        let name = format!("slice-yol-{}", files::random_hex(4).unwrap());
        let root = Temporary(std::env::temp_dir().join(name));
        let (home, place) = (root.0.join("Şükrü"), root.0.join("ortak"));
        fs::create_dir_all(&home).unwrap();
        fs::create_dir(&place).unwrap();
        fs::write(home.join("dosya"), "x").unwrap();

        let plain = through(&home, &place).unwrap();
        assert!(plain.join("dosya").is_file());
        assert!(is_plain(plain.strip_prefix(&root.0).unwrap()));
        assert_eq!(through(&home, &place).unwrap(), plain, "her açılışta aynı");
        assert_eq!(fs::read_dir(&place).unwrap().count(), 1);

        // Klasör taşındı, başka bir klasör eski yerine geçti: yenisi kurulur.
        let moved = root.0.join("Gökçe");
        fs::rename(&home, &moved).unwrap();
        fs::create_dir(&home).unwrap();
        let again = through(&moved, &place).unwrap();
        assert!(again != plain && again.join("dosya").is_file());

        assert!(through(&home, &root.0.join("yok")).is_err());
        assert!(!home.join(NOTE).exists());
    }

    #[test]
    fn a_plain_folder_is_left_alone() {
        let home = Path::new("/home/ayse/SliceGame");
        assert_eq!(path(home), home);
    }
}
