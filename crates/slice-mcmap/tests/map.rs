mod synth;

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::SystemTime;

use slice_mcmap::{Error, MAX_ZOOM, Map, World};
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
fn old_and_new_chunk_formats_look_the_same() {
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
    let images = [Format::Old, Format::New].map(|format| {
        let folder = Folder::new();
        w.write(&folder.region("overworld"), format);
        tile(&folder.open(), 0, 0, 0)
    });
    assert!(images[0].0 == images[1].0);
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
        let nbt = w.nbt((x, 0), Format::New);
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
        folder.open().tile(World::Overworld, 0, 0, 0);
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
    let folder = Folder::new();
    let mut w = flat(0..2, 0..1);
    w.proto.push((1, 0));
    w.write(&folder.region("overworld"), Format::New);
    let image = tile(&folder.open(), 0, 0, 0);
    assert!(is_green(image.block(8, 8)));
    assert_eq!(image.block(24, 8), [0; 4]);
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
    let pngs = std::thread::scope(|scope| {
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
        for round in 0..3 {
            w.set(-5, 63, round, "red_wool");
            w.save(-1, 0);
            w.write(&region, Format::New);
            map.refresh();
        }
        threads
            .into_iter()
            .map(|t| t.join().unwrap())
            .collect::<HashSet<_>>()
    });
    assert_eq!(pngs.len(), 3, "her zoom için tek sonuç");
    map.refresh();
    assert!(is_red(tile(&map, 0, -1, 0).block(123, 2)));
}
