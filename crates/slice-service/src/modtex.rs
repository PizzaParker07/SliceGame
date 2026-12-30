//! Modların blok dokuları: sunucunun `mods/` klasöründeki jar'lardan çıkarılır, hiçbir şey
//! indirilmez. Jar'a güvenilmez; yalnızca haritanın okuyacağı dosyalar, sınırlarla alınır.

use std::{
    fs,
    io::{BufReader, Read},
    path::{Path, PathBuf},
    time::SystemTime,
};

use sha1::{Digest, Sha1};

use crate::{Result, files};

const LARGEST: u64 = 4 << 20;
/// Tek jar'dan çıkarılanların toplamı.
const MOST_BYTES: u64 = 64 << 20;
const MOST_FILES: usize = 20_000;
const MOST_DEPTH: usize = 12;

/// Dosyanın değişip değişmediği bundan anlaşılır; özet yalnızca o zaman çıkarılır.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Jar {
    pub path: PathBuf,
    written: Option<SystemTime>,
    size: u64,
}

/// `mods/` içindeki açık jar'lar, ada göre sıralı.
pub fn jars(server: &Path) -> Vec<Jar> {
    let entries = fs::read_dir(server.join("mods")).into_iter().flatten();
    let mut found: Vec<Jar> = (entries.flatten())
        .filter(|e| e.path().extension().is_some_and(|end| end == "jar"))
        .filter_map(|e| {
            let about = e.metadata().ok().filter(fs::Metadata::is_file)?;
            Some(Jar {
                path: e.path(),
                written: about.modified().ok(),
                size: about.len(),
            })
        })
        .collect();
    found.sort_by(|a, b| a.path.cmp(&b.path));
    found
}

/// Jar'ın dokularını `shelf/mod-<özet>` klasörüne çıkarır; daha önce çıkarılmışsa dokunmaz.
/// İçinde blok dosyası yoksa klasör boş kalır ve `None` döner.
pub fn unpack(jar: &Path, shelf: &Path) -> Result<Option<PathBuf>> {
    let failed = |e: std::io::Error| format!("{}: {e}", jar.display());
    let mut file = fs::File::open(jar).map_err(failed)?;
    let mut hash = Sha1::new();
    let mut part = vec![0; 1 << 16];
    loop {
        match file.read(&mut part).map_err(failed)? {
            0 => break,
            n => hash.update(&part[..n]),
        }
    }
    let target = shelf.join(format!("mod-{}", files::hex(&hash.finalize())));
    if !target.is_dir() {
        let work = files::Temporary(shelf.join(format!(".{}", files::random_hex(8)?)));
        fs::create_dir_all(&work.0).map_err(failed)?;
        // Kütüphanenin beklemediği bir bozukluk haritayı düşürmesin.
        let copied = std::panic::catch_unwind(|| copy(jar, &work.0));
        copied.unwrap_or_else(|_| Err(format!("{}: jar bozuk", jar.display())))?;
        fs::rename(&work.0, &target).map_err(failed)?;
    }
    Ok(target.join("assets").is_dir().then_some(target))
}

fn copy(jar: &Path, out: &Path) -> Result<()> {
    let failed = |why: &str| format!("{}: {why}", jar.display());
    let file = fs::File::open(jar).map_err(|e| failed(&e.to_string()))?;
    let mut zip = zip::ZipArchive::new(BufReader::new(file)).map_err(|_| failed("jar bozuk"))?;
    let names: Vec<String> = (zip.file_names())
        .filter(|name| wanted(name))
        .map(Into::into)
        .collect();
    if names.len() > MOST_FILES {
        return Err(failed("beklenenden çok doku var"));
    }
    let mut total = 0;
    for name in names {
        // Tek bozuk dosya ötekileri engellemez, o blok düz renkte kalır.
        let Ok(entry) = zip.by_name(&name) else {
            continue;
        };
        let mut bytes = Vec::new();
        // Başlıktaki boyuta güvenilmez, okurken sayılır.
        let read = entry.take(LARGEST + 1).read_to_end(&mut bytes);
        total += bytes.len() as u64;
        if total > MOST_BYTES {
            return Err(failed("dokular beklenenden büyük"));
        }
        if read.is_err() || bytes.len() as u64 > LARGEST {
            continue;
        }
        let path = out.join(&name);
        let place = path.parent().map(fs::create_dir_all);
        if place.is_some_and(|made| made.is_ok()) {
            fs::write(&path, bytes).map_err(|e| failed(&e.to_string()))?;
        }
    }
    Ok(())
}

