//! Haritayı okur, içindekileri ve hızını yazar.
//!
//! `cargo run --release -p slice-rustmap --example oku -- <dosya.map> [monuments.txt ya da find_entity çıktısı]`
//!
//! İkinci dosyadaki konumların yüksekliğini haritadakiyle karşılaştırır.

use std::collections::BTreeMap;
use std::time::Instant;

use slice_rustmap::MapFile;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let path = args.next().ok_or("harita dosyası gerekli")?;
    let start = Instant::now();
    let map = MapFile::open(path)?;
    println!("{} metre, {:?}", map.size, start.elapsed());
    println!(
        "yükseklik {0}x{0}, zemin türü {1}x{1}",
        map.ground.side, map.splat.side
    );
    let mut kinds: BTreeMap<_, usize> = BTreeMap::new();
    for prefab in &map.prefabs {
        *kinds.entry(map.category(prefab)).or_default() += 1;
    }
    println!("{} prefab: {kinds:?}", map.prefabs.len());
    for line in &map.lines {
        let (kind, count) = (line.kind, line.nodes.len());
        println!(
            "{} ({kind:?}) {} m, önem {}, {count} düğüm",
            line.name, line.width, line.rank
        );
    }
    if let Some(path) = args.next() {
        let text = std::fs::read_to_string(path)?;
        let half = map.size as f32 / 2.0;
        let mut off: Vec<f32> = text
            .lines()
            .filter_map(place)
            .filter(|p| p[0].abs() < half && p[2].abs() < half)
            .map(|[x, y, z]| (map.height(x, z) - y).abs())
            .collect();
        off.sort_by(f32::total_cmp);
        if let [.., _] = off[..] {
            let at = |part: usize| off[(off.len() - 1) * part / 100];
            println!(
                "{} konum: fark medyan {:.3} m, %75 {:.3} m, %90 {:.3} m",
                off.len(),
                at(50),
                at(75),
                at(90)
            );
        }
    }
    Ok(())
}

/// Satırdaki ilk "(x, y, z)".
fn place(line: &str) -> Option<[f32; 3]> {
    line.split('(').skip(1).find_map(|part| {
        let mut numbers = part.split(')').next()?.split(',').map(|n| n.trim().parse());
        let mut next = || numbers.next()?.ok();
        Some([next()?, next()?, next()?])
    })
}
