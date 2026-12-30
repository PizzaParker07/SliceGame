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
    if zoom > MAX_ZOOM {
        return None;
    }
    let side = BLOCKS << zoom;
    let origin = corner(x, z, side)?;
    let rgba = if zoom <= DETAILED {
        detailed(guess, atlas, world, origin, side)?
    } else {
        plain(guess, atlas, world, origin, zoom)?
    };
    png_file::encode(&rgba, TILE)
}

/// `side` blokluk ızgaradaki yerin köşesi; dünyanın dışındaysa `None`.
pub(crate) fn corner(x: i32, z: i32, side: i32) -> Option<(i32, i32)> {
    const FAR: i32 = 30_000_000;
    let at = |v: i32| v.checked_mul(side).filter(|v| (-FAR..=FAR).contains(v));
    Some((at(x)?, at(z)?))
}

/// Kare bir alanın örnekleri ve aralarının doldurulması.
pub(crate) struct Samples<'a> {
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
    pub fn nearest(&self, x: i32, z: i32) -> &GuessColumn<'a> {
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
    pub fn height(&self, x: f32, z: f32) -> f32 {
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
#[derive(Clone, Copy)]
pub(crate) struct Tree {
    chance: f32,
    pub leaves: &'static str,
    radius: i32,
    pub trunk: i32,
}

const RED_CAP: &str =
    "red_mushroom_block[down=false,east=true,north=true,south=true,up=true,west=true]";
const BROWN_CAP: &str =
    "brown_mushroom_block[down=false,east=true,north=true,south=true,up=true,west=true]";

/// Biyomun asıl ağacının arasına karışanlar: pay, yaprak, taç yarıçapı, gövde boyu.
type Guests = &'static [(f32, &'static str, i32, i32)];

fn guests(biome: &str) -> Guests {
    let name = short(biome);
    match name {
        _ if name.contains("dark_forest") || name.contains("roofed") => &[
            (0.06, RED_CAP, 2, 5),
            (0.03, BROWN_CAP, 3, 5),
            (0.18, "birch_leaves", 2, 6),
            (0.08, "oak_leaves", 2, 6),
        ],
        "forest" | "wooded_hills" | "flower_forest" => &[(0.2, "birch_leaves", 2, 6)],
        _ if name.contains("savanna") => &[(0.2, "oak_leaves", 2, 5)],
        _ => &[],
    }
}

impl Tree {
    /// Bu yerdeki ağacın türü; `r` konuma bağlı 0..1.
    fn or_guest(self, biome: &str, mut r: f32) -> Self {
        for &(share, leaves, radius, trunk) in guests(biome) {
            if r < share {
                return Self {
                    chance: self.chance,
                    leaves,
                    radius,
                    trunk,
                };
            }
            r -= share;
        }
        self
    }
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

/// Çorak arazinin yatay renk kuşakları.
pub(crate) fn band(height: i32) -> &'static str {
    [
        "terracotta",
        "orange_terracotta",
        "terracotta",
        "yellow_terracotta",
        "red_terracotta",
        "orange_terracotta",
        "white_terracotta",
    ][height.rem_euclid(7) as usize]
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
                band(height)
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
        _ if has("birch") => "grass_block[snowy=false]",
        _ if has("pale_garden") && r > 0.45 => "pale_moss_block",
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
pub(crate) struct Looks {
    pub names: Vec<String>,
    known: HashMap<&'static str, (Style, u32)>,
}

impl Looks {
    pub fn get(&mut self, name: &'static str) -> (Style, u32) {
        *self.known.entry(name).or_insert_with(|| {
            let full = format!("minecraft:{name}");
            let style = blocks::parse(&full);
            self.names.push(full);
            (style, (self.names.len() - 1) as u32)
        })
    }
}

/// Tahminden kurulmuş yüzeyler, chunk konumuyla.
pub(crate) type Terrain = HashMap<(i32, i32), Surface>;

/// `origin`'den başlayan `side` blokluk alanın ve `draw::BORDER` blokluk çevresinin yüzeyi.
pub(crate) fn terrain(
    guess: &dyn Guess,
    world: World,
    origin: (i32, i32),
    side: i32,
) -> Option<Terrain> {
    let area = Area::take(
        guess,
        world,
        (origin.0 - EDGE, origin.1 - EDGE),
        side + 2 * EDGE,
    )?;
    let Area {
        samples,
        mut looks,
        mut columns,
        from,
        wide,
    } = area;
    plant_trees(&samples, &mut looks, &mut columns, from, wide);

    // Çizen kod chunk ister: alanı 16'lık parçalara böl.
    let mut chunks = Terrain::new();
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
    Some(chunks)
}

/// Ağaçsız, blok blok bir alan.
pub(crate) struct Area<'a> {
    pub samples: Samples<'a>,
    pub looks: Looks,
    pub columns: Vec<Column>,
    pub from: (i32, i32),
    pub wide: i32,
}

