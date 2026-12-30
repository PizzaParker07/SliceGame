//! Tohumdan hesaplanan arazinin 2B karosu.
//!
//! Hesabı yapan [`Guess`]'i uygular; burada yalnızca çizilir. Yakın zoom'larda tahmin edilen her
//! sütun gerçek bir chunk sütunu gibi kurulur ve gerçek karoların çizim kodundan geçer: aynı biyom
//! renkleri, gölgeler, su ve (yüklüyse) özgün dokular. Ağaç ve otların yeri tahmin değildir, yalnızca
//! dokudur; konuma bağlı olduğu için karolar arasında ve her çizimde aynıdır.

use std::collections::HashMap;

use slice_proto::World;

use crate::atlas::Atlas;
use crate::biomes;
use crate::blocks::{self, AIR, Layer, Style};
use crate::draw::{self, BLOCKS, TILE};
use crate::png_file;
use crate::surface::{Column, NO_LOOK, Surface};
use crate::{MAX_ZOOM, world};

/// Bir noktanın hesaplanmış yüzeyi.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GuessColumn<'a> {
    /// "minecraft:plains"; ad alanı olmayabilir. Yüzeydeki biyom.
    pub biome: &'a str,
    /// En üstteki katı bloğun yüksekliği; su altındaysa dibi. [`VOID`] ise orada hiçbir şey yok.
    pub ground: i16,
    /// Üstünde sıvı varsa en üst sıvı bloğunun yüksekliği (deniz 62). Nether'da lav sayılır.
    pub water: Option<i16>,
}

/// End boşluğu.
pub const VOID: i16 = i16::MIN;

/// Tohumdan yüzey hesabı. Karolar birden çok iş parçacığından çizilebilir.
pub trait Guess: Sync {
    /// `(x0 + i·step, z0 + j·step)` noktaları, `j·n + i` sırasıyla `n×n` tane. `step` 4'ün katıdır,
    /// `x0` ve `z0` da `step`'in katıdır: biyomlar zaten 4 blokluk hücrelerdedir.
    fn surface(&self, x0: i32, z0: i32, step: u32, n: u32) -> Vec<GuessColumn<'_>>;
}

/// Buraya kadar blok blok, sonrası sade çizilir.
const DETAILED: u8 = 1;
/// Örneklerin aralığı, blok (yakın zoom'da).
const STEP: i32 = 4;
/// Karonun çevresinde, gölgesi içeri düşebilen ağaçların payı.
const EDGE: i32 = draw::BORDER + 8;

/// [`Map::tile`](crate::Map::tile) ile aynı zoom ızgarasında ve boyutta PNG. Saydam yeri yalnızca
/// [`VOID`] olan noktalardır. `atlas` gerçek karolarınki olmalıdır: [`Map::atlas`](crate::Map::atlas).
///
/// Zoom [`MAX_ZOOM`]'dan büyükse, konum dünyanın dışındaysa ya da `guess` eksik nokta verirse `None`.
pub fn guess_tile(
    guess: &dyn Guess,
    atlas: &Atlas,
    world: World,
    zoom: u8,
    x: i32,
    z: i32,
) -> Option<Vec<u8>> {
    const FAR: i64 = 30_000_000;
    let side = (BLOCKS as i64) << zoom.min(MAX_ZOOM);
    let inside = |v: i32| (v as i64 * side).abs() <= FAR;
    if zoom > MAX_ZOOM || !inside(x) || !inside(z) {
        return None;
    }
    let side = side as i32;
    let origin = (x * side, z * side);
    let rgba = if zoom <= DETAILED {
        detailed(guess, atlas, world, origin, side)?
    } else {
        plain(guess, atlas, world, origin, zoom)?
    };
    png_file::encode(&rgba, TILE)
}

/// Kare bir alanın örnekleri ve aralarının doldurulması.
struct Samples<'a> {
    all: Vec<GuessColumn<'a>>,
    origin: (i32, i32),
    step: i32,
    count: i32,
}

impl<'a> Samples<'a> {
    /// `from`'dan başlayan `side` blokluk alanı, bir örnek kenarlıkla kapsar.
    fn take(guess: &'a dyn Guess, from: (i32, i32), side: i32, step: i32) -> Option<Self> {
        let origin = [from.0, from.1].map(|v| (v.div_euclid(step) - 1) * step);
        let count = side / step + 4;
        let all = guess.surface(origin[0], origin[1], step as u32, count as u32);
        (all.len() == (count * count) as usize).then_some(Self {
            all,
            origin: (origin[0], origin[1]),
            step,
            count,
        })
    }

