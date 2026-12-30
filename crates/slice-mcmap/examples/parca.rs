//! 3B parçaları örer, ölçer ve ekran kartı olmadan basit bir görüntüsünü çizer:
//! `cargo run --release -p slice-mcmap --example parca -- <dünya> <çıktı.png> [seçenekler]`

use std::time::{Duration, Instant};

use std::collections::HashMap;
use std::sync::Arc;

#[path = "../tests/synth/mod.rs"]
mod synth;
use synth::rays;

use slice_mcmap::{Atlas, Map, Piece, World};
use slice_proto::solid::Vertex;

const USAGE: &str = "Kullanım: parca <dünya klasörü> <çıktı.png> [--dunya overworld|nether|end]
             [--merkez X Z] [--yaricap PARÇA] [--uzaklik BLOK] [--don DERECE] [--egim DERECE]
             [--dokular KLASÖR] [--uzak KARO] [--tohum]
--uzak: çevreyi 128×128 blokluk kaba parçalarla doldurur.
--tohum: `sentetik` dünyasının kaydedilmemiş yerlerini tohumdan tahminle tamamlar.
--denetle: yukarıdan ve dört yandan 45° ışınlarla zeminde delik arar (yarıçap en az 3).
--dokum: hangi doku kaç dörtgen tutuyor.";

type Failure = Box<dyn std::error::Error>;

struct View {
    centre: [f32; 3],
    distance: f32,
    turn: f32,
    tilt: f32,
}

