//! Sentetik Minecraft dünyası: oyunu çalıştırmadan gerçek biçimde bölge dosyası yazar.
//! Testler ve `examples/sentetik.rs` kullanır.
#![allow(dead_code)]

pub mod rays;

use std::collections::{BTreeMap, HashMap};
use std::io::Write;
use std::path::Path;

const BOTTOM: i32 = -64;
const HEIGHT: usize = 320;

#[derive(Clone, Copy, PartialEq)]
pub enum Format {
    /// 1.2 – 1.12: `Blocks`, `Add`, `Data`; biyomlar bayt.
    Numbers,
    /// 1.13 – 1.15: `Level`, dizinler kelimeler arasında taşar.
    Spanning,
    /// 1.16 – 1.17: `Level`, dizinler taşmaz, biyomlar sayı.
    Level,
    /// 1.18 – 26.2: `Name`/`Properties`, `Status`, 4×4×4 biyom.
    Old,
    /// 26.4: `id`/`properties` ve düz metin, `status`, blok başına biyom.
    New,
}

struct Chunk {
    blocks: Vec<u16>,
    stamp: u32,
}

#[derive(Default)]
pub struct Synth {
    chunks: BTreeMap<(i32, i32), Chunk>,
    /// 0 her zaman hava.
    states: Vec<String>,
    ids: HashMap<String, u16>,
    biomes: HashMap<(i32, i32), &'static str>,
    /// Yarım üretilmiş yazılacak chunk'lar.
    pub proto: Vec<(i32, i32)>,
    /// Hesaplanmış gök ışığı; boşsa her yer 15 yazılır.
    light: HashMap<(i32, i32), Vec<u8>>,
    /// Chunk'ta başlayan yapılar: ad ve ilk parçanın kutusu (`x0, z0, x1, z1`).
    pub starts: Vec<((i32, i32), &'static str, [i32; 4])>,
}

impl Synth {
    pub fn new() -> Self {
        let mut synth = Self::default();
        synth.id("air");
        synth
    }

    fn id(&mut self, state: &str) -> u16 {
        if let Some(id) = self.ids.get(state) {
            return *id;
        }
        let id = self.states.len() as u16;
        self.states.push(state.to_owned());
        self.ids.insert(state.to_owned(), id);
        id
    }

    /// `state`: "wheat[age=7]" gibi. Chunk yoksa boş olarak doğar.
    pub fn set(&mut self, x: i32, y: i32, z: i32, state: &str) {
        let id = self.id(state);
        let chunk = self.chunk(x >> 4, z >> 4);
        chunk.blocks[place(x, y, z)] = id;
    }

    pub fn get(&self, x: i32, y: i32, z: i32) -> &str {
        let chunk = self.chunks.get(&(x >> 4, z >> 4));
        &self.states[chunk.map_or(0, |c| c.blocks[place(x, y, z)]) as usize]
    }

    pub fn column(&mut self, x: i32, z: i32, from: i32, to: i32, state: &str) {
        for y in from..to {
            self.set(x, y, z, state);
        }
    }

    fn chunk(&mut self, x: i32, z: i32) -> &mut Chunk {
        self.chunks.entry((x, z)).or_insert_with(|| Chunk {
            blocks: vec![0; 256 * HEIGHT],
            stamp: 1000,
        })
    }

    pub fn biome(&mut self, x: i32, z: i32, name: &'static str) {
        self.biomes.insert((x >> 2, z >> 2), name);
    }

    /// Gök ışığını oyundaki gibi yayar: dik inen azalmaz, yana ve yapraktan geçen bir azalır.
    pub fn shine(&mut self) {
        // 0 geçirmez, 1 yaprak ve su, 2 hava ve bitki.
        let clear: Vec<u8> = self
            .states
            .iter()
            .map(|state| {
                let name = state.split('[').next().unwrap();
                let thin = [
                    "air",
                    "grass",
                    "litter",
                    "vine",
                    "propagule",
                    "petals",
                    "carpet",
                    "poppy",
                    "roots",
                    "fence",
                    "lantern",
                    "torch",
                ];
                if name.ends_with("_leaves") || name == "water" {
                    1
                } else if thin.iter().any(|end| name.ends_with(end)) && name != "mangrove_roots" {
                    2
                } else {
                    0
                }
            })
            .collect();
        let blank = |_| vec![0u8; 256 * HEIGHT];
        self.light = self.chunks.keys().map(|at| (*at, blank(at))).collect();
        let mut edge = Vec::new();
        for (at, chunk) in &self.chunks {
            let light = self.light.get_mut(at).unwrap();
            for column in 0..256 {
                let mut level = 15u8;
                for y in (0..HEIGHT).rev() {
                    let cell = y * 256 + column;
                    match clear[chunk.blocks[cell] as usize] {
                        0 => break,
                        1 => level = level.saturating_sub(1),
                        _ => {}
                    }
                    light[cell] = level;
                    let (x, z) = ((column % 16) as i32, (column / 16) as i32);
                    edge.push((at.0 * 16 + x, y as i32, at.1 * 16 + z));
                }
            }
        }
        while !edge.is_empty() {
            let mut next = Vec::new();
            for (x, y, z) in edge {
                let find = |x: i32, y: i32, z: i32| (y * 256 + (z & 15) * 16 + (x & 15)) as usize;
                let level = self.light[&(x >> 4, z >> 4)][find(x, y, z)];
                for (dx, dy, dz) in [
                    (1, 0, 0),
                    (-1, 0, 0),
                    (0, 1, 0),
                    (0, -1, 0),
                    (0, 0, 1),
                    (0, 0, -1),
                ] {
                    let (x, y, z) = (x + dx, y + dy, z + dz);
                    let Some(chunk) = self.chunks.get(&(x >> 4, z >> 4)) else {
                        continue;
                    };
                    if !(0..HEIGHT as i32).contains(&y)
                        || clear[chunk.blocks[find(x, y, z)] as usize] == 0
                    {
                        continue;
                    }
                    let light = self.light.get_mut(&(x >> 4, z >> 4)).unwrap();
                    if light[find(x, y, z)] + 1 < level {
                        light[find(x, y, z)] = level - 1;
                        next.push((x, y, z));
                    }
                }
            }
            edge = next;
        }
    }

