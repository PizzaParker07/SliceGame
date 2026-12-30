//! Haritanın bir parçasını tek PNG'ye dizer, karo sürelerini yazar.
//!
//! `cargo run --release -p slice-rustmap --example harita -- <dosya.map> <çıktı.png> <zoom> [x0 z0 x1 z1]`
//!
//! Alan karo sayısıdır (son karo dahil); verilmezse bütün harita. Önbellek geçicidir.

use std::time::Instant;

use slice_rustmap::RustMap;

const SIDE: usize = 512;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [file, out, zoom, area @ ..] = &args[..] else {
        return Err("harita dosyası, çıktı ve zoom gerekli".into());
    };
    let zoom: u8 = zoom.parse()?;
    let cache = std::env::temp_dir().join(format!("slice-rustmap-{}", std::process::id()));
    let start = Instant::now();
    let map = RustMap::open(file, &cache)?;
    println!(
        "açılış {:?}, en uzak zoom {}",
        start.elapsed(),
        map.max_zoom()
    );
    let area: Vec<i32> = area.iter().map(|v| v.parse()).collect::<Result<_, _>>()?;
    let [x0, z0, x1, z1] = area.try_into().unwrap_or_else(|_| {
        let [x0, z0, x1, z1] = map.area();
        [x0, z0, x1 - 1, z1 - 1].map(|v| v.div_euclid(128 << zoom))
    });
    let (wide, tall) = ((x1 - x0 + 1) as usize, (z1 - z0 + 1) as usize);
    let mut image = vec![0; wide * tall * SIDE * SIDE * 3];
    let mut times = Vec::new();
    for z in 0..tall {
        for x in 0..wide {
            let start = Instant::now();
            let tile = map.tile(zoom, x0 + x as i32, z0 + z as i32);
            times.push(start.elapsed());
            let Some(tile) = tile else { continue };
            let mut reader = png::Decoder::new(std::io::Cursor::new(tile)).read_info()?;
            let mut pixels = vec![0; SIDE * SIDE * 3];
            reader.next_frame(&mut pixels)?;
            for (row, line) in pixels.as_chunks::<{ SIDE * 3 }>().0.iter().enumerate() {
                let at = ((z * SIDE + row) * wide + x) * SIDE * 3;
                image[at..at + SIDE * 3].copy_from_slice(line);
            }
        }
    }
    times.sort();
    println!(
        "{} karo: medyan {:?}, en uzun {:?}",
        times.len(),
        times[times.len() / 2],
        times[times.len() - 1]
    );
    // İnşaat yasağı katmanı; `YASAK=klasör` verilirse karoları oraya yazar.
    let start = Instant::now();
    let mut count = 0;
    for z in z0..=z1 {
        for x in x0..=x1 {
            if let Some(png) = map.no_build(zoom, x, z) {
                count += 1;
                if let Ok(folder) = std::env::var("YASAK") {
                    std::fs::write(format!("{folder}/{zoom}_{x}_{z}.png"), png)?;
                }
            }
        }
    }
    println!(
        "yasak: {count} karo, ortalama {:?}, tam: {}",
        start.elapsed() / times.len() as u32,
        map.no_build_complete()
    );
    let file = std::io::BufWriter::new(std::fs::File::create(out)?);
    let mut encoder = png::Encoder::new(file, (wide * SIDE) as u32, (tall * SIDE) as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.write_header()?.write_image_data(&image)?;
    std::fs::remove_dir_all(cache)?;
    Ok(())
}
