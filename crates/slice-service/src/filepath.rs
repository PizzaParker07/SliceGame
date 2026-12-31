//! Dosya sayfasının yol kuralları: neye ulaşılır, ne gizlidir, ne şu an değiştirilemez.
//!
//! Var olan yol, her klasörün içindekilerle harfi harfine karşılaştırılarak bulunur. Böylece
//! `SERVER.PROPERTIES`, `SLICE-~1.JSO` ya da `slice.json.` gibi aynı dosyaya giden başka yazımlar
//! gizli dosyanın kuralını atlatamaz.

use std::{
    fs,
    path::{Path, PathBuf},
};

use crate::Result;

/// Düzenleyicide açılan en büyük dosya.
pub const MAX_TEXT: u64 = 1024 * 1024;
/// Açık sunucuda bir klasöre dokunmadan önce bakılan en çok dosya.
const LOOK: usize = 50_000;

const BINARY: [&str; 44] = [
    "jar",
    "zip",
    "gz",
    "tgz",
    "tar",
    "7z",
    "rar",
    "xz",
    "zst",
    "png",
    "jpg",
    "jpeg",
    "gif",
    "webp",
    "ico",
    "bmp",
    "mca",
    "mcr",
    "mcc",
    "dat",
    "dat_old",
    "nbt",
    "schem",
    "schematic",
    "litematic",
    "db",
    "sqlite",
    "sav",
    "map",
    "dll",
    "so",
    "dylib",
    "exe",
    "class",
    "ogg",
    "mp3",
    "wav",
    "ttf",
    "otf",
    "bin",
    "lock",
    "pdb",
    "mdb",
    "h2",
];

fn extension(name: &str) -> String {
    let end = name.rsplit_once('.').map_or("", |(_, end)| end);
    end.to_ascii_lowercase()
}

/// Uzantısına ve boyuna göre metin olabilir mi? Kesin yanıt okuyunca belli olur.
pub fn may_be_text(name: &str, bytes: u64) -> bool {
    bytes <= MAX_TEXT && !BINARY.contains(&extension(name).as_str())
}

/// Bütün işletim sistemlerinde geçerli, düz bir ad mı?
pub fn good_name(name: &str) -> Result<()> {
    if name.is_empty() || name.len() > 200 {
        return Err("Ad boş olamaz ve çok uzun olamaz.".into());
    }
    let strange = |c: char| c.is_control() || "/\\:*?\"<>|".contains(c);
    if name == "." || name == ".." || name.contains(strange) {
        return Err("Adda / \\ : * ? \" < > | kullanılamaz.".into());
    }
    if name.ends_with(['.', ' ']) || name.starts_with(' ') {
        return Err("Ad boşlukla başlayamaz, nokta ya da boşlukla bitemez.".into());
    }
    let stem = name.split('.').next().unwrap_or("").trim_end();
    let stem = stem.to_ascii_lowercase();
    let port = ["com", "lpt"].iter().any(|start| {
        let rest = stem.strip_prefix(start);
        rest.is_some_and(|n| n.chars().count() == 1 && "123456789¹²³".contains(n))
    });
    if port || ["con", "prn", "aux", "nul", "conin$", "conout$"].contains(&stem.as_str()) {
        return Err(format!("Windows \"{name}\" adına izin vermiyor."));
    }
    Ok(())
}

pub fn split(path: &str) -> Result<Vec<&str>> {
    if path.is_empty() {
        return Ok(Vec::new());
    }
    let parts: Vec<_> = path.split('/').collect();
    for part in &parts {
        good_name(part).map_err(|_| "Bu yola buradan ulaşılamaz.")?;
    }
    if hidden(&parts) {
        return Err("Bu dosya SliceGame'in kendi kaydı, buradan açılamaz.".into());
    }
    Ok(parts)
}

/// SliceGame'in kayıtları (içlerinde şifreler vardır) ve yarım dosyalar.
pub fn hidden(parts: &[&str]) -> bool {
    let own = |part: &&str| {
        let name = part.to_lowercase();
        name == "slice.json"
            || name.starts_with("slice-")
            || name.ends_with(".yeni")
            || name.ends_with(".indiriliyor")
    };
    // Rust: `Bundles` ortak oyun dosyalarına giden bağdır. Oxide'ın oyun kopyasındaki dosyalar
    // Windows'ta ortak oyununkilerle aynı dosyadır; değiştiren bütün sunucuları bozar.
    let shared = ["Bundles", crate::oxide::COPY];
    let first = parts.first();
    parts.iter().any(own)
        || first.is_some_and(|part| shared.iter().any(|name| part.eq_ignore_ascii_case(name)))
}

