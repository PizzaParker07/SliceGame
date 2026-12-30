//! Sentetik dünyanın gerçek karolarını, aynı arazinin tohumdan tahminiyle çevreler; sınırın sırıtıp
//! sırıtmadığına bakmak ve süreyi ölçmek için:
//! `cargo run --release -p slice-mcmap --example tohum -- <çıktı.png> [zoom] [dokular klasörü]`

#[path = "../tests/synth/mod.rs"]
mod synth;

use std::sync::Arc;
use std::time::{Duration, Instant};

use slice_mcmap::{Atlas, Map, World, guess_tile};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let target = args
        .next()
        .ok_or("Kullanım: tohum <çıktı.png> [zoom] [dokular klasörü]")?;
    let zoom: u8 = args.next().map_or(Ok(0), |zoom| zoom.parse())?;
    let work = std::env::temp_dir().join(format!("slice-mcmap-tohum-{}", std::process::id()));
    let world = work.join("dunya");
    synth::overworld().write(
        &world.join("dimensions/minecraft/overworld/region"),
        synth::Format::New,
    );
    let map = Map::open(&world, work.join("onbellek"))?;
    if let Some(folder) = args.next() {
        map.set_atlas(Arc::new(Atlas::from_folder(folder)));
    }
    let atlas = map.atlas();

    const SIDE: usize = 4;
    let mut image = vec![0u8; (SIDE * 512).pow(2) * 4];
    let mut times: Vec<Duration> = Vec::new();
    for (i, j) in (0..SIDE * SIDE).map(|k| (k % SIDE, k / SIDE)) {
        let (x, z) = (i as i32 - 2, j as i32 - 2);
        let start = Instant::now();
        let guess = guess_tile(&synth::Seed, &atlas, World::Overworld, zoom, x, z);
        times.push(start.elapsed());
        let real = map.tile(World::Overworld, zoom, x, z);
        for png in [guess, real].into_iter().flatten() {
            let mut decoder = png::Decoder::new(std::io::Cursor::new(png));
            decoder.set_transformations(png::Transformations::ALPHA);
            let mut reader = decoder.read_info()?;
            let mut tile = vec![0; 512 * 512 * 4];
            reader.next_frame(&mut tile)?;
            for (k, pixel) in tile.as_chunks::<4>().0.iter().enumerate() {
                if pixel[3] == 255 {
                    let at = ((j * 512 + k / 512) * SIDE * 512 + i * 512 + k % 512) * 4;
                    image[at..at + 4].copy_from_slice(pixel);
                }
            }
        }
    }
    std::fs::remove_dir_all(&work)?;
    times.sort();
    println!(
        "zoom {zoom}: ortanca {:.1?}, en kötü {:.1?}",
        times[8], times[15]
    );
    let file = std::io::BufWriter::new(std::fs::File::create(&target)?);
    let mut encoder = png::Encoder::new(file, SIDE as u32 * 512, SIDE as u32 * 512);
    encoder.set_color(png::ColorType::Rgba);
    encoder.write_header()?.write_image_data(&image)?;
    println!("{target}");
    Ok(())
}
