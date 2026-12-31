mod synth;

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::SystemTime;

use slice_mcmap::{
    Atlas, BlockChange, Error, Guess, GuessColumn, MAX_ZOOM, Map, Piece, Place, VOID, World,
    guess_far, guess_near, guess_tile,
};
use slice_proto::solid::Vertex;
use synth::{Format, Synth};

/// Test bitince silinen klasör. İçinde `dunya` ve `onbellek`.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let count = COUNT.fetch_add(1, Ordering::Relaxed);
        let name = format!("mcmap-test-{}-{count}", std::process::id());
        let folder = Self(std::env::temp_dir().join(name));
        std::fs::create_dir_all(folder.world()).unwrap();
        folder
    }
    fn world(&self) -> PathBuf {
        self.0.join("dunya")
    }
    fn cache(&self) -> PathBuf {
        self.0.join("onbellek")
    }
    fn region(&self, dimension: &str) -> PathBuf {
        let dimensions = self.world().join("dimensions/minecraft");
        dimensions.join(dimension).join("region")
    }
    fn open(&self) -> Map {
        Map::open(self.world(), self.cache()).unwrap()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Düz çim; `x` ve `z` chunk aralığı.
fn flat(x: std::ops::Range<i32>, z: std::ops::Range<i32>) -> Synth {
    let mut w = Synth::new();
    for bz in z.start * 16..z.end * 16 {
        for bx in x.start * 16..x.end * 16 {
            w.column(bx, bz, 60, 63, "dirt");
            w.set(bx, 63, bz, "grass_block[snowy=false]");
        }
    }
    w
}

struct Image(Vec<u8>);

impl Image {
    fn open(png: &[u8]) -> Self {
        let mut decoder = png::Decoder::new(std::io::Cursor::new(png));
        decoder.set_transformations(png::Transformations::ALPHA);
        let mut reader = decoder.read_info().unwrap();
        assert_eq!((reader.info().width, reader.info().height), (512, 512));
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        reader.next_frame(&mut pixels).unwrap();
        Self(pixels)
    }
    fn at(&self, x: usize, z: usize) -> [u8; 4] {
        let at = (z * 512 + x) * 4;
        self.0[at..at + 4].try_into().unwrap()
    }
    /// Karo içi bloğun ortasındaki piksel.
    fn block(&self, x: usize, z: usize) -> [u8; 4] {
        self.at(x * 4 + 2, z * 4 + 2)
    }
}

fn tile(map: &Map, zoom: u8, x: i32, z: i32) -> Image {
    Image::open(&map.tile(World::Overworld, zoom, x, z).expect("karo var"))
}

fn is_red([r, g, b, a]: [u8; 4]) -> bool {
    a == 255 && r > 90 && g < 90 && b < 90
}

fn is_green([r, g, b, a]: [u8; 4]) -> bool {
    a == 255 && g > r && g > b
}

#[test]
fn every_chunk_format_looks_the_same() {
    let mut w = flat(0..2, 0..2);
    w.set(3, 64, 3, "wheat[age=7]");
    w.set(9, 64, 9, "oak_stairs[facing=east,half=bottom]");
    for z in 16..32 {
        w.biome(20, z, "swamp");
        w.set(5, 63, z, "water[level=0]");
    }
    // 16'dan uzun palet: dizinler dört bitten geniş ve kelimeye tam sığmıyor.
    let dyes = "white orange magenta light_blue yellow lime pink gray light_gray cyan purple \
                blue brown green red black";
    for (i, dye) in dyes.split(' ').enumerate() {
        w.set(i as i32, 63, 12, &format!("{dye}_wool"));
        w.set(i as i32, 63, 13, &format!("{dye}_concrete"));
    }
    let formats = [Format::New, Format::Old, Format::Level, Format::Spanning];
    let images = formats.map(|format| {
        let folder = Folder::new();
        w.write(&folder.region("overworld"), format);
        tile(&folder.open(), 0, 0, 0)
    });
    for (i, image) in images.iter().enumerate() {
        assert!(image.0 == images[0].0, "biçim {i}");
    }

    // Güncellenmiş dünya: her chunk başka biçimde.
    let folder = Folder::new();
    let mixed = |(x, z)| formats[(x + z * 2) as usize];
    w.write_mixed(&folder.region("overworld"), mixed);
    assert!(tile(&folder.open(), 0, 0, 0).0 == images[0].0);
    assert!(is_red(images[0].block(14, 12)));
    assert!(is_green(images[0].block(2, 2)));
    assert_ne!(
        images[0].block(22, 20),
        images[0].block(12, 20),
        "biyom rengi"
    );
    assert_eq!(images[0].block(40, 40), [0; 4], "olmayan chunk saydam");
}

#[test]
fn negative_coordinates() {
    let folder = Folder::new();
    let mut w = flat(-9..1, -9..1);
    w.set(-1, 63, -1, "red_wool");
    w.set(-128, 63, -1, "red_wool");
    w.set(-129, 63, -129, "red_wool");
    w.write(&folder.region("overworld"), Format::New);
    let map = folder.open();
    let near = tile(&map, 0, -1, -1);
    assert!(is_red(near.block(127, 127)));
    assert!(is_red(near.block(0, 127)));
    assert!(is_green(near.block(64, 64)));
    assert!(is_red(tile(&map, 0, -2, -2).block(127, 127)));
    let mut tiles = map.tiles(World::Overworld, 0);
    tiles.sort();
    let expected: Vec<_> = (-2..1).flat_map(|x| (-2..1).map(move |z| (x, z))).collect();
    assert_eq!(tiles, expected);
    assert!(map.tile(World::Overworld, 0, 5, 5).is_none());
    assert!(map.tile(World::Overworld, 0, i32::MIN, i32::MAX).is_none());
    assert!(map.tile(World::Overworld, u8::MAX, 0, 0).is_none());
}

/// Komşu karodaki kule ve fener, karonun ortasındakiyle aynı izi bırakır.
#[test]
fn shadows_and_light_cross_tile_edges() {
    let image = |build: &dyn Fn(&mut Synth)| {
        let folder = Folder::new();
        let mut w = flat(-2..8, -2..8);
        build(&mut w);
        w.write(&folder.region("overworld"), Format::New);
        tile(&folder.open(), 0, 0, 0)
    };
    let plain = image(&|_| {});
    let change = |image: &Image, at: usize, x: usize, z: usize| {
        image.at(x + at, z + at)[0] as i32 - plain.at(x + at, z + at)[0] as i32
    };
    let all = || (0..48).flat_map(|z| (0..48).map(move |x| (x, z)));

    let tower = |at: i32| image(&|w| w.column(at - 1, at - 1, 64, 74, "stone"));
    let (edge, middle) = (tower(0), tower(64));
    let shaded = |image: &Image, at| {
        all()
            .filter(|(x, z)| change(image, at, *x, *z) < 0)
            .collect()
    };
    let expected: Vec<_> = shaded(&middle, 256);
    assert!(expected.len() > 50, "{}", expected.len());
    assert_eq!(shaded(&edge, 0), expected);

    let lantern = |at: i32| image(&|w| w.set(at - 1, 64, at - 1, "lantern[hanging=false]"));
    let (edge, middle) = (lantern(0), lantern(64));
    let light = |image: &Image, at| all().map(|(x, z)| change(image, at, x, z)).sum::<i32>();
    let (edge, middle) = (light(&edge, 0) as f32, light(&middle, 256) as f32);
    assert!(
        middle > 1000.0 && (edge / middle - 1.0).abs() < 0.1,
        "{edge} {middle}"
    );
}

#[test]
fn upper_zooms_shrink_the_lower_ones() {
    let folder = Folder::new();
    let mut w = flat(0..8, 0..8);
    w.column(20, 20, 64, 70, "red_wool");
    w.set(300, 63, 300, "white_wool");
    w.write(&folder.region("overworld"), Format::New);
    let map = folder.open();
    // Üsttekini önce iste: alttakiler kendiliğinden çizilir.
    let (up, down) = (tile(&map, 1, 0, 0), tile(&map, 0, 0, 0));
    for z in 0..256 {
        for x in 0..256 {
            let four = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(i, j)| down.at(x * 2 + i, z * 2 + j));
            let mean = |c: usize| (four.iter().map(|p| p[c] as u32).sum::<u32>() / 4) as u8;
            assert_eq!(up.at(x, z), [mean(0), mean(1), mean(2), 255]);
        }
    }
    assert_eq!(up.at(300, 100), [0; 4]);
    assert_eq!(map.tiles(World::Overworld, 2), [(0, 0)]);
    let far = tile(&map, MAX_ZOOM, 0, 0);
    assert!(is_green(far.at(0, 0)));
    assert_eq!(far.at(100, 100), [0; 4]);
}

fn changed(map: &Map) -> BTreeMap<u8, Vec<(i32, i32)>> {
    let mut zooms: BTreeMap<u8, Vec<_>> = BTreeMap::new();
    for tile in map.refresh() {
        assert_eq!(tile.world, World::Overworld);
        zooms.entry(tile.zoom).or_default().push((tile.x, tile.z));
    }
    zooms.values_mut().for_each(|tiles| tiles.sort());
    zooms
}

#[test]
fn only_changed_tiles_are_renewed() {
    let folder = Folder::new();
    let region = folder.region("overworld");
    let mut w = flat(-8..24, 0..8);
    w.write(&region, Format::New);
    let map = folder.open();
    assert!(map.refresh().is_empty());
    let drawn = |x| std::fs::metadata(folder.cache().join(format!("overworld/0/{x}.0.karo")));
    let time = |x| drawn(x).unwrap().modified().unwrap();
    for x in -1..3 {
        tile(&map, 0, x, 0);
    }
    let up = tile(&map, 1, 0, 0);
    let before: Vec<SystemTime> = (-1..3).map(time).collect();

    // Ortadaki chunk yalnızca kendi karosunu ve üstlerini etkiler.
    w.set(200, 63, 60, "red_wool");
    w.save(12, 3);
    w.write(&region, Format::New);
    let zooms = changed(&map);
    assert_eq!(zooms[&0], [(1, 0)]);
    assert!((1..=MAX_ZOOM).all(|zoom| zooms[&zoom] == [(0, 0)]));
    assert!(map.refresh().is_empty());
    assert!(is_red(tile(&map, 0, 1, 0).block(72, 60)));
    assert!(tile(&map, 1, 0, 0).0 != up.0);
    for x in [-1, 0, 2] {
        tile(&map, 0, x, 0);
        assert_eq!(time(x), before[(x + 1) as usize], "karo {x} boşuna çizildi");
    }

    // Kenardaki chunk komşunun gölgesini de değiştirebilir.
    w.column(127, 40, 64, 70, "stone");
    w.save(7, 2);
    w.write(&region, Format::New);
    assert_eq!(changed(&map)[&0], [(0, 0), (1, 0)]);

    // Otomatik kayıt: damga ilerledi, görünen bir şey değişmedi.
    tile(&map, 0, 0, 0);
    w.set(5, 61, 5, "diamond_ore");
    w.save(0, 0);
    w.write(&region, Format::New);
    assert!(map.refresh().is_empty());

    // Yeni bölge ve silinen bölge.
    flat(40..41, 4..5).write(&region, Format::New);
    assert_eq!(changed(&map)[&0], [(5, 0)]);
    std::fs::remove_file(region.join("r.1.0.mca")).unwrap();
    assert_eq!(changed(&map)[&0], [(5, 0)]);
    assert!(map.tile(World::Overworld, 0, 5, 0).is_none());
}

#[test]
fn cache_survives_a_restart_but_not_a_changed_world() {
    let folder = Folder::new();
    let region = folder.region("overworld");
    let mut w = flat(0..8, 0..8);
    w.write(&region, Format::New);
    let first = folder.open().tile(World::Overworld, 0, 0, 0).unwrap();
    let file = folder.cache().join("overworld/0/0.0.karo");
    let time = || std::fs::metadata(&file).unwrap().modified().unwrap();
    let drawn = time();
    let map = folder.open();
    assert!(map.tile(World::Overworld, 0, 0, 0).unwrap() == first);
    assert_eq!(time(), drawn);
    drop(map);

    // Yarım kalmış önbellek dosyası kullanılmaz.
    let bytes = std::fs::read(&file).unwrap();
    std::fs::write(&file, &bytes[..bytes.len() / 2]).unwrap();
    assert!(folder.open().tile(World::Overworld, 0, 0, 0).unwrap() == first);

    // Servis kapalıyken değişen dünya.
    w.set(64, 63, 64, "red_wool");
    w.save(4, 4);
    w.write(&region, Format::New);
    assert!(is_red(tile(&folder.open(), 0, 0, 0).block(64, 64)));
}

/// Başlıktan chunk'ın bölge dosyasındaki yeri.
fn chunk_start(file: &[u8], x: usize, z: usize) -> usize {
    let at = (z * 32 + x) * 4;
    u32::from_be_bytes([0, file[at], file[at + 1], file[at + 2]]) as usize * 4096
}

