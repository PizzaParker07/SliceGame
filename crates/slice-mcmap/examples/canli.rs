//! Diske yazılmamış blokların bedeli: patlama büyüklüğünde değişikliğin haritaya konması ve
//! parçanın yeniden örülmesi.
//! `cargo run --release -p slice-mcmap --example canli -- <sentetik dünya> [dokular klasörü]`

use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use slice_mcmap::{Atlas, BlockChange, Map, World};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let world = args.next().ok_or("Kullanım: canli <dünya> [dokular]")?;
    let cache = std::env::temp_dir().join(format!("slice-mcmap-canli-{}", std::process::id()));
    let map = Map::open(world, &cache)?;
    if let Some(folder) = args.next() {
        map.set_atlas(Arc::new(Atlas::from_folder(folder)));
    }
    let kind = World::Overworld;
    map.solid(kind, 0, 0);
    map.tile(kind, 0, 0, 0);
    println!("blok     koyma   parça   uzak    karo");
    for reach in [0, 3, 8, 14] {
        let mut times: Vec<[Duration; 4]> = Vec::new();
        for round in 0..9 {
            let block = (round % 2 == 0).then(|| "minecraft:stone".to_owned());
            let all = (-reach..=reach).flat_map(|x| {
                (-reach..=reach).flat_map(move |y| (-reach..=reach).map(move |z| (x, y, z)))
            });
            let changes = all.map(|(x, y, z)| BlockChange {
                x: 16 + x,
                y: 64 + y,
                z: 16 + z,
                block: block.clone(),
            });
            let changes: Vec<_> = changes.collect();
            let time = |job: &dyn Fn()| {
                let start = Instant::now();
                job();
                start.elapsed()
            };
            times.push([
                time(&|| drop(map.overlay(kind, &changes, SystemTime::now()))),
                time(&|| drop(map.solid(kind, 0, 0))),
                time(&|| drop(map.far(kind, 0, 0))),
                time(&|| drop(map.tile(kind, 0, 0, 0))),
            ]);
        }
        let middle = |i: usize| {
            let mut all: Vec<_> = times.iter().map(|t| t[i]).collect();
            all.sort();
            format!("{:.1} ms", all[4].as_secs_f64() * 1000.0)
        };
        let count = (2 * reach + 1i32).pow(3);
        println!(
            "{count:<8} {:<7} {:<7} {:<7} {}",
            middle(0),
            middle(1),
            middle(2),
            middle(3)
        );
    }
    std::fs::remove_dir_all(&cache)?;
    Ok(())
}