    /// Chunk yeniden kaydedilmiş gibi zaman damgasını ilerletir.
    pub fn save(&mut self, x: i32, z: i32) {
        self.chunk(x, z).stamp += 1;
    }

    /// Bütün chunk'ları `dir` içine bölge dosyaları olarak yazar.
    pub fn write(&self, dir: &Path, format: Format) {
        self.write_mixed(dir, |_| format);
    }

    /// Her chunk'ı kendi biçiminde yazar: güncellenmiş dünya gibi.
    pub fn write_mixed(&self, dir: &Path, format: impl Fn((i32, i32)) -> Format) {
        std::fs::create_dir_all(dir).unwrap();
        let mut regions: BTreeMap<(i32, i32), Vec<(i32, i32)>> = BTreeMap::new();
        for at in self.chunks.keys() {
            regions.entry((at.0 >> 5, at.1 >> 5)).or_default().push(*at);
        }
        for ((rx, rz), chunks) in regions {
            let mut file = vec![0u8; 8192];
            for at in chunks {
                let mut zip =
                    flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
                zip.write_all(&self.nbt(at, format(at))).unwrap();
                let packed = zip.finish().unwrap();
                let first = file.len() / 4096;
                file.extend((packed.len() as u32 + 1).to_be_bytes());
                file.push(2);
                file.extend(packed);
                file.resize(file.len().div_ceil(4096) * 4096, 0);
                let sectors = file.len() / 4096 - first;
                let entry = (at.1.rem_euclid(32) * 32 + at.0.rem_euclid(32)) as usize * 4;
                let place = (first as u32) << 8 | sectors as u32;
                file[entry..entry + 4].copy_from_slice(&place.to_be_bytes());
                let stamp = self.chunks[&at].stamp.to_be_bytes();
                file[4096 + entry..4100 + entry].copy_from_slice(&stamp);
            }
            std::fs::write(dir.join(format!("r.{rx}.{rz}.mca")), file).unwrap();
        }
    }

    /// 1.18 öncesi. Yalnızca y 0..256 yazılır; o sürümlerde altı yoktu.
    fn old_nbt(&self, at: (i32, i32), format: Format) -> Vec<u8> {
        let spanning = format == Format::Spanning;
        let mut n = Nbt(vec![10, 0, 0]);
        n.int("DataVersion", if spanning { 2230 } else { 2586 });
        n.tag(10, "Level");
        n.int("xPos", at.0);
        n.int("zPos", at.1);
        let half = self.proto.contains(&at);
        n.string("Status", if half { "features" } else { "full" });
        n.tag(11, "Biomes");
        n.0.extend(1024u32.to_be_bytes());
        for cell in 0..1024 {
            let at = (at.0 * 4 + cell % 4, at.1 * 4 + cell / 4 % 4);
            let number = match self.biomes.get(&at).copied().unwrap_or("plains") {
                "plains" => 1,
                "forest" => 4,
                "dark_forest" => 29,
                "swamp" => 6,
                "snowy_slopes" => 13,
                "crimson_forest" => 171,
                "soul_sand_valley" => 170,
                _ => 8i32,
            };
            n.0.extend(number.to_be_bytes());
        }
        self.structures(&mut n, at, "Structures", "Starts");
        let blocks = &self.chunks[&at].blocks[(-BOTTOM * 256) as usize..];
        // Boş bölüm yazılmaz; en altta yalnızca ışık taşıyan bir bölüm olur.
        let full = |section: &&[u16]| section.iter().any(|id| *id != 0);
        n.list("Sections", 10, 1 + blocks.chunks(4096).filter(full).count());
        n.tag(1, "Y");
        n.0.push(-1i8 as u8);
        n.end();
        for (i, section) in blocks.chunks(4096).enumerate() {
            if full(&section) {
                n.tag(1, "Y");
                n.0.push(i as u8);
                self.palette(&mut n, section, format);
                n.end();
            }
        }
        n.end();
        n.end();
        n.0
    }

    pub fn nbt(&self, at: (i32, i32), format: Format) -> Vec<u8> {
        if format == Format::Numbers {
            return self.number_nbt(at);
        }
        if matches!(format, Format::Spanning | Format::Level) {
            return self.old_nbt(at, format);
        }
        let new = format == Format::New;
        let mut n = Nbt(vec![10, 0, 0]);
        n.int("DataVersion", if new { 5000 } else { 2860 });
        n.int("xPos", at.0);
        n.int("zPos", at.1);
        n.int("yPos", BOTTOM >> 4);
        let status = if self.proto.contains(&at) {
            "minecraft:features"
        } else {
            "minecraft:full"
        };
        n.string(if new { "status" } else { "Status" }, status);
        // Okuyucunun atlaması gereken, gerçek chunk'larda da olan alanlar.
        n.tag(10, "Heightmaps");
        n.longs("WORLD_SURFACE", &[7; 37]);
        n.end();
        n.list("block_entities", 0, 0);

        self.structures(&mut n, at, "structures", "starts");
        let blocks = &self.chunks[&at].blocks;
        n.list("sections", 10, HEIGHT / 16);
        for (i, section) in blocks.chunks(4096).enumerate() {
            n.tag(1, "Y");
            n.0.push((i as i32 + (BOTTOM >> 4)) as u8);
            n.tag(10, "block_states");
            self.palette(&mut n, section, format);
            n.end();
            n.tag(10, "biomes");
            self.section_biomes(&mut n, at, new);
            n.end();
            n.tag(7, "SkyLight");
            n.0.extend(2048u32.to_be_bytes());
            match self.light.get(&at) {
                Some(light) => {
                    let pairs = light[i * 4096..][..4096].as_chunks::<2>().0;
                    n.0.extend(pairs.iter().map(|p| p[1] << 4 | p[0]));
                }
                None => n.0.extend([0xff; 2048]),
            }
            n.end();
        }
        n.end();
        n.0
    }