#[test]
fn broken_chunks_leave_a_hole_and_nothing_else() {
    type Break = fn(&mut Vec<u8>);
    let breaks: [(&str, Break); 7] = [
        ("çöp veri", |file| {
            let at = chunk_start(file, 1, 1);
            file[at + 5..at + 300].fill(0xa5);
        }),
        ("dev uzunluk", |file| {
            let at = chunk_start(file, 1, 1);
            file[at..at + 4].fill(0xff);
        }),
        ("sıfır uzunluk", |file| {
            let at = chunk_start(file, 1, 1);
            file[at..at + 4].fill(0);
        }),
        ("bilinmeyen sıkıştırma", |file| {
            let at = chunk_start(file, 1, 1);
            file[at + 4] = 99;
        }),
        ("dosyanın dışı", |file| {
            let at = (32 + 1) * 4;
            file[at..at + 3].copy_from_slice(&[0xff, 0xff, 0xff]);
        }),
        ("başlığın içi", |file| {
            let at = (32 + 1) * 4;
            file[at..at + 3].copy_from_slice(&[0, 0, 1]);
        }),
        ("başka chunk'ın verisi", |file| {
            let (from, to) = (2 * 4, (32 + 1) * 4);
            file.copy_within(from..from + 4, to);
        }),
    ];
    let w = flat(0..4, 0..4);
    for (name, damage) in breaks {
        let folder = Folder::new();
        w.write(&folder.region("overworld"), Format::New);
        let path = folder.region("overworld").join("r.0.0.mca");
        let mut file = std::fs::read(&path).unwrap();
        damage(&mut file);
        std::fs::write(&path, file).unwrap();
        let image = tile(&folder.open(), 0, 0, 0);
        assert_eq!(image.block(24, 24), [0; 4], "{name}");
        for (x, z) in [(8, 8), (40, 24), (24, 40), (8, 24)] {
            assert!(is_green(image.block(x, z)), "{name}");
        }
    }
}

#[test]
fn half_written_files_do_not_break_the_map() {
    let folder = Folder::new();
    let w = flat(0..4, 0..4);
    let region = folder.region("overworld");
    w.write(&region, Format::New);
    let path = region.join("r.0.0.mca");
    let file = std::fs::read(&path).unwrap();
    for length in [0, 100, 8191] {
        std::fs::write(&path, &file[..length]).unwrap();
        assert!(folder.open().tiles(World::Overworld, 0).is_empty());
    }
    // Son chunk'lar henüz yazılmamış.
    std::fs::write(&path, &file[..file.len() / 2]).unwrap();
    let map = folder.open();
    let image = tile(&map, 0, 0, 0);
    assert!(is_green(image.block(8, 8)));
    assert_eq!(image.block(56, 56), [0; 4]);
}

/// Rastgele bozulan dosya hiçbir zaman panik ettirmez.
#[test]
fn random_damage_never_panics() {
    for format in [
        Format::New,
        Format::Level,
        Format::Spanning,
        Format::Numbers,
    ] {
        damage(format);
    }
}

fn damage(format: Format) {
    let mut w = flat(0..2, 0..1);
    w.set(3, 64, 3, "wheat[age=7]");
    let mut seed = 7u32;
    let mut random = move |limit: usize| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as usize % limit
    };
    // Sıkıştırmasız yaz ki bozulan baytlar NBT okuyucusuna ulaşsın.
    let mut clean = vec![0u8; 8192];
    for x in 0..2 {
        let nbt = w.nbt((x, 0), format);
        let first = clean.len() / 4096;
        clean.extend((nbt.len() as u32 + 1).to_be_bytes());
        clean.push(3);
        clean.extend(nbt);
        clean.resize(clean.len().div_ceil(4096) * 4096, 0);
        let sectors = clean.len() / 4096 - first;
        let at = x as usize * 4;
        clean[at + 2] = first as u8;
        clean[at + 3] = sectors as u8;
    }
    let folder = Folder::new();
    std::fs::create_dir_all(folder.region("overworld")).unwrap();
    let path = folder.region("overworld").join("r.0.0.mca");
    std::fs::write(&path, &clean).unwrap();
    assert!(is_green(tile(&folder.open(), 0, 0, 0).block(20, 8)));
    for round in 0..150 {
        let mut file = clean.clone();
        for _ in 0..1 + round % 12 {
            // Yarısı başlıkta ve chunk'ların başındaki yapıda.
            let area = if random(2) == 0 {
                300
            } else {
                file.len() - 8192
            };
            let at = 8192 + random(area);
            file[at] = random(256) as u8;
        }
        file[random(8)] ^= (random(8) == 0) as u8 * 3;
        std::fs::write(&path, file).unwrap();
        let _ = std::fs::remove_dir_all(folder.cache());
        let map = folder.open();
        map.tile(World::Overworld, 0, 0, 0);
        map.solid(World::Overworld, 0, 0);
        map.places(World::Overworld);
    }
}

#[test]
fn oversized_chunks_live_in_their_own_file() {
    let folder = Folder::new();
    let region = folder.region("overworld");
    flat(-1..1, 0..1).write(&region, Format::New);
    let path = region.join("r.-1.0.mca");
    let mut file = std::fs::read(&path).unwrap();
    let at = chunk_start(&file, 31, 0);
    let length = u32::from_be_bytes(file[at..at + 4].try_into().unwrap()) as usize;
    std::fs::write(region.join("c.-1.0.mcc"), &file[at + 5..at + 4 + length]).unwrap();
    file[at..at + 5].copy_from_slice(&[0, 0, 0, 1, 0x82]);
    file[at + 5..].fill(0);
    std::fs::write(&path, file).unwrap();
    assert!(is_green(tile(&folder.open(), 0, -1, 0).block(120, 8)));
}

#[test]
fn unfinished_chunks_stay_clear() {
    for format in [Format::New, Format::Level, Format::Numbers] {
        let folder = Folder::new();
        let mut w = flat(0..2, 0..1);
        w.proto.push((1, 0));
        w.write(&folder.region("overworld"), format);
        let image = tile(&folder.open(), 0, 0, 0);
        assert!(is_green(image.block(8, 8)));
        assert_eq!(image.block(24, 8), [0; 4]);
    }
}

#[test]
fn old_nether_and_scenes() {
    let mut w = Synth::new();
    for (x, z) in (0..256).map(|i| (i % 16, i / 16)) {
        w.column(x, z, 0, 40, "netherrack");
        w.set(x, 40, z, "warped_nylium");
        w.column(x, z, 90, 128, "netherrack");
    }
    let [old, new] = [
        ("DIM-1/region", Format::Level),
        ("dimensions/minecraft/the_nether/region", Format::New),
    ]
    .map(|(dir, format)| {
        let folder = Folder::new();
        w.write(&folder.world().join(dir), format);
        let changes = [change(4, 60, 4, Some("gold_block"))];
        let map = folder.open();
        let scene = map
            .scene(World::Nether, [0, 0, 16, 16], 4, &changes)
            .unwrap();
        (map.tile(World::Nether, 0, 0, 0).unwrap(), scene)
    });
    assert!(old == new);
}

/// Dosya, bakıldığı saat adımında bir daha yazılınca zamanı da boyu da aynı kalabilir.
#[test]
fn a_second_write_in_the_same_instant_is_seen() {
    let folder = Folder::new();
    let region = folder.region("overworld");
    let mut w = flat(0..1, 0..1);
    w.write(&region, Format::New);
    let map = folder.open();
    let file = region.join("r.0.0.mca");
    let seen = std::fs::metadata(&file).unwrap();
    w.set(4, 63, 4, "gold_block");
    w.save(0, 0);
    w.write(&region, Format::New);
    let again = std::fs::File::options().write(true).open(&file).unwrap();
    again.set_modified(seen.modified().unwrap()).unwrap();
    assert_eq!(again.metadata().unwrap().len(), seen.len());
    assert!(!map.refresh().is_empty());
    assert!(map.refresh().is_empty());
}

/// Tür değişince (Paper → Fabric) iki klasör de kalır; oyunun son yazdığı geçerlidir.
#[test]
fn the_folder_in_use_wins() {
    let folder = Folder::new();
    let paper = folder.0.join("dunya_nether/DIM-1/region");
    let vanilla = folder.world().join("DIM-1/region");
    let shown = |map: &Map| map.tiles(World::Nether, 0);
    let age = |dir: &Path, seconds: u64| {
        for file in std::fs::read_dir(dir).unwrap() {
            let file = std::fs::File::options()
                .write(true)
                .open(file.unwrap().path());
            let time = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(seconds);
            file.unwrap().set_modified(time).unwrap();
        }
    };
    flat(0..1, 0..1).write(&paper, Format::Level);
    // Bölgesi olmayan klasör dolu olanı gizlemesin.
    std::fs::create_dir_all(&vanilla).unwrap();
    std::fs::create_dir_all(folder.region("the_nether")).unwrap();
    let map = folder.open();
    assert_eq!(shown(&map), [(0, 0)]);

    flat(16..17, 0..1).write(&vanilla, Format::Level);
    age(&paper, 2000);
    age(&vanilla, 1000);
    map.refresh();
    assert_eq!(shown(&map), [(0, 0)]);
    age(&vanilla, 3000);
    map.refresh();
    assert_eq!(shown(&map), [(2, 0)]);

    // 26.1'e yükseltilince yeni düzen her zaman önce gelir.
    flat(32..33, 0..1).write(&folder.region("the_nether"), Format::New);
    age(&folder.region("the_nether"), 10);
    map.refresh();
    assert_eq!(shown(&map), [(4, 0)]);
}

#[test]
fn mod_dimensions_are_found() {
    let folder = Folder::new();
    let root = folder.world().join("dimensions");
    for name in [
        "aether/the_aether",
        "mod/deep/dark",
        "minecraft/overworld",
        "mod/empty",
    ] {
        std::fs::create_dir_all(root.join(name).join("region")).unwrap();
    }
    for name in ["aether/the_aether", "mod/deep/dark", "minecraft/overworld"] {
        std::fs::write(root.join(name).join("region/r.0.0.mca"), []).unwrap();
    }
    std::fs::write(root.join("not.txt"), []).unwrap();
    let found = slice_mcmap::mod_dimensions(&folder.world());
    let ids: Vec<&str> = found.iter().map(|(id, _)| &**id).collect();
    assert_eq!(ids, ["aether:the_aether", "mod:deep/dark"]);
    assert_eq!(found[1].1, root.join("mod/deep/dark/region"));
    assert!(slice_mcmap::mod_dimensions(&folder.0.join("yok")).is_empty());
}

#[test]
fn nether_is_seen_from_below_its_roof() {
    let folder = Folder::new();
    let mut w = Synth::new();
    for z in 0..16 {
        for x in 0..16 {
            w.column(x, z, 0, 40, "netherrack");
            w.column(x, z, 90, 128, "netherrack");
            // Tavanın içindeki küçük oyuk asıl mağarayı gizlemesin.
            w.column(x, z, 100, 103, "air");
            w.set(x, 127, z, "bedrock");
            w.set(x, 40, z, "warped_nylium");
        }
    }
    w.column(8, 8, 0, 127, "netherrack");
    w.write(&folder.region("the_nether"), Format::New);
    let map = folder.open();
    let image = Image::open(&map.tile(World::Nether, 0, 0, 0).unwrap());
    let [r, g, b, _] = image.block(4, 4);
    assert!(g > r && b > r, "warped_nylium görünmeli");
    let [r, g, _, a] = image.block(8, 8);
    assert!(a == 255 && r > g && r < 90, "kaya sütunu koyu");
    assert!(map.tile(World::Overworld, 0, 0, 0).is_none());
}

#[test]
fn the_void_is_clear_in_the_end() {
    let folder = Folder::new();
    let mut w = Synth::new();
    w.set(3, 50, 3, "end_stone");
    w.write(&folder.region("the_end"), Format::New);
    let image = Image::open(&folder.open().tile(World::End, 0, 0, 0).unwrap());
    assert_eq!(image.block(3, 3)[3], 255);
    assert_eq!(image.block(4, 3), [0; 4]);
}

#[test]
fn older_folder_layouts() {
    let w = flat(0..1, 0..1);
    // Vanilla.
    let folder = Folder::new();
    w.write(&folder.world().join("region"), Format::Old);
    w.write(&folder.world().join("DIM-1/region"), Format::Old);
    let map = folder.open();
    assert!(map.tile(World::Overworld, 0, 0, 0).is_some());
    assert!(map.tile(World::Nether, 0, 0, 0).is_some());
    assert!(map.tile(World::End, 0, 0, 0).is_none());

    // 26.1 öncesi Paper, sonra açıkken yükseltme.
    let folder = Folder::new();
    let old = folder.0.join("dunya_the_end/DIM1/region");
    w.write(&old, Format::Old);
    let map = folder.open();
    assert!(map.tile(World::End, 0, 0, 0).is_some());
    std::fs::remove_dir_all(&old).unwrap();
    flat(8..9, 0..1).write(&folder.region("the_end"), Format::New);
    map.refresh();
    assert!(map.tile(World::End, 0, 0, 0).is_none());
    assert!(map.tile(World::End, 0, 1, 0).is_some());
}

fn listing(dir: &Path, into: &mut Vec<(PathBuf, u64, SystemTime)>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let meta = entry.metadata().unwrap();
        into.push((entry.path(), meta.len(), meta.modified().unwrap()));
        if meta.is_dir() {
            listing(&entry.path(), into);
        }
    }
    into.sort();
}

#[test]
fn the_world_folder_is_never_written() {
    let folder = Folder::new();
    flat(0..1, 0..1).write(&folder.region("overworld"), Format::New);
    let (mut before, mut after) = (Vec::new(), Vec::new());
    listing(&folder.world(), &mut before);
    for inside in ["", "harita", "a/../b/harita"] {
        let result = Map::open(folder.world(), folder.world().join(inside));
        assert!(matches!(result, Err(Error::CacheInWorld(_))), "{inside}");
    }
    let map = folder.open();
    tile(&map, 3, 0, 0);
    map.refresh();
    listing(&folder.world(), &mut after);
    assert_eq!(before, after);
    let missing = Map::open(folder.0.join("yok"), folder.cache());
    assert!(matches!(missing, Err(Error::NoWorld(_))));
}