    fn index(&self, i: i32, j: i32) -> usize {
        let clamp = |v: i32| v.clamp(0, self.count - 1);
        (clamp(j) * self.count + clamp(i)) as usize
    }

    /// Bloğun ait olduğu örnek. Sınırlar 4 blokluk kareler hâlinde durmasın diye biraz dalgalanır.
    fn nearest(&self, x: i32, z: i32) -> &GuessColumn<'a> {
        &self.all[self.nearest_index(x, z)]
    }

    fn nearest_index(&self, x: i32, z: i32) -> usize {
        let reach = self.step as f32 * 0.9;
        let scale = 0.8 / self.step as f32;
        let wave = |salt: u32| {
            let n = draw::noise(x as f32 * scale, z as f32 * scale, salt);
            ((n - 0.5) * reach) as i32
        };
        let half = self.step / 2;
        let i = (x + wave(71) - self.origin.0 + half).div_euclid(self.step);
        let j = (z + wave(72) - self.origin.1 + half).div_euclid(self.step);
        self.index(i, j)
    }

    /// Dört örnek arasında doğrusal yükseklik. Boşluk komşuluğu kullanılmaz.
    fn height(&self, x: f32, z: f32) -> f32 {
        let (u, v) = (
            (x - self.origin.0 as f32) / self.step as f32,
            (z - self.origin.1 as f32) / self.step as f32,
        );
        let (i, j) = (u.floor(), v.floor());
        let (u, v) = (u - i, v - j);
        let mut sum = 0.0;
        let mut weight = 0.0;
        for (a, b, w) in [
            (0, 0, (1.0 - u) * (1.0 - v)),
            (1, 0, u * (1.0 - v)),
            (0, 1, (1.0 - u) * v),
            (1, 1, u * v),
        ] {
            let ground = self.all[self.index(i as i32 + a, j as i32 + b)].ground;
            if ground != VOID {
                sum += ground as f32 * w;
                weight += w;
            }
        }
        if weight > 0.0 { sum / weight } else { 0.0 }
    }
}

// ---- Biyomun örtüsü ----

/// Ağaç: seyreklik (5×5 blokluk hücrede olasılık), yaprak, taç yarıçapı, gövde boyu.
struct Tree {
    chance: f32,
    leaves: &'static str,
    radius: i32,
    trunk: i32,
}

fn short(biome: &str) -> &str {
    biome.rsplit_once(':').map_or(biome, |(_, name)| name)
}

fn tree(biome: &str) -> Option<Tree> {
    let name = short(biome);
    let has = |part: &str| name.contains(part);
    let (chance, leaves, radius, trunk) = match name {
        _ if has("dark_forest") || has("roofed") => (0.86, "dark_oak_leaves", 3, 6),
        _ if has("pale_garden") => (0.7, "pale_oak_leaves", 3, 6),
        _ if has("dappled") => (0.55, "poplar_leaves", 2, 6),
        _ if has("cherry") => (0.4, "cherry_leaves", 3, 6),
        _ if has("bamboo_jungle") => (0.75, "jungle_leaves", 3, 8),
        _ if has("sparse_jungle") || name == "jungle_edge" => (0.14, "jungle_leaves", 3, 6),
        _ if has("jungle") => (0.8, "jungle_leaves", 3, 9),
        _ if has("mangrove") => (0.75, "mangrove_leaves", 3, 6),
        _ if has("birch") => (0.55, "birch_leaves", 2, 6),
        _ if has("old_growth") || has("giant") => (0.62, "spruce_leaves", 3, 12),
        _ if has("taiga") => (0.5, "spruce_leaves", 2, 7),
        _ if name == "grove" => (0.45, "spruce_leaves", 2, 7),
        _ if name == "flower_forest" => (0.3, "oak_leaves", 2, 5),
        _ if name == "windswept_forest" || name == "wooded_mountains" => {
            (0.4, "spruce_leaves", 2, 7)
        }
        _ if has("wooded") && has("badlands") => (0.3, "oak_leaves", 2, 5),
        _ if has("forest") && !has("crimson") && !has("warped") => (0.6, "oak_leaves", 2, 5),
        _ if name.starts_with("swamp") => (0.24, "oak_leaves", 3, 5),
        _ if has("savanna") => (0.1, "acacia_leaves", 3, 5),
        _ if has("windswept") || name == "mountains" => (0.05, "spruce_leaves", 2, 6),
        _ if name == "meadow" => (0.012, "birch_leaves", 2, 6),
        "plains" | "sunflower_plains" => (0.012, "oak_leaves", 2, 5),
        "crimson_forest" => (0.42, "nether_wart_block", 2, 7),
        "warped_forest" => (0.42, "warped_wart_block", 2, 7),
        _ => return None,
    };
    Some(Tree {
        chance,
        leaves,
        radius,
        trunk,
    })
}

