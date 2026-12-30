//! Rust oyununun arazisi, 2B karosu üstüne serili. Harita burada üretilir ya da `.map` dosyası
//! verilir: `cargo run --release -p slice-3d --example arazi -- <klasör> [dosya.map]`
//!
//! `KARO=yok` karoları vermez, `ADLAR=genis,yakin` yalnızca o görünümleri çizer.

#[path = "../../slice-rustmap/tests/synth/mod.rs"]
mod synth;

use std::time::{Duration, Instant};

use slice_3d::{DVec3, Pose, Quality, Size, Viewer};
use slice_proto::solid::Piece;
use slice_rustmap::RustMap;
use synth::{bytes, float, number, step, vector};

const METRES: f32 = 2000.0;
const SIDE: usize = 500;

fn hash(x: i32, y: i32, seed: u32) -> f32 {
    let mut h = seed
        .wrapping_mul(0x9E37_79B9)
        .wrapping_add((x as u32).wrapping_mul(0x8DA6_B343))
        .wrapping_add((y as u32).wrapping_mul(0xD816_3841));
    h = (h ^ (h >> 13)).wrapping_mul(0x5BD1_E995);
    h = (h ^ (h >> 15)).wrapping_mul(0x27D4_EB2D);
    ((h ^ (h >> 16)) & 0xFFFF) as f32 / 65535.0
}

fn noise(x: f32, y: f32, seed: u32) -> f32 {
    let (i, j) = (x.floor(), y.floor());
    let (u, v) = (x - i, y - j);
    let (u, v) = (u * u * (3.0 - 2.0 * u), v * v * (3.0 - 2.0 * v));
    let at = |a: i32, b: i32| hash(i as i32 + a, j as i32 + b, seed);
    let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
    mix(mix(at(0, 0), at(1, 0), u), mix(at(0, 1), at(1, 1), u), v)
}

fn fbm(x: f32, y: f32, seed: u32) -> f32 {
    (0..5).fold(0.0, |sum, i| {
        let f = 2.0_f32.powi(i);
        sum + noise(x * f, y * f, seed + i as u32) / f
    }) / 1.94
}

/// Adanın yüksekliği, metre; z kuzeye.
fn height(x: f32, z: f32) -> f32 {
    let shore = x.hypot(z) / 860.0 + (fbm(x * 0.004, z * 0.004, 3) - 0.5) * 0.7;
    let hills = fbm(x * 0.005 + 9.0, z * 0.005, 11);
    let ridge = (1.0 - (fbm(x * 0.003, z * 0.003 + 5.0, 31) * 2.0 - 1.0).abs()).powi(4);
    let land = (1.0 - shore).clamp(-0.4, 1.0);
    land * 34.0 + land.max(0.0) * (hills * 40.0 + ridge * 95.0 - 14.0)
}