#[test]
fn many_threads_at_once() {
    let folder = Folder::new();
    let region = folder.region("overworld");
    let mut w = flat(-8..8, -8..8);
    w.write(&region, Format::New);
    let map = folder.open();
    let ask = |busy: &mut dyn FnMut()| {
        std::thread::scope(|scope| {
            let threads: Vec<_> = (0..8)
                .map(|i| {
                    let map = &map;
                    scope.spawn(move || {
                        if i % 4 == 3 {
                            map.refresh();
                        }
                        map.tile(World::Overworld, (i % 3) as u8, -1, -1).unwrap()
                    })
                })
                .collect();
            busy();
            let pngs = threads.into_iter().map(|t| t.join().unwrap());
            pngs.collect::<HashSet<_>>()
        })
    };
    // Dünya yazılırken: eski ya da yeni hâl gelebilir ama her sonuç bütün bir resimdir.
    let mut round = 0;
    let pngs = ask(&mut || {
        while round < 3 {
            w.set(-5, 63, round, "red_wool");
            w.save(-1, 0);
            w.write(&region, Format::New);
            map.refresh();
            round += 1;
        }
    });
    pngs.iter().for_each(|png| drop(Image::open(png)));
    // Dünya durunca herkes aynı resmi alır.
    map.refresh();
    let _ = std::fs::remove_dir_all(folder.cache());
    assert_eq!(ask(&mut || {}).len(), 3, "her zoom için tek sonuç");
    map.refresh();
    assert!(is_red(tile(&map, 0, -1, 0).block(123, 2)));
}

// ---- Sahne ----

fn change(x: i32, y: i32, z: i32, block: Option<&str>) -> BlockChange {
    let block = block.map(|name| format!("minecraft:{name}"));
    BlockChange { x, y, z, block }
}

fn sized(png: &[u8]) -> (u32, u32, Vec<u8>) {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(png));
    decoder.set_transformations(png::Transformations::ALPHA);
    let mut reader = decoder.read_info().unwrap();
    let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
    reader.next_frame(&mut pixels).unwrap();
    (reader.info().width, reader.info().height, pixels)
}

/// `before` + `changes` sahnesi, değişikliklerin gerçekten yazıldığı dünyanın sahnesiyle aynı olmalı.
fn same_as_written(
    world: World,
    before: &Synth,
    changes: &[BlockChange],
    after: &Synth,
    area: [i32; 4],
) {
    let dimension = match world {
        World::Nether => "the_nether",
        _ => "overworld",
    };
    let [old, new] = [before, after].map(|w| {
        let folder = Folder::new();
        w.write(&folder.region(dimension), Format::New);
        folder
    });
    let plain = old.open().scene(world, area, 4, &[]).unwrap();
    let changed = old.open().scene(world, area, 4, changes).unwrap();
    let written = new.open().scene(world, area, 4, &[]).unwrap();
    assert!(
        changed == written,
        "değişiklik diske yazılmış gibi görünmeli"
    );
    assert!(changed != plain, "değişiklik hiç görünmüyor");
}

/// `w`'ye uygulanan her değişikliği listeye de yazar.
fn apply(w: &mut Synth, changes: &[BlockChange]) {
    for c in changes {
        let block = c.block.as_deref().unwrap_or("minecraft:air");
        w.set(c.x, c.y, c.z, block.strip_prefix("minecraft:").unwrap());
    }
}

/// Chunk ve bölge sınırının iki yanında, eksi konumda bir oda; `roof` ise çatılı.
fn hut(w: &mut Synth, roof: bool) {
    for z in -5..5 {
        for x in -5..5 {
            w.set(x, 63, z, "birch_planks");
            if x == -5 || z == -5 || x == 4 || z == 4 {
                w.column(x, z, 64, 68, "oak_planks");
            }
            if roof {
                w.set(x, 68, z, "oak_stairs[facing=south,half=bottom]");
            }
        }
    }
    w.set(1, 64, 1, "red_bed[part=head]");
}

fn roof(block: Option<&str>) -> Vec<BlockChange> {
    let cells = (-5..5).flat_map(|z| (-5..5).map(move |x| (x, z)));
    cells.map(|(x, z)| change(x, 68, z, block)).collect()
}

#[test]
fn a_roof_can_be_put_back_and_taken_off() {
    let (mut open, mut closed) = (flat(-3..3, -3..3), flat(-3..3, -3..3));
    hut(&mut open, false);
    hut(&mut closed, true);
    let area = [-20, -13, 19, 14];
    let stairs = Some("oak_stairs[facing=south,half=bottom]");
    same_as_written(World::Overworld, &open, &roof(stairs), &closed, area);
    same_as_written(World::Overworld, &closed, &roof(None), &open, area);

    // Yatak yalnızca çatısızken görünür.
    let folder = Folder::new();
    closed.write(&folder.region("overworld"), Format::New);
    let frames = [vec![], roof(None)];
    let pngs = folder
        .open()
        .scenes(World::Overworld, area, 4, &frames)
        .unwrap();
    let bed = |png: &Vec<u8>| {
        let (width, height, pixels) = sized(png);
        assert_eq!((width, height), (39 * 4, 27 * 4));
        let at = ((1 + 13) * 4 + 2) * width as usize + (1 + 20) * 4 + 2;
        is_red(pixels[at * 4..at * 4 + 4].try_into().unwrap())
    };
    assert_eq!([bed(&pngs[0]), bed(&pngs[1])], [false, true]);
}

#[test]
fn a_crater_across_chunk_and_region_edges() {
    let mut before = flat(-4..4, -4..4);
    hut(&mut before, true);
    let mut crater = Vec::new();
    for x in -8..=8i32 {
        for z in -8..=8i32 {
            for y in 60..=68i32 {
                if x * x + z * z + (y - 65) * (y - 65) < 60 {
                    crater.push(change(x, y, z, None));
                }
            }
        }
    }
    let mut after = flat(-4..4, -4..4);
    hut(&mut after, true);
    apply(&mut after, &crater);
    same_as_written(
        World::Overworld,
        &before,
        &crater,
        &after,
        [-24, -24, 24, 24],
    );
}

#[test]
fn the_last_change_to_a_block_wins() {
    let before = flat(-1..1, -1..1);
    let changes = [
        change(-3, 64, -3, Some("red_wool")),
        change(-3, 64, -3, None),
        change(-3, 64, -3, Some("stone")),
        change(2, 64, 2, Some("red_wool")),
        change(2, 64, 2, None),
        change(2, 63, 2, Some("sand")),
    ];
    let mut after = flat(-1..1, -1..1);
    after.set(-3, 64, -3, "stone");
    after.set(2, 63, 2, "sand");
    same_as_written(
        World::Overworld,
        &before,
        &changes,
        &after,
        [-16, -16, 16, 16],
    );
}

#[test]
fn shadows_come_in_from_outside_the_area() {
    let before = flat(-2..2, -2..2);
    let tower: Vec<_> = (64..74).map(|y| change(-2, y, -2, Some("stone"))).collect();
    let mut after = flat(-2..2, -2..2);
    apply(&mut after, &tower);
    same_as_written(World::Overworld, &before, &tower, &after, [0, 0, 10, 10]);
}

#[test]
fn nether_changes_stay_below_the_roof() {
    let cave = || {
        let mut w = Synth::new();
        for z in -16..16 {
            for x in -16..16 {
                w.column(x, z, 0, 41, "netherrack");
                w.column(x, z, 90, 128, "netherrack");
            }
        }
        w
    };
    let mut changes = Vec::new();
    for z in -4..4 {
        for x in -4..4 {
            changes.push(change(x, 45, z, Some("nether_bricks")));
            changes.push(change(x + 8, 40, z, None));
            // Tavanın içi: görünen yeri değiştirmez.
            changes.push(change(x, 120, z, None));
        }
    }
    let mut after = cave();
    apply(&mut after, &changes);
    same_as_written(World::Nether, &cave(), &changes, &after, [-16, -16, 16, 16]);
}

#[test]
fn blocks_above_the_stored_sections_are_drawn() {
    let folder = Folder::new();
    flat(0..1, 0..1).write(&folder.region("overworld"), Format::New);
    let changes = [
        change(5, 270, 5, Some("red_wool")),
        change(5, i32::MAX, 5, Some("stone")),
        change(5, i32::MIN, 5, None),
        change(i32::MIN, 64, i32::MAX, None),
    ];
    let png = folder
        .open()
        .scene(World::Overworld, [5, 5, 6, 6], 4, &changes)
        .unwrap();
    let (_, _, pixels) = sized(&png);
    assert!(is_red(pixels[..4].try_into().unwrap()));
}

#[test]
fn scenes_match_tiles_and_leave_the_cache_alone() {
    let folder = Folder::new();
    let region = folder.region("overworld");
    let mut w = flat(-2..7, 0..7);
    hut(&mut w, true);
    w.set(40, 64, 40, "lantern[hanging=false]");
    w.write(&region, Format::New);
    let map = folder.open();
    let tile = map.tile(World::Overworld, 0, 0, 0).unwrap();
    let (mut before, mut after) = (Vec::new(), Vec::new());
    listing(&folder.cache(), &mut before);

    let area = [0, 0, 128, 128];
    assert!(map.scene(World::Overworld, area, 4, &[]).unwrap() == tile);
    // Büyütme keskin: her 4×4 piksel, küçüğün tek pikseli.
    let small = sized(&map.scene(World::Overworld, [8, 8, 40, 24], 4, &[]).unwrap());
    let large = sized(
        &map.scene(World::Overworld, [8, 8, 40, 24], 16, &[])
            .unwrap(),
    );
    assert_eq!((large.0, large.1), (32 * 16, 16 * 16));
    for (i, pixel) in large.2.as_chunks::<4>().0.iter().enumerate() {
        let at = (i / 512 / 4) * 128 + i % 512 / 4;
        assert_eq!(pixel, &small.2[at * 4..at * 4 + 4]);
    }

    map.scene(World::Overworld, area, 4, &roof(None)).unwrap();
    listing(&folder.cache(), &mut after);
    assert_eq!(before, after);
    assert!(map.refresh().is_empty());
    assert!(map.tile(World::Overworld, 0, 0, 0).unwrap() == tile);

    // Diskteki değişiklik `refresh` beklemeden görünür.
    w.set(60, 63, 60, "red_wool");
    w.save(3, 3);
    w.write(&region, Format::New);
    let (_, _, pixels) = sized(
        &map.scene(World::Overworld, [60, 60, 61, 61], 4, &[])
            .unwrap(),
    );
    assert!(is_red(pixels[..4].try_into().unwrap()));
}

#[test]
fn scene_limits_and_missing_ground() {
    let folder = Folder::new();
    flat(0..1, 0..1).write(&folder.region("overworld"), Format::New);
    let map = folder.open();
    let scene =
        |area, scale, changes: &[BlockChange]| map.scene(World::Overworld, area, scale, changes);
    let area = [8, 0, 24, 8];
    // Üretilmemiş chunk'a konan blok da görünmez.
    let (_, _, pixels) = sized(&scene(area, 4, &[change(20, 64, 4, Some("stone"))]).unwrap());
    assert_eq!(pixels[2 * 4 + 3], 255);
    assert!((0..32 * 64).all(|i| (pixels[i * 4 + 3] == 255) == (i % 64 < 32)));

    assert!(
        scene([100, 100, 110, 110], 4, &[]).is_none(),
        "hiç chunk yok"
    );
    assert!(map.scene(World::End, area, 4, &[]).is_none());
    for scale in [0, 3, 6, 36, u32::MAX] {
        assert!(scene(area, scale, &[]).is_none(), "ölçek {scale}");
    }
    let edge = i32::MAX;
    for bad in [
        [0, 0, 0, 8],
        [8, 0, 0, 8],
        [0, 0, 257, 8],
        [-edge, 0, edge, 8],
        [0, 0, 256, 256],
    ] {
        assert!(scene(bad, 16, &[]).is_none(), "{bad:?}");
    }
    let many = vec![change(0, 0, 0, None); slice_mcmap::MAX_CHANGES + 1];
    assert!(scene(area, 4, &many).is_none());
    let frames = vec![Vec::new(); slice_mcmap::MAX_FRAMES + 1];
    assert!(map.scenes(World::Overworld, area, 4, &frames).is_none());
    assert_eq!(map.scenes(World::Overworld, area, 4, &[]), Some(Vec::new()));
}

// ---- 3B parça ----

fn solid(w: &Synth, world: World, x: i32, z: i32) -> Option<Piece> {
    let folder = Folder::new();
    let dimension = match world {
        World::Nether => "the_nether",
        _ => "overworld",
    };
    w.write(&folder.region(dimension), Format::New);
    folder.open().solid(world, x, z)
}

fn quads(list: &[Vertex]) -> impl Iterator<Item = &[Vertex; 4]> {
    list.as_chunks::<4>().0.iter()
}

/// Bir dörtgenin kapladığı alan, blok.
fn area(quad: &[Vertex; 4]) -> f32 {
    let side = |a: usize, b: usize| {
        let far = |k: usize| (quad[a].at[k] - quad[b].at[k]) as f32 / 16.0;
        (far(0).powi(2) + far(1).powi(2) + far(2).powi(2)).sqrt()
    };
    side(0, 1) * side(1, 2)
}