/// Kökten başlayarak iner. Bağdan (sembolik bağ, Windows kavşağı) geçmez.
pub fn find(root: &Path, path: &str) -> Result<PathBuf> {
    let mut here = root.to_owned();
    for part in split(path)? {
        let entries = fs::read_dir(&here).map_err(|e| format!("Klasör okunamadı: {e}"))?;
        let same = entries.flatten().find(|entry| entry.file_name() == *part);
        let entry = same.ok_or("Böyle bir dosya yok. Listeyi yenileyin.")?;
        if entry.file_type().map_err(|e| e.to_string())?.is_symlink() {
            return Err("Bu, başka bir yere giden bir bağ. Buradan açılmaz.".into());
        }
        here = entry.path();
    }
    Ok(here)
}

/// Henüz olmayan bir şeyin yeri. Klasörü durmalıdır, aynı ad (büyük küçük harf ayırmadan)
/// kullanılmıyor olmalıdır.
pub fn free(root: &Path, path: &str) -> Result<PathBuf> {
    let (above, name) = path.rsplit_once('/').unwrap_or(("", path));
    good_name(name)?;
    split(path)?;
    let above = find(root, above)?;
    if taken(&above, name) {
        return Err(format!("\"{name}\" adında bir şey zaten var."));
    }
    Ok(above.join(name))
}

pub fn taken(folder: &Path, name: &str) -> bool {
    let name = name.to_lowercase();
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    let mut names = entries.map(|entry| entry.file_name().to_string_lossy().to_lowercase());
    names.any(|other| other == name)
}

/// Oyunun açıkken yazdığı kayıt dosyası.
fn saved_world(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let ends = [
        ".mca",
        ".mcr",
        ".mcc",
        ".db",
        ".db-wal",
        ".db-shm",
        ".db-journal",
        ".sqlite",
        ".map",
        ".sav",
        ".dat_old",
    ];
    // Rust eski kayıtları `dunya.sav.1` diye saklar.
    ends.iter().any(|end| name.ends_with(end))
        || name.contains(".sav.")
        || name == "session.lock"
        || name == "level.dat"
}

const WORLD: &str =
    "Sunucu açıkken dünya dosyalarına dokunulmaz, dünya bozulur. Önce sunucuyu kapatın.";
const PROGRAM: &str =
    "Sunucu açıkken çalışan program ve eklenti dosyaları değiştirilemez. Önce sunucuyu kapatın.";

/// Bu yol şu an neden değiştirilemez? Yol henüz var olmayabilir.
pub fn locked(root: &Path, parts: &[&str], open: bool) -> Option<&'static str> {
    let first = parts.first()?;
    if parts.len() == 1 && first.eq_ignore_ascii_case("eula.txt") {
        return Some("Minecraft sözleşmesi buradan onaylanmaz; onayı sunucuyu açarken verirsiniz.");
    }
    if matches!(
        parts,
        ["carbon", "managed" | "native" | "libdoorstop.so", ..]
    ) {
        return Some("Bunlar Carbon'un kendi dosyaları. Eklentiler sayfasından güncellenir.");
    }
    if !open {
        return None;
    }
    let name = parts.last()?;
    if name.to_ascii_lowercase().ends_with(".jar") {
        return Some(PROGRAM);
    }
    if saved_world(name) {
        return Some(WORLD);
    }
    if name.eq_ignore_ascii_case("latest.log") {
        return Some("Sunucu bu dosyaya şu an yazıyor.");
    }
    // `level.dat`'ın durduğu klasör dünyadır. Veri paketleri ve mod ayarları açıkken de değişir.
    let mut here = root.to_owned();
    for (i, part) in parts.iter().enumerate() {
        here.push(part);
        if here.join("level.dat").is_file() {
            let inside = parts.get(i + 1);
            let free = matches!(inside, Some(&"datapacks" | &"serverconfig"));
            return (!free || parts.len() == i + 2).then_some(WORLD);
        }
    }
    None
}

/// Klasörün içinde şu an dokunulmaması gereken bir şey varsa nedeni.
pub fn locked_inside(root: &Path, parts: &[&str], open: bool) -> Option<&'static str> {
    if let Some(why) = locked(root, parts, open) {
        return Some(why);
    }
    if !open {
        return None;
    }
    let mut left = LOOK;
    let mut folders = vec![parts.iter().fold(root.to_owned(), |at, part| at.join(part))];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).into_iter().flatten().flatten() {
            left = left.saturating_sub(1);
            if left == 0 {
                return Some("Bu klasörde çok dosya var. Önce sunucuyu kapatın.");
            }
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if saved_world(&name) {
                return Some(WORLD);
            }
            if name.to_ascii_lowercase().ends_with(".jar") {
                return Some(PROGRAM);
            }
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                folders.push(entry.path());
            }
        }
    }
    None
}

