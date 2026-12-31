//! Oyuncular deneme köyünde, kendi ürettiğimiz görünümlerle:
//!
//! `cargo run -p slice-3d --example oyuncular -- <klasör> [ad...]`
//!
//! `SAYI=50` hız ölçer: o kadar kişi yürürken ve hiç kimse yokken ortanca kare süresi. Adlarda
//! `insan` varsa kişiler giyinik Rust oyuncularıdır.

mod demo;

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use demo::Demo;
use image::{Rgba, RgbaImage};
use slice_3d::{DVec3, Frame, Person, Pose, Quality, Size, Track, Viewer, Wear, World};

/// Yüzlerin yerini belli eden görünüm: önü sarı ve yüzlü, arkası mor, kişinin sağı kırmızı, solu
/// mavi, üstü yeşil; şapkası ve ceketi delikli turkuaz.
fn marked() -> RgbaImage {
    let mut skin = RgbaImage::new(64, 64);
    let mut fill = |x: u32, y: u32, wide: u32, tall: u32, color: [u8; 4]| {
        for (x, y) in (y..y + tall).flat_map(|y| (x..x + wide).map(move |x| (x, y))) {
            skin.put_pixel(x, y, Rgba(color));
        }
    };
    let parts = [
        (0, 0, 8, 8, 8),
        (16, 16, 8, 12, 4),
        (40, 16, 4, 12, 4),
        (32, 48, 4, 12, 4),
        (0, 16, 4, 12, 4),
        (16, 48, 4, 12, 4),
    ];
    for (x, y, wide, tall, deep) in parts {
        fill(x + deep, y, wide, deep, [70, 170, 80, 255]);
        fill(x + deep + wide, y, wide, deep, [60, 60, 60, 255]);
        let side = y + deep;
        fill(x, side, deep, tall, [200, 60, 60, 255]);
        fill(x + deep, side, wide, tall, [230, 200, 90, 255]);
        fill(x + deep + wide, side, deep, tall, [60, 90, 210, 255]);
        fill(x + 2 * deep + wide, side, wide, tall, [140, 80, 170, 255]);
    }
    // Gözler ve ağız; kişinin sağ gözü yeşil, sol gözü mavi.
    fill(9, 12, 2, 1, [30, 150, 60, 255]);
    fill(13, 12, 2, 1, [30, 60, 200, 255]);
    fill(11, 14, 2, 1, [120, 40, 40, 255]);
    // Şapkanın siperi ve ceketin yakası.
    fill(32, 8, 32, 2, [40, 190, 190, 255]);
    fill(40, 0, 8, 8, [40, 190, 190, 255]);
    fill(20, 36, 2, 12, [40, 190, 190, 255]);
    fill(26, 36, 2, 12, [40, 190, 190, 255]);
    skin
}

/// Rust oyuncuları: çıplak, bez, ceketli, zırhlı, tulumlu.
fn survivors() -> [Wear; 6] {
    let bare = Wear {
        skin: [214, 165, 130],
        hair: [62, 44, 32],
        top: [150, 128, 92],
        legs: [112, 96, 72],
        head: [120, 112, 100],
        boots: [62, 48, 36],
        pack: [92, 94, 66],
        plate: [150, 144, 132],
        gear: Wear::HAIR | Wear::BARE_TOP | Wear::BARE_LEGS | Wear::BAREFOOT,
    };
    [
        bare,
        Wear {
            skin: [150, 104, 74],
            gear: Wear::HAIR | Wear::BEARD | Wear::SHORT_SLEEVES,
            ..bare
        },
        Wear {
            top: [78, 86, 70],
            legs: [70, 74, 82],
            gear: Wear::HAIR | Wear::BEARD | Wear::PACK | Wear::GLOVES,
            ..bare
        },
        Wear {
            top: [86, 58, 48],
            legs: [84, 78, 62],
            head: [138, 128, 112],
            gear: Wear::HELMET | Wear::MASK | Wear::PLATE | Wear::KILT | Wear::GLOVES,
            ..bare
        },
        Wear {
            top: [204, 160, 46],
            legs: [204, 160, 46],
            boots: [40, 40, 42],
            gear: Wear::HOOD | Wear::GLOVES,
            ..bare
        },
        Wear {
            skin: [236, 196, 168],
            hair: [150, 104, 56],
            top: [62, 82, 108],
            legs: [92, 82, 66],
            head: [104, 96, 84],
            gear: Wear::HELMET | Wear::PACK,
            ..bare
        },
    ]
}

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

fn save(mut frame: Frame, path: &str) {
    for p in frame.image.pixels_mut() {
        p.0.swap(0, 2);
    }
    frame.image.save(path).expect("kayıt");
    println!("{path}");
}