/// Yöne göre toplam yüz alanı.
fn faces(list: &[Vertex]) -> [f32; 7] {
    let mut sum = [0.0; 7];
    for quad in quads(list) {
        sum[(quad[0].face & 7) as usize] += area(quad);
    }
    sum
}

#[test]
fn flat_ground_merges_and_hides_its_inside() {
    let piece = solid(&flat(-3..5, -3..5), World::Overworld, 0, 0).unwrap();
    // Komşular var: yalnızca üst yüz, 4×4 bloklar hâlinde.
    assert_eq!(faces(&piece.solid), [0.0, 0.0, 0.0, 1024.0, 0.0, 0.0, 0.0]);
    assert_eq!(quads(&piece.solid).count(), 64);
    assert!(piece.clear.is_empty());
    let v = &piece.solid[0];
    assert_eq!((v.at, v.face, v.light), ([0, 64 * 16, 0], 3 | 3 << 3, 0xf0));
    assert_eq!(Piece::read(&piece.write()), Some(piece));
}

#[test]
fn edges_without_neighbours_are_closed() {
    // Dünya yalnızca bu parça kadar: dört yan, dört blok yüksekliğinde.
    let w = flat(-2..0, -2..0);
    let piece = solid(&w, World::Overworld, -1, -1).unwrap();
    // Zemin havada asılı: altındaki karanlığın kapakları sayılmaz.
    let lit: Vec<Vertex> = piece
        .solid
        .iter()
        .filter(|v| v.tint != [6, 6, 8])
        .copied()
        .collect();
    let [west, east, _, up, north, south, _] = faces(&lit);
    assert_eq!(
        [west, east, up, north, south],
        [128.0, 128.0, 1024.0, 128.0, 128.0]
    );
    assert!(solid(&w, World::Overworld, 0, 0).is_none());
    assert!(solid(&w, World::Overworld, i32::MIN, i32::MAX).is_none());

    // Yarısı olan parça çizilir; olmayan yarı boştur.
    let piece = solid(&flat(1..2, 0..2), World::Overworld, 0, 0).unwrap();
    assert_eq!(faces(&piece.solid)[3], 512.0);
    assert!(piece.solid.iter().all(|v| v.at[0] >= 16 * 16));
}

/// Dolu bir taş kütlesi; `dig` içine boşluk açar.
fn rock(dig: impl Fn(&mut Synth)) -> Piece {
    let mut w = Synth::new();
    for z in -48..80 {
        for x in -48..80 {
            w.column(x, z, 0, 64, "stone");
        }
    }
    dig(&mut w);
    solid(&w, World::Overworld, 0, 0).unwrap()
}

#[test]
fn only_reachable_caves_are_built() {
    let plain = rock(|_| {});
    let sealed = rock(|w| {
        for (x, z) in (5..25).flat_map(|x| (5..25).map(move |z| (x, z))) {
            w.column(x, z, 20, 30, "air");
        }
    });
    assert_eq!(plain, sealed, "kapalı mağara görünmez");

    // Ağzı komşu parçada olan tünel: içi ağızdan 15 blok boyunca örülür, sonrası örülmez.
    let tunnel = rock(|w| {
        w.column(-1, 8, 40, 64, "air");
        (0..32).for_each(|x| w.column(x, 8, 40, 42, "air"));
    });
    let floor: Vec<f32> = quads(&tunnel.solid)
        .filter(|q| q[0].at[1] == 40 * 16 && q[0].face & 7 == 3)
        .map(area)
        .collect();
    let floor = floor.iter().sum::<f32>();
    assert!((12.0..=16.0).contains(&floor), "{floor}");
}

#[test]
fn corners_are_darker_next_to_walls() {
    let mut w = flat(-3..5, -3..5);
    w.column(10, 10, 64, 66, "stone");
    let piece = solid(&w, World::Overworld, 0, 0).unwrap();
    let ground = |x: i16, z: i16| {
        let mut found = quads(&piece.solid).filter(|q| {
            let xs = q.iter().map(|v| v.at[0]);
            let zs = q.iter().map(|v| v.at[2]);
            q[0].face & 7 == 3
                && q[0].at[1] == 64 * 16
                && (xs.clone().min().unwrap(), xs.max().unwrap()) == (x * 16, x * 16 + 16)
                && (zs.clone().min().unwrap(), zs.max().unwrap()) == (z * 16, z * 16 + 16)
        });
        let quad = found.next().expect("duvarın dibindeki yüz birleşmez");
        let mut ao = quad.map(|v| (v.at[0] / 16 - x, v.at[2] / 16 - z, v.face >> 3 & 3));
        ao.sort();
        ao.map(|(_, _, ao)| ao)
    };
    // Direğin batısındaki blok: doğu köşeleri gölgede.
    assert_eq!(ground(9, 10), [3, 3, 2, 2]);
    assert_eq!(ground(9, 9), [3, 3, 3, 2]);
}

#[test]
fn shapes_water_and_plants() {
    let mut w = flat(-3..5, -3..5);
    w.set(4, 64, 4, "stone_slab[type=bottom]");
    w.set(8, 64, 8, "poppy");
    for (x, z) in (12..20).flat_map(|x| (12..20).map(move |z| (x, z))) {
        w.column(x, z, 61, 64, "water[level=0]");
    }
    let piece = solid(&w, World::Overworld, 0, 0).unwrap();
    // Göl: 8×8 yüzey dört dörtgen, blok yüzeyinden iki pay alçak; dibi ve kıyıları katı listede.
    let water: Vec<_> = quads(&piece.clear).collect();
    assert_eq!(water.len(), 4);
    assert!(water.iter().all(|q| q[0].at[1] == 64 * 16 - 2));
    // Yalnızca su işaretlidir.
    assert!(piece.clear.iter().all(|v| v.spare == 1));
    assert!(piece.solid.iter().all(|v| v.spare == 0));
    // Göl dibi de yukarı bakar; basamak altındaki çimi örter, kendi üstünü ekler.
    assert_eq!(faces(&piece.solid)[3], 1024.0);
    let tall = piece.solid.iter().filter(|v| v.at[1] > 64 * 16);
    let (cross, slab): (Vec<&Vertex>, Vec<&Vertex>) = tall.partition(|v| v.face & 7 == 6);
    assert_eq!(cross.len(), 4, "iki levha, tek yüz, üstte ikişer köşe");
    assert!(slab.iter().all(|v| v.at[1] == 64 * 16 + 8));
}

#[test]
fn nether_pieces_have_no_roof() {
    let mut w = Synth::new();
    for z in -48..80 {
        for x in -48..80 {
            w.column(x, z, 0, 40, "netherrack");
            w.column(x, z, 90, 128, "netherrack");
        }
    }
    let piece = solid(&w, World::Nether, 0, 0).unwrap();
    assert_eq!(faces(&piece.solid), [0.0, 0.0, 0.0, 1024.0, 0.0, 0.0, 0.0]);
    assert!(piece.solid.iter().all(|v| v.at[1] == 40 * 16));
}

#[test]
fn old_chunks_build_the_same_piece() {
    let mut w = flat(-3..5, -3..5);
    w.set(3, 64, 3, "oak_stairs[facing=east,half=bottom]");
    w.biome(20, 20, "swamp");
    let pieces = [Format::New, Format::Old, Format::Level, Format::Spanning].map(|format| {
        let folder = Folder::new();
        w.write(&folder.region("overworld"), format);
        folder.open().solid(World::Overworld, 0, 0).unwrap()
    });
    assert!(pieces.iter().all(|piece| *piece == pieces[0]));
}

// ---- Doku klasörü ----

/// Oyununkine benzeyen ama bütünüyle uydurma bir `assets` klasörü.
struct Look(PathBuf);

impl Look {
    fn new(folder: &Folder) -> Self {
        Self(folder.0.join("dokular/assets/minecraft"))
    }

    fn file(&self, path: &str, bytes: &[u8]) {
        let path = self.0.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    fn texture(&self, name: &str, size: (u32, u32), pixel: impl Fn(u32, u32) -> [u8; 4]) {
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, size.0, size.1);
        encoder.set_color(png::ColorType::Rgba);
        let cells = (0..size.1).flat_map(|v| (0..size.0).map(move |u| (u, v)));
        let pixels: Vec<u8> = cells.flat_map(|(u, v)| pixel(u, v)).collect();
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&pixels).unwrap();
        writer.finish().unwrap();
        self.file(&format!("textures/{name}.png"), &out);
    }

    fn flat(&self, name: &str, rgb: [u8; 3]) {
        self.texture(&format!("block/{name}"), (16, 16), |_, _| {
            [rgb[0], rgb[1], rgb[2], 255]
        });
    }

    fn cube_models(&self) {
        let faces = ["down", "up", "north", "south", "west", "east"]
            .map(|dir| format!(r##""{dir}": {{"texture": "#{dir}", "cullface": "{dir}"}}"##));
        let cube = format!(
            r#"{{"elements": [{{"from": [0, 0, 0], "to": [16, 16, 16], "faces": {{{}}}}}]}}"#,
            faces.join(",")
        );
        self.file("models/block/cube.json", cube.as_bytes());
        let names = ["down", "up", "north", "south", "west", "east"];
        let all = names.map(|dir| format!(r##""{dir}": "#all""##)).join(",");
        let all = format!(r#"{{"parent": "block/cube", "textures": {{{all}}}}}"#);
        self.file("models/block/cube_all.json", all.as_bytes());
    }

    /// Tek dokulu küp blok.
    fn block(&self, name: &str) {
        let state =
            format!(r#"{{"variants": {{"": [{{"model": "block/{name}"}}, {{"model": "x"}}]}}}}"#);
        self.file(&format!("blockstates/{name}.json"), state.as_bytes());
        let model = format!(
            r#"{{"parent": "minecraft:block/cube_all", "textures": {{"all": "block/{name}"}}}}"#
        );
        self.file(&format!("models/block/{name}.json"), model.as_bytes());
    }

    fn atlas(&self) -> Arc<Atlas> {
        Arc::new(Atlas::from_folder(
            self.0.parent().unwrap().parent().unwrap(),
        ))
    }
}

/// `at` yüksekliğinde, `dir`'e bakan ilk yüzün ortasındaki doku rengi × tint.
fn colour(piece: &Piece, atlas: &Atlas, dir: u8, inside: impl Fn(&[Vertex; 4]) -> bool) -> [u8; 4] {
    let (width, _, pixels) = sized(&atlas.png());
    let all = quads(&piece.solid).chain(quads(&piece.clear));
    let quad = all
        .filter(|q| q[0].face & 7 == dir)
        .find(|q| inside(q))
        .expect("yüz var");
    let mean = |i: usize| quad.iter().map(|v| v.uv[i] as usize).sum::<usize>() / 4;
    let at = (mean(1) * width as usize + mean(0)) * 4;
    let tint = |c: usize| (pixels[at + c] as u32 * quad[0].tint[c] as u32 / 255) as u8;
    [tint(0), tint(1), tint(2), pixels[at + 3]]
}

#[test]
fn original_textures_and_models() {
    let folder = Folder::new();
    let look = Look::new(&folder);
    look.cube_models();
    look.flat("stone", [10, 20, 30]);
    look.block("stone");
    // Animasyonlu ve büyük doku: ilk kare, 16 piksele küçülür.
    look.texture("block/gold_block", (32, 128), |_, v| {
        [if v < 32 { 200 } else { 0 }, 100, 0, 255]
    });
    look.block("gold_block");
    // Yatık kütük: x=90, y=90 ile uçları doğu-batıya bakar.
    look.flat("oak_log", [90, 60, 30]);
    look.flat("oak_log_top", [180, 150, 90]);
    look.file(
        "blockstates/oak_log.json",
        br#"{"variants": {"axis=x": {"model": "block/oak_log", "x": 90, "y": 90},
                          "axis=y": {"model": "block/oak_log"}}}"#,
    );
    look.file(
        "models/block/oak_log.json",
        br##"{"parent": "block/cube", "textures": {"side": "block/oak_log",
             "up": "block/oak_log_top", "down": "#up", "north": "#side", "south": "#side",
             "west": "#side", "east": {"sprite": "#side"}}}"##,
    );
    // Bozuk doku, eksik doku, sonsuz ebeveyn, klasör dışı.
    look.file("textures/block/dirt.png", b"\x89PNG bozuk");
    look.block("dirt");
    look.block("sand");
    look.file(
        "blockstates/gravel.json",
        br#"{"variants": {"": {"model": "block/loop"}}}"#,
    );
    look.file("models/block/loop.json", br#"{"parent": "block/loop"}"#);
    look.file(
        "blockstates/clay.json",
        br#"{"variants": {"": {"model": "../../gizli"}}}"#,
    );
    look.file("blockstates/granite.json", b"{");

    let mut w = flat(-3..5, -3..5);
    let row = [
        "stone",
        "gold_block",
        "oak_log[axis=x]",
        "oak_log[axis=y]",
        "dirt",
        "sand",
        "gravel",
        "clay",
        "granite",
    ];
    for (i, name) in row.iter().enumerate() {
        w.set(i as i32 * 3 + 1, 64, 5, name);
    }
    w.write(&folder.region("overworld"), Format::New);
    let map = folder.open();
    let atlas = look.atlas();
    assert!(atlas.is_original());
    let plain = map.solid(World::Overworld, 0, 0).unwrap();
    let own = map.atlas();
    map.set_atlas(atlas.clone());
    let piece = map.solid(World::Overworld, 0, 0).unwrap();
    let top = |i: i16| {
        move |q: &[Vertex; 4]| q[0].at[1] == 65 * 16 && q.iter().all(|v| v.at[0] / 48 == i)
    };
    let side =
        |i: i16| move |q: &[Vertex; 4]| q.iter().all(|v| v.at[0] / 48 == i && v.at[1] >= 64 * 16);
    assert_eq!(colour(&piece, &atlas, 3, top(0)), [10, 20, 30, 255]);
    assert_eq!(colour(&piece, &atlas, 3, top(1)), [200, 100, 0, 255]);
    let (bark, ring) = ([90, 60, 30, 255], [180, 150, 90, 255]);
    assert_eq!(colour(&piece, &atlas, 3, top(2)), bark);
    assert_eq!(colour(&piece, &atlas, 1, side(2)), ring);
    assert_eq!(colour(&piece, &atlas, 3, top(3)), ring);
    assert_eq!(colour(&piece, &atlas, 1, side(3)), bark);
    // Yatık kütük de küp sayılır: yan yana gelince birleşir.
    let mut four = flat(-3..5, -3..5);
    (4..8).for_each(|x| four.set(x, 64, 4, "oak_log[axis=x]"));
    let other = Folder::new();
    four.write(&other.region("overworld"), Format::New);
    let logs = other.open();
    logs.set_atlas(atlas.clone());
    let logs = logs.solid(World::Overworld, 0, 0).unwrap();
    let lying: Vec<_> = quads(&logs.solid)
        .filter(|q| q.iter().all(|v| v.at[1] == 65 * 16))
        .collect();
    assert_eq!(lying.len(), 1);
    // Dosyası olmayan her şey kendi rengimizde.
    for i in 4..9 {
        let ours = colour(&plain, &own, 3, top(i));
        assert_eq!(
            colour(&piece, &atlas, 3, top(i)),
            ours,
            "{}",
            row[i as usize]
        );
    }
    let missing = Atlas::from_folder(folder.0.join("yok"));
    assert!(!missing.is_original());
    assert_eq!(missing.png(), own.png());
}

#[test]
fn grass_takes_the_colour_of_its_biome() {
    let folder = Folder::new();
    let look = Look::new(&folder);
    look.cube_models();
    look.flat("dirt", [100, 70, 50]);
    look.flat("grass_block_top", [128, 128, 128]);
    look.flat("grass_block_side", [100, 70, 50]);
    // Örtü yalnızca üst yarıda.
    look.texture("block/grass_block_side_overlay", (16, 16), |_, v| {
        [200, 200, 200, if v < 8 { 255 } else { 0 }]
    });
    let grass = |u: u32, v: u32| [u as u8, 200, v as u8, 255];
    look.texture("colormap/grass", (256, 256), grass);
    look.texture("colormap/foliage", (256, 256), grass);
    let side = |texture: &str, extra: &str| {
        let faces = ["north", "south", "west", "east"].map(|dir| {
            format!(r#""{dir}": {{"texture": "{texture}", "cullface": "{dir}"{extra}}}"#)
        });
        faces.join(",")
    };
    let model = format!(
        r##"{{"textures": {{"top": "block/grass_block_top", "side": "block/grass_block_side",
            "over": "block/grass_block_side_overlay", "bottom": "block/dirt"}},
            "elements": [{{"from": [0, 0, 0], "to": [16, 16, 16], "faces": {{{},
              "up": {{"texture": "#top", "cullface": "up", "tintindex": 0}},
              "down": {{"texture": "#bottom", "cullface": "down"}}}}}},
            {{"from": [0, 0, 0], "to": [16, 16, 16], "faces": {{{}}}}}]}}"##,
        side("#side", ""),
        side("#over", r#", "tintindex": 0"#)
    );
    look.file("models/block/grass_block.json", model.as_bytes());
    look.file(
        "blockstates/grass_block.json",
        br#"{"variants": {"snowy=false": {"model": "block/grass_block"}}}"#,
    );
    let mut w = flat(0..2, 0..2);
    for (x, z) in (16..32).flat_map(|x| (0..32).map(move |z| (x, z))) {
        w.biome(x, z, "desert");
    }
    w.write(&folder.region("overworld"), Format::New);
    let map = folder.open();
    let atlas = look.atlas();
    map.set_atlas(atlas.clone());
    let piece = map.solid(World::Overworld, 0, 0).unwrap();
    let low = |x: i16| move |q: &[Vertex; 4]| q.iter().all(|v| (x..=x + 80).contains(&v.at[0]));
    // Çöl haritanın sol alt köşesidir (kırmızı 0, mavi 255); ova sıcaklık 0,8.
    assert_eq!(colour(&piece, &atlas, 3, low(26 * 16)), [0, 100, 128, 255]);
    let plains = colour(&piece, &atlas, 3, low(0));
    assert!(plains[0] > 15 && plains[2] < 100, "{plains:?}");

    // Yan yüz tek katmandır: üst yarısı biyom renginde, altı toprak.
    let (width, _, pixels) = sized(&atlas.png());
    let wall = quads(&piece.solid)
        .find(|q| q[0].face & 7 == 1 && q[0].at[1] == 64 * 16)
        .unwrap();
    assert_eq!(wall[0].tint, [255; 3]);
    let texel = |down: usize| {
        let at = ((wall[0].uv[1] as usize + down) * width as usize + wall[0].uv[0] as usize) * 4;
        [pixels[at], pixels[at + 1], pixels[at + 2]]
    };
    assert_eq!((texel(2), texel(12)), ([0, 156, 200], [100, 70, 50]));
}