    /// Yalnızca y 0..256. Işık yazılmaz: 1.12'de ışıklandırılmamış chunk da olur.
    fn number_nbt(&self, at: (i32, i32)) -> Vec<u8> {
        let mut n = Nbt(vec![10, 0, 0]);
        n.int("DataVersion", 1343);
        n.tag(10, "Level");
        n.int("xPos", at.0);
        n.int("zPos", at.1);
        n.tag(1, "TerrainPopulated");
        n.0.push(!self.proto.contains(&at) as u8);
        n.tag(7, "Biomes");
        n.0.extend(256u32.to_be_bytes());
        for column in 0..256 {
            let at = (at.0 * 4 + column % 16 / 4, at.1 * 4 + column / 64);
            n.0.push(match self.biomes.get(&at).copied().unwrap_or("plains") {
                "swamp" => 6,
                "forest" => 4,
                "dark_forest" => 29,
                "snowy_slopes" => 13,
                _ => 1,
            });
        }
        let blocks = &self.chunks[&at].blocks[(-BOTTOM * 256) as usize..];
        let full = |section: &&[u16]| section.iter().any(|id| *id != 0);
        n.list("Sections", 10, blocks.chunks(4096).filter(full).count());
        for (i, section) in blocks.chunks(4096).enumerate() {
            if !full(&section) {
                continue;
            }
            let numbers: Vec<(u16, u8)> = section
                .iter()
                .map(|id| number(&self.states[*id as usize]))
                .collect();
            let halves = |pick: &dyn Fn(&(u16, u8)) -> u8| -> Vec<u8> {
                let pairs = numbers.as_chunks::<2>().0.iter();
                pairs.map(|p| pick(&p[1]) << 4 | pick(&p[0])).collect()
            };
            n.tag(1, "Y");
            n.0.push(i as u8);
            n.bytes("Blocks", numbers.iter().map(|(id, _)| *id as u8).collect());
            if numbers.iter().any(|(id, _)| *id > 255) {
                n.bytes("Add", halves(&|(id, _)| (id >> 8) as u8));
            }
            n.bytes("Data", halves(&|(_, data)| *data));
            n.end();
        }
        n.end();
        n.end();
        n.0
    }

    fn structures(&self, n: &mut Nbt, at: (i32, i32), outer: &str, inner: &str) {
        n.tag(10, outer);
        n.tag(10, "References");
        n.end();
        n.tag(10, inner);
        for (_, name, [x0, z0, x1, z1]) in self.starts.iter().filter(|s| s.0 == at) {
            n.tag(10, name);
            n.string("id", name);
            n.int("ChunkX", at.0);
            n.int("ChunkZ", at.1);
            n.list("Children", 10, 2);
            for shift in [0, 100] {
                n.tag(11, "BB");
                n.0.extend(6u32.to_be_bytes());
                for v in [x0 + shift, 60, z0 + shift, x1 + shift, 80, z1 + shift] {
                    n.0.extend(v.to_be_bytes());
                }
                n.string("id", "minecraft:jigsaw");
                n.end();
            }
            n.end();
        }
        // Bakılıp bulunamayan yapı da kaydedilir.
        n.tag(10, "minecraft:mansion");
        n.string("id", "INVALID");
        n.end();
        n.end();
        n.end();
    }

    fn palette(&self, n: &mut Nbt, section: &[u16], format: Format) {
        let new = format == Format::New;
        let old = matches!(format, Format::Spanning | Format::Level);
        let mut palette: Vec<u16> = Vec::new();
        let mut slots = vec![usize::MAX; self.states.len()];
        let cells: Vec<usize> = section
            .iter()
            .map(|id| {
                let slot = &mut slots[*id as usize];
                if *slot == usize::MAX {
                    *slot = palette.len();
                    palette.push(*id);
                }
                *slot
            })
            .collect();
        let states: Vec<&str> = palette
            .iter()
            .map(|id| &*self.states[*id as usize])
            .collect();
        let plain = states.iter().all(|state| !state.contains('['));
        let field = if old { "Palette" } else { "palette" };
        n.list(field, if new && plain { 8 } else { 10 }, states.len());
        for state in states {
            let (name, props) = state.split_once('[').unwrap_or((state, ""));
            let name = format!("minecraft:{name}");
            if new && plain {
                n.text(&name);
                continue;
            }
            let short = new && props.is_empty();
            n.string(
                if short {
                    ""
                } else if new {
                    "id"
                } else {
                    "Name"
                },
                &name,
            );
            if !props.is_empty() {
                n.tag(10, if new { "properties" } else { "Properties" });
                for prop in props.trim_end_matches(']').split(',') {
                    let (key, value) = prop.split_once('=').unwrap();
                    n.string(key, value);
                }
                n.end();
            }
            n.end();
        }
        if format == Format::Spanning {
            let bits = (usize::BITS - (palette.len() - 1).leading_zeros()).max(4) as usize;
            let mut words = vec![0u64; 64 * bits];
            for (i, cell) in cells.iter().enumerate() {
                for bit in 0..bits {
                    let at = i * bits + bit;
                    words[at / 64] |= ((cell >> bit & 1) as u64) << (at % 64);
                }
            }
            n.longs("BlockStates", &words);
        } else if old {
            // Tek bloklu bölümün de dizisi yazılır.
            pack_as(n, "BlockStates", &cells, palette.len().max(2), 4);
        } else {
            pack(n, &cells, palette.len(), 4);
        }
    }

