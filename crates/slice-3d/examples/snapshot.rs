//! Deneme dünyasını pencere açmadan PNG'ye çizer:
//!
//! `cargo run -p slice-3d --example snapshot -- cikti_klasoru [ad...]`
//!
//! Ad verilmezse bütün görünümler çizilir. `QUALITY=low|medium|high|ultra`, `SIZE=1440x900`.

mod demo;

use std::time::{Duration, Instant};

use demo::Demo;
use slice_3d::{DVec3, Frame, Pose, Quality, Size, Viewer, World};

struct Scene {
    name: &'static str,
    world: World,
    hour: f32,
    pose: Pose,
    ceiling: Option<f64>,
}

fn scenes() -> Vec<Scene> {
    let pose = |x: f64, y: f64, z: f64, yaw: f64, pitch: f64, distance: f64| Pose {
        pivot: DVec3::new(x, y, z),
        yaw,
        pitch,
        distance,
        ..Pose::default()
    };
    let scene = |name, hour, pose| Scene {
        name,
        world: World::Overworld,
        hour,
        pose,
        ceiling: None,
    };
    vec![
        scene("gunduz", 0.42, pose(4.0, 58.0, 8.0, 0.6, 0.55, 120.0)),
        scene("koy", 0.40, pose(6.0, 59.0, 6.0, 0.5, 0.42, 46.0)),
        scene("aksam", 0.725, pose(4.0, 58.0, 8.0, 1.9, 0.26, 95.0)),
        scene("gece", 0.02, pose(6.0, 59.0, 6.0, 0.5, 0.42, 52.0)),
        scene("su", 0.40, pose(50.0, 51.0, 0.0, 0.9, 0.30, 34.0)),
        scene("yansima", 0.715, pose(46.0, 52.0, 6.0, 1.35, 0.13, 40.0)),
        scene("yakin", 0.40, pose(13.0, 59.0, 22.0, 0.7, 0.18, 12.0)),
        scene("tepeden", 0.45, pose(4.0, 58.0, 8.0, 0.0, 1.45, 260.0)),
        scene("ufuk", 0.40, pose(4.0, 58.0, 8.0, 0.6, 0.20, 150.0)),
        scene("uzak", 0.36, pose(4.0, 58.0, 8.0, 2.4, 0.42, 420.0)),
        scene("deniz", 0.44, pose(50.0, 51.0, 0.0, 2.2, 0.12, 60.0)),
        scene("dag", 0.33, pose(0.0, 70.0, -90.0, 0.2, 0.30, 150.0)),
        Scene {
            name: "nether",
            world: World::Nether,
            hour: 0.5,
            pose: pose(0.0, 40.0, 0.0, 0.6, 0.12, 60.0),
            // Tavan kapalı: kamera yer altında sayılıp yukarı alınmasın.
            ceiling: Some(127.0),
        },
        Scene {
            name: "nether-kesit",
            world: World::Nether,
            hour: 0.5,
            pose: pose(0.0, 40.0, 0.0, 0.6, 0.7, 150.0),
            ceiling: Some(72.0),
        },
        Scene {
            name: "end",
            world: World::End,
            hour: 0.5,
            pose: pose(0.0, 62.0, 0.0, 0.5, 0.30, 130.0),
            ceiling: None,
        },
    ]
}

/// 2B haritadan inişin kareleri: `inis-0.png` … Yüklü dünyayı kullanır, başka bir adla çağır.
fn landing(viewer: &Viewer, folder: &str) {
    viewer.land([4.0, 58.0, 8.0], 0.25);
    let mut count = 0;
    loop {
        let Some(mut frame) = viewer.frame() else {
            std::thread::sleep(Duration::from_millis(1));
            continue;
        };
        if frame.gliding || count > 0 {
            for p in frame.image.pixels_mut() {
                p.0.swap(0, 2);
            }
            let path = format!("{folder}/inis-{count}.png");
            frame.image.save(path).expect("kayıt");
            count += 1;
        }
        if frame.settled && count > 0 {
            return;
        }
    }
}

/// Görüntü durulana kadar bekler.
fn settle(viewer: &Viewer) -> Frame {
    let start = Instant::now();
    loop {
        if let Some(why) = viewer.trouble() {
            panic!("{why}");
        }
        if let Some(frame) = viewer.frame()
            && frame.settled
        {
            return frame;
        }
        assert!(start.elapsed() < Duration::from_secs(300), "durulmadı");
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let folder = args.next().unwrap_or_else(|| ".".into());
    let names: Vec<String> = args.collect();
    let quality = match std::env::var("QUALITY").as_deref() {
        Ok("low") => Quality::Low,
        Ok("medium") => Quality::Medium,
        Ok("ultra") => Quality::Ultra,
        _ => Quality::High,
    };
    let size = std::env::var("SIZE").unwrap_or_else(|_| "1440x900".into());
    let (width, height) = size.split_once('x').expect("SIZE=genişlikxyükseklik");
    let size = Size {
        width: width.parse().expect("genişlik"),
        height: height.parse().expect("yükseklik"),
        scale: 1.0,
    };
    let viewer = Viewer::start(size);
    viewer.animate(false);
    viewer.set_atlas(demo::atlas());
    let mut have = None;
    for scene in scenes() {
        if !names.is_empty() && !names.iter().any(|n| n == scene.name) {
            continue;
        }
        viewer.set_world(scene.world);
        viewer.set_hour(scene.hour);
        viewer.set_ceiling(scene.ceiling);
        viewer.jump(scene.pose);
        if have != Some(scene.world) {
            // Yükleme sürerken hızlı çizilsin.
            viewer.set_quality(Quality::Low);
            have = Some(scene.world);
            viewer.clear();
            let demo = Demo::new(scene.world, 14);
            for (x, z) in demo.places() {
                viewer.put(x, z, demo.piece(x, z));
            }
            if scene.world == World::Overworld {
                // Yavaş makinede üretimi paylaştır.
                std::thread::scope(|scope| {
                    for part in 0..4 {
                        let viewer = &viewer;
                        scope.spawn(move || {
                            for i in (part..18 * 18).step_by(4) {
                                let (x, z) = (i % 18 - 9, i / 18 - 9);
                                viewer.put_far(x, z, demo::far(x, z));
                            }
                        });
                    }
                });
            }
        }
        // İlk durgun kare eski görünümden kalmış olabilir.
        settle(&viewer);
        viewer.set_quality(quality);
        viewer.jump(scene.pose);
        let mut image = settle(&viewer).image;
        for p in image.pixels_mut() {
            p.0.swap(0, 2);
        }
        let path = format!("{folder}/{}.png", scene.name);
        image.save(&path).expect("kayıt");
        println!("{path}: {:?}", viewer.stats());
    }
    if names.iter().any(|n| n == "inis") {
        landing(&viewer, &folder);
    }
}