/// Kapalı sunucuda dünyaya dokunulacak mı? Harita dosyaları önce bırakılmalıdır.
pub fn holds_world(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    if path.is_file() {
        return saved_world(&name);
    }
    let known = |folder: &Path| folder.join("level.dat").is_file();
    let mut above = path.ancestors().take(6);
    let inside = above.any(known);
    let entries = fs::read_dir(path).into_iter().flatten().flatten();
    inside
        || entries
            .into_iter()
            .any(|entry| known(&entry.path()) || saved_world(&entry.file_name().to_string_lossy()))
        || path.join("dunya").is_dir()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::{Temporary, random_hex};

    fn place() -> Temporary {
        let dir = std::env::temp_dir().join(format!("slice-yollar-{}", random_hex(8).unwrap()));
        fs::create_dir(&dir).unwrap();
        Temporary(dir)
    }

    #[test]
    fn nothing_outside_the_folder_is_reached() {
        let home = place();
        let root = home.0.join("sunucu");
        fs::create_dir_all(root.join("plugins/Harita")).unwrap();
        fs::write(home.0.join("gizli.txt"), "x").unwrap();
        fs::write(root.join("server.properties"), "a=1").unwrap();
        fs::write(root.join("slice.json"), "{}").unwrap();
        assert!(
            find(&root, "server.properties")
                .unwrap()
                .ends_with("server.properties")
        );
        assert_eq!(find(&root, "").unwrap(), root);
        for path in [
            "..",
            "../gizli.txt",
            "plugins/../../gizli.txt",
            "/etc/passwd",
            "plugins//Harita",
            "C:/Windows",
            "plugins\\Harita",
            "server.properties:akis",
            "server.properties.",
            "server.properties ",
            "SERVER.PROPERTIES",
            "slice.json",
            "SLICE.JSON",
            "plugins/",
            "Slice-rcon.json",
            "slice-cop/a",
            "nul",
            "a\0b",
            "./plugins",
            "Bundles",
            "bundles",
            "oxide-oyun/RustDedicated_Data",
        ] {
            assert!(find(&root, path).is_err(), "{path:?}");
        }
        assert!(
            free(&root, "Server.Properties").is_err(),
            "harf farkı yetmez"
        );
        assert!(free(&root, "plugins/yeni.yml").is_ok());
        for path in [
            "slice-rcon.json",
            "plugins/CON",
            "a/b",
            "com1.txt",
            "plugins/a:b",
            "",
        ] {
            assert!(free(&root, path).is_err(), "{path:?}");
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&home.0, root.join("bag")).unwrap();
            std::os::unix::fs::symlink(home.0.join("gizli.txt"), root.join("bag.txt")).unwrap();
            for path in ["bag", "bag/gizli.txt", "bag.txt"] {
                assert!(find(&root, path).is_err(), "{path}");
            }
            assert!(free(&root, "bag/yeni.txt").is_err());
        }
    }

    #[test]
    fn an_open_world_is_left_alone() {
        let home = place();
        let root = &home.0;
        for folder in [
            "world/region",
            "world/datapacks/a",
            "plugins/X",
            "server/dunya/cfg",
        ] {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        for file in ["world/level.dat", "plugins/a.jar", "server/dunya/proc.map"] {
            fs::write(root.join(file), "x").unwrap();
        }
        let why = |path: &str, open| {
            let parts: Vec<_> = path.split('/').collect();
            locked_inside(root, &parts, open)
        };
        for path in [
            "world",
            "world/region",
            "world/icon.png",
            "world/datapacks",
            "plugins/a.jar",
            "plugins",
            "server",
            "server/dunya/player.db",
            "server/dunya/x.sav.2",
            "logs/latest.log",
        ] {
            assert!(why(path, true).is_some(), "{path}");
            assert!(why(path, false).is_none(), "{path}");
        }
        for path in [
            "server.properties",
            "world/datapacks/a",
            "world/datapacks/b/pack.mcmeta",
            "plugins/X",
            "server/dunya/cfg",
            "server/dunya/cfg/server.cfg",
        ] {
            assert!(why(path, true).is_none(), "{path}");
        }
        // Sözleşme kapalıyken de buradan onaylanmaz.
        assert!(why("eula.txt", false).is_some());
        assert!(why("EULA.txt", false).is_some());
    }
}