    fn section_biomes(&self, n: &mut Nbt, at: (i32, i32), new: bool) {
        let (side, step) = if new { (16, 1) } else { (4, 4) };
        let mut names: Vec<&str> = Vec::new();
        let mut cells = Vec::new();
        for cell in 0..side * side * side {
            let (x, z) = (cell % side * step, cell / side % side * step);
            let at = ((at.0 * 16 + x) >> 2, (at.1 * 16 + z) >> 2);
            let name = self.biomes.get(&at).copied().unwrap_or("plains");
            let slot = names.iter().position(|n| *n == name).unwrap_or_else(|| {
                names.push(name);
                names.len() - 1
            });
            cells.push(slot);
        }
        n.list("palette", 8, names.len());
        for name in &names {
            n.text(&format!("minecraft:{name}"));
        }
        pack(n, &cells, names.len(), 1);
    }
}

fn place(x: i32, y: i32, z: i32) -> usize {
    ((y - BOTTOM) * 256 + (z & 15) * 16 + (x & 15)) as usize
}

fn pack(n: &mut Nbt, cells: &[usize], palette: usize, least: usize) {
    pack_as(n, "data", cells, palette, least);
}

fn pack_as(n: &mut Nbt, name: &str, cells: &[usize], palette: usize, least: usize) {
    if palette < 2 {
        return;
    }
    let bits = (usize::BITS - (palette - 1).leading_zeros()) as usize;
    let bits = bits.max(least);
    let words: Vec<u64> = cells
        .chunks(64 / bits)
        .map(|cells| {
            let each = cells.iter().enumerate();
            each.fold(0, |word, (i, cell)| word | (*cell as u64) << (i * bits))
        })
        .collect();
    n.longs(name, &words);
}

/// Kütüphanedeki tablodan bağımsız, elle yazılmış birkaç kimlik.
fn number(state: &str) -> (u16, u8) {
    match state {
        "air" | "cave_air" => (0, 0),
        "stone" => (1, 0),
        "granite" => (1, 1),
        "andesite" => (1, 5),
        "grass_block[snowy=false]" => (2, 0),
        "dirt" => (3, 0),
        "cobblestone" => (4, 0),
        "oak_planks" => (5, 0),
        "birch_planks" => (5, 2),
        "bedrock" => (7, 0),
        "water[level=0]" => (9, 0),
        "lava[level=0]" => (11, 0),
        "sand" => (12, 0),
        "gravel" => (13, 0),
        "oak_log[axis=y]" => (17, 0),
        "oak_log[axis=x]" => (17, 4),
        "red_wool" => (35, 14),
        "light_gray_wool" => (35, 8),
        "poppy" => (38, 0),
        "short_grass" => (31, 1),
        "oak_stairs[facing=east,half=bottom]" => (53, 0),
        "oak_stairs[facing=south,half=bottom]" => (53, 2),
        "wheat[age=7]" => (59, 7),
        "oak_door[facing=south,half=lower,hinge=right,open=true]" => (64, 5),
        "oak_door[facing=south,half=upper,hinge=right,open=true]" => (64, 9),
        "snow[layers=2]" => (78, 1),
        "netherrack" => (87, 0),
        "glowstone" => (89, 0),
        "stone_slab[type=bottom]" => (44, 0),
        "oak_fence" => (85, 0),
        "vine[east=false,north=true,south=false,up=false,west=false]" => (106, 4),
        // Forge'un bu dünyada verdiği numaralar; bkz. `level_dat`.
        "ruby_block" => (300, 0),
        "zorp" => (4095, 15),
        other => panic!("numarası yok: {other}"),
    }
}

/// 1.12 Forge (`Registries`) ya da 1.7 (`ItemData`) kaydı olan `level.dat`.
pub fn level_dat(world: &Path, blocks: &[(&str, i32)], modern: bool) {
    let mut n = Nbt(vec![10, 0, 0]);
    n.tag(10, "Data");
    n.string("LevelName", "deneme");
    n.end();
    n.tag(10, "FML");
    let entries = |n: &mut Nbt, prefix: &str| {
        for (name, id) in blocks {
            n.string("K", &format!("{prefix}{name}"));
            n.int("V", *id);
            n.end();
        }
    };
    if modern {
        n.tag(10, "Registries");
        for (registry, shift) in [("minecraft:items", "yanlis"), ("minecraft:blocks", "")] {
            n.tag(10, registry);
            n.list("ids", 10, blocks.len());
            entries(&mut n, shift);
            n.end();
        }
        n.end();
    } else {
        n.list("ItemData", 10, blocks.len() * 2);
        entries(&mut n, "\u{1}");
        entries(&mut n, "\u{2}yanlis");
    }
    n.end();
    n.end();
    std::fs::create_dir_all(world).unwrap();
    let file = std::fs::File::create(world.join("level.dat")).unwrap();
    let mut zip = flate2::write::GzEncoder::new(file, flate2::Compression::fast());
    zip.write_all(&n.0).unwrap();
    zip.finish().unwrap();
}

struct Nbt(Vec<u8>);

impl Nbt {
    fn text(&mut self, text: &str) {
        self.0.extend((text.len() as u16).to_be_bytes());
        self.0.extend(text.as_bytes());
    }
    fn tag(&mut self, tag: u8, name: &str) {
        self.0.push(tag);
        self.text(name);
    }
    fn end(&mut self) {
        self.0.push(0);
    }
    fn bytes(&mut self, name: &str, values: Vec<u8>) {
        self.tag(7, name);
        self.0.extend((values.len() as u32).to_be_bytes());
        self.0.extend(values);
    }
    fn int(&mut self, name: &str, value: i32) {
        self.tag(3, name);
        self.0.extend(value.to_be_bytes());
    }
    fn string(&mut self, name: &str, value: &str) {
        self.tag(8, name);
        self.text(value);
    }
    fn longs(&mut self, name: &str, values: &[u64]) {
        self.tag(12, name);
        self.0.extend((values.len() as u32).to_be_bytes());
        self.0.extend(values.iter().flat_map(|v| v.to_be_bytes()));
    }
    fn list(&mut self, name: &str, tag: u8, count: usize) {
        self.tag(9, name);
        self.0.push(tag);
        self.0.extend((count as u32).to_be_bytes());
    }
}

// ---- Örnek dünyalar ----

fn hash(x: i32, z: i32, salt: u32) -> f32 {
    let mut n = (x as u32)
        .wrapping_mul(0x9e37_79b1)
        .wrapping_add((z as u32).wrapping_mul(0x85eb_ca77))
        .wrapping_add(salt.wrapping_mul(0xc2b2_ae3d));
    n = (n ^ n >> 15).wrapping_mul(0x2c1b_3c6d);
    n = (n ^ n >> 12).wrapping_mul(0x297a_2d39);
    (n ^ n >> 15) as f32 / u32::MAX as f32
}

fn fbm(mut x: f32, mut z: f32, salt: u32) -> f32 {
    let (mut weight, mut total, mut sum) = (0.5, 0.0, 0.0);
    for _ in 0..4 {
        let (i, j) = (x.floor(), z.floor());
        let ease = |t: f32| t * t * (3.0 - 2.0 * t);
        let (u, v) = (ease(x - i), ease(z - j));
        let at = |a: i32, b: i32| hash(i as i32 + a, j as i32 + b, salt);
        let top = at(0, 0) * (1.0 - u) + at(1, 0) * u;
        let low = at(0, 1) * (1.0 - u) + at(1, 1) * u;
        sum += weight * (top * (1.0 - v) + low * v);
        total += weight;
        weight *= 0.5;
        (x, z) = (x * 1.62 - z * 1.18 + 5.2, x * 1.18 + z * 1.62 + 1.3);
    }
    sum / total
}

/// Dere, göl, köy, orman ve karlı dağ. x −192..192, z −128..128; köy (0, 0) çevresinde.
const SEA: i32 = 62;

fn village(x: i32, z: i32) -> f32 {
    (x as f32 / 44.0).hypot(z as f32 / 34.0)
}

/// `overworld` arazisinin yüksekliği; dünyanın dışında da sürer.
fn height(x: i32, z: i32) -> i32 {
    let (fx, fz) = (x as f32, z as f32);
    let mut y = 55.0 + fbm(fx * 0.014 + 4.0, fz * 0.014 + 9.0, 1) * 27.0;
    let far = ((fx - 60.0) / 50.0).clamp(0.0, 1.0) * ((-fz + 10.0) / 50.0).clamp(0.0, 1.0);
    y += (fbm(fx * 0.017 + 30.0, fz * 0.017, 5) - 0.36).max(0.0) * 170.0 * far;
    let v = village(x, z);
    y = 67.0 + (y - 67.0) * ((v - 0.8) / 0.6).clamp(0.0, 1.0);
    // Dere batıdan geçip güneydeki göle açılır.
    let bed = -58.0 + (fz * 0.035).sin() * 16.0 + (fbm(fz * 0.03, 3.0, 8) - 0.5) * 34.0;
    let river = ((fx - bed).abs() - 7.0) / 9.0;
    let lake = ((fx + 10.0) / 58.0).hypot((fz - 84.0) / 30.0);
    let lake = (lake + (fbm(fx * 0.04, fz * 0.04, 6) - 0.5) * 0.7 - 1.0) * 3.0;
    let wet = river.min(lake).clamp(-1.0, 1.0);
    if wet < 1.0 {
        let keep = (wet + 1.0) / 2.0;
        y = y * keep + 54.0 * (1.0 - keep);
    }
    y as i32
}

fn overworld_biome(x: i32, z: i32, y: i32) -> &'static str {
    let dark = fbm(x as f32 * 0.022 + 60.0, z as f32 * 0.022 + 20.0, 41);
    match (dark, y) {
        (_, 90..) => "snowy_slopes",
        (d, _) if d > 0.55 && village(x, z) > 1.0 => "dark_forest",
        (d, _) if d > 0.47 && village(x, z) > 1.0 => "forest",
        _ => "plains",
    }
}

