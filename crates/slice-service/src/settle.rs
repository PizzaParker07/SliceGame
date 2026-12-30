//! Oyun dünyayı gerçekten diske yazdı mı?
//!
//! Eski sürümler "Saved the world" dedikten sonra chunk'ları ayrı bir iş parçacığında, tek tek
//! yazar (1.4.7'de her biri arasında 10 ms bekler). Hemen kopyalanan dünya eksik kalırdı.

use std::{
    fs::{self, File},
    hash::{DefaultHasher, Hash, Hasher},
    io::Read,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use crate::{Result, map::world_folder};

const LONGEST: Duration = Duration::from_secs(5 * 60);
/// Hiç bölge dosyası yoksa bu kadar beklenir.
const APPEAR: Duration = Duration::from_secs(30);
/// Bölge dosyasının başlığı: her chunk'ın yeri ve son yazılışı.
const HEADER: u64 = 8192;

/// Dünyanın bütün boyutlarının bölge dosyaları; modların ekledikleri de.
fn regions(world: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let beside = ["", "_nether", "_the_end"].map(|end| {
        let mut name = world.as_os_str().to_owned();
        name.push(end);
        PathBuf::from(name)
    });
    for world in beside {
        search(&world, 5, &mut found);
    }
    found.sort();
    found
}

fn search(folder: &Path, deep: u8, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        if entry.file_name() == "region" {
            let files = fs::read_dir(&path).into_iter().flatten().flatten();
            let files = files.map(|e| e.path());
            found.extend(files.filter(|p| p.extension().is_some_and(|end| end == "mca")));
        } else if deep > 0 {
            search(&path, deep - 1, found);
        }
    }
}

/// Bölge dosyası sayısı ve başlıklarının izi. Dosyanın zamanına bakılmaz: Windows onu,
/// dosya açıkken geç günceller.
fn print(world: &Path) -> (usize, u64) {
    let files = regions(world);
    let mut hash = DefaultHasher::new();
    for path in &files {
        path.hash(&mut hash);
        if let Ok(file) = File::open(path) {
            file.metadata()
                .map(|about| about.len())
                .ok()
                .hash(&mut hash);
            let mut header = Vec::new();
            let _ = file.take(HEADER).read_to_end(&mut header);
            header.hash(&mut hash);
        }
    }
    (files.len(), hash.finish())
}

/// Dünya `quiet` boyunca değişmeyene kadar bekler. Beklemelidir. `stop`: vazgeçme nedeni.
pub fn wait(folder: &Path, quiet: Duration, stop: &dyn Fn() -> Option<String>) -> Result<()> {
    let world = world_folder(folder).ok_or("Dünya klasörü bulunamadı.")?;
    let start = Instant::now();
    let (mut seen, mut since) = (print(&world), Instant::now());
    loop {
        if let Some(why) = stop() {
            return Err(why);
        }
        if seen.0 > 0 && since.elapsed() >= quiet {
            return Ok(());
        }
        if seen.0 == 0 && start.elapsed() > APPEAR {
            return Err(
                "Sunucu dünyayı diske yazmadı. Eksik olacağı için yedek alınmadı; \
                        biraz sonra yeniden deneyin."
                    .into(),
            );
        }
        if start.elapsed() > LONGEST {
            return Err("Sunucu dünyayı yazmayı bitirmedi, yedek alınmadı.".into());
        }
        std::thread::sleep(Duration::from_millis(200));
        let now = print(&world);
        if now != seen {
            (seen, since) = (now, Instant::now());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files;

    #[test]
    fn a_world_still_being_written_is_waited_for() {
        let name = format!("slice-durul-{}", files::random_hex(8).unwrap());
        let dir = files::Temporary(std::env::temp_dir().join(name));
        let region = dir.0.join("world/dimensions/minecraft/overworld/region");
        fs::create_dir_all(&region).unwrap();
        let place = region.clone();
        let writer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            // Boyutu değişmeyen, yalnızca başlığı değişen yazışlar.
            for i in 0..6u8 {
                let mut bytes = vec![0; 8192];
                bytes[4096] = i;
                fs::write(place.join("r.0.0.mca"), bytes).unwrap();
                std::thread::sleep(Duration::from_millis(250));
            }
        });
        let quiet = Duration::from_millis(700);
        wait(&dir.0, quiet, &|| None).unwrap();
        assert!(writer.is_finished(), "yazma bitmeden dönmemeli");
        writer.join().unwrap();
        assert_eq!(fs::read(region.join("r.0.0.mca")).unwrap()[4096], 5);
        let stopped = wait(&dir.0, quiet, &|| Some("iptal".into()));
        assert_eq!(stopped, Err("iptal".into()));
        // Mod boyutu ve Paper'ın ayrı Nether klasörü de sayılır.
        for more in [
            "world/dimensions/aether/a/region",
            "world_nether/DIM-1/region",
        ] {
            fs::create_dir_all(dir.0.join(more)).unwrap();
            fs::write(dir.0.join(more).join("r.0.0.mca"), "").unwrap();
        }
        assert_eq!(print(&dir.0.join("world")).0, 3);
    }
}
