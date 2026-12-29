//! Diskteki bir Minecraft dünyasını `slice-mcmap` ile örüp çizer:
//!
//! `cargo run --release -p slice-3d --example dunya -- <dünya> <çıktı.png> [overworld|nether|end]
//!  [x y z uzaklık dönüş eğim saat] [doku klasörü]`

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use slice_3d::{DVec3, Pose, Quality, Size, Viewer, World};
use slice_mcmap::{Atlas, Map};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [folder, target, rest @ ..] = &args[..] else {
        panic!("dunya <dünya klasörü> <çıktı.png> …");
    };
    let (kind, world) = match rest.first().map(String::as_str) {
        Some("nether") => (slice_mcmap::World::Nether, World::Nether),
        Some("end") => (slice_mcmap::World::End, World::End),
        _ => (slice_mcmap::World::Overworld, World::Overworld),
    };
    let number = |i: usize, or: f64| rest.get(i).map_or(or, |n| n.parse().expect("sayı"));
    let cache = std::env::temp_dir().join(format!("slice-3d-dunya-{}", std::process::id()));
    let map = Map::open(folder, &cache).expect("dünya");
    if let Some(textures) = rest.get(8) {
        map.set_atlas(Arc::new(Atlas::from_folder(textures)));
    }
    let atlas = image::load_from_memory(&map.atlas().png()).expect("atlas");

    let viewer = Viewer::start(Size {
        width: 1440.0,
        height: 900.0,
        scale: 1.0,
    });
    viewer.animate(false);
    viewer.set_atlas(atlas.to_rgba8());
    viewer.set_world(world);
    viewer.set_hour(number(7, 0.42) as f32);
    let pose = Pose {
        pivot: DVec3::new(number(1, 0.0), number(2, 70.0), number(3, 0.0)),
        distance: number(4, 130.0),
        yaw: number(5, 0.6),
        pitch: number(6, 0.6),
        ..Pose::default()
    };
    viewer.jump(pose);
    viewer.set_quality(Quality::High);
    let mut asked = false;
    let start = Instant::now();
    loop {
        if let Some(why) = viewer.trouble() {
            panic!("{why}");
        }
        assert!(start.elapsed() < Duration::from_secs(300), "durulmadı");
        let Some(mut frame) = viewer.frame() else {
            std::thread::sleep(Duration::from_millis(2));
            continue;
        };
        if !asked {
            asked = true;
            let mut found = 0;
            for (x, z) in viewer.wanted() {
                let piece = map.solid(kind, x, z);
                found += usize::from(piece.is_some());
                viewer.put(x, z, piece.unwrap_or_default());
            }
            if std::env::var_os("UZAK_YOK").is_none() {
                for (x, z) in viewer.wanted_far() {
                    viewer.put_far(x, z, map.far(kind, x, z).unwrap_or_default());
                }
            }
            println!("{found} parça örüldü: {:?}", start.elapsed());
        } else if frame.settled && viewer.stats().pieces > 0 {
            for p in frame.image.pixels_mut() {
                p.0.swap(0, 2);
            }
            frame.image.save(target).expect("kayıt");
            println!("{target}: {:?}", viewer.stats());
            break;
        }
    }
    let _ = std::fs::remove_dir_all(cache);
}