impl<'a> Area<'a> {
    pub fn take(guess: &'a dyn Guess, world: World, from: (i32, i32), wide: i32) -> Option<Self> {
        let samples = Samples::take(guess, from, wide, STEP)?;
        let mut looks = Looks::default();
        let mut columns: Vec<Column> = Vec::with_capacity((wide * wide) as usize);
        for z in from.1..from.1 + wide {
            for x in from.0..from.0 + wide {
                let r = draw::hash(x, z, 81);
                columns.push(column(&samples, &mut looks, world, (x, z), r));
            }
        }
        Some(Self {
            samples,
            looks,
            columns,
            from,
            wide,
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
    let chunks = terrain(guess, world, origin, side)?;
    let find = |x, z| chunks.get(&(x, z));
    let mut rgba = draw::area(origin, (side, side), atlas, draw::SCALE, find);
    let mut width = side as usize * draw::SCALE;
    while width > TILE {
        rgba = world::halve(&rgba, width);
        width /= 2;
    }
    Some(rgba)
}

/// `r`: yüzey bloğunu seçen, konuma bağlı 0..1.
fn column(
    samples: &Samples,
    looks: &mut Looks,
    world: World,
    (x, z): (i32, i32),
    r: f32,
) -> Column {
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

/// `from`'dan başlayan `wide` blokluk alanın ağaçları: gövdenin yeri ve ağaç.
pub(crate) fn each_tree<'a>(
    from: (i32, i32),
    wide: i32,
    biome: impl Fn(i32, i32) -> &'a str,
    mut found: impl FnMut(i32, i32, &'a str, Tree),
) {
    let cells = |start: i32| start.div_euclid(GRID)..=(start + wide).div_euclid(GRID);
    for (i, j) in cells(from.1).flat_map(|j| cells(from.0).map(move |i| (i, j))) {
        let shift = |salt: u32| (draw::hash(i, j, salt) * GRID as f32) as i32;
        let (x, z) = (i * GRID + shift(91), j * GRID + shift(92));
        let biome = biome(x, z);
        let Some(tree) = tree(biome).filter(|tree| draw::hash(i, j, 93) <= tree.chance) else {
            continue;
        };
        let mut tree = tree.or_guest(biome, draw::hash(i, j, 96));
        tree.trunk += (draw::hash(i, j, 94) * 3.0) as i32;
        found(x, z, biome, tree);
    }
}

impl Tree {
    /// Tacın blokları: yeri ve gövdenin dibinden yüksekliği. Ortası yüksek, kenarı alçaktır.
    pub fn crown(&self, x: i32, z: i32, mut block: impl FnMut(i32, i32, i32)) {
        let r = self.radius;
        // Mantar şapkası düzdür: kahverengi tek kat, kırmızının ortası bir blok yüksek.
        let rise = match self.leaves {
            BROWN_CAP => 0,
            RED_CAP => 1,
            _ => 2,
        };
        for (a, b) in (-r..=r).flat_map(|b| (-r..=r).map(move |a| (a, b))) {
            let corner = a.abs() == r && b.abs() == r;
            if !corner || draw::hash(x + a, z + b, 95) <= 0.35 {
                let far = a.abs().max(b.abs());
                block(x + a, z + b, self.trunk + (r - far).min(rise));
            }
        }
    }
}

fn plant_trees(
    samples: &Samples,
    looks: &mut Looks,
    columns: &mut [Column],
    from: (i32, i32),
    wide: i32,
) {
    let at = |x: i32, z: i32| {
        let (x, z) = (x - from.0, z - from.1);
        let inside = (0..wide).contains(&x) && (0..wide).contains(&z);
        inside.then_some((z * wide + x) as usize)
    };
    let biome = |x, z| samples.nearest(x, z).biome;
    each_tree(from, wide, biome, |x, z, _, tree| {
        let base = at(x, z).map(|at| &columns[at]);
        if !base.is_some_and(|c| c.ground.layer == Layer::Solid && c.depth == 0) {
            return;
        }
        let ground = samples.height(x as f32, z as f32).round() as i32;
        let (style, look) = looks.get(tree.leaves);
        tree.crown(x, z, |x, z, top| {
            let Some(at) = at(x, z) else {
                return;
            };
            let column = &mut columns[at];
            let top = ground + top;
            if column.is_void() || column.height as i32 >= top {
                return;
            }
            (column.ground, column.ground_look) = (style, look);
            (column.over, column.over_look) = (AIR, NO_LOOK);
            (column.height, column.depth) = (top as i16, 0);
        });
    });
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

/// Bu zoom'a kadar ağaç taçları tek tek çizilir; sonrasında yalnızca ortalama tondur.
const CROWNS: u8 = 4;
/// Karonun çevresinde, tacı ya da gölgesi içeri düşebilen ağaçların payı.
const AROUND: i32 = 16;

/// Uzak karodaki taçlar, blok blok. Gölgelendirmesi `draw`'daki blok çiziminin sadesidir.
struct Crowns {
    from: (i32, i32),
    wide: i32,
    /// Bloğun üstündeki taç: `colours` içindeki yeri ve yerden yüksekliği; 0 yükseklik boş.
    cells: Vec<(u8, u8)>,
    colours: Vec<[f32; 3]>,
}

/// Bir pikselin taçları.
struct Canopy {
    /// Işığı işlenmiş yaprak rengi, kapladığı payla çarpılı.
    leaves: [f32; 3],
    /// Görünen zeminin payı, ağaç gölgesi işlenmiş.
    ground: f32,
}

impl Crowns {
    /// `origin`'den başlayan `side` blokluk alan ve çevresi. `biome`: ağaç duramazsa boş ad.
    fn grow<'a>(
        biome: impl Fn(i32, i32) -> &'a str,
        looks: &mut Looks,
        colours: &mut draw::Colours,
        origin: (i32, i32),
        side: i32,
    ) -> Self {
        let from = (origin.0 - AROUND, origin.1 - AROUND);
        let wide = side + 2 * AROUND;
        let mut crowns = Self {
            from,
            wide,
            cells: vec![(0, 0); (wide * wide) as usize],
            colours: Vec::new(),
        };
        let mut known: HashMap<(&str, &str), u8> = HashMap::new();
        each_tree(from, wide, biome, |x, z, biome, tree| {
            let colour = *known.entry((biome, tree.leaves)).or_insert_with(|| {
                let index = biomes::index(biome);
                let colour = leaf_colour(looks, colours, index, tree.leaves);
                crowns.colours.push(colour);
                (crowns.colours.len() - 1).min(255) as u8
            });
            tree.crown(x, z, |x, z, top| {
                let (x, z) = (x - from.0, z - from.1);
                if (0..wide).contains(&x) && (0..wide).contains(&z) {
                    let cell = &mut crowns.cells[(z * wide + x) as usize];
                    if (cell.1 as i32) < top {
                        *cell = (colour, top as u8);
                    }
                }
            });
        });
        crowns
    }

    /// Sol üst bloğu `(x, z)` olan `scale` blokluk piksel.
    fn at(&self, x: i32, z: i32, scale: i32) -> Canopy {
        let mut canopy = Canopy {
            leaves: [0.0; 3],
            ground: 0.0,
        };
        let part = 1.0 / (scale * scale) as f32;
        let start = ((z - self.from.1) * self.wide + x - self.from.0) as usize;
        let row = self.wide as usize;
        for at in (0..scale as usize).flat_map(|j| (0..scale as usize).map(move |i| (i, j))) {
            let at = start + at.1 * row + at.0;
            let (colour, height) = self.cells[at];
            let height = height as i32;
            let top = |back: usize| self.cells[at - back].1 as i32;
            // Kuzeybatıdaki tacın gölgesi blok başına 2,3 blok alçalır; ucu bloğu kısmen örter.
            let shade = (1..=4).fold(0.0, |most: f32, far| {
                let rise = top(far * (row + 1)) - height;
                let part = (rise as f32 * 0.43 - far as f32 + 1.0).clamp(0.0, 1.0);
                most.max(part * 0.37)
            });
            let mut light = 1.0 - shade;
            if height > 0 {
                let slope = (2 * height - top(1) - top(row)) as f32;
                light *= 1.0 + (slope * 0.055).clamp(-0.26, 0.2);
                light *= 1.0 + height as f32 * 0.0022;
                // Bloğun kuzey kenarındaki ince parlak çizginin payı.
                let shine = if height > top(row) { 0.025 } else { 0.0 };
                let leaves = self.colours[colour as usize];
                for c in 0..3 {
                    let lit = leaves[c] * light * (1.0 - shine) + 255.0 * shine;
                    canopy.leaves[c] += lit * part;
                }
            } else {
                canopy.ground += light * part;
            }
        }
        canopy
    }

    /// Biyomun taçlarının geniş bir alandaki ortalaması.
    fn mean(biome: &str, looks: &mut Looks, colours: &mut draw::Colours) -> Canopy {
        const SIDE: i32 = 96;
        Self::grow(|_, _| biome, looks, colours, (0, 0), SIDE).at(0, 0, SIDE)
    }
}

impl Canopy {
    fn over(&self, ground: [f32; 3]) -> [f32; 3] {
        std::array::from_fn(|c| ground[c] * self.ground + self.leaves[c])
    }
}

fn leaf_colour(
    looks: &mut Looks,
    colours: &mut draw::Colours,
    biome: u8,
    leaves: &'static str,
) -> [f32; 3] {
    let (ground, ground_look) = looks.get(leaves);
    let column = Column {
        ground,
        over: AIR,
        ground_look,
        over_look: NO_LOOK,
        height: 0,
        depth: 0,
        biome,
        buried: false,
    };
    let colour = colours.named(&looks.names, &column);
    // `named` biyom yapraklarını kendi gölgeleriyle koyulaştırır; burada gölge ayrıca işlenir.
    let shaded = ground.tint == blocks::Tint::Foliage && !colours.is_original();
    colour.map(|v| if shaded { v * 1.1 } else { v })
}

fn main_of<'s, 'a>(samples: &'s Samples<'a>, parts: &[(usize, f32); 4]) -> &'s GuessColumn<'a> {
    let main = parts.iter().max_by(|a, b| a.1.total_cmp(&b.1));
    &samples.all[main.map_or(0, |(index, _)| *index)]
}

/// Örnek başına bir renk, piksel başına yamaç ışığı ve (yakınsa) ağaç taçları.
fn plain(
    guess: &dyn Guess,
    atlas: &Atlas,
    world: World,
    origin: (i32, i32),
    zoom: u8,
) -> Option<Vec<u8>> {
    let side = BLOCKS << zoom;
    let step = 1 << zoom;
    let crowned = zoom <= CROWNS;
    let edge = if crowned { AROUND } else { 0 };
    let from = (origin.0 - edge, origin.1 - edge);
    let samples = Samples::take(guess, from, side + 2 * edge, step)?;
    let mut looks = Looks::default();
    let mut colours = draw::Colours::new(atlas);
    let mut means: HashMap<&str, Canopy> = HashMap::new();
    let mut shade: Vec<[f32; 3]> = Vec::with_capacity(samples.all.len());
    for (k, sample) in samples.all.iter().enumerate() {
        let (i, j) = (k as i32 % samples.count, k as i32 / samples.count);
        let at = (samples.origin.0 + i * step, samples.origin.1 + j * step);
        let (ground, dry) = ground_tone(&samples, &mut looks, &mut colours, world, at);
        shade.push(if dry && !crowned && tree(sample.biome).is_some() {
            let canopy = means
                .entry(sample.biome)
                .or_insert_with(|| Crowns::mean(sample.biome, &mut looks, &mut colours));
            canopy.over(ground)
        } else {
            ground
        });
    }
    let crowns = crowned.then(|| {
        let biome = |x, z| {
            let sample = main_of(&samples, &blend_of(&samples, x as f32, z as f32));
            let dry = sample.ground != VOID && sample.water.is_none_or(|w| w <= sample.ground);
            if dry { sample.biome } else { "" }
        };
        Crowns::grow(biome, &mut looks, &mut colours, origin, side)
    });

    // Piksel başına blok.
    let scale = side / TILE as i32;
    // Uzaklaştıkça benek kaybolur: gerçek karolar da ortalanarak düzleşir.
    let near = if crowned && atlas.is_original() {
        0.03
    } else {
        0.11
    };
    let grain = near / (1 << (zoom - 2)) as f32;
    let rough = |biome| if crowned { 1.0 } else { roughness(biome) };
    let mut rgba = vec![0; TILE * TILE * 4];
    for (at, pixel) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let (left, top) = (
            origin.0 + (at % TILE) as i32 * scale,
            origin.1 + (at / TILE) as i32 * scale,
        );
        let half = scale as f32 / 2.0;
        let (x, z) = (left as f32 + half, top as f32 + half);
        let parts = blend_of(&samples, x, z);
        let sample = main_of(&samples, &parts);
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
        base = base.map(|v| v / f32::max(weight, 1e-3));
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
            light *= 1.0 + (draw::hash(x as i32, z as i32, 83) - 0.5) * grain * rough(sample.biome);
        }
        if let Some(crowns) = &crowns {
            base = crowns.at(left, top, scale).over(base);
        }
        for c in 0..3 {
            pixel[c] = (base[c] * light).clamp(0.0, 255.0) as u8;
        }
        pixel[3] = 255;
    }
    Some(rgba)
}

/// Taçlar tek tek seçilmeyecek kadar uzaktayken geriye kalan beneğin, düz zemine göre gücü.
fn roughness(biome: &str) -> f32 {
    match tree(biome) {
        Some(tree) if tree.chance > 0.05 => {
            // Sık ve tek türden orman uzaktan düz görünür.
            let packed = tree.chance * (tree.radius * tree.radius) as f32 > 6.0;
            if packed && guests(biome).is_empty() {
                9.0
            } else {
                20.0
            }
        }
        _ => 1.0,
    }
}

/// Örneğin ışıksız, ağaçsız ortalama rengi ve üstünde ağaç durup duramayacağı.
fn ground_tone(
    samples: &Samples,
    looks: &mut Looks,
    colours: &mut draw::Colours,
    world: World,
    at: (i32, i32),
) -> ([f32; 3], bool) {
    // Örnek bir sürü bloğun yerine geçer: karışık zeminde (podzol ve çim gibi) ortalama alınır.
    const PICKS: [f32; 4] = [0.125, 0.375, 0.625, 0.875];
    let mut sum = [0.0; 3];
    let mut dry = false;
    for r in PICKS {
        let mut column = column(samples, looks, world, at, r);
        if column.is_void() {
            return ([0.0; 3], false);
        }
        if column.depth > 0 {
            return (colours.deep(&column), false);
        }
        dry = column.ground.layer == Layer::Solid;
        (column.over, column.over_look) = (AIR, NO_LOOK);
        let mut tone = colours.named(&looks.names, &column);
        if column.ground.tint == blocks::Tint::Grass && !colours.is_original() {
            // Kendi çimimizin sarımsı ve mavimsi lekeleri.
            let patch = draw::patches(at.0, at.1) - 0.5;
            tone[0] *= 1.0 + patch * 0.75;
            tone[2] *= 1.0 - patch * 0.3;
        }
        (0..3).for_each(|c| sum[c] += tone[c] / PICKS.len() as f32);
    }
    (sum, dry)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Even(&'static str);

    impl Guess for Even {
        fn surface(&self, _: i32, _: i32, _: u32, n: u32) -> Vec<GuessColumn<'_>> {
            let column = GuessColumn {
                biome: self.0,
                ground: 70,
                water: None,
            };
            vec![column; (n * n) as usize]
        }
    }

    /// Ortalama renk ve yan yana piksellerin ortalama farkı.
    fn look(rgba: &[u8]) -> [f32; 4] {
        let pixels = rgba.as_chunks::<4>().0;
        let count = pixels.len() as f32;
        let mean = |c: usize| pixels.iter().map(|p| p[c] as f32).sum::<f32>() / count;
        let rows = pixels.chunks(TILE).flat_map(|row| row.windows(2));
        let rough = rows.map(|p| p[0][1].abs_diff(p[1][1]) as f32).sum::<f32>() / count;
        [mean(0), mean(1), mean(2), rough]
    }

    #[test]
    fn far_tiles_look_like_the_detailed_ones() {
        let atlas = Atlas::plain();
        for biome in [
            "plains",
            "forest",
            "dark_forest",
            "old_growth_birch_forest",
            "pale_garden",
            "taiga",
            "jungle",
            "savanna",
        ] {
            let far =
                |zoom| look(&plain(&Even(biome), &atlas, World::Overworld, (0, 0), zoom).unwrap());
            let near =
                look(&detailed(&Even(biome), &atlas, World::Overworld, (0, 0), 512).unwrap());
            for zoom in 2..=6 {
                let far = far(zoom);
                for c in 0..3 {
                    let change = (far[c] - near[c]).abs();
                    assert!(change < 6.0, "{biome} {zoom}: {far:?} {near:?}");
                }
                // Taçlar seçilir; uzaklaştıkça benek azalır.
                if zoom == 2 {
                    assert!(far[3] > near[3] * 0.65, "{biome}: {far:?} {near:?}");
                }
            }
            assert!(far(8)[3] < far(5)[3]);
        }
    }

    #[test]
    fn birch_forests_have_no_podzol() {
        for r in [0.1, 0.5, 0.9] {
            let cover = |biome| cover(World::Overworld, biome, 70, false, 0.0, r);
            assert!(cover("minecraft:old_growth_birch_forest").starts_with("grass_block"));
        }
    }

    #[test]
    fn far_forests_continue_in_the_next_tile() {
        // Taç karo kenarında kesilse sınırın iki yanı birbirinden kopuk olurdu.
        let atlas = Atlas::plain();
        let draw = |x: i32, zoom| {
            let origin = (x * (BLOCKS << zoom), 0);
            plain(&Even("dark_forest"), &atlas, World::Overworld, origin, zoom).unwrap()
        };
        let column = |rgba: &[u8], x: usize| -> Vec<f32> {
            let rows = rgba.as_chunks::<4>().0.chunks(TILE);
            rows.map(|row| row[x][1] as f32).collect()
        };
        let far = |a: Vec<f32>, b: Vec<f32>| -> f32 {
            a.iter().zip(&b).map(|(a, b)| (a - b).abs()).sum()
        };
        let (west, east) = (draw(2, 2), draw(3, 2));
        let across = far(column(&west, TILE - 1), column(&east, 0));
        let inside = far(column(&west, 300), column(&west, 301));
        assert!(across < inside * 1.4, "{across} {inside}");
    }
}