#[test]
fn tiles_use_original_textures_when_present() {
    let folder = Folder::new();
    let look = Look::new(&folder);
    look.cube_models();
    // Sol yarısı kırmızı, sağ yarısı mavi: yön ve ayrıntı belli olsun.
    look.texture("block/stone", (16, 16), |u, _| {
        if u < 8 {
            [200, 0, 0, 255]
        } else {
            [0, 0, 200, 255]
        }
    });
    look.block("stone");
    let mut w = Synth::new();
    for (x, z) in (-16..48).flat_map(|x| (-16..48).map(move |z| (x, z))) {
        w.column(x, z, 60, 64, "stone");
    }
    w.set(40, 63, 40, "sand");
    w.write(&folder.region("overworld"), Format::New);
    let map = folder.open();
    let plain = map.tile(World::Overworld, 0, 0, 0).unwrap();
    let far = map.tile(World::Overworld, 1, 0, 0).unwrap();
    assert!(
        map.close(World::Overworld, 0, 0).is_none(),
        "dokusuz yakın karo yok"
    );

    let own = map.atlas();
    map.set_atlas(look.atlas());
    let zoom0 = tile(&map, 0, 0, 0);
    let (left, right) = (zoom0.at(41, 41), zoom0.at(43, 41));
    assert!(left[0] > 150 && left[2] == 0, "{left:?}");
    assert!(right[2] > 150 && right[0] == 0, "{right:?}");
    // Dokusu olmayan blok kendi rengimizde.
    let sand = Image::open(&plain).block(40, 40);
    assert_eq!(zoom0.block(40, 40), sand);
    assert!(map.tile(World::Overworld, 1, 0, 0).unwrap() != far);

    let close = Image::open(&map.close(World::Overworld, 0, 0).unwrap());
    let (left, right) = (close.at(16 * 5 + 7, 90), close.at(16 * 5 + 8, 90));
    assert!(left[0] > 150 && left[2] == 0 && right[2] > 150 && right[0] == 0);
    // Yarısı üretilmiş karonun gerisi saydam, ötesi yok.
    let edge = Image::open(&map.close(World::Overworld, 1, 0).unwrap());
    assert_eq!((edge.at(255, 0)[3], edge.at(256, 0)[3]), (255, 0));
    assert!(map.close(World::Overworld, 2, 0).is_none());
    assert!(map.close(World::Overworld, -1, -1).is_some());
    assert!(map.close(World::Overworld, i32::MIN, 0).is_none());

    // Sahne de aynı dokuyu, 16 pikselde bütün ayrıntısıyla kullanır.
    let changes = [change(1, 64, 0, Some("stone"))];
    let png = map
        .scene(World::Overworld, [0, 0, 4, 1], 16, &changes)
        .unwrap();
    let (width, _, pixels) = sized(&png);
    let at = |x: usize| &pixels[(8 * width as usize + x) * 4..][..3];
    assert!(at(16 + 7)[0] > 150 && at(16 + 8)[2] > 150);

    // Dokular geri alınınca eski görüntü aynen gelir.
    map.set_atlas(own);
    assert!(map.tile(World::Overworld, 0, 0, 0).unwrap() == plain);
    assert!(map.tile(World::Overworld, 1, 0, 0).unwrap() == far);
}

#[test]
fn structures_are_found_once() {
    let place = |kind: &str, x, z| Place {
        kind: kind.into(),
        x,
        z,
        guess: false,
        name: None,
    };
    for format in [Format::New, Format::Old, Format::Level] {
        let folder = Folder::new();
        let region = folder.region("overworld");
        let mut w = flat(-2..3, -1..2);
        w.starts = vec![
            ((0, 0), "minecraft:village_plains", [4, 2, 14, 12]),
            // Yarım chunk'ta ve eski, ad alanı yazılmamış ad.
            ((-2, -1), "Stronghold", [-30, -14, -26, -10]),
            ((1, 1), "aether:gold_dungeon", [20, 20, 30, 30]),
            // Aynı yapı komşu chunk'ta da kayıtlı.
            ((2, 1), "aether:gold_dungeon", [20, 20, 30, 30]),
            // Uydurma kutu: chunk'ın ortası sayılır.
            (
                (2, 0),
                "minecraft:igloo",
                [i32::MAX - 100, 0, i32::MAX - 100, 0],
            ),
        ];
        w.proto = vec![(-2, -1)];
        w.write(&region, format);
        let map = folder.open();
        let expected = [
            place("aether:gold_dungeon", 25, 25),
            place("minecraft:igloo", 40, 8),
            place("minecraft:stronghold", -28, -12),
            place("minecraft:village_plains", 9, 7),
        ];
        assert_eq!(map.places(World::Overworld), expected);
        assert_eq!(map.places(World::Overworld), expected);
        assert!(map.places(World::Nether).is_empty());

        // Yeni chunk eklenir, silinen bölgedekiler gider.
        w.starts
            .push(((40, 0), "minecraft:monument", [640, 0, 650, 10]));
        w.save(40, 0);
        w.write(&region, format);
        assert_eq!(map.places(World::Overworld).len(), 5);
        std::fs::remove_file(region.join("r.1.0.mca")).unwrap();
        assert_eq!(map.places(World::Overworld), expected);
    }
}

#[test]
fn glowing_blocks_light_their_own_faces() {
    let mut w = flat(-3..5, -3..5);
    w.set(4, 64, 4, "glowstone");
    w.set(8, 64, 8, "torch");
    w.set(12, 63, 12, "lava[level=0]");
    w.set(20, 64, 20, "furnace[facing=north,lit=true]");
    w.set(24, 64, 24, "furnace[facing=north,lit=false]");
    let piece = solid(&w, World::Overworld, 0, 0).unwrap();
    let near = |x: i16| {
        let inside = move |v: &&Vertex| {
            let at = |k: usize| (x * 16..=x * 16 + 16).contains(&v.at[k]);
            at(0) && at(2) && v.at[1] > 64 * 16
        };
        piece
            .solid
            .iter()
            .filter(inside)
            .map(|v| v.light & 15)
            .collect::<HashSet<_>>()
    };
    assert_eq!(near(4), HashSet::from([15]));
    assert_eq!(near(8), HashSet::from([15]));
    assert_eq!(near(20), HashSet::from([15]));
    assert_eq!(near(24), HashSet::from([0]));
    // Işıyan yüz işaretli; fırında yalnızca ağzı (kuzey).
    let marked = |x: i16| {
        let all = piece.solid.iter().filter(|v| v.spare == 2);
        let here = all.filter(|v| {
            v.at[1] > 64 * 16
                && [0, 2]
                    .iter()
                    .all(|k| (x * 16..=x * 16 + 16).contains(&v.at[*k]))
        });
        here.map(|v| v.face & 7).collect::<HashSet<_>>()
    };
    assert_eq!(marked(4), HashSet::from([0, 1, 3, 4, 5]));
    assert_eq!(marked(20), HashSet::from([4]));
    assert!(marked(24).is_empty());
    // Lavın yüzeyi bloğun üstünden iki pay alçaktır; su değildir.
    let lava: Vec<_> = piece
        .solid
        .iter()
        .filter(|v| v.at[1] == 64 * 16 - 2)
        .collect();
    assert_eq!(lava.len(), 4);
    assert!(lava.iter().all(|v| v.light & 15 == 15 && v.spare == 2));
}

#[test]
fn stamps_follow_every_save() {
    let folder = Folder::new();
    let region = folder.region("overworld");
    let mut w = flat(-4..8, -4..8);
    w.write(&region, Format::New);
    let map = folder.open();
    let stamp = |x, z| map.stamp(World::Overworld, x, z);
    let all = || [stamp(0, 0), stamp(1, 0), stamp(-1, -1), stamp(3, 3)];
    let before = all();
    assert!(before.iter().all(Option::is_some));
    assert_eq!(stamp(9, 9), None);
    assert_eq!(stamp(i32::MIN, i32::MAX), None);
    map.tile(World::Overworld, 0, 0, 0);
    assert_eq!(map.refresh(), []);
    assert_eq!(all(), before);

    // Yerin altındaki değişiklik 2B karoyu değiştirmez ama parçayı eskitir. (2, 0) numaralı
    // chunk (1, 0) parçasının içinde, (0, 0) parçasının kenarındadır.
    w.set(35, 61, 5, "air");
    w.save(2, 0);
    w.write(&region, Format::New);
    assert_eq!(map.refresh(), []);
    let after = all();
    assert_ne!(after[0], before[0]);
    assert_ne!(after[1], before[1]);
    assert_eq!(after[2..], before[2..]);
    // Yeniden açılınca da aynı sayı çıkar; başka atlasla başka.
    assert_eq!(folder.open().stamp(World::Overworld, 0, 0), after[0]);
    let look = Look::new(&folder);
    look.flat("stone", [1, 2, 3]);
    map.set_atlas(look.atlas());
    assert_ne!(map.stamp(World::Overworld, 0, 0), after[0]);
}