/// `overworld` arazisini tohumdan hesaplanmış gibi verir: köy ve ağaç bilgisi yoktur.
pub struct Seed;

impl slice_mcmap::Guess for Seed {
    fn surface(&self, x0: i32, z0: i32, step: u32, n: u32) -> Vec<slice_mcmap::GuessColumn<'_>> {
        let at = |i: u32| ((i % n) * step, (i / n) * step);
        let each = (0..n * n).map(at).map(|(i, j)| {
            let (x, z) = (x0 + i as i32, z0 + j as i32);
            let ground = height(x, z);
            slice_mcmap::GuessColumn {
                biome: overworld_biome(x, z, ground),
                ground: ground as i16,
                water: (ground < SEA).then_some(SEA as i16),
            }
        });
        each.collect()
    }
}

/// Dere, göl, köy, orman ve karlı dağ. x −192..192, z −128..128; köy (0, 0) çevresinde.
pub fn overworld() -> Synth {
    let mut w = Synth::new();
    for z in -128..128 {
        for x in -192..192 {
            let y = height(x, z);
            // Taşın içi de gerçekçi karışık olsun ki hız ölçümü kolaya kaçmasın.
            for deep in -64..y - 3 {
                let vein = hash(x >> 2, z >> 2, deep as u32 >> 2 & 0xffff);
                let r = hash(x, z, deep as u32);
                let rock = match (vein, deep) {
                    (_, -64) => "bedrock",
                    (v, _) if v > 0.93 && r > 0.5 => [
                        "coal_ore",
                        "iron_ore",
                        "copper_ore",
                        "deepslate_diamond_ore",
                    ][(r * 97.0) as usize % 4],
                    (v, _) if v > 0.8 => "andesite",
                    (v, _) if v > 0.7 => "granite",
                    (v, _) if v < 0.06 => "cave_air",
                    (_, ..0) => "deepslate[axis=y]",
                    _ => "stone",
                };
                w.set(x, deep, z, rock);
            }
            let snow = y > 96 + (hash(x, z, 40) * 5.0) as i32;
            let (soil, top) = match y {
                _ if snow => ("stone", "snow_block"),
                _ if y > 84 + (hash(x, z, 41) * 5.0) as i32 => ("stone", "stone"),
                ..SEA => (
                    "sand",
                    if hash(x, z, 42) > 0.8 {
                        "gravel"
                    } else {
                        "sand"
                    },
                ),
                SEA => ("sand", "sand"),
                _ => ("dirt", "grass_block[snowy=false]"),
            };
            w.column(x, z, y - 3, y, soil);
            w.set(x, y, z, top);
            w.column(x, z, y + 1, SEA + 1, "water[level=0]");
            if x & 3 == 0 && z & 3 == 0 {
                w.biome(x, z, overworld_biome(x, z, y));
            }
        }
    }

    road(&mut w, (-46, 2), (52, -6));
    road(&mut w, (2, -32), (0, 34));
    road(&mut w, (-24, 22), (0, 2));
    road(&mut w, (24, -22), (2, 0));
    for (x, z, dx, dz, crop) in [
        (-34, -22, 13, 10, "wheat[age=7]"),
        (18, 8, 15, 11, "carrots[age=5]"),
        (-28, 8, 11, 9, "potatoes[age=7]"),
    ] {
        farm(&mut w, x, z, dx, dz, crop);
    }
    for z in -5..=5i32 {
        for x in -5..=5i32 {
            if x * x + z * z < 28 {
                let stone = if hash(x, z, 9) > 0.7 {
                    "mossy_cobblestone"
                } else {
                    "stone_bricks"
                };
                w.set(x, 67, z, stone);
                w.set(x, 68, z, "air");
            }
        }
    }
    for z in -2..=2i32 {
        for x in -2..=2i32 {
            let rim = x.abs().max(z.abs()) == 2;
            w.set(
                x,
                68,
                z,
                if rim {
                    "stone_brick_slab[type=bottom]"
                } else {
                    "water[level=0]"
                },
            );
        }
    }
    for (x, z, dx, dz, wood) in [
        (-18, -15, 11, 8, "acacia"),
        (6, -15, 7, 11, "spruce"),
        (-18, -3, 8, 7, "dark_oak"),
        (8, 7, 9, 8, "mangrove"),
        (-13, 11, 12, 8, "deepslate_tile"),
        (12, -32, 10, 8, "spruce"),
        (-30, -34, 14, 9, "mangrove"),
        (34, -17, 8, 9, "acacia"),
        (-44, -14, 7, 9, "spruce"),
        (38, 6, 9, 8, "dark_oak"),
    ] {
        house(&mut w, x, z, dx, dz, wood);
    }
    for (x, z) in [
        (-7, -4),
        (6, -3),
        (3, 8),
        (-9, 8),
        (19, -17),
        (-21, -5),
        (-4, -20),
        (25, 1),
    ] {
        w.set(x, 68, z, "oak_fence");
        w.set(x, 69, z, "lantern[hanging=false]");
    }

    // Ağaçlar ve otlar
    for z in -124..124 {
        for x in -188..188 {
            let y = height(x, z);
            if !w.get(x, y, z).starts_with("grass_block") || w.get(x, y + 1, z) != "air" {
                continue;
            }
            let wood = fbm(x as f32 * 0.022 + 60.0, z as f32 * 0.022 + 20.0, 41);
            let r = hash(x, z, 31);
            if village(x, z) > 1.05 && r > if wood > 0.5 { 0.955 } else { 0.9965 } {
                let kind = match hash(x, z, 33) {
                    k if k > 0.95 => "poplar",
                    _ if wood > 0.56 => "dark_oak",
                    k if k > 0.8 => "birch",
                    _ => "oak",
                };
                let radius = if kind == "dark_oak" || hash(x, z, 34) > 0.6 {
                    3
                } else {
                    2
                };
                tree(&mut w, x, y + 1, z, radius, kind);
                continue;
            }
            let plant = match hash(x, z, 35) {
                p if p > 0.985 => "poppy",
                p if p > 0.972 => "dandelion",
                p if p > 0.965 => "oxeye_daisy",
                p if p > 0.96 => "cornflower",
                p if p > 0.90 => "short_grass",
                _ => continue,
            };
            w.set(x, y + 1, z, plant);
        }
    }
    w
}