fn main() {
    let mut args = std::env::args().skip(1);
    let folder = args.next().unwrap_or_else(|| ".".into());
    let names: Vec<String> = args.collect();
    let size = std::env::var("SIZE").unwrap_or_else(|_| "960x600".into());
    let (width, height) = size.split_once('x').expect("SIZE=genişlikxyükseklik");
    let viewer = Viewer::start(Size {
        width: width.parse().expect("genişlik"),
        height: height.parse().expect("yükseklik"),
        scale: 1.0,
    });
    viewer.set_quality(Quality::Low);
    viewer.animate(false);
    viewer.set_atlas(demo::atlas());
    let demo = Demo::new(World::Overworld, 8);
    for (x, z) in demo.places() {
        viewer.put(x, z, demo.piece(x, z));
    }
    let ground = |x: f64, z: f64| f64::from(demo.top(x.floor() as i32, z.floor() as i32) + 1);
    let skin = Arc::new(marked());
    let person = |id: u64, x: f64, z: f64, yaw: f32| Person {
        id,
        track: Track::new([x, ground(x, z), z], Some(yaw), Instant::now()),
        skin: None,
        wear: None,
        slim: false,
        picked: false,
    };

    if let Some(count) = std::env::var("SAYI").ok().and_then(|n| n.parse().ok()) {
        let human = names.iter().any(|n| n == "insan");
        let wears = survivors();
        measure(&viewer, count, &|id, x, z, yaw| Person {
            wear: human.then(|| wears[id as usize % wears.len()]),
            ..person(id, x, z, yaw)
        });
        return;
    }

    let pose = |x: f64, z: f64, yaw: f64, pitch: f64, distance: f64| Pose {
        pivot: DVec3::new(x, ground(x, z) + 1.0, z),
        yaw,
        pitch,
        distance,
        ..Pose::default()
    };
    let mut own = person(1, 2.0, 11.5, 0.0);
    own.skin = Some(skin.clone());
    let mut slim = person(2, 4.0, 11.5, 180.0);
    (slim.skin, slim.slim) = (Some(skin.clone()), true);
    let mut picked = person(3, 0.0, 11.5, 20.0);
    picked.picked = true;
    let row = vec![
        own.clone(),
        slim,
        picked,
        person(4, 6.0, 11.5, -30.0),
        person(5, 7.6, 11.5, 90.0),
    ];
    // Evin içindeki, arkasındaki ve yolda yürüyen.
    let mut inside = person(12, -10.5, -3.0, 0.0);
    inside.track = Track::new([-10.5, 58.0, -3.0], Some(0.0), Instant::now());
    let mut behind = person(13, 27.5, -1.5, 0.0);
    behind.picked = true;
    let village = vec![
        inside,
        behind,
        person(11, 2.5, 6.0, 0.0),
        person(14, 10.0, 7.5, -90.0),
        person(15, -4.0, 7.5, 90.0),
        own,
    ];
    let shots = [
        ("sira", row.clone(), pose(3.6, 11.5, 0.0, 0.16, 8.0), 0.42),
        ("sira-arka", row, pose(3.6, 11.5, 2.7, 0.35, 8.0), 0.42),
        (
            "koy",
            village.clone(),
            pose(4.0, 6.0, 0.35, 0.45, 40.0),
            0.40,
        ),
        ("gece", village, pose(2.0, 8.0, 0.35, 0.32, 17.0), 0.02),
    ];
    if names.iter().any(|n| n.starts_with("insan")) {
        let still = names.iter().any(|n| n == "insan");
        let people: Vec<Person> = (survivors().iter().enumerate())
            .map(|(i, wear)| Person {
                wear: Some(*wear),
                picked: i == 1,
                ..person(i as u64, i as f64 * 1.05, 11.5, 12.0 - 5.0 * i as f32)
            })
            .collect();
        viewer.set_hour(0.42);
        for (name, yaw, pitch, away, middle) in [
            ("insan-on", 0.0, 0.10, 4.6, 2.6),
            ("insan-arka", 2.8, 0.22, 4.6, 2.6),
            ("insan-yuz", 0.1, -0.05, 1.7, 2.1),
        ] {
            if !still {
                continue;
            }
            viewer.jump(pose(middle, 11.5, yaw, pitch, away));
            viewer.set_people(people.clone());
            settle(&viewer);
            viewer.set_quality(Quality::High);
            save(settle(&viewer), &format!("{folder}/{name}.png"));
        }
        // Yandan yürüyüş ve koşu.
        viewer.jump(pose(2.6, 11.5, 0.0, 0.12, 5.2));
        for (name, step) in [("insan-yuru", 1.5), ("insan-kos", 3.6)] {
            let place = |i: usize| (i as f64 * 1.05 - step * 0.6 + 0.12 * i as f64, 11.5);
            let mut moving: Vec<Person> = (people.iter().enumerate())
                .map(|(i, p)| {
                    let (x, z) = place(i);
                    let track = Track::new([x, ground(x, z), z], Some(-90.0), Instant::now());
                    Person {
                        track,
                        picked: false,
                        ..p.clone()
                    }
                })
                .collect();
            viewer.set_people(moving.clone());
            settle(&viewer);
            let now = Instant::now();
            for (i, p) in moving.iter_mut().enumerate() {
                let (x, z) = place(i);
                p.track
                    .report([x + step, ground(x, z), z], Some(-90.0), now);
            }
            viewer.set_people(moving);
            loop {
                assert!(now.elapsed() < Duration::from_secs(60), "yürümedi");
                let frame = viewer.frame();
                let gone = viewer
                    .person_at(0)
                    .is_some_and(|at| at[0] > step * -0.6 + step * 0.4);
                if let Some(frame) = frame.filter(|_| gone) {
                    save(frame, &format!("{folder}/{name}.png"));
                    break;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        return;
    }
    if names.iter().any(|n| n == "hareket") {
        let start = [-6.0, ground(-6.0, 7.5), 7.5];
        stroll(&viewer, &folder, start, pose(-0.5, 7.5, 0.0, 0.42, 8.0));
        return;
    }
    for (name, people, pose, hour) in shots {
        if !names.is_empty() && !names.iter().any(|n| n == name) {
            continue;
        }
        viewer.set_hour(hour);
        viewer.jump(pose);
        viewer.set_people(people.clone());
        settle(&viewer);
        viewer.set_quality(Quality::High);
        if name == "koy" {
            // Yürürken: haber gelmiş, yolun yarısındalar.
            let (mut next, now) = (people, Instant::now());
            for p in &mut next[2..5] {
                let [x, y, z] = p.track.told();
                p.track = Track::new([x, y, z], None, now);
                p.track.report([x + 3.0, y, z], None, now);
            }
            viewer.set_people(next);
            let start = Instant::now();
            loop {
                let Some(frame) = viewer.frame() else {
                    std::thread::sleep(Duration::from_millis(1));
                    continue;
                };
                let walked = viewer.person_at(11).is_some_and(|at| at[0] > 3.6);
                assert!(start.elapsed() < Duration::from_secs(100), "yürümedi");
                if walked {
                    save(frame, &format!("{folder}/{name}.png"));
                    break;
                }
            }
        } else {
            save(settle(&viewer), &format!("{folder}/{name}.png"));
        }
    }
}

/// Saniyede on kez, sarsak aralıkla ve ara sıra kayıpla bildirilen koşu: kareler ve çizilen yer.
/// Yolda bir kez zıplar.
fn stroll(viewer: &Viewer, folder: &str, [x, y, z]: [f64; 3], pose: Pose) {
    let mut track = Track::new([x, y, z], Some(-90.0), Instant::now());
    let who = |track: &Track| Person {
        id: 2,
        track: track.clone(),
        skin: Some(Arc::new(marked())),
        wear: None,
        slim: false,
        picked: false,
    };
    let mut person = who(&track);
    viewer.jump(pose);
    viewer.set_people(vec![person.clone()]);
    settle(viewer);
    let start = Instant::now();
    let late = [0, 30, 10, 45, 5, 25];
    let (mut told, mut shot, mut last) = (0_u64, 0, x);
    while told < 40 {
        let due = told * 100 + late[told as usize % late.len()];
        if start.elapsed() >= Duration::from_millis(due) {
            if told % 9 != 5 {
                let walked = (told as f64 * 0.1).min(3.0);
                let leap = (walked - 1.2).clamp(0.0, 0.6) / 0.6;
                let up = 1.25 * 4.0 * leap * (1.0 - leap);
                let at = [x + walked * 4.3, y + up, z];
                track.go(at, Some(-90.0), Instant::now());
                person.track = track.clone();
                viewer.set_people(vec![person.clone()]);
            }
            told += 1;
        }
        let Some(frame) = viewer.frame() else {
            std::thread::sleep(Duration::from_millis(1));
            continue;
        };
        let at = viewer.person_at(2).expect("sahnede");
        let clock = start.elapsed().as_millis();
        println!(
            "{clock} ms: x {:.2} (+{:.2}) y {:.2}",
            at[0],
            at[0] - last,
            at[1] - y
        );
        last = at[0];
        if clock > 1150 && shot < 8 {
            save(frame, &format!("{folder}/hareket-{shot}.png"));
            shot += 1;
        }
    }
}

fn measure(viewer: &Viewer, count: u64, person: &impl Fn(u64, f64, f64, f32) -> Person) {
    viewer.jump(Pose {
        pivot: DVec3::new(4.0, 59.0, 8.0),
        pitch: 0.5,
        distance: 45.0,
        ..Pose::default()
    });
    settle(viewer);
    viewer.set_quality(Quality::High);
    settle(viewer);
    for crowd in [0, count, 0, count] {
        let mut times = Vec::new();
        for turn in 0..14 {
            let step = f64::from(turn) * 0.4;
            let people = (0..crowd)
                .map(|i| {
                    let (x, z) = ((i % 10) as f64 * 3.0 - 11.0, (i / 10) as f64 * 3.0 - 2.0);
                    person(i, x + step, z, 0.0)
                })
                .collect();
            viewer.set_people(people);
            viewer.look(2.0, 0.0);
            let from = Instant::now();
            while viewer.frame().is_none() {
                std::thread::sleep(Duration::from_micros(200));
            }
            times.push(from.elapsed());
        }
        times.sort_unstable();
        println!("{crowd} kişi: {:?}", times[times.len() / 2]);
    }
}