/// Kendi ürettiğimiz `.map`; oyundan dosya yoktur.
fn island() -> Vec<u8> {
    let mut out = Vec::new();
    number(1, METRES as u64, &mut out);
    let place = |i: usize| (i as f32 / SIDE as f32 - 0.5) * METRES;
    let mut layer = |name: &str, data: &[u8]| {
        let mut one = Vec::new();
        bytes(1, name.as_bytes(), &mut one);
        bytes(2, data, &mut one);
        bytes(2, &one, &mut out);
    };
    let corners = SIDE + 1;
    let ground: Vec<u8> = (0..corners * corners)
        .flat_map(|i| step(height(place(i % corners), place(i / corners))).to_le_bytes())
        .collect();
    layer("terrain", &ground);
    layer("height", &ground);
    layer("water", &vec![0; corners * corners * 2]);
    let area = SIDE * SIDE;
    // Katmanlar: toprak, kar, kum, kaya, çim, orman, taş, çakıl.
    let (mut splat, mut biome) = (vec![0; area * 8], vec![0; area * 5]);
    let mut bits = Vec::new();
    for i in 0..area {
        let (x, z) = (place(i % SIDE), place(i / SIDE));
        let h = height(x, z);
        let steep = (height(x + 4.0, z) - h).abs() + (height(x, z + 4.0) - h).abs();
        let mood = fbm(x * 0.012, z * 0.012, 77);
        let cold = z + (mood - 0.5) * 400.0 > 330.0;
        let kind = match () {
            () if h < 3.5 => 2,
            () if steep > 5.0 => 3,
            () if cold => 1,
            () if mood > 0.58 => 5,
            () if mood < 0.38 => 0,
            () => 4,
        };
        splat[area * kind + i] = 255;
        biome[area * if cold { 3 } else { 1 } + i] = 255;
        bits.extend(if h < 0.0 { 1_u32 << 7 } else { 1 }.to_le_bytes());
    }
    layer("splat", &splat);
    layer("biome", &biome);
    layer("topology", &bits);
    layer("alpha", &vec![255; area]);
    let mut road = Vec::new();
    bytes(1, b"Road 0", &mut road);
    float(5, 10.0, &mut road);
    for i in 0..28 {
        let x = -540.0 + i as f32 * 40.0;
        let z = -60.0 + (i as f32 * 0.55).sin() * 70.0;
        bytes(15, &vector([x, height(x, z) - 1.0, z]), &mut road);
    }
    number(16, 1, &mut road);
    bytes(4, &road, &mut out);
    // Kayalar: karda karlı, kıyıda ve tepelerde gri.
    for i in 0..420 {
        let (x, z) = (
            (hash(i, 1, 5) - 0.5) * METRES,
            (hash(i, 2, 5) - 0.5) * METRES,
        );
        let y = height(x, z);
        if y < 1.0 {
            continue;
        }
        let (folder, name) = match (z > 330.0, i % 3) {
            (true, _) => ("coastal_rocks_large_arctic", "coastal_rocks_large_a"),
            (_, 0) => ("v3_rock_formations_large", "rock_formation_a"),
            (_, 1) => ("v3_rock_formations", "rock_formation_medium_b"),
            _ => ("v3_rock_formations_small", "rock_formation_small_c"),
        };
        let path = format!("assets/bundled/prefabs/autospawn/decor/{folder}/{name}.prefab");
        let mut one = Vec::new();
        bytes(1, b"Decor", &mut one);
        number(2, slice_rustmap::prefab_id(&path).into(), &mut one);
        bytes(3, &vector([x, y, z]), &mut one);
        bytes(4, &vector([0.0, hash(i, 3, 5) * 360.0, 0.0]), &mut one);
        bytes(5, &vector([1.0, 1.0, 1.0]), &mut one);
        bytes(3, &one, &mut out);
    }
    synth::wrap(&out)
}