/// Yüzey bloğu. `steep`: komşu bloğa göre yükseklik farkı; `r`: konuma bağlı 0..1.
fn cover(world: World, biome: &str, height: i32, wet: bool, steep: f32, r: f32) -> &'static str {
    let name = short(biome);
    let has = |part: &str| name.contains(part);
    match world {
        World::End => return "end_stone",
        World::Nether => {
            return match name {
                "crimson_forest" => "crimson_nylium",
                "warped_forest" => "warped_nylium",
                _ if has("soul") => {
                    if r > 0.5 {
                        "soul_sand"
                    } else {
                        "soul_soil"
                    }
                }
                _ if has("basalt") => {
                    if r > 0.45 {
                        "basalt"
                    } else {
                        "blackstone"
                    }
                }
                _ => "netherrack",
            };
        }
        World::Overworld => {}
    }
    if wet {
        return match name {
            _ if has("mangrove") => "mud",
            _ if has("swamp") => "dirt",
            _ if has("warm") || has("beach") || has("river") => "sand",
            _ if has("ocean") || has("frozen") => "gravel",
            _ if r > 0.7 => "gravel",
            _ => "sand",
        };
    }
    let snowy = has("snowy") || has("frozen") || has("ice") || has("jagged") || name == "grove";
    match name {
        _ if has("beach") && !snowy => "sand",
        _ if has("stony") || has("stone_shore") => {
            if r > 0.85 {
                "gravel"
            } else {
                "stone"
            }
        }
        // Dik yamaç toprak tutmaz.
        _ if steep > 1.6 && height > 90 && !has("badlands") => "stone",
        _ if snowy => "snow_block",
        _ if has("desert") => "sand",
        _ if has("badlands") => {
            // Yatay renk kuşakları.
            if height > 78 || steep > 0.9 {
                [
                    "terracotta",
                    "orange_terracotta",
                    "terracotta",
                    "yellow_terracotta",
                    "red_terracotta",
                    "orange_terracotta",
                    "white_terracotta",
                ][height.rem_euclid(7) as usize]
            } else if has("wooded") && height > 72 {
                if r > 0.5 {
                    "coarse_dirt"
                } else {
                    "grass_block[snowy=false]"
                }
            } else {
                "red_sand"
            }
        }
        _ if has("mushroom") => "mycelium[snowy=false]",
        _ if has("gravelly") => {
            if r > 0.4 {
                "gravel"
            } else {
                "stone"
            }
        }
        _ if has("old_growth") || has("giant") => {
            if r > 0.45 {
                "podzol[snowy=false]"
            } else {
                "grass_block[snowy=false]"
            }
        }
        _ if has("mangrove") => "mud",
        _ if (has("windswept") || name == "mountains") && height > 128 => "snow_block",
        _ if (has("windswept") || name == "mountains") && height > 104 && r > 0.3 => "stone",
        _ => "grass_block[snowy=false]",
    }
}

/// Otların üstünde seyrek bitki.
fn plant(biome: &str, r: f32) -> Option<&'static str> {
    let name = short(biome);
    let flowers = ["poppy", "dandelion", "oxeye_daisy", "cornflower"];
    let rich = match name {
        "flower_forest" => 0.12,
        "meadow" | "sunflower_plains" => 0.03,
        _ => 0.006,
    };
    if r < rich {
        return Some(flowers[(r / rich * 3.99) as usize]);
    }
    let grass = if name.contains("savanna") || name.contains("plains") {
        0.2
    } else {
        0.08
    };
    (r > 1.0 - grass).then_some("short_grass")
}

// ---- Blok blok çizim ----

