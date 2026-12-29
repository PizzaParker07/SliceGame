//! Sentetik köyde bir evin yıkılışını kare kare çizer ve süreyi ölçer:
//! `cargo run --release -p slice-mcmap --example sahne -- <çıktı klasörü>`

#[path = "../tests/synth/mod.rs"]
mod synth;

use std::path::Path;
use std::time::Instant;

use slice_mcmap::{BlockChange, Map, World};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let target = std::env::args()
        .nth(1)
        .ok_or("Kullanım: sahne <çıktı klasörü>")?;
    let work = std::env::temp_dir().join(format!("slice-mcmap-sahne-{}", std::process::id()));
    let world = work.join("dunya");
    let region = world.join("dimensions/minecraft/overworld/region");
    synth::overworld().write(&region, synth::Format::New);
    let map = Map::open(&world, work.join("onbellek"))?;

    // Ortası (−12, 71, −11) olan evde büyüyen patlama; her kare bir öncekini de içerir.
    let frames: Vec<Vec<BlockChange>> = (0..12)
        .map(|step| {
            let reach = step as f32 * 0.6;
            let mut changes = Vec::new();
            for (x, y, z) in cube(8) {
                let ragged = ((x * 7 + y * 3 + z * 5) & 3) as f32 * 0.3;
                if ((x * x + y * y + z * z) as f32).sqrt() + ragged < reach {
                    let (x, y, z) = (x - 12, y + 70, z - 11);
                    changes.push(BlockChange {
                        x,
                        y,
                        z,
                        block: None,
                    });
                }
            }
            changes
        })
        .collect();
    let area = [-58, -42, 38, 22];
    let start = Instant::now();
    let one = map
        .scene(World::Overworld, area, 16, &frames[11])
        .ok_or("sahne çizilemedi")?;
    println!("tek kare: {:.0?}, {} KB", start.elapsed(), one.len() / 1024);
    let start = Instant::now();
    let all = map
        .scenes(World::Overworld, area, 16, &frames)
        .ok_or("sahne çizilemedi")?;
    println!("{} kare: {:.0?}", all.len(), start.elapsed());
    std::fs::create_dir_all(&target)?;
    for (i, png) in all.iter().enumerate() {
        std::fs::write(Path::new(&target).join(format!("{i:02}.png")), png)?;
    }
    std::fs::remove_dir_all(&work)?;
    Ok(())
}

fn cube(reach: i32) -> impl Iterator<Item = (i32, i32, i32)> {
    let side = move || -reach..=reach;
    side().flat_map(move |x| side().flat_map(move |y| side().map(move |z| (x, y, z))))
}
