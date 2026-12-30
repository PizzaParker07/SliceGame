mod synth;

use std::fs;
use std::path::PathBuf;

use slice_rustmap::{Error, RustMap};
use synth::Synth;

/// Testin kendi klasörü; bitince silinir.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("slice-rustmap-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn open(&self, synth: &Synth) -> RustMap {
        let file = self.0.join("dunya.map");
        fs::write(&file, synth.file()).unwrap();
        RustMap::open(file, self.0.join("karo")).unwrap()
    }

    fn tiles(&self) -> Vec<PathBuf> {
        let maps = fs::read_dir(self.0.join("karo")).unwrap().flatten();
        let maps = maps.filter(|m| m.path().is_dir());
        maps.flat_map(|m| fs::read_dir(m.path()).unwrap().flatten().map(|f| f.path()))
            .collect()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Picture(Vec<u8>);

impl Picture {
    fn new(png: &[u8]) -> Self {
        let mut reader = png::Decoder::new(std::io::Cursor::new(png))
            .read_info()
            .unwrap();
        let info = reader.info();
        assert_eq!((info.width, info.height), (512, 512));
        assert_eq!(info.color_type, png::ColorType::Rgb);
        let mut pixels = vec![0; 512 * 512 * 3];
        reader.next_frame(&mut pixels).unwrap();
        Self(pixels)
    }

    fn at(&self, x: usize, y: usize) -> [i32; 3] {
        let at = (y * 512 + x) * 3;
        [0, 1, 2].map(|i| i32::from(self.0[at + i]))
    }

    fn mean(&self) -> [i32; 3] {
        [0, 1, 2].map(|i| {
            let sum: i32 = self
                .0
                .iter()
                .skip(i)
                .step_by(3)
                .map(|v| i32::from(*v))
                .sum();
            sum / (512 * 512)
        })
    }
}

#[test]
fn north_is_up_and_sea_goes_on() {
    let folder = Folder::new("yon");
    let map = folder.open(&Synth::default());
    // Kar kuzeyde: karoda z'nin eksi yanında.
    let snow = Picture::new(&map.tile(0, 0, -2).unwrap()).mean();
    let grass = Picture::new(&map.tile(0, 0, 1).unwrap()).mean();
    assert!(snow.iter().all(|v| *v > 170), "{snow:?}");
    assert!(grass[1] > grass[2] + 25 && grass[1] < 160, "{grass:?}");
    // Dünya ±512 metre; deniz 500 metreden fazla dışarıda sürer.
    let [x0, z0, x1, z1] = map.area();
    assert!(x0 <= -1012 && z0 <= -1012 && x1 >= 1012 && z1 >= 1012);
    for (x, z) in [
        (x0 / 128, 0),
        (x1 / 128 - 1, 3),
        (0, z0 / 128),
        (2, z1 / 128 - 1),
    ] {
        let sea = Picture::new(&map.tile(0, x, z).unwrap()).mean();
        assert!(sea[2] > sea[0] + 30, "{x} {z} {sea:?}");
    }
    assert!(map.tile(0, x0 / 128 - 1, 0).is_none());
    assert!(map.tile(0, 0, z1 / 128).is_none());
}

#[test]
fn a_pit_below_the_sea_is_dry() {
    let folder = Folder::new("cukur");
    let map = folder.open(&Synth::default());
    // Çukur (-200, kuzey 100)'de; karo batıda -256..-128, kuzeyde 0..128.
    let picture = Picture::new(&map.tile(0, -2, -1).unwrap());
    let pixel = picture.at((256 - 200) * 4, (128 - 100) * 4);
    assert!(pixel[1] > pixel[2] + 10, "{pixel:?}");
    let piece = map.far(-2, -1).unwrap();
    assert!(piece.clear.is_empty());
}

#[test]
fn every_zoom_covers_the_map() {
    let folder = Folder::new("zoom");
    let map = folder.open(&Synth::default());
    let last = map.max_zoom();
    for zoom in 0..=last {
        assert!(map.tile(zoom, 0, 0).is_some());
        assert!(map.tile(zoom, -1, -1).is_some());
    }
    // En uzakta dört karo yeter.
    assert!(map.tile(last, 1, 0).is_none() && map.tile(last, -2, 0).is_none());
    assert!(map.tile(last + 1, 0, 0).is_none());
    assert!(map.tile(200, i32::MAX, i32::MIN).is_none());
    assert!(map.tile(0, i32::MAX, i32::MIN).is_none());
}

#[test]
fn neighbours_meet_without_a_seam() {
    let folder = Folder::new("dikis");
    let map = folder.open(&Synth::default());
    for zoom in [0, 1, 3] {
        let [left, right] = [-1, 0].map(|x| Picture::new(&map.tile(zoom, x, -1).unwrap()));
        let apart = |a: [i32; 3], b: [i32; 3]| -> i64 {
            (0..3).map(|i| i64::from((a[i] - b[i]).abs())).sum()
        };
        // Sınırın iki yanı, karonun içindeki komşu sütunlardan daha farklı olmamalı.
        let border: i64 = (0..512)
            .map(|y| apart(left.at(511, y), right.at(0, y)))
            .sum();
        let inner: i64 = (0..512)
            .map(|y| apart(right.at(1, y), right.at(2, y)))
            .sum();
        assert!(border < inner * 2 + 1500, "{zoom}: {border} {inner}");
    }
}

#[test]
fn cache_is_used_repaired_and_cleaned() {
    let folder = Folder::new("onbellek");
    let map = folder.open(&Synth::default());
    let first = map.tile(1, 0, 0).unwrap();
    let [path] = &folder.tiles()[..] else {
        panic!("tek karo olmalı");
    };
    // Yarım kalmış dosya yeniden çizilir.
    fs::write(path, &first[..first.len() / 2]).unwrap();
    assert_eq!(map.tile(1, 0, 0).unwrap(), first);
    assert_eq!(fs::read(path).unwrap(), first);
    // Başka harita eskisinin karolarını siler, başkasının dosyasına dokunmaz.
    let other = folder.0.join("karo").join("baska");
    fs::create_dir_all(&other).unwrap();
    let larger = Synth {
        size: 2048,
        ..Synth::default()
    };
    let map = folder.open(&larger);
    assert_eq!(folder.tiles().len(), 0);
    assert!(other.is_dir());
    assert_ne!(map.tile(1, 0, 0).unwrap(), first);
}

#[test]
fn bare_ground_is_the_same_place() {
    let folder = Folder::new("zemin");
    let map = folder.open(&Synth::default());
    // Bu haritada orman ve kaya yok: iki karo yalnızca adıyla ayrılır.
    assert_eq!(map.ground(0, 0), map.tile(0, 0, 0));
    assert_eq!(folder.tiles().len(), 2);
    assert!(map.ground(400, 0).is_none());
}

#[test]
fn threads_can_share_it() {
    let folder = Folder::new("kanal");
    let map = folder.open(&Synth::default());
    std::thread::scope(|scope| {
        for x in -2..2 {
            let map = &map;
            scope.spawn(move || assert!(map.tile(0, x / 2, 0).is_some()));
        }
    });
}

#[test]
fn missing_file_is_an_error() {
    let folder = Folder::new("yok");
    let map = RustMap::open(folder.0.join("yok.map"), folder.0.join("karo"));
    assert!(matches!(map, Err(Error::Io(_))));
    assert!(!folder.0.join("karo").exists());
}

#[test]
fn building_is_closed_near_monuments_and_on_roads() {
    let folder = Folder::new("yasak");
    let map = folder.open(&Synth::default());
    assert!(map.no_build_complete());
    // Zoom 2'de piksel bir metredir; karonun köşesi (-512, -512).
    let closed = |map: &RustMap, east: i32, north: i32| {
        let (x, z) = (east, -north);
        let Some(png) = map.no_build(2, x.div_euclid(512), z.div_euclid(512)) else {
            return false;
        };
        let mut reader = png::Decoder::new(std::io::Cursor::new(png))
            .read_info()
            .unwrap();
        assert_eq!(reader.info().color_type, png::ColorType::Rgba);
        let mut pixels = vec![0; 512 * 512 * 4];
        reader.next_frame(&mut pixels).unwrap();
        let at = z.rem_euclid(512) * 512 + x.rem_euclid(512);
        pixels[at as usize * 4 + 3] > 0
    };
    // İskele doğu 100, kuzey -40'ta; arazi ondan ~25 metre yüksek.
    assert!(closed(&map, 100, -40) && closed(&map, 100, 140) && closed(&map, -80, -40));
    assert!(!closed(&map, 100, 175) && !closed(&map, -130, -40));
    // Kürenin dışındaki yol; hemen yanı serbest.
    assert!(closed(&map, -130, -60) && !closed(&map, -130, -80));
    // Açık denizde ve alanın dışında katman yoktur.
    assert!(map.no_build(0, 7, 7).is_none());
    assert!(map.no_build(0, 400, 0).is_none() && map.no_build(99, 0, 0).is_none());
    // Tanınmayan önemli yer söylenir.
    let folder = Folder::new("yabanci");
    let strange = Synth {
        monument: 12345,
        ..Synth::default()
    };
    let map = folder.open(&strange);
    assert!(!map.no_build_complete());
    assert!(!closed(&map, 100, 140));
}