/// Aynı blok adını bir kez çözer; `Surface::looks` yerine bütün alanın ortak listesi.
#[derive(Default)]
struct Looks {
    names: Vec<String>,
    known: HashMap<&'static str, (Style, u32)>,
}

impl Looks {
    fn get(&mut self, name: &'static str) -> (Style, u32) {
        *self.known.entry(name).or_insert_with(|| {
            let full = format!("minecraft:{name}");
            let style = blocks::parse(&full);
            self.names.push(full);
            (style, (self.names.len() - 1) as u32)
        })
    }
}

fn detailed(
    guess: &dyn Guess,
    atlas: &Atlas,
    world: World,
    origin: (i32, i32),
    side: i32,
) -> Option<Vec<u8>> {
    let from = (origin.0 - EDGE, origin.1 - EDGE);
    let wide = side + 2 * EDGE;
    let samples = Samples::take(guess, from, wide, STEP)?;
    let mut looks = Looks::default();
    let mut columns: Vec<Column> = Vec::with_capacity((wide * wide) as usize);
    for z in from.1..from.1 + wide {
        for x in from.0..from.0 + wide {
            columns.push(column(&samples, &mut looks, world, x, z));
        }
    }
    plant_trees(&samples, &mut looks, &mut columns, from, wide);

    // Çizen kod chunk ister: alanı 16'lık parçalara böl.
    let mut chunks: HashMap<(i32, i32), Surface> = HashMap::new();
    let first = [origin.0, origin.1].map(|v| (v - draw::BORDER) >> 4);
    let count = (side + 2 * draw::BORDER) / 16;
    for (i, j) in (0..count * count).map(|k| (k % count, k / count)) {
        let (cx, cz) = (first[0] + i, first[1] + j);
        let part = (0..256).map(|k| {
            let (x, z) = (cx * 16 + k % 16 - from.0, cz * 16 + k / 16 - from.1);
            columns[(z * wide + x) as usize]
        });
        let part: Vec<Column> = part.collect();
        let surface = Surface {
            columns: part.into_boxed_slice().try_into().ok()?,
            looks: looks.names.clone(),
        };
        chunks.insert((cx, cz), surface);
    }
    let find = |x, z| chunks.get(&(x, z));
    let rgba = draw::area(origin, (side, side), atlas, draw::SCALE, find);
    let mut width = side as usize * draw::SCALE;
    let mut rgba = rgba;
    while width > TILE {
        rgba = world::halve(&rgba, width);
        width /= 2;
    }
    Some(rgba)
}

fn column(samples: &Samples, looks: &mut Looks, world: World, x: i32, z: i32) -> Column {
    let sample = samples.nearest(x, z);
    let mut column = Column {
        ground: AIR,
        over: AIR,
        ground_look: NO_LOOK,
        over_look: NO_LOOK,
        height: 0,
        depth: 0,
        biome: biomes::index(sample.biome),
        buried: false,
    };
    if sample.ground == VOID {
        return column;
    }
    let (fx, fz) = (x as f32, z as f32);
    let ground = samples.height(fx, fz);
    let steep = (samples.height(fx + 1.0, fz) - ground)
        .abs()
        .max((samples.height(fx, fz + 1.0) - ground).abs());
    let mut height = ground.round() as i32;
    let r = draw::hash(x, z, 81);
    // Örnekler arasında kıyı: su varsa ve zemin altında kalıyorsa ıslaktır.
    let level = sample.water.map(i32::from);
    let wet = level.is_some_and(|level| height < level);
    if let Some(level) = level.filter(|_| !wet) {
        height = height.max(level);
    }
    let name = cover(world, sample.biome, height, wet, steep, r);
    let frozen = short(sample.biome).contains("frozen") && world == World::Overworld;
    let name = match (wet, world) {
        (true, World::Nether) => "lava[level=0]",
        (true, _) if frozen => "ice",
        _ => name,
    };
    (column.ground, column.ground_look) = looks.get(name);
    column.height = height as i16;
    if let (true, Some(level)) = (wet, level) {
        column.height = level as i16;
        if world != World::Nether && !frozen {
            column.depth = (level - height).clamp(1, 255) as u8;
        }
    }
    if !wet
        && name.starts_with("grass_block")
        && let Some(plant) = plant(sample.biome, draw::hash(x, z, 82))
    {
        (column.over, column.over_look) = looks.get(plant);
    }
    column
}