/// `assets/<ad alanı>/{textures/block,blockstates,models}` altındaki düz adlı dosya mı?
fn wanted(name: &str) -> bool {
    let parts: Vec<&str> = name.split('/').collect();
    let ["assets", _, inside @ ..] = parts.as_slice() else {
        return false;
    };
    let kind = match inside {
        // 1.12 ve öncesinin modlarında `blocks`.
        ["textures", "block" | "blocks", _, ..] => name.ends_with(".png"),
        ["models", "item", ..] => false,
        ["models" | "blockstates", _, ..] => name.ends_with(".json"),
        _ => false,
    };
    kind && parts.len() <= MOST_DEPTH && name.len() <= 200 && parts.iter().all(|part| plain(part))
}

/// Her işletim sisteminde aynı yere yazılan ad: ne `..`, ne `C:`, ne Windows'un aygıt adları.
fn plain(part: &str) -> bool {
    let fine = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_-.".contains(&b);
    let stem = part.split('.').next().unwrap_or_default();
    let device = matches!(stem, "con" | "prn" | "aux" | "nul")
        || (stem.len() == 4 && (stem.starts_with("com") || stem.starts_with("lpt")))
            && stem.ends_with(|c: char| c.is_ascii_digit());
    !stem.is_empty() && !part.ends_with('.') && !device && part.bytes().all(fine)
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    fn pack(path: &Path, entries: &[(&str, usize)]) {
        let mut zip = zip::ZipWriter::new(fs::File::create(path).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        for (name, size) in entries {
            zip.start_file(*name, options).unwrap();
            zip.write_all(&vec![0; *size]).unwrap();
        }
        zip.finish().unwrap();
    }

    #[test]
    fn only_plain_block_files_are_taken() {
        for good in [
            "assets/create/textures/block/cogwheel.png",
            "assets/create/textures/block/gear/a.png",
            "assets/eski/textures/blocks/a.png",
            "assets/create/models/block/cog/item-1.json",
            "assets/create/models/custom.json",
            "assets/minecraft/blockstates/stone.json",
        ] {
            assert!(wanted(good), "{good}");
        }
        for bad in [
            "assets/create/textures/item/a.png",
            "assets/create/models/item/a.json",
            "assets/create/textures/block/a.json",
            "assets/create/textures/block/../../../../a.png",
            "assets/../textures/block/a.png",
            "assets/create/textures/block//a.png",
            "assets/create/textures/block/c:a.png",
            "assets/create/textures/block/a\\b.png",
            "assets/create/textures/block/con.png",
            "assets/create/models/com1.json",
            "/assets/create/models/a.json",
            "data/create/models/a.json",
        ] {
            assert!(!wanted(bad), "{bad}");
        }
    }

    #[test]
    fn jars_are_unpacked_once_and_within_limits() {
        let home = std::env::temp_dir().join(format!("slice-mod-{}", std::process::id()));
        let home = files::Temporary(home);
        let (server, shelf) = (home.0.join("sunucu"), home.0.join("dokular"));
        fs::create_dir_all(server.join("mods")).unwrap();
        let jar = server.join("mods/a.jar");
        let big = LARGEST as usize + 1;
        pack(
            &jar,
            &[
                ("assets/a/textures/block/iyi.png", 10),
                ("assets/a/textures/block/dev.png", big),
                ("assets/a/textures/block/../../../../../kacak.png", 10),
            ],
        );
        fs::write(server.join("mods/b.jar.kapali"), "").unwrap();
        let found = jars(&server);
        assert_eq!(found.len(), 1);
        let out = unpack(&jar, &shelf).unwrap().unwrap();
        let block = out.join("assets/a/textures/block");
        assert_eq!(fs::read_dir(&block).unwrap().count(), 1);
        assert!(block.join("iyi.png").is_file());
        fs::remove_file(block.join("iyi.png")).unwrap();
        assert_eq!(unpack(&jar, &shelf).unwrap(), Some(out));
        assert!(!block.join("iyi.png").exists(), "ikinci kez çıkarılmaz");

        pack(&jar, &[("a.class", 1)]);
        assert_ne!(jars(&server), found);
        assert_eq!(unpack(&jar, &shelf), Ok(None));
        let names: Vec<String> = (0..17)
            .map(|i| format!("assets/a/textures/block/{i}.png"))
            .collect();
        let many: Vec<_> = names.iter().map(|n| (n.as_str(), big - 1)).collect();
        pack(&jar, &many);
        assert!(unpack(&jar, &shelf).unwrap_err().contains("büyük"));
        fs::write(&jar, "zip değil").unwrap();
        assert!(unpack(&jar, &shelf).is_err());
        assert_eq!(fs::read_dir(&shelf).unwrap().count(), 2, "yarım iş kalmaz");
        assert!(!home.0.join("kacak.png").exists());
    }
}
