//! Gerçek çizim: ekran kartı (ya da yazılım çizicisi) olan makinede çalışır, yoksa atlanır.

#[path = "../examples/demo/mod.rs"]
mod demo;

use std::time::{Duration, Instant};

use demo::Demo;
use slice_3d::{DVec3, Frame, Person, Pose, Quality, Size, Track, Viewer, World};
use slice_proto::solid::{Piece, Vertex};

const SIZE: Size = Size {
    width: 320.0,
    height: 200.0,
    scale: 1.0,
};

/// Koşulu sağlayan ilk kare; ekran kartı yoksa `None`.
fn wait(viewer: &Viewer, want: impl Fn(&Frame) -> bool) -> Option<Frame> {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(60) {
        if let Some(why) = viewer.trouble() {
            assert!(why.contains("bulunamadı"), "{why}");
            eprintln!("atlandı: {why}");
            return None;
        }
        if let Some(frame) = viewer.frame()
            && want(&frame)
        {
            return Some(frame);
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    panic!("kare gelmedi");
}

fn village(world: World) -> (Viewer, Demo) {
    let viewer = Viewer::start(SIZE);
    viewer.set_quality(Quality::Low);
    viewer.animate(false);
    viewer.set_atlas(demo::atlas());
    viewer.set_world(world);
    let demo = Demo::new(world, 4);
    for (x, z) in demo.places() {
        viewer.put(x, z, demo.piece(x, z));
    }
    viewer.jump(Pose {
        pivot: DVec3::new(6.0, 59.0, 6.0),
        distance: 60.0,
        ..Pose::default()
    });
    (viewer, demo)
}

/// Ortalama renk, BGRA'dan RGB'ye.
fn average(frame: &Frame) -> [f32; 3] {
    let mut sum = [0.0; 3];
    for p in frame.image.pixels() {
        for (sum, c) in sum.iter_mut().zip([p.0[2], p.0[1], p.0[0]]) {
            *sum += f32::from(c);
        }
    }
    sum.map(|s| s / (frame.image.width() * frame.image.height()) as f32)
}

#[test]
fn draws_labels_picks_and_then_rests() {
    let (viewer, demo) = village(World::Overworld);
    let Some(frame) = wait(&viewer, |f| f.settled) else {
        return;
    };
    assert_eq!(frame.image.dimensions(), (320, 200));
    assert!(frame.image.pixels().all(|p| p.0[3] == 255));
    let [r, g, b] = average(&frame);
    assert!(
        g > r && g > b && g > 60.0,
        "çayır yeşil olmalı: {r} {g} {b}"
    );

    // Ekrandan seçilen blok gerçekten orada ve yüzeyde.
    let hit = viewer.pick([160.0, 150.0]).expect("zemin");
    let [x, y, z] = hit.block;
    assert!(y <= demo.top(x, z), "{hit:?}");
    // Seçilen bloğun yeri ekranda aynı noktaya düşer.
    let middle = hit.block.map(|n| f64::from(n) + 0.5);
    let spot = viewer.project(middle).expect("önde");
    let miss = (spot.at[0] - 160.0).hypot(spot.at[1] - 150.0);
    assert!(miss < 8.0, "{spot:?}");
    // Havadaki nokta görünür, yerin altındaki gizlidir.
    assert!(!viewer.project([6.0, 80.0, 6.0]).expect("önde").hidden);
    assert!(viewer.project([6.0, 40.0, 6.0]).expect("önde").hidden);

    // Bir şey değişmezse yeni kare gelmez.
    std::thread::sleep(Duration::from_millis(250));
    assert!(viewer.frame().is_none());
    viewer.look(10.0, 0.0);
    wait(&viewer, |f| f.settled);

    // Gece karanlıktır.
    viewer.set_hour(0.0);
    let night = wait(&viewer, |f| f.settled).expect("çizdi");
    let dark = average(&night);
    assert!(dark[1] < g * 0.6, "{dark:?}");

    // Boyut ve ölçek.
    viewer.resize(Size {
        width: 100.0,
        height: 70.0,
        scale: 1.5,
    });
    wait(&viewer, |f| f.image.dimensions() == (150, 105)).expect("çizdi");
}

/// Kare yoldayken verilen komut o kareyi durulmamış yapar; hızlı makinede de yavaşta da.
#[test]
fn settled_means_every_order_is_in_the_picture() {
    let viewer = Viewer::start(SIZE);
    viewer.set_quality(Quality::Low);
    viewer.animate(false);
    for i in 0..60 {
        let x = f64::from(i) * 500.0;
        viewer.jump(Pose {
            pivot: DVec3::new(x, 64.0, 0.0),
            ..Pose::default()
        });
        if i % 3 == 0 {
            std::thread::sleep(Duration::from_millis(15));
        }
        if i % 2 == 0 {
            continue;
        }
        if wait(&viewer, |f| f.settled).is_none() {
            return;
        }
        assert_eq!(viewer.pose().expect("çizdi").pivot.x, x);
    }
}

#[test]
fn wants_near_pieces_first_and_forgets_far_ones() {
    let viewer = Viewer::start(SIZE);
    viewer.set_quality(Quality::Low);
    viewer.jump(Pose {
        pivot: DVec3::new(16.0, 64.0, 16.0),
        ..Pose::default()
    });
    if wait(&viewer, |f| f.settled).is_none() {
        return;
    }
    assert_eq!(viewer.loaded_near(), 0.0);
    let wanted = viewer.wanted();
    assert_eq!(wanted[0], (0, 0));
    assert!(wanted.len() > 150);
    viewer.put(0, 0, Piece::default());
    // Yolda olan bir daha istenmez.
    assert!(!viewer.wanted().contains(&(0, 0)));
    viewer.drop(0, 0);
    assert_eq!(viewer.wanted()[0], (0, 0));

    viewer.put(0, 0, Piece::default());
    viewer.jump(Pose {
        pivot: DVec3::new(9000.0, 64.0, 16.0),
        ..Pose::default()
    });
    wait(&viewer, |f| f.settled);
    viewer.jump(Pose {
        pivot: DVec3::new(16.0, 64.0, 16.0),
        ..Pose::default()
    });
    wait(&viewer, |f| f.settled);
    assert_eq!(viewer.wanted()[0], (0, 0));
}

#[test]
fn far_pieces_fill_the_view_and_give_way_to_near_ones() {
    let viewer = Viewer::start(SIZE);
    viewer.set_quality(Quality::Low);
    viewer.animate(false);
    viewer.set_atlas(demo::atlas());
    viewer.jump(Pose {
        pivot: DVec3::new(6.0, 59.0, 6.0),
        distance: 60.0,
        ..Pose::default()
    });
    let Some(empty) = wait(&viewer, |f| f.settled) else {
        return;
    };
    let wanted = viewer.wanted_far();
    assert_eq!(wanted[0], (0, 0));
    for (x, z) in wanted {
        viewer.put_far(x, z, demo::far(x, z));
    }
    assert!(viewer.wanted_far().is_empty());
    let far = wait(&viewer, |f| f.settled).expect("çizdi");
    assert!(average(&far)[1] > average(&empty)[2] * 0.3 && far.image != empty.image);
    // Yakını yokken seçme ve kamera kaba yüzeyi kullanır.
    let hit = viewer.pick([160.0, 150.0]).expect("zemin");
    assert!((45..70).contains(&hit.block[1]), "{hit:?}");
    let coarse = viewer.stats().quads;
    viewer.drop_far(0, 0);
    assert_eq!(viewer.wanted_far(), [(0, 0)]);
    wait(&viewer, |f| f.settled);
    viewer.put_far(0, 0, demo::far(0, 0));
    let demo = Demo::new(World::Overworld, 4);
    for (x, z) in demo.places() {
        viewer.put(x, z, demo.piece(x, z));
    }
    let near = wait(&viewer, |f| f.settled).expect("çizdi");
    assert!(viewer.stats().quads > coarse && near.image != far.image);
}

/// Eğik dörtgenlerden kırmızı, dalgalı bir arazi: aradan gök görünmemeli.
#[test]
fn sloped_ground_has_no_pinholes() {
    let viewer = Viewer::start(SIZE);
    viewer.set_quality(Quality::High);
    viewer.animate(false);
    let height = |x: i32, z: i32| {
        let (x, z) = (x as f32 * 0.05, z as f32 * 0.05);
        ((40.0 + 34.0 * (x + 0.4 * z).sin() + 7.0 * (z * 1.3).cos()) * 16.0) as i16
    };
    for tile in (0..64).map(|i| (i % 8 - 4, i / 8 - 4)) {
        let mut piece = Piece::default();
        for i in 0..32 * 32 {
            // Kare kare sıralı olması gerekmez; görünüm kendisi ayırır.
            let (x, z) = (i % 32 * 4, i / 32 * 4);
            for (a, b) in [(0, 0), (0, 4), (4, 4), (4, 0)] {
                let (x, z) = (x + a, z + b);
                piece.solid.push(Vertex {
                    at: [
                        x as i16 * 16,
                        height(tile.0 * 128 + x, tile.1 * 128 + z),
                        z as i16 * 16,
                    ],
                    uv: [8, 8],
                    tint: [230, 30, 30],
                    face: 3 | 3 << 3,
                    light: 0xF0,
                    spare: 3,
                });
            }
        }
        viewer.put_far(tile.0, tile.1, piece);
    }
    for (pitch, distance) in [(0.35, 200.0), (0.6, 300.0), (1.2, 400.0)] {
        viewer.jump(Pose {
            pivot: DVec3::new(0.0, 40.0, 0.0),
            yaw: 0.4,
            pitch,
            distance,
            ..Pose::default()
        });
        let Some(frame) = wait(&viewer, |f| f.settled) else {
            return;
        };
        // Tek noktalık açık leke: komşularının ikisinden de belirgin parlak.
        let image = &frame.image;
        let blue = |x: u32, y: u32| i32::from(image.get_pixel(x, y).0[0]);
        let holes = (1..image.width() - 1)
            .flat_map(|x| (110..image.height() - 1).map(move |y| (x, y)))
            .filter(|(x, y)| {
                let near = [(1, 0), (-1, 0), (0, 1), (0, -1)]
                    .map(|(i, j)| blue(x.wrapping_add_signed(i), y.wrapping_add_signed(j)));
                blue(*x, *y) > near.into_iter().max().unwrap_or(0) + 6
            })
            .count();
        assert_eq!(holes, 0, "bakış {pitch}");
    }
}

/// Tek dörtgenlik düz parça; `spare` giydirme işareti.
fn plate(spare: u8) -> Piece {
    let at = [(0, 0), (0, 128), (128, 128), (128, 0)];
    Piece {
        solid: at
            .map(|(x, z)| Vertex {
                at: [x * 16, 0, z * 16],
                uv: [8, 8],
                tint: [120, 120, 120],
                face: 3 | 3 << 3,
                light: 0xF0,
                spare,
            })
            .to_vec(),
        clear: Vec::new(),
    }
}

#[test]
fn drapes_cover_marked_ground_the_right_way_up() {
    let viewer = Viewer::start(SIZE);
    viewer.set_quality(Quality::High);
    viewer.animate(false);
    viewer.jump(Pose {
        pivot: DVec3::new(0.0, 0.0, 64.0),
        yaw: 0.0,
        pitch: 1.54,
        distance: 170.0,
        ..Pose::default()
    });
    for (x, z) in [(-1, 0), (0, 0), (0, -1), (-1, -1), (0, 1), (-1, 1)] {
        // Sol yarı işaretsiz: karo verilse de boyanmaz.
        viewer.put_far(x, z, plate(if x == 0 { 3 } else { 0 }));
    }
    let Some(before) = wait(&viewer, |f| f.settled) else {
        return;
    };
    assert_eq!(viewer.wanted_drapes()[0], (0, 0));
    assert!(viewer.wanted_drapes().iter().all(|(x, _)| *x == 0));
    // Kuzeyi (üstü) kırmızı, güneyi mavi karo.
    let sheet = image::RgbaImage::from_fn(512, 512, |_, y| {
        image::Rgba(if y < 256 {
            [220, 30, 30, 255]
        } else {
            [30, 30, 220, 255]
        })
    });
    for z in -1..=1 {
        viewer.put_drape(0, z, sheet.clone());
        viewer.put_drape(-1, z, sheet.clone());
    }
    let after = wait(&viewer, |f| f.settled).expect("çizdi");
    assert!(viewer.wanted_drapes().is_empty());
    let [b, _, r, _] = after.image.get_pixel(200, 70).0;
    assert!(r > b.saturating_add(60), "kuzey kırmızı olmalı: {r} {b}");
    let [b, _, r, _] = after.image.get_pixel(200, 130).0;
    assert!(b > r.saturating_add(60), "güney mavi olmalı: {r} {b}");
    // Komşu karoların ışıması buraya da az vurur.
    let same = |a: &Frame, b: &Frame, x, y| {
        let [a, b] = [a, b].map(|f| f.image.get_pixel(x, y).0);
        assert!((0..3).all(|c| a[c].abs_diff(b[c]) < 16), "{a:?} {b:?}");
    };
    same(&before, &after, 100, 100);

    // Bırakılan karo yeniden istenir ve köşe rengi geri gelir.
    viewer.drop_drape(0, 0);
    let bare = wait(&viewer, |f| f.settled).expect("çizdi");
    assert_eq!(viewer.wanted_drapes(), [(0, 0)]);
    same(&bare, &before, 200, 130);
    // Olmayan karo bir daha istenmez; `clear` eskisini unutur.
    viewer.put_drape(0, 0, image::RgbaImage::new(0, 0));
    wait(&viewer, |f| f.settled);
    assert!(viewer.wanted_drapes().is_empty());
    viewer.clear();
    viewer.put_far(0, 0, plate(3));
    wait(&viewer, |f| f.settled);
    assert_eq!(viewer.wanted_drapes(), [(0, 0)]);
}

/// Sığ suda parlak dip görünür, derinde görünmez; hem Minecraft'ta hem Rust arazisinde.
#[test]
fn shallow_water_shows_the_bed_and_deep_water_hides_it() {
    for spare in [0, 3] {
        let viewer = Viewer::start(SIZE);
        viewer.set_quality(Quality::High);
        viewer.animate(false);
        viewer.jump(Pose {
            pivot: DVec3::new(16.0, 60.0, 16.0),
            yaw: 0.0,
            pitch: 1.2,
            distance: 40.0,
            ..Pose::default()
        });
        // Batı yarısı 1, doğu yarısı 24 blok derin.
        let flat = |x: i16, y: i16, spare: u8, tint: [u8; 3]| {
            [(0, 0), (0, 32), (16, 32), (16, 0)].map(|(a, z)| Vertex {
                at: [(x + a) * 16, y * 16, z * 16],
                uv: [8, 8],
                tint,
                face: 3 | 3 << 3,
                light: 0xF0,
                spare,
            })
        };
        let bright = [240, 230, 200];
        let water = [63, 118, 228];
        viewer.put(
            0,
            0,
            Piece {
                solid: [flat(0, 59, spare, bright), flat(16, 36, spare, bright)].concat(),
                clear: [flat(0, 60, 1, water), flat(16, 60, 1, water)].concat(),
            },
        );
        let Some(frame) = wait(&viewer, |f| f.settled && viewer.stats().pieces > 0) else {
            return;
        };
        let red = |x: u32| i32::from(frame.image.get_pixel(x, 100).0[2]);
        let (shallow, deep) = (red(120), red(200));
        assert!(shallow > deep + 50, "{spare}: sığ {shallow}, derin {deep}");
    }
}

/// Düz çim ve üstünde, kameranın önünü kesen isteğe bağlı bir duvar.
fn lawn(wall: bool) -> Piece {
    let quad = |at: [[i16; 3]; 4], face: u8, tint: [u8; 3]| {
        at.map(|p| Vertex {
            at: p.map(|n| n * 16),
            uv: [8, 8],
            tint,
            face: face | 3 << 3,
            light: 0xF0,
            spare: 0,
        })
    };
    let mut solid = quad(
        [[0, 64, 0], [0, 64, 32], [32, 64, 32], [32, 64, 0]],
        3,
        [60, 60, 60],
    )
    .to_vec();
    if wall {
        let at = [[8, 72, 20], [8, 64, 20], [24, 64, 20], [24, 72, 20]];
        solid.extend(quad(at, 5, [60, 60, 60]));
    }
    Piece {
        solid,
        clear: Vec::new(),
    }
}

fn person(id: u64, x: f64) -> Person {
    // Baştan ayağa parlak kırmızı.
    let red = image::RgbaImage::from_pixel(64, 64, image::Rgba([230, 20, 20, 255]));
    Person {
        id,
        track: Track::new([x, 64.0, 16.0], Some(0.0), Instant::now()),
        skin: Some(std::sync::Arc::new(red)),
        wear: None,
        slim: false,
        picked: false,
    }
}

#[test]
fn people_stand_where_they_should_and_show_through_walls() {
    for quality in [Quality::Low, Quality::High] {
        let viewer = Viewer::start(SIZE);
        viewer.set_quality(quality);
        viewer.animate(false);
        viewer.jump(Pose {
            pivot: DVec3::new(16.0, 65.0, 16.0),
            yaw: 0.0,
            pitch: 0.3,
            distance: 9.0,
            ..Pose::default()
        });
        // Kesit açıkken kamera duvarın üstünden aşmaz, arkasında kalır.
        viewer.set_ceiling(Some(200.0));
        viewer.put(0, 0, lawn(false));
        let people = vec![person(1, 16.0), person(2, 18.0)];
        viewer.set_people(people.clone());
        let Some(frame) = wait(&viewer, |f| f.settled && viewer.stats().pieces > 0) else {
            return;
        };
        assert_eq!(viewer.person_at(1), Some([16.0, 64.0, 16.0]));
        assert_eq!(viewer.person_at(9), None);
        // Göğsünün ekrandaki yeri kırmızıdır; yanı çimdir.
        let color = |frame: &Frame, point: [f64; 3]| {
            let at = viewer.project(point).expect("önde").at;
            let [b, g, r, _] = frame.image.get_pixel(at[0] as u32, at[1] as u32).0;
            [i32::from(r), i32::from(g), i32::from(b)]
        };
        let chest = [16.0, 65.0, 16.1];
        let [r, g, b] = color(&frame, chest);
        assert!(r > g + 60 && r > b + 60, "{quality:?}: {r} {g} {b}");
        let [r, g, _] = color(&frame, [14.5, 65.0, 16.0]);
        assert!((r - g).abs() < 30);

        // Aynı liste yeni kare istemez.
        viewer.set_people(people.clone());
        std::thread::sleep(Duration::from_millis(200));
        assert!(viewer.frame().is_none());

        // Görünmeyenin yürümesi kare istemez, görüneninki ister.
        let mut all = people.clone();
        all.push(person(3, 900.0));
        viewer.set_people(all.clone());
        for step in 1..=4 {
            let at = [900.0 + f64::from(step) * 0.4, 64.0, 16.0];
            all[2].track.go(at, None, Instant::now());
            viewer.set_people(all.clone());
            std::thread::sleep(Duration::from_millis(60));
        }
        assert!(!viewer.has_news());
        all[1].track.go([18.4, 64.0, 16.0], None, Instant::now());
        viewer.set_people(all);
        assert!(wait(&viewer, |f| f.moving).is_some());
        let rested = wait(&viewer, |f| f.settled);
        assert!(rested.is_some_and(|f| !f.moving));
        assert_eq!(viewer.person_at(2).map(|at| at[0]), Some(18.4));
        viewer.set_people(people.clone());

        // Duvarın arkasında kırmızı görünmez, ama siluet duvarın renginden ayrılır.
        viewer.put(0, 0, lawn(true));
        let behind = wait(&viewer, |f| f.settled).expect("çizdi");
        let wall = color(&behind, [14.0, 65.0, 20.0]);
        let [x, y] = viewer.project(chest).expect("önde").at.map(|n| n as u32);
        // Kaba kalitede siluet bir dolu bir boş pikseldir: küçük bir alana bakılır.
        let mut ghost = [0; 3];
        for (i, j) in (0..4).flat_map(|i| (0..4).map(move |j| (i, j))) {
            let p = behind.image.get_pixel(x + i - 2, y + j - 2).0;
            (0..3).for_each(|c| ghost[c] += i32::from(p[2 - c]) / 16);
        }
        assert!(ghost[0] < ghost[2], "siluet mavimsi: {ghost:?}");
        assert!(ghost[2] > wall[2] + 15, "{quality:?}: {ghost:?} {wall:?}");

        // Listeden çıkan söner, `clear` herkesi siler.
        viewer.set_people(vec![people[1].clone()]);
        wait(&viewer, |f| f.settled);
        assert_eq!(viewer.person_at(1), None);
        assert!(viewer.person_at(2).is_some());
        viewer.clear();
        wait(&viewer, |f| f.settled);
        assert_eq!(viewer.person_at(2), None);
        viewer.set_people(vec![people[1].clone()]);
        wait(&viewer, |f| f.settled);
        assert!(
            viewer.person_at(2).is_some(),
            "silinince aynı liste yeniden geçerlidir"
        );
    }
}

#[test]
fn landing_glides_and_every_quality_draws() {
    let (viewer, _) = village(World::Overworld);
    if wait(&viewer, |f| f.settled).is_none() {
        return;
    }
    assert!(viewer.loaded_near() > 0.4, "{}", viewer.loaded_near());
    viewer.land([6.0, 58.0, 6.0], 0.5);
    let first = wait(&viewer, |f| f.gliding).expect("çizdi");
    let last = wait(&viewer, |f| f.settled).expect("çizdi");
    assert!(!last.gliding && first.image != last.image);
    let pose = viewer.pose().expect("çizdi");
    assert!(
        pose.pitch < 1.2 && (pose.pivot.x - 6.0).abs() < 1.0,
        "{pose:?}"
    );
    let mut have = average(&last);
    for quality in [Quality::Medium, Quality::High, Quality::Ultra] {
        viewer.set_quality(quality);
        let frame = wait(&viewer, |f| f.settled).expect("çizdi");
        let now = average(&frame);
        let far = have.iter().zip(now).any(|(a, b)| (a - b).abs() > 14.0);
        assert!(!far, "{quality:?}: {have:?} {now:?}");
        have = now;
    }
}

#[test]
fn the_nether_opens_when_cut() {
    let (viewer, _) = village(World::Nether);
    viewer.jump(Pose {
        pivot: DVec3::new(0.0, 40.0, 0.0),
        pitch: 1.0,
        distance: 130.0,
        ..Pose::default()
    });
    let Some(closed) = wait(&viewer, |f| f.settled) else {
        return;
    };
    let above = viewer.pick([160.0, 100.0]).expect("tavan");
    viewer.set_ceiling(Some(70.0));
    let open = wait(&viewer, |f| f.settled).expect("çizdi");
    let below = viewer.pick([160.0, 100.0]).expect("zemin");
    assert!(above.block[1] > 100 && below.block[1] < 70);
    assert!(open.image != closed.image);
}