/// Ağaçlar 5 blokluk ızgarada, hücre içinde kaydırılmış durur.
const GRID: i32 = 5;

fn plant_trees(
    samples: &Samples,
    looks: &mut Looks,
    columns: &mut [Column],
    from: (i32, i32),
    wide: i32,
) {
    let cells = |start: i32| start.div_euclid(GRID)..=(start + wide).div_euclid(GRID);
    for (i, j) in cells(from.1).flat_map(|j| cells(from.0).map(move |i| (i, j))) {
        let shift = |salt: u32| (draw::hash(i, j, salt) * GRID as f32) as i32;
        let (x, z) = (i * GRID + shift(91), j * GRID + shift(92));
        let sample = samples.nearest(x, z);
        let Some(tree) = tree(sample.biome) else {
            continue;
        };
        let at = |x: i32, z: i32| {
            let (x, z) = (x - from.0, z - from.1);
            let inside = (0..wide).contains(&x) && (0..wide).contains(&z);
            inside.then_some((z * wide + x) as usize)
        };
        let base = at(x, z).map(|at| &columns[at]);
        let rooted = base.is_some_and(|c| c.ground.layer == Layer::Solid && c.depth == 0);
        if !rooted || draw::hash(i, j, 93) > tree.chance {
            continue;
        }
        let ground = samples.height(x as f32, z as f32).round() as i32;
        let trunk = tree.trunk + (draw::hash(i, j, 94) * 3.0) as i32;
        let (style, look) = looks.get(tree.leaves);
        let r = tree.radius;
        for (a, b) in (-r..=r).flat_map(|b| (-r..=r).map(move |a| (a, b))) {
            let corner = a.abs() == r && b.abs() == r;
            if corner && draw::hash(x + a, z + b, 95) > 0.35 {
                continue;
            }
            let Some(at) = at(x + a, z + b) else {
                continue;
            };
            // Ortası yüksek, kenarı alçak taç.
            let far = a.abs().max(b.abs());
            let top = ground + trunk + (r - far).min(2);
            let column = &mut columns[at];
            if column.is_void() || column.height as i32 >= top {
                continue;
            }
            (column.ground, column.ground_look) = (style, look);
            (column.over, column.over_look) = (AIR, NO_LOOK);
            (column.height, column.depth) = (top as i16, 0);
        }
    }
}

// ---- Uzak zoom ----

/// Piksel için dört komşu örnek ve payları. Kıyı ve orman kenarı köşeli durmasın diye yer biraz
/// dalgalanır, ama geçiş bulanık değil keskindir.
fn blend_of(samples: &Samples, x: f32, z: f32) -> [(usize, f32); 4] {
    let step = samples.step as f32;
    let wave = |salt: u32| {
        let at = |scale: f32| draw::noise(x / step * scale, z / step * scale, salt) - 0.5;
        at(0.7) * 0.9 + at(1.9) * 0.6
    };
    let u = (x - samples.origin.0 as f32) / step + wave(71);
    let v = (z - samples.origin.1 as f32) / step + wave(72);
    let (i, j) = (u.floor(), v.floor());
    let sharp = |t: f32| ((t - 0.5) * 3.0 + 0.5).clamp(0.0, 1.0);
    let (u, v) = (sharp(u - i), sharp(v - j));
    let (i, j) = (i as i32, j as i32);
    [
        (samples.index(i, j), (1.0 - u) * (1.0 - v)),
        (samples.index(i + 1, j), u * (1.0 - v)),
        (samples.index(i, j + 1), (1.0 - u) * v),
        (samples.index(i + 1, j + 1), u * v),
    ]
}