fn road(w: &mut Synth, from: (i32, i32), to: (i32, i32)) {
    let (mut x, mut z) = from;
    while (x, z) != to {
        if (hash(x, z, 8) < 0.5 && x != to.0) || z == to.1 {
            x += (to.0 - x).signum();
        } else {
            z += (to.1 - z).signum();
        }
        for (i, j) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            for y in 63..75 {
                if w.get(x + i, y, z + j).starts_with("grass_block") {
                    w.set(x + i, y, z + j, "dirt_path");
                }
            }
        }
    }
}

fn farm(w: &mut Synth, x: i32, z: i32, dx: i32, dz: i32, crop: &str) {
    for j in 0..dz {
        for i in 0..dx {
            let edge = i == 0 || j == 0 || i == dx - 1 || j == dz - 1;
            let (floor, top) = match () {
                _ if edge => ("oak_log[axis=x]", "air"),
                _ if i == dx / 2 => ("water[level=0]", "air"),
                _ => ("farmland[moisture=7]", crop),
            };
            w.column(x + i, z + j, 68, 72, "air");
            w.set(x + i, 67, z + j, floor);
            w.set(x + i, 68, z + j, top);
        }
    }
}

fn house(w: &mut Synth, x: i32, z: i32, dx: i32, dz: i32, wood: &str) {
    let tall = dz > dx;
    let half = if tall { dx } else { dz };
    for j in 0..dz {
        for i in 0..dx {
            let wall = i == 0 || j == 0 || i == dx - 1 || j == dz - 1;
            w.set(x + i, 67, z + j, "birch_planks");
            if wall {
                w.column(x + i, z + j, 68, 71, "oak_planks");
            }
            let across = if tall { i } else { j };
            let rise = across.min(half - 1 - across);
            let first = across * 2 < half;
            let facing = match (tall, first) {
                (true, true) => "east",
                (true, false) => "west",
                (false, true) => "south",
                (false, false) => "north",
            };
            if wall {
                w.column(x + i, z + j, 71, 71 + rise, "oak_planks");
            }
            let roof = format!("{wood}_stairs[facing={facing},half=bottom]");
            w.set(x + i, 71 + rise, z + j, &roof);
        }
    }
    w.column(x + 1, z + 1, 68, 74, "cobblestone");
    // Çatı kalkınca görünecek eşya.
    w.set(x + dx - 2, 68, z + 1, "red_bed[facing=north,part=head]");
    w.set(x + dx - 2, 68, z + 2, "red_bed[facing=north,part=foot]");
    w.set(x + 2, 68, z + dz - 2, "crafting_table");
    w.set(x + 1, 68, z + dz - 2, "chest[facing=north]");
    w.set(x + dx / 2, 68, z + dz / 2, "light_blue_carpet");
}

