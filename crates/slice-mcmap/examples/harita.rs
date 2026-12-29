//! Dünya klasöründen tek, büyük PNG çıkarır:
//! `cargo run --release -p slice-mcmap --example harita -- <dünya> <çıktı.png> [seçenekler]`

use std::fs::File;
use std::io::BufWriter;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use slice_mcmap::{Atlas, Map, World};

const USAGE: &str = "Kullanım: harita <dünya klasörü> <çıktı.png> [--dunya overworld|nether|end]
              [--zoom N] [--alan X Z GENİŞLİK YÜKSEKLİK] [--onbellek KLASÖR] [--dokular KLASÖR] [--yakin]
--alan blok cinsindendir; verilmezse dünyanın tamamı çizilir.
--dokular: oyunun çıkarılmış assets klasörü. --yakin: onunla blok başına 16 piksel.";
/// Görüntünün kenarı için üst sınır, piksel.
const LIMIT: i64 = 16_384;

type Failure = Box<dyn std::error::Error>;

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Failure> {
    let mut args = std::env::args().skip(1);
    let (Some(world), Some(target)) = (args.next(), args.next()) else {
        return Err(USAGE.into());
    };
    let (mut kind, mut zoom, mut area) = (World::Overworld, 0u8, None);
    let mut cache: Option<PathBuf> = None;
    let (mut textures, mut close) = (None, false);
    while let Some(option) = args.next() {
        let mut value = || args.next().ok_or(USAGE);
        match &*option {
            "--dunya" => {
                kind = match &*value()? {
                    "overworld" => World::Overworld,
                    "nether" => World::Nether,
                    "end" => World::End,
                    _ => return Err(USAGE.into()),
                }
            }
            "--zoom" => zoom = value()?.parse()?,
            "--alan" => {
                let mut number = || Ok::<i64, Failure>(value()?.parse::<i32>()? as i64);
                area = Some([number()?, number()?, number()?, number()?]);
            }
            "--dokular" => textures = Some(value()?),
            "--yakin" => close = true,
            "--onbellek" => cache = Some(value()?.into()),
            _ => return Err(USAGE.into()),
        }
    }
    if zoom > slice_mcmap::MAX_ZOOM {
        return Err(format!("En büyük zoom {}", slice_mcmap::MAX_ZOOM).into());
    }

    let own = std::env::temp_dir().join(format!("slice-mcmap-{}", std::process::id()));
    let map = Map::open(world, cache.as_ref().unwrap_or(&own))?;
    if let Some(folder) = textures {
        map.set_atlas(Arc::new(Atlas::from_folder(folder)));
    }
    // Bir karonun kenarı, blok.
    let blocks = if close { 32 } else { 128i64 << zoom };
    let mut tiles = map.tiles(kind, if close { 0 } else { zoom });
    if close {
        let inside = |t: (i32, i32)| (0..16).map(move |i| (t.0 * 4 + i % 4, t.1 * 4 + i / 4));
        tiles = tiles.into_iter().flat_map(inside).collect();
    }
    let [x, z, width, height] = match area {
        Some(area) => area,
        None => {
            let xs = tiles.iter().map(|t| t.0 as i64);
            let zs = tiles.iter().map(|t| t.1 as i64);
            let (Some(x), Some(z)) = (xs.clone().min(), zs.clone().min()) else {
                return Err("Bu dünyada hiç chunk yok.".into());
            };
            let (right, bottom) = (xs.max().unwrap_or(x), zs.max().unwrap_or(z));
            let side = |from: i64, to: i64| (to - from + 1) * blocks;
            [x * blocks, z * blocks, side(x, right), side(z, bottom)]
        }
    };
    let pixel = |block: i64| block * 512 / blocks;
    let (left, top) = (pixel(x), pixel(z));
    let (w, h) = (pixel(width), pixel(height));
    if !(1..=LIMIT).contains(&w) || !(1..=LIMIT).contains(&h) {
        return Err(format!("Görüntü {w}×{h} olurdu; --zoom ya da --alan kullan.").into());
    }

    let mut image = vec![0u8; (w * h * 4) as usize];
    let start = Instant::now();
    let mut count = 0;
    for (tx, tz) in tiles {
        let (ox, oz) = (tx as i64 * 512 - left, tz as i64 * 512 - top);
        if ox >= w || oz >= h || ox <= -512 || oz <= -512 {
            continue;
        }
        let png = match close {
            true => map.close(kind, tx, tz),
            false => map.tile(kind, zoom, tx, tz),
        };
        let Some(png) = png else {
            continue;
        };
        count += 1;
        let mut decoder = png::Decoder::new(std::io::Cursor::new(png));
        decoder.set_transformations(png::Transformations::ALPHA);
        let mut reader = decoder.read_info()?;
        let mut tile = vec![0; 512 * 512 * 4];
        reader.next_frame(&mut tile)?;
        for v in oz.max(0)..(oz + 512).min(h) {
            let (from, to) = (ox.max(0), (ox + 512).min(w));
            let source = (((v - oz) * 512 + from - ox) * 4) as usize;
            let place = ((v * w + from) * 4) as usize;
            let length = ((to - from) * 4) as usize;
            image[place..place + length].copy_from_slice(&tile[source..source + length]);
        }
    }
    println!("{count} karo, {:.0?}", start.elapsed());
    if cache.is_none() {
        let _ = std::fs::remove_dir_all(&own);
    }

    let mut encoder = png::Encoder::new(BufWriter::new(File::create(&target)?), w as u32, h as u32);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header()?.write_image_data(&image)?;
    println!("{target}: {w}×{h}");
    Ok(())
}