fn main() -> Result<(), Failure> {
    let mut args = std::env::args().skip(1);
    let (world, target) = (args.next().ok_or(USAGE)?, args.next().ok_or(USAGE)?);
    let mut kind = World::Overworld;
    let (mut check, mut count, mut seed) = (false, false, false);
    let (mut textures, mut far) = (None, 0);
    let (mut centre, mut radius) = ([0i32, 0], 3);
    let (mut distance, mut turn, mut tilt) = (110.0f32, 35.0f32, 38.0f32);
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
            "--merkez" => centre = [value()?.parse()?, value()?.parse()?],
            "--yaricap" => radius = value()?.parse::<i32>()?.clamp(0, 16),
            "--uzaklik" => distance = value()?.parse()?,
            "--don" => turn = value()?.parse()?,
            "--dokum" => count = true,
            "--denetle" => check = true,
            "--tohum" => seed = true,
            "--uzak" => far = value()?.parse::<i32>()?.clamp(0, 32),
            "--dokular" => textures = Some(value()?),
            "--egim" => tilt = value()?.parse()?,
            _ => return Err(USAGE.into()),
        }
    }

    let cache = std::env::temp_dir().join(format!("slice-mcmap-parca-{}", std::process::id()));
    let map = Map::open(world, &cache)?;
    let _ = std::fs::remove_dir_all(&cache);
    if let Some(folder) = textures {
        let start = Instant::now();
        let atlas = Atlas::from_folder(folder);
        println!("atlas: {:?}, {:.0?}", atlas.size(), start.elapsed());
        map.set_atlas(Arc::new(atlas));
    }
    let mut pieces = Vec::new();
    let (mut times, mut sizes): (Vec<Duration>, Vec<usize>) = Default::default();
    let (px, pz) = (centre[0].div_euclid(32), centre[1].div_euclid(32));
    for z in pz - radius..=pz + radius {
        for x in px - radius..=px + radius {
            let start = Instant::now();
            let piece = match seed {
                true => map.solid_with(&synth::Seed, kind, x, z),
                false => map.solid(kind, x, z),
            };
            if let Some(piece) = piece {
                times.push(start.elapsed());
                sizes.push(piece.write().len());
                pieces.push(([x * 32, z * 32], piece));
            }
        }
    }
    if pieces.is_empty() {
        return Err("Orada hiç parça yok.".into());
    }
    times.sort();
    let mean = sizes.iter().sum::<usize>() / sizes.len() / 1024;
    println!(
        "{} parça: örme ortanca {:.1?}, en kötü {:.1?}; ortalama {mean} KB, en büyük {} KB",
        pieces.len(),
        times[times.len() / 2],
        times[times.len() - 1],
        sizes.iter().max().unwrap_or(&0) / 1024
    );

    if count {
        let atlas = map.atlas();
        let mut names: HashMap<&str, usize> = HashMap::new();
        let mut all = 0;
        for quad in pieces.iter().flat_map(|(_, p)| {
            let (solid, clear) = (p.solid.as_chunks::<4>().0, p.clear.as_chunks::<4>().0);
            solid.iter().chain(clear)
        }) {
            let low = |i: usize| quad.iter().map(|v| v.uv[i]).min().unwrap_or(0);
            *names.entry(atlas.texture_at(low(0), low(1))).or_default() += 1;
            all += 1;
        }
        let mut names: Vec<_> = names.into_iter().collect();
        names.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
        for (name, count) in names.into_iter().take(30) {
            let share = count as f32 * 100.0 / all as f32;
            println!(
                "{:>7} dörtgen/parça  %{share:>4.1}  {name}",
                count / pieces.len()
            );
        }
    }

    if check {
        let (width, rgba) = {
            let atlas = decode(&map.atlas().png())?;
            (atlas.width, atlas.rgba)
        };
        let picture = rays::Picture { width, rgba };
        let mut total = 0;
        // Işın yandan girip çıkmasın: yalnızca çevresinde iki parça olanlara bakılır.
        for z in pz - radius + 2..=pz + radius - 2 {
            for x in px - radius + 2..=px + radius - 2 {
                for look in rays::LOOKS {
                    let holes = rays::holes(&pieces, &picture, [x * 32, z * 32], 64.0, look);
                    total += holes.len();
                    if let Some(first) = holes.first() {
                        println!(
                            "delik: parça {x} {z}, yön {look:?}: {} ışın, ilki {first:?}",
                            holes.len()
                        );
                    }
                }
            }
        }
        println!("denetim: {total} ışın boşa gitti");
    }

    if far > 0 {
        let near: Vec<[i32; 2]> = pieces.iter().map(|(corner, _)| *corner).collect();
        let (tx, tz) = (centre[0].div_euclid(128), centre[1].div_euclid(128));
        let (mut times, mut size, mut most) = (Vec::new(), 0, 0);
        for z in tz - far..=tz + far {
            for x in tx - far..=tx + far {
                let start = Instant::now();
                let piece = match seed {
                    true => map.far_with(&synth::Seed, kind, x, z),
                    false => map.far(kind, x, z),
                };
                if let Some(mut piece) = piece {
                    times.push(start.elapsed());
                    let own = piece.write().len();
                    size += own;
                    most = most.max(own / 1024);
                    // Yakın parçası olan 32 blokluk karelerin kabası çizilmez.
                    let hide = |list: &mut Vec<Vertex>| {
                        let quads = list.as_chunks::<4>().0.iter();
                        let kept = quads.filter(|q| {
                            let low = |k: usize| q.iter().map(|v| v.at[k]).min().unwrap_or(0);
                            let high = |k: usize| q.iter().map(|v| v.at[k]).max().unwrap_or(0);
                            // Kare sınırındaki yan yüz, baktığı yönün tersindeki kareye aittir.
                            let zone = |k: usize, east: u8| {
                                let shift = (q[0].face & 7 == east) as i32;
                                (low(k) as i32 / 16 - (low(k) == high(k)) as i32 * shift) & !31
                            };
                            !near.contains(&[x * 128 + zone(0, 1), z * 128 + zone(2, 5)])
                        });
                        *list = kept.flatten().copied().collect();
                    };
                    hide(&mut piece.solid);
                    hide(&mut piece.clear);
                    pieces.push(([x * 128, z * 128], piece));
                }
            }
        }
        times.sort();
        if let (Some(middle), Some(worst)) = (times.get(times.len() / 2), times.last()) {
            let mean = size / times.len() / 1024;
            println!(
                "{} uzak parça: ortanca {middle:.1?}, en kötü {worst:.1?}; ortalama {mean} KB, en büyük {most} KB",
                times.len()
            );
        }
    }

    // Bakılan yer: ortadaki en yüksek zemin yerine kabaca ortalama yükseklik.
    let tops = pieces.iter().flat_map(|(_, p)| p.solid.iter());
    let tops: Vec<f32> = tops
        .filter(|v| v.face & 7 == 3)
        .map(|v| v.at[1] as f32 / 16.0)
        .collect();
    let height = tops.iter().sum::<f32>() / tops.len().max(1) as f32;
    let view = View {
        centre: [centre[0] as f32, height, centre[1] as f32],
        distance,
        turn: turn.to_radians(),
        tilt: tilt.to_radians(),
    };
    let atlas = decode(&map.atlas().png())?;
    let image = draw(&pieces, &atlas, &view);
    let file = std::io::BufWriter::new(std::fs::File::create(&target)?);
    let mut encoder = png::Encoder::new(file, WIDTH as u32, HEIGHT as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.write_header()?.write_image_data(&image)?;
    println!("{target}: {WIDTH}×{HEIGHT}");
    Ok(())
}

struct Picture {
    width: usize,
    rgba: Vec<u8>,
}

fn decode(png: &[u8]) -> Result<Picture, Failure> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(png));
    decoder.set_transformations(png::Transformations::ALPHA);
    let mut reader = decoder.read_info()?;
    let mut rgba = vec![0; reader.output_buffer_size().ok_or("atlas çok büyük")?];
    reader.next_frame(&mut rgba)?;
    let width = reader.info().width as usize;
    Ok(Picture { width, rgba })
}

// ---- Küçük bir yazılım çizicisi ----

const WIDTH: usize = 1280;
const HEIGHT: usize = 800;

