//! Karo hızını ölçer: `cargo run --release -p slice-mcmap --example hiz -- <dünya klasörü>`
//! Önbellekler her turda boşaltılır; dosyalar işletim sisteminin belleğinden gelir.

use std::time::{Duration, Instant};

use slice_mcmap::{Map, World};

fn main() {
    let Some(world) = std::env::args().nth(1) else {
        eprintln!("Kullanım: hiz <dünya klasörü>");
        std::process::exit(2);
    };
    let cache = std::env::temp_dir().join(format!("slice-mcmap-hiz-{}", std::process::id()));
    for kind in [World::Overworld, World::Nether, World::End] {
        let (mut cold, mut warm, mut disk) = (Vec::new(), Vec::new(), Vec::new());
        let mut bytes = 0;
        let map = Map::open(&world, &cache).expect("dünya açılamadı");
        let mut tiles = map.tiles(kind, 0);
        tiles.sort();
        // En çok 24 karo, her biri ilk kez.
        for (x, z) in tiles.into_iter().take(24) {
            let mut time = |into: &mut Vec<Duration>, map: &Map| {
                let start = Instant::now();
                bytes = bytes.max(map.tile(kind, 0, x, z).map_or(0, |png| png.len()));
                into.push(start.elapsed());
            };
            let _ = std::fs::remove_dir_all(&cache);
            let map = Map::open(&world, &cache).expect("dünya açılamadı");
            time(&mut cold, &map);
            let _ = std::fs::remove_dir_all(&cache);
            time(&mut warm, &map);
            time(&mut disk, &map);
        }
        println!(
            "{kind:?}: {} karo, en büyüğü {} KB",
            cold.len(),
            bytes / 1024
        );
        for (name, mut times) in [
            ("chunk okuma dahil", cold),
            ("yüzeyler bellekte", warm),
            ("diskten hazır", disk),
        ] {
            times.sort();
            if let (Some(middle), Some(worst)) = (times.get(times.len() / 2), times.last()) {
                println!("  {name}: ortanca {middle:.1?}, en kötü {worst:.1?}");
            }
        }
    }
    let map = Map::open(&world, &cache).expect("dünya açılamadı");
    let start = Instant::now();
    let count = map.places(World::Overworld).len();
    let first = start.elapsed();
    let start = Instant::now();
    map.places(World::Overworld);
    println!(
        "Yapılar: {count} tane, ilk {first:.1?}, sonra {:.1?}",
        start.elapsed()
    );
    let _ = std::fs::remove_dir_all(&cache);
}