#[test]
fn far_pieces_cover_the_tile_with_few_quads() {
    let folder = Folder::new();
    let region = folder.region("overworld");
    let mut w = flat(-1..9, -1..9);
    // Göl ve bir tepe.
    for (x, z) in (64..96).flat_map(|x| (0..32).map(move |z| (x, z))) {
        w.column(x, z, 58, 64, "water[level=0]");
        w.column(x, z + 64, 64, 74, "stone");
    }
    w.write(&region, Format::New);
    let map = folder.open();
    let piece = map.far(World::Overworld, 0, 0).unwrap();
    // Üst yüzler alanı tam kaplar; suyun yüzeyi ayrı ve işaretlidir.
    assert_eq!(faces(&piece.solid)[3], 128.0 * 128.0);
    assert_eq!(quads(&piece.clear).count(), 1);
    assert_eq!(faces(&piece.clear)[3], 32.0 * 32.0);
    assert!(
        piece
            .clear
            .iter()
            .all(|v| v.spare == 1 && v.at[1] == 64 * 16 - 2)
    );
    let hill = quads(&piece.solid).filter(|q| q.iter().all(|v| v.at[1] == 74 * 16));
    assert_eq!(hill.map(area).sum::<f32>(), 1024.0);
    let count = quads(&piece.solid).count();
    assert!(count < 200, "{count}");
    // Hiçbir dörtgen 32 blokluk kareyi aşmaz.
    for quad in quads(&piece.solid).chain(quads(&piece.clear)) {
        for k in [0, 2] {
            let all = quad.iter().map(|v| v.at[k]);
            let (low, high) = (all.clone().min().unwrap(), all.max().unwrap());
            assert!(low / 512 == (high - 1).max(low) / 512, "{quad:?}");
        }
    }
    assert_eq!(Piece::read(&piece.write()), Some(piece));

    // Kenarda komşu yoksa yan yüz iner; hiç chunk yoksa parça yok.
    let edge = map.far(World::Overworld, 1, 0).unwrap();
    assert_eq!(faces(&edge.solid)[3], 16.0 * 128.0);
    assert!(faces(&edge.solid)[1] >= 16.0 * 128.0);
    assert!(map.far(World::Overworld, 5, 5).is_none());
    assert!(map.far(World::Overworld, i32::MAX, i32::MIN).is_none());

    // Kimliği yalnızca görünen değişiklik değiştirir.
    let stamp = map.far_stamp(World::Overworld, 0, 0);
    assert!(stamp.is_some() && map.far_stamp(World::Overworld, 5, 5).is_none());
    w.set(40, 61, 40, "diamond_ore");
    w.save(2, 2);
    w.write(&region, Format::New);
    map.refresh();
    assert_eq!(map.far_stamp(World::Overworld, 0, 0), stamp);
    w.set(40, 63, 40, "red_wool");
    w.save(2, 2);
    w.write(&region, Format::New);
    map.refresh();
    assert_ne!(map.far_stamp(World::Overworld, 0, 0), stamp);
}

#[test]
fn far_pieces_in_the_other_worlds() {
    let folder = Folder::new();
    let (mut nether, mut end) = (Synth::new(), Synth::new());
    for (x, z) in (0..64).flat_map(|x| (0..64).map(move |z| (x, z))) {
        nether.column(x, z, 0, 31, "netherrack");
        nether.set(x, 31, z, "lava[level=0]");
        nether.column(x, z, 90, 128, "netherrack");
        if x < 32 {
            end.column(x, z, 40, 50, "end_stone");
        }
    }
    end.set(63, 0, 63, "air");
    nether.write(&folder.region("the_nether"), Format::New);
    end.write(&folder.region("the_end"), Format::New);
    let map = folder.open();
    let lava = map.far(World::Nether, 0, 0).unwrap();
    let top = lava.solid.iter().filter(|v| v.face & 7 == 3);
    assert!(top.clone().count() > 0);
    assert!(
        top.clone()
            .all(|v| v.spare == 2 && v.light == 0xff && v.at[1] == 32 * 16)
    );
    let island = map.far(World::End, 0, 0).unwrap();
    assert_eq!(faces(&island.solid)[3], 32.0 * 64.0, "boşluk örülmez");
}

#[test]
fn mod_folders_come_after_the_game() {
    let folder = Folder::new();
    let look = Look::new(&folder);
    look.cube_models();
    look.flat("stone", [10, 20, 30]);
    look.block("stone");
    // Mod: kendi bloğu oyunun modelini ebeveyn alır; oyunun taşını değiştirmeye çalışır.
    let addon = Look(folder.0.join("mod/assets/minecraft"));
    addon.flat("stone", [200, 0, 0]);
    let own = Look(folder.0.join("mod/assets/gems"));
    own.flat("ruby_block", [150, 10, 40]);
    own.file(
        "blockstates/ruby_block.json",
        br#"{"variants": {"": {"model": "gems:block/ruby_block"}}}"#,
    );
    own.file(
        "models/block/ruby_block.json",
        br#"{"parent": "block/cube_all", "textures": {"all": "gems:block/ruby_block"}}"#,
    );
    let mut w = flat(-3..5, -3..5);
    w.set(4, 64, 4, "stone");
    w.set(20, 64, 20, "ruby_block");
    w.write(&folder.region("overworld"), Format::New);
    let map = folder.open();
    let dirs = [
        folder.0.join("dokular"),
        folder.0.join("yok"),
        folder.0.join("mod"),
    ];
    let atlas = Arc::new(Atlas::from_folders(&dirs));
    map.set_atlas(atlas.clone());
    let changes = [change(4, 65, 4, None)];
    let gem = BlockChange {
        block: Some("gems:ruby_block".into()),
        ..change(20, 64, 20, None)
    };
    let changes = [&changes[..], &[gem]].concat();
    let png = map
        .scene(World::Overworld, [0, 0, 32, 32], 16, &changes)
        .unwrap();
    let (width, _, pixels) = sized(&png);
    let at = |x: usize, z: usize| {
        let at = ((z * 16 + 8) * width as usize + x * 16 + 8) * 4;
        [pixels[at], pixels[at + 1], pixels[at + 2]]
    };
    let ([r, g, b], [r2, g2, b2]) = (at(4, 4), at(20, 20));
    assert!(r < g && g < b, "oyunun taşı: {r} {g} {b}");
    assert!(
        r2 > 120 && g2 < 30 && b2 < 70,
        "modun bloğu: {r2} {g2} {b2}"
    );
}

fn plain_picture(atlas: &Atlas) -> synth::rays::Picture {
    let (width, _, rgba) = sized(&atlas.png());
    synth::rays::Picture {
        width: width as usize,
        rgba,
    }
}

/// Hiçbir açıdan zeminin içinden gök görünmemeli.
#[test]
fn no_look_goes_through_the_ground() {
    let folder = Folder::new();
    synth::wilds().write(&folder.region("overworld"), Format::New);
    let map = folder.open();
    let atlas = plain_picture(&map.atlas());
    let mut pieces = Vec::new();
    for (x, z) in (-3..3).flat_map(|x| (-3..3).map(move |z| (x, z))) {
        let piece = map.solid(World::Overworld, x, z).unwrap();
        pieces.push(([x * 32, z * 32], piece));
    }
    let mut bad = Vec::new();
    for middle in [[-32, -32], [-64, -32], [0, 0], [0, -32], [-32, 0]] {
        for look in synth::rays::LOOKS {
            let holes = synth::rays::holes(&pieces, &atlas, middle, 64.0, look);
            if !holes.is_empty() {
                bad.push((middle, look, holes.len(), holes[0]));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:?}");
}

#[test]
fn low_and_hanging_blocks_merge() {
    let mut w = flat(-3..5, -3..5);
    // Her yer kar: yalnızca üst yüzler, 4×4 bloklar hâlinde.
    for (x, z) in (-48..80).flat_map(|x| (-48..80).map(move |z| (x, z))) {
        w.set(x, 64, z, "snow[layers=2]");
    }
    let snow = solid(&w, World::Overworld, 0, 0).unwrap();
    assert_eq!(faces(&snow.solid), [0.0, 0.0, 0.0, 1024.0, 0.0, 0.0, 0.0]);
    assert_eq!(quads(&snow.solid).count(), 64);
    assert!(snow.solid.iter().all(|v| v.at[1] == 64 * 16 + 4));

    // Alçak yama: üstü, dört yanı; yanların dokusu da kısa.
    let mut w = flat(-3..5, -3..5);
    for (x, z) in (8..12).flat_map(|x| (8..12).map(move |z| (x, z))) {
        w.set(x, 64, z, "stone_slab[type=bottom]");
    }
    let slab = solid(&w, World::Overworld, 0, 0).unwrap();
    let sides = quads(&slab.solid).filter(|q| q[0].face & 7 != 3);
    let sides: Vec<_> = sides.collect();
    assert_eq!(sides.iter().map(|q| area(q)).sum::<f32>(), 4.0 * 4.0 * 0.5);
    for quad in &sides {
        let tall = quad.iter().map(|v| v.uv[1]).max().unwrap()
            - quad.iter().map(|v| v.uv[1]).min().unwrap();
        assert_eq!(tall, 8);
    }

    // Duvardan sarkan on blokluk sarmaşık: dörderli katlar, tek yüz.
    let mut w = flat(-3..5, -3..5);
    w.column(10, 9, 64, 74, "stone");
    let vine = "vine[east=false,north=true,south=false,up=false,west=false]";
    w.column(10, 10, 64, 74, vine);
    let piece = solid(&w, World::Overworld, 0, 0).unwrap();
    let hanging: Vec<_> = quads(&piece.solid).filter(|q| q[0].face & 7 == 6).collect();
    assert_eq!(hanging.len(), 3);
    assert_eq!(hanging.iter().map(|q| area(q)).sum::<f32>(), 10.0);
}

// ---- 1.12.2 ve öncesi ----

/// Sayısal kimlikli dünya, aynı dünyanın bugünkü biçimiyle aynı görünür: 2B, sahne ve 3B.
#[test]
fn numbered_blocks_look_like_named_ones() {
    let mut w = flat(-3..5, -3..5);
    let row = [
        "granite",
        "light_gray_wool",
        "red_wool",
        "poppy",
        "short_grass",
        "wheat[age=7]",
        "oak_log[axis=x]",
        "oak_stairs[facing=east,half=bottom]",
        "glowstone",
        "snow[layers=2]",
    ];
    for (i, name) in row.iter().enumerate() {
        w.set(i as i32 * 3 - 12, 64, 5, name);
    }
    // Kapı bölüm sınırının iki yanında değil: iki yarısı birbirini görür.
    w.set(
        3,
        64,
        20,
        "oak_door[facing=south,half=lower,hinge=right,open=true]",
    );
    w.set(
        3,
        65,
        20,
        "oak_door[facing=south,half=upper,hinge=right,open=true]",
    );
    for z in 16..32 {
        w.biome(20, z, "swamp");
        w.set(25, 63, z, "water[level=0]");
    }
    let results = [Format::Old, Format::Numbers].map(|format| {
        let folder = Folder::new();
        w.write(&folder.world().join("region"), format);
        let map = folder.open();
        let tiles = [(0, 0), (-1, 0)].map(|(x, z)| map.tile(World::Overworld, 0, x, z).unwrap());
        let area = [-16, 0, 32, 32];
        (
            tiles,
            map.scene(World::Overworld, area, 4, &[]),
            map.solid(World::Overworld, 0, 0),
        )
    });
    assert!(results[0].0 == results[1].0, "2B");
    assert!(results[0].1 == results[1].1, "sahne");
    assert!(results[0].2 == results[1].2, "3B");
}

#[test]
fn forge_names_mod_blocks() {
    let mut w = flat(0..1, 0..1);
    w.set(4, 63, 4, "ruby_block");
    w.set(8, 63, 8, "zorp");
    let colour = |register: &dyn Fn(&Path)| {
        let folder = Folder::new();
        w.write(&folder.world().join("region"), Format::Numbers);
        register(&folder.world());
        let image = tile(&folder.open(), 0, 0, 0);
        [image.block(4, 4), image.block(8, 8)]
    };
    let blocks = [("gems:ruby_block", 300), ("gems:red_marble", 4095)];
    let named = colour(&|world| synth::level_dat(world, &blocks, true));
    assert!(is_red(named[0]), "{named:?}");
    assert!(named[1][0] > named[1][1] + 30, "{named:?}");
    // 1.7: blok adının başında işaret vardır, eşyalar karışmaz.
    assert_eq!(
        colour(&|world| synth::level_dat(world, &blocks, false)),
        named
    );
    // Kayıt yoksa ya da bozuksa blok yine çizilir, griye yakın.
    for broken in [&b""[..], b"\x1f\x8b bozuk"] {
        let plain = colour(&|world| std::fs::write(world.join("level.dat"), broken).unwrap());
        assert!(plain[0][3] == 255 && !is_red(plain[0]), "{plain:?}");
    }

    // Mod sonradan eklenince kayıt yeniden okunur.
    let folder = Folder::new();
    let region = folder.world().join("region");
    w.write(&region, Format::Numbers);
    let map = folder.open();
    synth::level_dat(&folder.world(), &blocks, true);
    w.save(0, 0);
    w.write(&region, Format::Numbers);
    map.refresh();
    assert!(is_red(tile(&map, 0, 0, 0).block(4, 4)));
}

#[test]
fn old_fences_join_their_neighbours() {
    let mut w = flat(-3..5, -3..5);
    // Chunk sınırını aşan üçlü çit; ortadakinin iki kolu vardır.
    (15..18).for_each(|x| w.set(x, 64, 8, "oak_fence"));
    let count = |format| {
        let folder = Folder::new();
        w.write(&folder.world().join("region"), format);
        let piece = folder.open().solid(World::Overworld, 0, 0).unwrap();
        let tall = quads(&piece.solid).filter(|q| q.iter().any(|v| v.at[1] > 64 * 16));
        let xs: Vec<i16> = tall.flat_map(|q| q.iter().map(|v| v.at[0])).collect();
        (*xs.iter().min().unwrap(), *xs.iter().max().unwrap())
    };
    // Direk 6..10; kollar 15. bloğun ortasından 17.'nin ortasına kesintisiz uzanır.
    assert_eq!(count(Format::Numbers), (15 * 16 + 6, 17 * 16 + 10));
    let folder = Folder::new();
    w.write(&folder.world().join("region"), Format::Numbers);
    let piece = folder.open().solid(World::Overworld, 0, 0).unwrap();
    let rail = quads(&piece.solid)
        .filter(|q| q[0].face & 7 == 3 && q.iter().all(|v| v.at[1] == 64 * 16 + 15));
    let long: f32 = rail.map(area).sum();
    // Dört kol, her biri 6/16 × 2/16 blok.
    assert!((long - 4.0 * 6.0 * 2.0 / 256.0).abs() < 1e-3, "{long}");
}

/// 1.8 – 1.12, 1.6 – 1.7 ve 1.5 doku düzenleri; hepsi uydurma resimlerle.
#[test]
fn old_texture_folders() {
    let mut w = flat(-3..5, -3..5);
    w.set(4, 64, 4, "stone");
    w.set(8, 64, 8, "oak_log[axis=y]");
    let (stone, bark, ring) = ([10, 20, 30], [90, 60, 30], [180, 150, 90]);
    let check = |folder: &Folder, dir: PathBuf| {
        w.write(&folder.world().join("region"), Format::Numbers);
        let map = folder.open();
        let atlas = Arc::new(Atlas::from_folder(dir));
        assert!(atlas.is_original());
        map.set_atlas(atlas.clone());
        let piece = map.solid(World::Overworld, 0, 0).unwrap();
        let at = |x: i16| {
            move |q: &[Vertex; 4]| {
                // Zeminin yüzü tam 64'tedir; blok onun üstünde.
                q.iter().any(|v| v.at[1] > 64 * 16)
                    && q.iter().all(|v| (x * 16..=x * 16 + 16).contains(&v.at[0]))
            }
        };
        let rgb = |[r, g, b, _]: [u8; 4]| [r, g, b];
        assert_eq!(rgb(colour(&piece, &atlas, 3, at(4))), stone);
        assert_eq!(rgb(colour(&piece, &atlas, 3, at(8))), ring);
        assert_eq!(rgb(colour(&piece, &atlas, 1, at(8))), bark);
        // 2B karo da aynı dokuyu kullanır.
        let top = tile(&map, 0, 0, 0).block(8, 8);
        assert!(top[0] > 120 && top[2] < top[0], "{top:?}");
    };

    // 1.12: model JSON'u var, model adında `block/` yok, klasör `blocks`.
    let folder = Folder::new();
    let look = Look::new(&folder);
    look.cube_models();
    for (name, rgb) in [("stone", stone), ("log_oak", bark), ("log_oak_top", ring)] {
        look.texture(&format!("blocks/{name}"), (16, 16), |_, _| {
            [rgb[0], rgb[1], rgb[2], 255]
        });
    }
    look.file(
        "blockstates/stone.json",
        br#"{"variants": {"normal": {"model": "stone"}}}"#,
    );
    look.file(
        "models/block/stone.json",
        br#"{"parent": "block/cube_all", "textures": {"all": "blocks/stone"}}"#,
    );
    look.file(
        "blockstates/oak_log.json",
        br#"{"variants": {"axis=y": {"model": "oak_log"}, "axis=none": {"model": "x"}}}"#,
    );
    look.file(
        "models/block/oak_log.json",
        br##"{"parent": "block/cube", "textures": {"side": "blocks/log_oak", "up":
             "blocks/log_oak_top", "down": "#up", "north": "#side", "south": "#side",
             "west": "#side", "east": "#side"}}"##,
    );
    check(&folder, folder.0.join("dokular"));

    // 1.7: yalnızca dokular.
    let folder = Folder::new();
    let look = Look::new(&folder);
    for (name, rgb) in [("stone", stone), ("log_oak", bark), ("log_oak_top", ring)] {
        look.texture(&format!("blocks/{name}"), (16, 16), |_, _| {
            [rgb[0], rgb[1], rgb[2], 255]
        });
    }
    check(&folder, folder.0.join("dokular"));

    // 1.5: `assets` yok, adlar başka.
    let folder = Folder::new();
    let look = Look(folder.0.join("eski"));
    for (name, rgb) in [("stone", stone), ("tree_side", bark), ("tree_top", ring)] {
        look.texture(&format!("blocks/{name}"), (16, 16), |_, _| {
            [rgb[0], rgb[1], rgb[2], 255]
        });
    }
    check(&folder, folder.0.join("eski"));
}