fn tree(w: &mut Synth, x: i32, y: i32, z: i32, radius: i32, kind: &str) {
    let trunk = 3 + radius + (hash(x, z, 36) * 2.0) as i32;
    let leaves = format!("{kind}_leaves[distance=1,persistent=false]");
    for level in -2..=1i32 {
        let r = radius - level.max(0) - (level == -2) as i32;
        for j in -r..=r {
            for i in -r..=r {
                let corner = i.abs() == r && j.abs() == r;
                let ragged = corner || i.abs().max(j.abs()) == radius;
                if (corner && hash(x + i, z + j, 4) > 0.3)
                    || (ragged && hash(x + i, z + j, 5u32.wrapping_add(level as u32)) > 0.8)
                {
                    continue;
                }
                if w.get(x + i, y + trunk + level, z + j) == "air" {
                    w.set(x + i, y + trunk + level, z + j, &leaves);
                }
            }
        }
    }
    w.column(x, z, y, y + trunk, &format!("{kind}_log[axis=y]"));
}

/// Yüksek, seyrek yapraklı ağaç: taçlar arasından eğik bakınca zemin görünür.
fn tall_tree(w: &mut Synth, x: i32, y: i32, z: i32) {
    let trunk = 8 + (hash(x, z, 50) * 7.0) as i32;
    for (i, j) in (-4..=4).flat_map(|i| (-4..=4).map(move |j| (i, j))) {
        for level in -2..=1 {
            let near = i * i + j * j + level * level * 3 < 17;
            let at = [x + i, y + trunk + level, z + j];
            if near
                && hash(at[0], at[2], 60 + at[1] as u32) > 0.12
                && w.get(at[0], at[1], at[2]) == "air"
            {
                w.set(
                    at[0],
                    at[1],
                    at[2],
                    "dark_oak_leaves[distance=1,persistent=false]",
                );
            }
        }
    }
    w.column(x, z, y, y + trunk, "dark_oak_log[axis=y]");
    // Gövdeden ve taçtan sarkanlar.
    let long = (hash(x, z, 51) * trunk as f32) as i32;
    let vine = "vine[east=false,north=false,south=true,up=false,west=false]";
    w.column(x, z - 1, y + trunk - 3 - long, y + trunk - 3, vine);
    if hash(x, z, 52) > 0.5 && w.get(x + 2, y + trunk - 3, z) == "air" {
        let hanging = "mangrove_propagule[age=4,hanging=true,stage=0,waterlogged=false]";
        w.set(x + 2, y + trunk - 3, z, hanging);
    }
}

/// Kapalı tavan, lav denizi, kızıl orman, ruh kumu vadisi ve kalın duvarlar.
pub fn nether() -> Synth {
    let mut w = Synth::new();
    for z in -128..128 {
        for x in -192..192 {
            let (fx, fz) = (x as f32, z as f32);
            let floor = (18.0 + fbm(fx * 0.02 + 9.0, fz * 0.02 + 3.0, 2) * 42.0) as i32;
            let kind = fbm(fx * 0.018 + 50.0, fz * 0.018, 9);
            let ceiling = 84 + (fbm(fx * 0.05, fz * 0.05, 11) * 24.0) as i32;
            let (top, biome) = match kind {
                k if k > 0.56 => ("crimson_nylium", "crimson_forest"),
                k if k < 0.42 => ("soul_soil", "soul_sand_valley"),
                _ => ("netherrack", "nether_wastes"),
            };
            if x & 3 == 0 && z & 3 == 0 {
                w.biome(x, z, biome);
            }
            w.column(x, z, 1, floor, "netherrack");
            w.set(x, floor, z, top);
            w.column(x, z, floor + 1, 32, "lava[level=0]");
            w.column(x, z, ceiling, 127, "netherrack");
            w.set(x, 0, z, "bedrock");
            w.set(x, 127, z, "bedrock");
        }
    }
    for z in -124..124 {
        for x in -188..188 {
            let r = hash(x, z, 31);
            let top = (32..70).find(|y| w.get(x, *y, z) == "air").unwrap_or(70);
            match w.get(x, top - 1, z) {
                "crimson_nylium" if r > 0.97 => {
                    fungus(&mut w, x, top, z, "crimson_stem", "nether_wart_block")
                }
                "crimson_nylium" if r > 0.85 => w.set(x, top, z, "crimson_roots"),
                "soul_soil" if r > 0.988 => {
                    fungus(&mut w, x, top, z, "warped_stem", "warped_wart_block")
                }
                "netherrack" if r > 0.998 => w.set(x, top - 1, z, "glowstone"),
                _ => {}
            }
        }
    }
    w
}