/// Örnek başına bir renk, piksel başına yamaç ışığı. Ağaçlar yalnızca ton ve hafif benektir.
fn plain(
    guess: &dyn Guess,
    atlas: &Atlas,
    world: World,
    origin: (i32, i32),
    zoom: u8,
) -> Option<Vec<u8>> {
    let side = BLOCKS << zoom;
    let step = 1 << zoom;
    let samples = Samples::take(guess, origin, side, step)?;
    let mut looks = Looks::default();
    let mut colours = draw::Colours::new(atlas);
    let shade: Vec<[f32; 3]> = samples
        .all
        .iter()
        .enumerate()
        .map(|(k, sample)| {
            let (i, j) = (k as i32 % samples.count, k as i32 / samples.count);
            let at = (samples.origin.0 + i * step, samples.origin.1 + j * step);
            let mut tone = tone(sample, &samples, &mut looks, &mut colours, world, at);
            if world == World::Overworld && !atlas.is_original() && sample.water.is_none() {
                // Kendi çimimizin sarımsı ve mavimsi lekeleri.
                let patch = draw::patches(at.0, at.1) - 0.5;
                let green = (tone[1] > tone[0] && tone[1] > tone[2]) as i32 as f32;
                tone[0] *= 1.0 + patch * 0.75 * green;
                tone[2] *= 1.0 - patch * 0.3 * green;
            }
            tone
        })
        .collect();

    // Piksel başına blok.
    let scale = side as f32 / TILE as f32;
    // Uzaklaştıkça benek kaybolur: gerçek karolar da ortalanarak düzleşir.
    let grain = 0.16 / (1 << (zoom - 2)) as f32;
    let mut rgba = vec![0; TILE * TILE * 4];
    for (at, pixel) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let (u, v) = (at % TILE, at / TILE);
        let (x, z) = (
            origin.0 as f32 + (u as f32 + 0.5) * scale,
            origin.1 as f32 + (v as f32 + 0.5) * scale,
        );
        let parts = blend_of(&samples, x, z);
        let main = parts.iter().max_by(|a, b| a.1.total_cmp(&b.1));
        let sample = &samples.all[main.map_or(0, |(index, _)| *index)];
        if sample.ground == VOID {
            continue;
        }
        let mut base = [0.0; 3];
        let mut weight = 0.0;
        for (index, part) in parts {
            if samples.all[index].ground != VOID {
                (0..3).for_each(|c| base[c] += shade[index][c] * part);
                weight += part;
            }
        }
        let mut light = 1.0;
        let wet = sample.water.is_some_and(|level| sample.ground < level);
        if !wet {
            // Işık kuzeybatıdan: oraya bakan yamaç aydınlık, güneydoğuya bakan gölgeli.
            let step = step as f32;
            let here = samples.height(x, z);
            let slope =
                (2.0 * here - samples.height(x - step, z) - samples.height(x, z - step)) / step;
            light = (1.0 + slope * 0.09).clamp(0.72, 1.08);
            light *= (1.0 + (here - 66.0) * 0.0022).clamp(0.9, 1.1);
            let rough = if tree(sample.biome).is_some_and(|t| t.chance > 0.2) {
                2.2
            } else {
                0.7
            };
            light *= 1.0 + (draw::hash(x as i32, z as i32, 83) - 0.5) * grain * rough;
        }
        for c in 0..3 {
            pixel[c] = (base[c] / weight.max(1e-3) * light).clamp(0.0, 255.0) as u8;
        }
        pixel[3] = 255;
    }
    Some(rgba)
}

/// Örneğin ışıksız ortalama rengi: zemin, su derinliği ve üstündeki ağaç örtüsü.
fn tone(
    sample: &GuessColumn,
    samples: &Samples,
    looks: &mut Looks,
    colours: &mut draw::Colours,
    world: World,
    (x, z): (i32, i32),
) -> [f32; 3] {
    let one = |looks: &mut Looks, column: &mut Column, colours: &mut draw::Colours, name| {
        (column.ground, column.ground_look) = looks.get(name);
        colours.named(&looks.names, column)
    };
    let mut column = column(samples, looks, world, x, z);
    if column.is_void() {
        return [0.0; 3];
    }
    if column.depth > 0 {
        return colours.deep(&column);
    }
    (column.over, column.over_look) = (AIR, NO_LOOK);
    let ground = colours.named(&looks.names, &column);
    let Some(tree) = tree(sample.biome).filter(|_| column.ground.layer == Layer::Solid) else {
        return ground;
    };
    // Tacın kapladığı pay; ağaç gölgesi de zemini koyulaştırır.
    let spread = (2 * tree.radius + 1).pow(2) as f32 / (GRID * GRID) as f32;
    let covered = 1.0 - (-tree.chance * spread * 1.15).exp();
    let leaves = one(looks, &mut column, colours, tree.leaves);
    std::array::from_fn(|c| {
        let under = ground[c] * (1.0 - 0.22 * covered.min(tree.chance * 2.0));
        under + (leaves[c] * 1.02 - under) * covered
    })
}