// ---- Tohum karosu ----

/// Her yerde aynı sütun.
struct Same(&'static str, i16, Option<i16>);

impl Guess for Same {
    fn surface(&self, x0: i32, z0: i32, step: u32, n: u32) -> Vec<GuessColumn<'_>> {
        // Sözleşme: 4'ün katı aralık ve ona hizalı köşe.
        assert!(step.is_multiple_of(4));
        assert_eq!((x0 % step as i32, z0 % step as i32), (0, 0));
        let column = GuessColumn {
            biome: self.0,
            ground: self.1,
            water: self.2,
        };
        vec![column; (n * n) as usize]
    }
}

fn guessed(guess: &dyn Guess, world: World, zoom: u8, x: i32, z: i32) -> Image {
    Image::open(&guess_tile(guess, &Atlas::plain(), world, zoom, x, z).unwrap())
}

/// Resmin 8×8 bölmelerinin ortalama renkleri.
fn blurred(image: &Image) -> Vec<[f32; 3]> {
    let mut cells = vec![[0.0; 3]; 64];
    for (i, pixel) in image.0.as_chunks::<4>().0.iter().enumerate() {
        let cell = (i / 512 / 64) * 8 + i % 512 / 64;
        (0..3).for_each(|c| cells[cell][c] += pixel[c] as f32 / 4096.0);
    }
    cells
}

#[test]
fn guesses_look_like_the_real_world() {
    let folder = Folder::new();
    synth::overworld().write(&folder.region("overworld"), Format::New);
    let map = folder.open();
    // Köyün olmadığı karolar: dere, orman, dağ.
    for (x, z) in [(-2, -1), (-2, 0), (1, -1), (1, 0)] {
        let real = blurred(&tile(&map, 0, x, z));
        let guess = blurred(&guessed(&synth::Seed, World::Overworld, 0, x, z));
        // Dünya x ±192'de biter: karonun gerçek yarısına bak.
        let inside = |cell: usize| if x < 0 { cell % 8 >= 4 } else { cell % 8 < 4 };
        let far = |cell: usize| {
            let change = |c: usize| (real[cell][c] - guess[cell][c]).abs();
            (change(0) + change(1) + change(2)) / 3.0
        };
        let all: Vec<f32> = (0..64).filter(|cell| inside(*cell)).map(far).collect();
        let mean = all.iter().sum::<f32>() / all.len() as f32;
        assert!(mean < 16.0, "{x} {z}: {mean}");
    }
}

#[test]
fn guess_tiles_meet_without_seams() {
    // Zoom 1 tek parça çizilir; dört zoom 0 karosunun küçülmüşüyle aynıysa arada dikiş yoktur.
    let up = guessed(&synth::Seed, World::Overworld, 1, -1, 0);
    for (i, j) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
        let part = guessed(&synth::Seed, World::Overworld, 0, -2 + i, j);
        for (x, z) in (0..256).flat_map(|z| (0..256).map(move |x| (x, z))) {
            let four = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(a, b)| part.at(x * 2 + a, z * 2 + b));
            let mean = |c: usize| (four.iter().map(|p| p[c] as u32).sum::<u32>() / 4) as u8;
            let at = up.at(x + i as usize * 256, z + j as usize * 256);
            assert_eq!(at, [mean(0), mean(1), mean(2), 255]);
        }
    }
    // Uzak karolar da komşusuyla sürer: sınırın iki yanındaki sütunlar birbirine yakındır.
    let [west, east] = [4, 5].map(|x| guessed(&synth::Seed, World::Overworld, 3, x, 1));
    let far = |a: [u8; 4], b: [u8; 4]| (0..3).map(|c| a[c].abs_diff(b[c]) as u32).sum::<u32>();
    let across: u32 = (0..512).map(|z| far(west.at(511, z), east.at(0, z))).sum();
    let inside: u32 = (0..512)
        .map(|z| far(west.at(300, z), west.at(301, z)))
        .sum();
    assert!(across < inside * 2 + 2000, "{across} {inside}");
}

#[test]
fn guess_tiles_cover_every_world_and_zoom() {
    let sea = Same("minecraft:ocean", 40, Some(62));
    let nether = Same("minecraft:nether_wastes", 30, Some(31));
    let void = Same("minecraft:the_end", VOID, None);
    let island = Same("the_end", 60, None);
    for zoom in 0..=MAX_ZOOM {
        let water = guessed(&sea, World::Overworld, zoom, -3, 2).at(200, 200);
        assert!(
            water[2] > 100 && water[2] > water[0] + 50,
            "{zoom} {water:?}"
        );
        let lava = guessed(&nether, World::Nether, zoom, 0, 0).at(200, 200);
        assert!(lava[0] > 150 && lava[2] < 90, "{zoom} {lava:?}");
        assert_eq!(guessed(&void, World::End, zoom, 0, 0).at(9, 9), [0; 4]);
        assert_eq!(guessed(&island, World::End, zoom, 0, 0).at(9, 9)[3], 255);
        // Aynı istek hep aynı resmi verir.
        let again = |x| guess_tile(&synth::Seed, &Atlas::plain(), World::Overworld, zoom, x, 0);
        assert!(again(1) == again(1) && again(1) != again(2));
    }
    // Bilinmeyen biyom da çizilir.
    let odd = guessed(
        &Same("mod:zorp_valley", 70, None),
        World::Overworld,
        0,
        0,
        0,
    );
    assert_eq!(odd.at(5, 5)[3], 255);
}

#[test]
fn bad_guesses_are_refused() {
    struct Short;
    impl Guess for Short {
        fn surface(&self, _: i32, _: i32, _: u32, _: u32) -> Vec<GuessColumn<'_>> {
            Vec::new()
        }
    }
    let atlas = Atlas::plain();
    let ask = |guess: &dyn Guess, zoom, x| guess_tile(guess, &atlas, World::Overworld, zoom, x, 0);
    assert!(ask(&Short, 0, 0).is_none() && ask(&Short, 4, 0).is_none());
    let land = Same("plains", 70, None);
    assert!(ask(&land, MAX_ZOOM + 1, 0).is_none());
    assert!(ask(&land, 0, i32::MAX).is_none() && ask(&land, 8, i32::MIN).is_none());
    // Uçlardaki yükseklikler taşmaz.
    for height in [VOID + 1, -2048, 2048, i16::MAX] {
        assert!(ask(&Same("forest", height, Some(i16::MAX)), 0, 0).is_some());
        assert!(ask(&Same("badlands", height, Some(VOID)), 3, 0).is_some());
    }
}

fn biggest(pieces: &[Piece]) -> usize {
    pieces.iter().map(|p| p.write().len()).max().unwrap_or(0)
}

#[test]
fn guessed_far_pieces_match_the_real_grid() {
    let atlas = Atlas::plain();
    let far = |guess: &dyn Guess, x, z| guess_far(guess, &atlas, World::Overworld, x, z);
    // Düz su: tek tek 32 blokluk kareler.
    let sea = far(&Same("ocean", 40, Some(62)), 3, -2).unwrap();
    assert_eq!(faces(&sea.clear)[3], 128.0 * 128.0);
    assert!(
        sea.clear
            .iter()
            .all(|v| v.spare == 1 && v.at[1] == 63 * 16 - 2)
    );
    let plain = far(&Same("desert", 70, None), 0, 0).unwrap();
    assert_eq!(faces(&plain.solid)[3], 128.0 * 128.0);
    assert!(plain.solid.iter().all(|v| v.at[1] <= 71 * 16));

    // Orman düz tepe gibi durmaz: taçlar zeminden yükselir, hepsi aynı boyda değildir.
    let forests = ["forest", "dark_forest", "birch_forest", "taiga", "jungle"];
    let forests: Vec<Piece> = forests
        .into_iter()
        .map(|name| far(&Same(name, 70, None), 0, 0).unwrap())
        .collect();
    for piece in &forests {
        let tops = quads(&piece.solid).filter(|q| q[0].face & 7 == 3);
        let heights: HashSet<i16> = tops.map(|q| q[0].at[1] / 16).collect();
        assert!(heights.len() > 4 && heights.iter().any(|y| *y > 74));
    }
    let size = biggest(&forests);
    assert!(size < 200 << 10, "{size}");
    assert_eq!(Piece::read(&forests[0].write()).as_ref(), Some(&forests[0]));

    for (world, x) in [
        (World::Nether, 0),
        (World::End, 0),
        (World::Overworld, i32::MAX),
        (World::Overworld, i32::MIN),
    ] {
        let land = Same("plains", 70, None);
        assert!(guess_far(&land, &atlas, world, x, 0).is_none());
        assert!(guess_near(&land, &atlas, world, x, 0).is_none());
    }
    assert!(far(&Same("plains", VOID, None), 0, 0).is_none());
}