fn fungus(w: &mut Synth, x: i32, y: i32, z: i32, stem: &str, cap: &str) {
    let tall = 4 + (hash(x, z, 3) * 5.0) as i32;
    for (level, r) in [(-1, 2i32), (0, 2), (1, 1)] {
        for j in -r..=r {
            for i in -r..=r {
                if i.abs() + j.abs() < r + 2 && hash(x + i, z + j, 6) < 0.9 {
                    w.set(x + i, y + tall + level, z + j, cap);
                }
            }
        }
    }
    w.column(x, z, y, y + tall, &format!("{stem}[axis=y]"));
}

/// Ana ada, obsidyen kuleler ve uzak adacıklar. Aradaki chunk'lar boştur.
pub fn end() -> Synth {
    let mut w = Synth::new();
    for z in -128..128 {
        for x in -192..192 {
            let (fx, fz) = (x as f32, z as f32);
            let from = (fx / 88.0).hypot(fz / 74.0) + (fbm(fx * 0.04, fz * 0.04, 3) - 0.5) * 0.5;
            let small = from > 1.4 && fbm(fx * 0.03 + 8.0, fz * 0.03 + 3.0, 6) > 0.6;
            w.set(x, 0, z, "air");
            if from < 1.0 || small {
                let top = 56 + (fbm(fx * 0.05, fz * 0.05, 8) * 9.0) as i32;
                w.column(x, z, top - 14, top, "end_stone");
                if small && hash(x, z, 31) > 0.98 {
                    w.column(x, z, top, top + 5, "chorus_plant");
                    w.set(x, top + 5, z, "chorus_flower[age=5]");
                }
            }
        }
    }
    for k in 0..10 {
        let turn = k as f32 * std::f32::consts::TAU / 10.0;
        let (x, z) = ((turn.cos() * 42.0) as i32, (turn.sin() * 42.0) as i32);
        for j in -3..=3i32 {
            for i in -3..=3i32 {
                if i * i + j * j < 12 {
                    w.column(x + i, z + j, 50, 76 + k * 3, "obsidian");
                }
            }
        }
        w.set(x, 76 + k * 3, z, "bedrock");
    }
    w
}

/// Gerçek arazinin zor yanları: kesintisiz sık orman, otlu zemin, dev obruk ve ona bağlı salon,
/// yüzeye açılan tüneller, mangrov kökleri. x ve z −96..96.
pub fn wilds() -> Synth {
    let mut w = Synth::new();
    let height = |x: i32, z: i32| 62 + (fbm(x as f32 * 0.02, z as f32 * 0.02, 1) * 22.0) as i32;
    for (x, z) in (-96..96).flat_map(|x| (-96..96).map(move |z| (x, z))) {
        let y = height(x, z);
        for deep in -64..y - 3 {
            let r = hash(x, z, deep as u32);
            let rock = if r > 0.96 { "coal_ore" } else { "stone" };
            w.set(x, deep, z, rock);
        }
        w.set(x, -64, z, "bedrock");
        w.column(x, z, y - 3, y, "dirt");
        w.set(x, y, z, "grass_block[snowy=false]");
        w.biome(x, z, "dark_forest");
    }
    // Taçlar birbirine değer: altı onlarca blok boyunca gök görmez.
    for (i, j) in (-19..19).flat_map(|i| (-19..19).map(move |j| (i, j))) {
        let shift = |salt| (hash(i, j, salt) * 3.0) as i32;
        let (x, z) = (i * 5 + shift(1), j * 5 + shift(2));
        if (-90..90).contains(&x) && (-90..90).contains(&z) {
            tall_tree(&mut w, x, height(x, z) + 1, z);
        }
    }
    for (x, z) in (-96..96).flat_map(|x| (-96..96).map(move |z| (x, z))) {
        let y = height(x, z) + 1;
        if w.get(x, y, z) == "air" {
            match hash(x, z, 35) {
                r if r > 0.8 => w.set(x, y, z, "short_grass"),
                r if r > 0.7 => w.set(x, y, z, "leaf_litter[facing=north,segment_amount=3]"),
                r if r > 0.66 => {
                    let roots = 1 + (hash(x, z, 37) * 4.0) as i32;
                    w.column(x, z, y, y + roots, "mangrove_roots[waterlogged=false]");
                }
                r if r > 0.64 => w.set(x, y, z, "pink_petals[facing=north,flower_amount=4]"),
                r if r > 0.60 => w.set(x, y, z, "moss_carpet"),
                r if r > 0.597 => {
                    let log = "oak_log[axis=x]";
                    (0..4).for_each(|i| w.set((x + i).min(95), y, z, log));
                }
                _ => {}
            }
        }
    }
    // Obruk, dibinde geniş salon ve salondan çıkan uzun tüneller.
    let dig = |w: &mut Synth, x: i32, y: i32, z: i32| {
        if (-95..95).contains(&x) && (-95..95).contains(&z) && y > -60 {
            w.set(x, y, z, "air");
        }
    };
    for y in 8..110 {
        let reach = if y < 28 { 24 } else { 8 + (y - 28) / 12 };
        for (x, z) in (-24..=24).flat_map(|x| (-24..=24).map(move |z| (x, z))) {
            let rough = (hash(x / 2, z / 2, y as u32 / 3) * 3.0) as i32;
            if x * x + z * z < (reach - rough).max(1).pow(2) {
                dig(&mut w, x - 30, y, z - 25);
            }
        }
    }
    for t in 0..150 {
        let (fx, turn) = (t as f32, (t as f32 * 0.05).sin());
        let places = [
            (
                -30 + t,
                14 + (turn * 5.0) as i32,
                -25 + (turn * 12.0) as i32,
            ),
            (40 - t / 3, 78 - t / 2, 40 - (fx * 0.6) as i32),
        ];
        for (x, y, z) in places {
            for (i, j, k) in (0..343).map(|n| (n % 7 - 3, n / 7 % 7 - 3, n / 49 - 3)) {
                if i * i + j * j + k * k < 9 {
                    dig(&mut w, x + i, y + j, z + k);
                }
            }
        }
    }
    w.shine();
    w
}