fn draw(pieces: &[([i32; 2], Piece)], atlas: &Picture, view: &View) -> Vec<u8> {
    let mut colour = vec![[150.0f32, 190.0, 235.0]; WIDTH * HEIGHT];
    let mut depth = vec![f32::INFINITY; WIDTH * HEIGHT];
    for clear in [false, true] {
        for (corner, piece) in pieces {
            let list = if clear { &piece.clear } else { &piece.solid };
            for quad in list.as_chunks::<4>().0 {
                let points = quad.map(|v| view.project(corner, &v));
                for [a, b, c] in [[0, 1, 2], [0, 2, 3]] {
                    let corners = [
                        (points[a], quad[a]),
                        (points[b], quad[b]),
                        (points[c], quad[c]),
                    ];
                    triangle(corners, atlas, clear, &mut colour, &mut depth);
                }
            }
        }
    }
    colour
        .iter()
        .flatten()
        .map(|v| v.clamp(0.0, 255.0) as u8)
        .collect()
}

impl View {
    /// Ekran konumu ve derinlik.
    fn project(&self, corner: &[i32; 2], v: &Vertex) -> [f32; 3] {
        let p = [
            (corner[0] as f32 + v.at[0] as f32 / 16.0) - self.centre[0],
            v.at[1] as f32 / 16.0 - self.centre[1],
            (corner[1] as f32 + v.at[2] as f32 / 16.0) - self.centre[2],
        ];
        let (sin, cos) = self.turn.sin_cos();
        let (x, z) = (p[0] * cos - p[2] * sin, p[0] * sin + p[2] * cos);
        let (sin, cos) = self.tilt.sin_cos();
        let (y, z) = (p[1] * cos - z * sin, p[1] * sin + z * cos);
        let far = self.distance - z;
        let scale = HEIGHT as f32 * 1.1 / far.max(0.01);
        [
            WIDTH as f32 / 2.0 + x * scale,
            HEIGHT as f32 / 2.0 - y * scale,
            far,
        ]
    }
}

fn triangle(
    corners: [([f32; 3], Vertex); 3],
    atlas: &Picture,
    clear: bool,
    colour: &mut [[f32; 3]],
    depth: &mut [f32],
) {
    let [(a, va), (b, vb), (c, vc)] = corners;
    if [a, b, c].iter().any(|p| p[2] < 1.0) {
        return;
    }
    // Ekranda y aşağı: dışarıdan saat yönünün tersi olan üçgenin alanı eksidir.
    let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
    // Çapraz bitki iki yandan görünür.
    if area == 0.0 || (area > 0.0 && va.face & 7 != 6) {
        return;
    }
    let range = |i: usize, most: usize| {
        let low = a[i].min(b[i]).min(c[i]).max(0.0) as usize;
        let high = a[i].max(b[i]).max(c[i]).ceil().clamp(0.0, most as f32) as usize;
        low..high
    };
    let shade = |v: &Vertex| {
        let side = [0.78, 0.7, 0.5, 1.0, 0.66, 0.84, 0.95, 1.0][(v.face & 7) as usize];
        let ao = [0.5, 0.68, 0.84, 1.0][(v.face >> 3 & 3) as usize];
        let light = (v.light >> 4).max(v.light & 15) as f32 / 15.0;
        side * ao * (0.12 + 0.88 * light)
    };
    let shades = [shade(&va), shade(&vb), shade(&vc)];
    for y in range(1, HEIGHT) {
        for x in range(0, WIDTH) {
            let p = [x as f32 + 0.5, y as f32 + 0.5];
            let edge = |m: [f32; 3], n: [f32; 3]| {
                ((n[0] - m[0]) * (p[1] - m[1]) - (n[1] - m[1]) * (p[0] - m[0])) / area
            };
            let w = [edge(b, c), edge(c, a), edge(a, b)];
            if w.iter().any(|w| *w < 0.0) {
                continue;
            }
            // Perspektife göre düzeltilmiş ağırlıklar.
            let q = [w[0] / a[2], w[1] / b[2], w[2] / c[2]];
            let far = 1.0 / (q[0] + q[1] + q[2]);
            let q = q.map(|q| q * far);
            let at = y * WIDTH + x;
            if far >= depth[at] {
                continue;
            }
            let mix = |f: &dyn Fn(&Vertex) -> f32| q[0] * f(&va) + q[1] * f(&vb) + q[2] * f(&vc);
            let least = |i: usize| va.uv[i].min(vb.uv[i]).min(vc.uv[i]) as f32;
            let most = |i: usize| va.uv[i].max(vb.uv[i]).max(vc.uv[i]) as f32 - 0.01;
            let pixel = |i: usize| {
                let value = mix(&|v| v.uv[i] as f32);
                value.clamp(least(i), most(i).max(least(i))) as usize
            };
            let texel = (pixel(1) * atlas.width + pixel(0)) * 4;
            let texel = &atlas.rgba[texel..texel + 4];
            let shade = q[0] * shades[0] + q[1] * shades[1] + q[2] * shades[2];
            let lit: [f32; 3] =
                std::array::from_fn(|i| texel[i] as f32 / 255.0 * va.tint[i] as f32 * shade);
            if clear {
                let alpha = texel[3] as f32 / 255.0;
                colour[at] =
                    std::array::from_fn(|i| colour[at][i] * (1.0 - alpha) + lit[i] * alpha);
            } else if texel[3] >= 128 {
                colour[at] = lit;
                depth[at] = far;
            }
        }
    }
}