#[test]
fn guessed_near_pieces_are_made_of_blocks() {
    let atlas = Atlas::plain();
    let near = |guess: &dyn Guess| guess_near(guess, &atlas, World::Overworld, -4, 7);
    let sand = near(&Same("desert", 70, None)).unwrap();
    assert_eq!(faces(&sand.solid)[3], 1024.0);
    // Komşusu da tahmindir: düz yerde yan yüz yoktur.
    assert_eq!(faces(&sand.solid)[0], 0.0);
    let sea = near(&Same("ocean", 50, Some(62))).unwrap();
    assert_eq!(faces(&sea.clear)[3], 1024.0);
    assert!(sea.clear.iter().all(|v| v.spare == 1));
    // Dip de örülür.
    assert_eq!(faces(&sea.solid)[3], 1024.0);

    // Ağacın gövdesi yanlarda, tacı yukarıdadır.
    let wood = near(&Same("forest", 70, None)).unwrap();
    let names: HashSet<&str> = quads(&wood.solid)
        .map(|q| {
            let low = |i: usize| q.iter().map(|v| v.uv[i]).min().unwrap();
            atlas.texture_at(low(0), low(1))
        })
        .collect();
    assert!(names.iter().any(|n| *n == "Leaves"), "{names:?}");
    assert!(names.iter().any(|n| *n == "Bark"), "{names:?}");

    assert!(near(&Same("plains", VOID, None)).is_none());
    // Uçlardaki yükseklikler taşmaz, belleği doldurmaz.
    for height in [VOID + 1, -2048, 2048, i16::MAX] {
        let _ = near(&Same("forest", height, Some(i16::MAX)));
        let _ = near(&Same("badlands", height, Some(VOID)));
        let _ = near(&Same("frozen_ocean", height, Some(height)));
        let _ = guess_far(
            &Same("jungle", height, None),
            &atlas,
            World::Overworld,
            0,
            0,
        );
    }
}

#[test]
fn guesses_fill_the_edge_of_the_real_world() {
    let folder = Folder::new();
    let mut w = synth::overworld();
    w.write(&folder.region("overworld"), Format::New);
    let map = folder.open();
    let (seed, world) = (&synth::Seed, World::Overworld);
    // Dünya x 192'de biter: 128..256 karosunun yarısı gerçektir.
    let half = map.far(world, 1, 0).unwrap();
    assert_eq!(faces(&half.solid)[3] + faces(&half.clear)[3], 64.0 * 128.0);
    let full = map.far_with(seed, world, 1, 0).unwrap();
    let covered = |p: &Piece| {
        let beds = quads(&p.clear).filter(|q| q[0].spare == 1).map(area);
        faces(&p.solid)[3] - beds.sum::<f32>() + faces(&p.clear)[3]
    };
    assert_eq!(covered(&full), 128.0 * 128.0);
    // Her yer kayıtlıysa tahmin kullanılmaz, hiçbir yer değilse yalnızca o vardır.
    let atlas = map.atlas();
    assert!(map.solid_with(seed, world, 2, 1) == map.solid(world, 2, 1));
    assert!(map.solid_with(seed, world, 20, 20) == guess_near(seed, &atlas, world, 20, 20));
    assert!(map.far_with(seed, world, 9, 9) == guess_far(seed, &atlas, world, 9, 9));
    assert!(map.far_with(seed, World::Nether, 0, 0).is_none());
    assert!(map.far_with(seed, world, i32::MAX, i32::MIN).is_none());
    assert!(map.solid_with(seed, world, i32::MAX, i32::MIN).is_none());
    assert!(map.stamp_with(world, i32::MAX, 0).is_none());

    // Sınırın iki yanından bakınca arada delik yoktur. Dağlar yüksek: ışın yandan girmesin.
    let pieces: Vec<_> = (0..81)
        .map(|i| (2 + i % 9, -4 + i / 9))
        .map(|(x, z)| {
            let piece = map.solid_with(seed, world, x, z).unwrap();
            ([x * 32, z * 32], piece)
        })
        .collect();
    let picture = plain_picture(&atlas);
    for look in synth::rays::LOOKS {
        let holes = synth::rays::holes(&pieces, &picture, [192, 0], 64.0, look);
        assert!(holes.is_empty(), "{look:?}: {} {:?}", holes.len(), holes[0]);
    }

    // Komşuya ilk chunk gelince kimlik değişir, uzaktakininki değişmez.
    let stamps = |map: &Map| {
        [
            map.stamp_with(world, 6, 0),
            map.far_stamp_with(world, 1, 0),
            map.stamp_with(world, 20, 20),
        ]
    };
    let before = stamps(&map);
    assert!(before.iter().all(Option::is_some));
    assert!(map.stamp(world, 6, 0).is_none());
    w.set(190, 90, 1, "red_wool");
    w.save(11, 0);
    w.write(&folder.region("overworld"), Format::New);
    map.refresh();
    let after = stamps(&map);
    assert!(before[0] != after[0] && before[1] != after[1] && before[2] == after[2]);
}

// ---- Diske yazılmamış bloklar ----

const LIVE_WORLDS: [(World, &str); 3] = [
    (World::Overworld, "overworld"),
    (World::Nether, "the_nether"),
    (World::End, "the_end"),
];

/// Ağaçlı, mağaralı, ışığı oyundaki gibi yazılmış küçük dünya ve parça (0, 0) çevresinde bir krater,
/// bir çatı deliği, konmuş bloklar. Hepsi parça ve karo sınırına da taşar.
fn before_and_after() -> (Synth, Vec<BlockChange>) {
    let mut w = Synth::new();
    for (x, z) in (-48..80).flat_map(|x| (-48..80).map(move |z| (x, z))) {
        w.column(x, z, 40, 63, "stone");
        w.set(x, 63, z, "grass_block[snowy=false]");
        // Yerin altında salon.
        if (4..28).contains(&x) && (4..28).contains(&z) {
            w.column(x, z, 50, 58, "air");
        }
    }
    let mut changes = Vec::new();
    for (x, y, z) in
        (-7..8).flat_map(|x| (-7..8).flat_map(move |z| (52..64).map(move |y| (x, y, z))))
    {
        if x * x + z * z + (y - 63) * (y - 63) < 50 {
            changes.push(change(x, y, z, None));
        }
    }
    for y in 58..64 {
        changes.push(change(16, y, 16, None));
    }
    changes.push(change(20, 64, 20, Some("oak_planks")));
    // Deneme dünyasının ışığı tam küpleri bilir; basamağın yerine gövde.
    changes.push(change(31, 64, 31, Some("oak_log[axis=x]")));
    changes.push(change(5, 62, 20, Some("gold_block")));
    // Sonra gelen geçerlidir.
    changes.push(change(24, 64, 4, Some("stone")));
    changes.push(change(24, 64, 4, None));
    (w, changes)
}

fn save(w: &mut Synth, changes: &[BlockChange]) {
    for c in changes {
        let block = c.block.as_deref().unwrap_or("air");
        w.set(c.x, c.y, c.z, block.trim_start_matches("minecraft:"));
        w.save(c.x >> 4, c.z >> 4);
    }
}

#[test]
fn blocks_not_saved_yet_look_like_saved_ones() {
    for (world, name) in LIVE_WORLDS {
        let (old, new) = (Folder::new(), Folder::new());
        let (mut w, changes) = before_and_after();
        w.shine();
        w.write(&old.region(name), Format::New);
        let live = old.open();
        let views = |map: &Map| {
            let near = (-1..2).flat_map(|x| (-1..2).map(move |z| (x, z)));
            let near: Vec<_> = near.map(|(x, z)| map.solid(world, x, z)).collect();
            let far = [(-1, -1), (0, 0)].map(|(x, z)| map.far(world, x, z));
            let tiles = [(0, 0, 0), (0, -1, 0), (1, 0, 0), (3, 0, 0)];
            let tiles = tiles.map(|(zoom, x, z)| map.tile(world, zoom, x, z));
            (near, far, tiles)
        };
        let stamps = |map: &Map| {
            [
                map.stamp(world, 0, 0),
                map.stamp(world, -1, 0),
                map.far_stamp(world, 0, 0),
                map.stamp_with(world, 0, 0),
            ]
        };
        let (first, before) = (views(&live), stamps(&live));
        let told = live.overlay(world, &changes, SystemTime::now());
        let told: HashSet<_> = told.iter().map(|t| (t.zoom, t.x, t.z)).collect();
        for tile in [
            (0, 0, 0),
            (0, -1, 0),
            (0, 0, -1),
            (0, -1, -1),
            (1, 0, 0),
            (8, 0, 0),
        ] {
            assert!(told.contains(&tile), "{tile:?}");
        }
        for (a, b) in before.iter().zip(stamps(&live)) {
            assert!(b.is_some() && *a != b);
        }

        save(&mut w, &changes);
        w.shine();
        w.write(&new.region(name), Format::New);
        let (live, saved) = (views(&live), views(&new.open()));
        assert!(live.0 != first.0 && live.1 != first.1 && live.2 != first.2);
        for (i, (live, saved)) in live.0.iter().zip(&saved.0).enumerate() {
            assert!(live == saved, "{world:?} parça {i}");
        }
        assert!(live.1 == saved.1, "{world:?} uzak");
        assert!(live.2 == saved.2, "{world:?} karo");
    }
}

/// Oyun chunk'ı yazınca bekleyen blok ancak diskte de varsa bırakılır.
#[test]
fn a_save_racing_with_the_change_does_not_bring_the_old_block_back() {
    let folder = Folder::new();
    let region = folder.region("overworld");
    let mut w = flat(0..2, 0..2);
    w.write(&region, Format::New);
    let map = folder.open();
    let world = World::Overworld;
    let look = |map: &Map| (map.tile(world, 0, 0, 0), map.solid(world, 0, 0));
    let old = look(&map);
    // Deneme dünyasında chunk 1000. saniyede yazılır, her kayıtta bir saniye sonra.
    let at = |seconds| SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(seconds);
    let gold = [change(3, 63, 3, Some("gold_block"))];
    map.overlay(world, &gold, at(1001));
    let new = look(&map);
    assert!(new.0 != old.0 && new.1 != old.1);

    // Aynı saniyede yazılan chunk'ta daha eski blok var.
    w.save(0, 0);
    w.write(&region, Format::New);
    assert!(map.refresh().is_empty(), "görünüş değişmedi");
    assert!(look(&map) == new);

    // Sonraki kayıtta blok da var: bırakılır, yine bir şey değişmez.
    w.set(3, 63, 3, "gold_block");
    w.save(0, 0);
    w.write(&region, Format::New);
    assert!(map.refresh().is_empty());
    assert!(look(&map) == new);
    // Bırakıldığı için artık yalnız disk geçerlidir.
    w.set(3, 63, 3, "grass_block[snowy=false]");
    w.save(0, 0);
    w.write(&region, Format::New);
    assert!(!map.refresh().is_empty());
    assert!(look(&map) == old);

    // Aracının kaçırdığı değişiklik: yeterince sonra yazılan chunk her durumda kazanır.
    map.overlay(world, &gold, at(1003));
    assert!(look(&map) == new);
    for _ in 0..15 {
        w.save(0, 0);
    }
    w.write(&region, Format::New);
    assert!(!map.refresh().is_empty());
    assert!(look(&map) == old);

    // Sunucu kapanınca hepsi düşer.
    map.overlay(world, &gold, SystemTime::now());
    assert!(!map.clear_overlay().is_empty() && map.clear_overlay().is_empty());
    assert!(look(&map) == old);
}

#[test]
fn a_change_in_a_chunk_not_on_disk_waits_for_it() {
    let folder = Folder::new();
    let region = folder.region("overworld");
    let mut w = flat(0..1, 0..1);
    w.write(&region, Format::New);
    let map = folder.open();
    let far = [
        change(170, 63, 5, Some("gold_block")),
        change(170, 90, 5, Some("stone")),
    ];
    assert!(
        map.overlay(World::Overworld, &far, SystemTime::now())
            .is_empty()
    );
    assert!(map.solid(World::Overworld, 5, 0).is_none());
    for (x, z) in (160..176).flat_map(|x| (0..16).map(move |z| (x, z))) {
        w.column(x, z, 60, 64, "dirt");
    }
    w.write(&region, Format::New);
    assert!(!map.refresh().is_empty());
    let piece = map.solid(World::Overworld, 5, 0).unwrap();
    // Chunk'ın en üst bölümünün de üstüne konan blok.
    assert!(piece.solid.iter().any(|v| v.at[1] == 91 * 16));
}