/// `slice-rustmap` henüz yazmıyorsa malzeme işaretlerini renge bakarak koyar.
fn marked(mut piece: Piece) -> Piece {
    for quad in piece.solid.as_chunks_mut::<4>().0 {
        let sum = |c: usize| quad.iter().map(|v| i32::from(v.tint[c])).sum::<i32>();
        let (r, g, b) = (sum(0), sum(1), sum(2));
        if quad[0].spare != 0 || quad[0].uv[0] != 8 {
            continue;
        }
        let material = if g > r + 40 && g > b + 60 {
            4
        } else if (r - b).abs() < 130 {
            2
        } else {
            8
        };
        quad.iter_mut().for_each(|v| v.uv[0] = material);
    }
    piece
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let folder = args.first().expect("arazi <klasör> [dosya.map]");
    let cache = std::env::temp_dir().join(format!("slice-3d-arazi-{}", std::process::id()));
    std::fs::create_dir_all(&cache).expect("geçici klasör");
    let file = args.get(1).map_or_else(
        || {
            let file = cache.join("ada.map");
            std::fs::write(&file, island()).expect("harita");
            file
        },
        Into::into,
    );
    let map = RustMap::open(file, cache.join("karo")).expect("harita");
    let atlas = image::load_from_memory(&slice_rustmap::atlas()).expect("atlas");
    let size = std::env::var("SIZE").unwrap_or_else(|_| "1440x900".into());
    let (width, height_px) = size.split_once('x').expect("SIZE=genişlikxyükseklik");
    let viewer = Viewer::start(Size {
        width: width.parse().expect("genişlik"),
        height: height_px.parse().expect("yükseklik"),
        scale: 1.0,
    });
    viewer.animate(false);
    viewer.set_atlas(atlas.to_rgba8());
    let sheets = std::env::var("KARO").as_deref() != Ok("yok");
    let only = std::env::var("ADLAR").unwrap_or_default();
    // Ad, x, güney, uzaklık, yön, eğim, saat.
    let shots = [
        ("genis", 40.0, 60.0, 420.0, 0.5, 0.5, 0.42),
        ("orta", 40.0, 60.0, 130.0, 0.5, 0.5, 0.42),
        ("yakin", 60.0, 76.0, 22.0, 0.9, 0.35, 0.42),
        ("yol", -40.0, 70.0, 45.0, 1.2, 0.4, 0.40),
        // Uzaklığı eksi: en yakın büyük kaya.
        ("kaya", 0.0, 300.0, -24.0, 0.6, 0.35, 0.42),
        ("karlikaya", 0.0, -480.0, -24.0, 0.8, 0.4, 0.42),
        ("kar", 0.0, -520.0, 60.0, 0.3, 0.4, 0.42),
        // Güneyi verilmeyen: o boylamın güney kıyısı.
        ("kiyi", 0.0, f64::NAN, 42.0, 1.2, 0.42, 0.40),
        ("deniz", 100.0, f64::NAN, 150.0, 2.4, 0.22, 0.36),
        ("sahil", -160.0, f64::NAN, 330.0, 0.5, 0.6, 0.42),
        ("aksam", 40.0, 60.0, 170.0, 1.7, 0.3, 0.72),
        ("gece", 40.0, 60.0, 130.0, 0.5, 0.5, 0.02),
    ];
    let picked = shots
        .iter()
        .filter(|s| only.is_empty() || only.split(',').any(|n| n == s.0));
    for &(name, x, south, distance, yaw, pitch, hour) in picked {
        let south = if south.is_nan() {
            let wet = |south: &i32| height(x as f32, -*south as f32) < 0.0;
            f64::from((0..1000).find(wet).expect("kıyı"))
        } else {
            south
        };
        let (x, south, distance) = if distance < 0.0 {
            let rock = (0..420)
                .map(|i| (hash(i, 1, 5) - 0.5, 0.5 - hash(i, 2, 5), i))
                .map(|(x, z, i)| (f64::from(x * METRES), f64::from(z * METRES), i))
                .filter(|(x, z, i)| height(*x as f32, -*z as f32) > 1.0 && i % 3 == 0)
                .min_by(|a, b| {
                    let away = |r: &(f64, f64, i32)| (r.0 - x).hypot(r.1 - south);
                    away(a).total_cmp(&away(b))
                })
                .expect("kaya");
            (rock.0, rock.1, -distance)
        } else {
            (x, south, distance)
        };
        viewer.set_quality(Quality::Low);
        viewer.set_hour(hour);
        let ground = |x: f64, south: f64| f64::from(height(x as f32, -south as f32)).max(0.0);
        viewer.jump(Pose {
            pivot: DVec3::new(x, ground(x, south), south),
            distance,
            yaw,
            pitch,
            ..Pose::default()
        });
        let start = Instant::now();
        // Yüklenince kalite yükselir, yarıçap büyür, yeniden istenir.
        for quality in [Quality::Low, Quality::High] {
            viewer.set_quality(quality);
            loop {
                if let Some(why) = viewer.trouble() {
                    panic!("{why}");
                }
                assert!(start.elapsed() < Duration::from_secs(600), "durulmadı");
                let Some(mut frame) = viewer.frame() else {
                    std::thread::sleep(Duration::from_millis(1));
                    continue;
                };
                if !frame.settled {
                    continue;
                }
                let far = viewer.wanted_far();
                for (x, z) in &far {
                    viewer.put_far(*x, *z, marked(map.far(*x, *z).unwrap_or_default()));
                }
                let near = viewer.wanted();
                for (x, z) in &near {
                    viewer.put(*x, *z, marked(map.solid(*x, *z).unwrap_or_default()));
                }
                let drapes = if sheets {
                    viewer.wanted_drapes()
                } else {
                    Vec::new()
                };
                std::thread::scope(|scope| {
                    for part in 0..4 {
                        let (viewer, map, drapes) = (&viewer, &map, &drapes);
                        scope.spawn(move || {
                            for (x, z) in drapes.iter().skip(part).step_by(4) {
                                let image =
                                    map.ground(*x, *z).map_or_else(Default::default, |png| {
                                        image::load_from_memory(&png).expect("karo").to_rgba8()
                                    });
                                viewer.put_drape(*x, *z, image);
                            }
                        });
                    }
                });
                if !far.is_empty() || !near.is_empty() || !drapes.is_empty() {
                    continue;
                }
                if quality == Quality::High {
                    for p in frame.image.pixels_mut() {
                        p.0.swap(0, 2);
                    }
                    frame
                        .image
                        .save(format!("{folder}/{name}.png"))
                        .expect("kayıt");
                    println!("{name}: {:?} {:?}", start.elapsed(), viewer.stats());
                }
                break;
            }
        }
    }
    let _ = std::fs::remove_dir_all(cache);
}
