//! Haritanın bütün 3B parçalarını örer; boylarını ve sürelerini yazar.
//!
//! `cargo run --release -p slice-rustmap --example parca -- <dosya.map>`

use std::time::Instant;

use slice_rustmap::{Piece, RustMap};

type Build<'a> = &'a dyn Fn(i32, i32) -> Option<Piece>;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let file = std::env::args().nth(1).ok_or("harita dosyası gerekli")?;
    let cache = std::env::temp_dir().join(format!("slice-rustmap-{}", std::process::id()));
    let map = RustMap::open(file, &cache)?;
    std::fs::remove_dir_all(cache)?;
    let [x0, z0, x1, z1] = map.area();
    let far = |x: i32, z: i32| map.far(x, z);
    let near = |x: i32, z: i32| map.solid(x, z);
    let kinds: [(&str, i32, Build); 2] = [("uzak", 128, &far), ("yakın", 32, &near)];
    for (name, side, build) in kinds {
        let (mut sizes, mut times) = (Vec::new(), Vec::new());
        for z in z0 / side..z1 / side {
            for x in x0 / side..x1 / side {
                let start = Instant::now();
                let Some(piece) = build(x, z) else { continue };
                times.push(start.elapsed());
                sizes.push(((piece.solid.len() + piece.clear.len()) / 64, (x, z)));
            }
        }
        sizes.sort();
        times.sort();
        let part = |of: usize| sizes[(sizes.len() - 1) * of / 100].0;
        let (largest, place) = sizes[sizes.len() - 1];
        println!(
            "{name}: {} parça, KB: medyan {}, %90 {}, en büyük {largest} {place:?}; süre medyan {:?}, en uzun {:?}",
            sizes.len(),
            part(50),
            part(90),
            times[times.len() / 2],
            times[times.len() - 1]
        );
    }
    Ok(())
}
