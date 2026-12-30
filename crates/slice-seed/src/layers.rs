//! 1.0 – 1.17: katman katman büyütülen biyom haritası.
//!
//! cubiomes'tan (MIT, bkz. `LICENSE-cubiomes`) taşınmıştır. Her katman, altındakinin bir
//! parçasını ister ve üstünde çalışır. Sayılar oyunun eski biyom numaralarıdır; ara katmanlarda
//! iklim kuşağı ve ırmak gürültüsü de aynı dizide taşınır.

use crate::Version;
use crate::noise::Perlin;
use crate::random::{Legacy, hashed_seed};

pub mod id {
    pub const OCEAN: i32 = 0;
    pub const PLAINS: i32 = 1;
    pub const DESERT: i32 = 2;
    pub const MOUNTAINS: i32 = 3;
    pub const FOREST: i32 = 4;
    pub const TAIGA: i32 = 5;
    pub const SWAMP: i32 = 6;
    pub const RIVER: i32 = 7;
    pub const FROZEN_OCEAN: i32 = 10;
    pub const FROZEN_RIVER: i32 = 11;
    pub const SNOWY_TUNDRA: i32 = 12;
    pub const SNOWY_MOUNTAINS: i32 = 13;
    pub const MUSHROOM_FIELDS: i32 = 14;
    pub const MUSHROOM_SHORE: i32 = 15;
    pub const BEACH: i32 = 16;
    pub const DESERT_HILLS: i32 = 17;
    pub const WOODED_HILLS: i32 = 18;
    pub const TAIGA_HILLS: i32 = 19;
    pub const MOUNTAIN_EDGE: i32 = 20;
    pub const JUNGLE: i32 = 21;
    pub const JUNGLE_HILLS: i32 = 22;
    pub const JUNGLE_EDGE: i32 = 23;
    pub const DEEP_OCEAN: i32 = 24;
    pub const STONE_SHORE: i32 = 25;
    pub const SNOWY_BEACH: i32 = 26;
    pub const BIRCH_FOREST: i32 = 27;
    pub const BIRCH_HILLS: i32 = 28;
    pub const DARK_FOREST: i32 = 29;
    pub const SNOWY_TAIGA: i32 = 30;
    pub const SNOWY_TAIGA_HILLS: i32 = 31;
    pub const GIANT_TAIGA: i32 = 32;
    pub const GIANT_TAIGA_HILLS: i32 = 33;
    pub const WOODED_MOUNTAINS: i32 = 34;
    pub const SAVANNA: i32 = 35;
    pub const SAVANNA_PLATEAU: i32 = 36;
    pub const BADLANDS: i32 = 37;
    pub const WOODED_BADLANDS: i32 = 38;
    pub const BADLANDS_PLATEAU: i32 = 39;
    pub const WARM_OCEAN: i32 = 44;
    pub const LUKEWARM_OCEAN: i32 = 45;
    pub const COLD_OCEAN: i32 = 46;
    pub const DEEP_WARM_OCEAN: i32 = 47;
    pub const DEEP_LUKEWARM_OCEAN: i32 = 48;
    pub const DEEP_COLD_OCEAN: i32 = 49;
    pub const DEEP_FROZEN_OCEAN: i32 = 50;
    /// Çeşitlemeler, asıl biyomun 128 fazlasıdır.
    pub const VARIANT: i32 = 128;
    pub const BAMBOO_JUNGLE: i32 = 168;
    pub const BAMBOO_JUNGLE_HILLS: i32 = 169;
}
use id::*;

/// 1.7'den beri kıta katmanlarında biyom yerine iklim kuşağı taşınır.
const WARM: i32 = 1;
const LUSH: i32 = 2;
const COLD: i32 = 3;
const FREEZING: i32 = 4;
/// Kuşağın özel çeşidi bu bitlerde durur.
const SPECIAL: i32 = 0xF00;

pub fn is_shallow(id: i32) -> bool {
    matches!(id, OCEAN | FROZEN_OCEAN | WARM_OCEAN..=COLD_OCEAN)
}

pub fn is_deep(id: i32) -> bool {
    matches!(id, DEEP_OCEAN | DEEP_WARM_OCEAN..=DEEP_FROZEN_OCEAN)
}

pub fn is_ocean(id: i32) -> bool {
    is_shallow(id) || is_deep(id)
}

fn is_badlands(id: i32) -> bool {
    matches!(id & !VARIANT, BADLANDS..=BADLANDS_PLATEAU)
}

fn is_snowy(id: i32) -> bool {
    matches!(
        id & !VARIANT,
        FROZEN_OCEAN | FROZEN_RIVER | SNOWY_TUNDRA | SNOWY_MOUNTAINS | SNOWY_BEACH | SNOWY_TAIGA
    ) || id == SNOWY_TAIGA_HILLS
}

fn deep(id: i32) -> i32 {
    match id {
        WARM_OCEAN => DEEP_WARM_OCEAN,
        LUKEWARM_OCEAN => DEEP_LUKEWARM_OCEAN,
        COLD_OCEAN => DEEP_COLD_OCEAN,
        FROZEN_OCEAN => DEEP_FROZEN_OCEAN,
        _ => DEEP_OCEAN,
    }
}

/// Komşuluk sınavında aynı sayılan biyomların temsilcisi.
fn family(old: bool, id: i32) -> i32 {
    match id {
        BEACH | SNOWY_BEACH => BEACH,
        MOUNTAIN_EDGE | WOODED_MOUNTAINS => MOUNTAINS,
        WOODED_HILLS | BIRCH_FOREST | BIRCH_HILLS | DARK_FOREST => FOREST,
        DESERT_HILLS => DESERT,
        SNOWY_MOUNTAINS => SNOWY_TUNDRA,
        JUNGLE_HILLS | JUNGLE_EDGE | BAMBOO_JUNGLE | BAMBOO_JUNGLE_HILLS => JUNGLE,
        // 1.16 yaylaları ayrı bir aile yaptı.
        WOODED_BADLANDS | BADLANDS_PLATEAU if old => BADLANDS,
        WOODED_BADLANDS | BADLANDS_PLATEAU => BADLANDS_PLATEAU,
        MUSHROOM_SHORE => MUSHROOM_FIELDS,
        FROZEN_RIVER => RIVER,
        SAVANNA_PLATEAU => SAVANNA,
        TAIGA_HILLS | SNOWY_TAIGA | SNOWY_TAIGA_HILLS | GIANT_TAIGA | GIANT_TAIGA_HILLS => TAIGA,
        _ if is_ocean(id) => OCEAN,
        165..=167 => BADLANDS,
        129..=164 => family(old, id - VARIANT),
        _ => id,
    }
}

fn step(seed: u64, salt: u64) -> u64 {
    seed.wrapping_mul(
        seed.wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407),
    )
    .wrapping_add(salt)
}

fn pick(seed: u64, bound: i32) -> i32 {
    ((seed as i64) >> 24).rem_euclid(i64::from(bound)) as i32
}

/// Noktanın üreteci; `next` katmanın tuzuyla ilerler.
struct Cell {
    seed: u64,
    salt: u64,
}

impl Cell {
    fn next(&mut self, bound: i32) -> i32 {
        let value = pick(self.seed, bound);
        self.seed = step(self.seed, self.salt);
        value
    }

    fn one_in(&mut self, bound: i32) -> bool {
        self.next(bound) == 0
    }
}

enum Kind {
    Continent,
    /// `fuzzy`: köşe çoğunluğa bakmadan seçilir.
    Zoom {
        fuzzy: bool,
    },
    Land,
    LandOld,
    Island,
    Snow,
    SnowOld,
    Cool,
    Heat,
    Special,
    Mushroom,
    DeepOcean,
    Biome,
    Bamboo,
    Noise,
    BiomeEdge,
    Hills,
    River,
    Smooth,
    Sunflower,
    Shore,
    SwampRiver,
    RiverMix,
    OceanTemperature(Box<Perlin>),
    OceanMix,
    /// Uzak bakışta: kıyı yumuşatması olmadan.
    OceanMixFar,
}

struct Layer {
    kind: Kind,
    /// Biri tuz, biri başlangıç.
    salt: u64,
    start: u64,
    below: usize,
    side: usize,
}

type Area = (i32, i32, i32, i32);

/// `(x, z, w, h)` alanındaki değerler; satır satır, önce x.
type Map = Vec<i32>;

pub struct Layers {
    list: Vec<Layer>,
    version: Version,
    /// Ölçeğine göre çıkışlar: 1:4, 1:16, 1:64, 1:256.
    scales: [usize; 4],
    /// Son büyütmenin tuzu ve başlangıcı (1.14 ve öncesi).
    voronoi: Option<(u64, u64)>,
    hashed: u64,
}

/// Katmanları sırayla ekler.
struct Stack {
    seed: i64,
    list: Vec<Layer>,
}

fn salts(seed: i64, base: u64) -> (u64, u64) {
    if base == 0 {
        // 1.13 öncesinde tepe katmanlarının tohumu hiç verilmezdi.
        return (0, 0);
    }
    let layer = (0..3).fold(base, |s, _| step(s, base));
    let salt = (0..3).fold(seed as u64, |s, _| step(s, layer));
    (salt, step(salt, 0))
}

impl Stack {
    fn add(&mut self, kind: Kind, base: u64, below: usize, side: usize) -> usize {
        let (salt, start) = salts(self.seed, base);
        self.list.push(Layer {
            kind,
            salt,
            start,
            below,
            side,
        });
        self.list.len() - 1
    }

    fn zoom(&mut self, base: u64, below: usize) -> usize {
        self.add(Kind::Zoom { fuzzy: false }, base, below, 0)
    }

    fn zooms(&mut self, bases: impl IntoIterator<Item = u64>, below: usize) -> usize {
        bases.into_iter().fold(below, |p, base| self.zoom(base, p))
    }
}

impl Layers {
    pub fn new(version: Version, seed: i64, large: bool) -> Self {
        let mut s = Stack {
            seed,
            list: Vec::new(),
        };
        let large = large && version >= Version(1, 3, 0);
        let new = version >= Version(1, 7, 0);
        let land = || if new { Kind::Land } else { Kind::LandOld };
        let mut p = s.add(Kind::Continent, 1, 0, 0);
        p = s.add(Kind::Zoom { fuzzy: true }, 2000, p, 0);
        p = s.add(land(), 1, p, 0);
        p = s.zoom(2001, p);
        p = s.add(land(), 2, p, 0);
        if new {
            p = s.add(land(), 50, p, 0);
            p = s.add(land(), 70, p, 0);
            p = s.add(Kind::Island, 2, p, 0);
            p = s.add(Kind::Snow, 2, p, 0);
            p = s.add(land(), 3, p, 0);
            p = s.add(Kind::Cool, 2, p, 0);
            p = s.add(Kind::Heat, 2, p, 0);
            p = s.add(Kind::Special, 3, p, 0);
            p = s.zooms([2002, 2003], p);
        } else {
            p = s.add(Kind::SnowOld, 2, p, 0);
            p = s.zoom(2002, p);
            p = s.add(land(), 3, p, 0);
            p = s.zoom(2003, p);
        }
        p = s.add(land(), 4, p, 0);
        p = s.add(Kind::Mushroom, 5, p, 0);
        if new {
            p = s.add(Kind::DeepOcean, 4, p, 0);
        }
        let noise = s.add(Kind::Noise, 100, p, 0);
        p = s.add(Kind::Biome, 200, p, 0);
        if version >= Version(1, 14, 0) {
            p = s.add(Kind::Bamboo, 1001, p, 0);
        }
        let mut scales = [0, 0, 0, p];
        p = s.zooms([1000, 1001], p);
        if new {
            p = s.add(Kind::BiomeEdge, 1000, p, 0);
        }
        let first = version < Version(1, 1, 0);
        if !first {
            let bases = if version < Version(1, 13, 0) {
                [0, 0]
            } else {
                [1000, 1001]
            };
            let hills = s.zooms(bases, noise);
            p = s.add(Kind::Hills, 1000, p, hills);
        }
        if new {
            p = s.add(Kind::Sunflower, 1001, p, 0);
        }
        scales[2] = p;
        p = s.zoom(1000, p);
        p = s.add(land(), 3, p, 0);
        if first {
            p = s.add(Kind::Shore, 1000, p, 0);
            p = s.zoom(1001, p);
        } else {
            p = s.zoom(1001, p);
            p = s.add(Kind::Shore, 1000, p, 0);
            if !new {
                p = s.add(Kind::SwampRiver, 1000, p, 0);
            }
        }
        scales[1] = p;
        p = s.zooms([1002, 1003], p);
        if large {
            // Biyomlar dört kat büyür; uzak ölçekler de bir basamak kayar.
            scales = [0, p, scales[1], scales[2]];
            p = s.zooms([1004, 1005], p);
        }
        p = s.add(Kind::Smooth, 1000, p, 0);
        let mut river = if new {
            s.zooms([1000, 1001, 1000, 1001, 1002, 1003], noise)
        } else {
            s.zooms(1000..=1005, noise)
        };
        if large && version < Version(1, 8, 0) {
            let bases = if new { [1004, 1005] } else { [1006, 1007] };
            river = s.zooms(bases, river);
        }
        river = s.add(Kind::River, 1, river, 0);
        river = s.add(Kind::Smooth, 1000, river, 0);
        p = s.add(Kind::RiverMix, 100, p, river);
        if version >= Version(1, 13, 0) {
            let noise = Perlin::new(&mut Legacy::new(seed));
            let far = s.add(Kind::OceanTemperature(Box::new(noise)), 2, 0, 0);
            let middle = s.zooms([2001, 2002], far);
            let near = s.zooms([2003, 2004], middle);
            let ocean = s.zooms([2005, 2006], near);
            p = s.add(Kind::OceanMix, 100, p, ocean);
            for (scale, ocean) in scales[1..].iter_mut().zip([near, middle, far]) {
                *scale = s.add(Kind::OceanMixFar, 1, *scale, ocean);
            }
        }
        scales[0] = p;
        Self {
            list: s.list,
            version,
            scales,
            hashed: hashed_seed(seed) as u64,
            voronoi: (version < Version(1, 15, 0)).then(|| salts(seed, 10)),
        }
    }

    /// 1:4 ölçekte alan.
    pub fn quarters(&self, area: Area) -> Map {
        self.map(self.scales[0], area)
    }

    /// `step` blok aralıkla örnekler. Uzakta kaba katmanlar kullanılır; ince ırmaklar kaybolur.
    pub fn sample(&self, [x0, z0]: [i32; 2], step: i32, n: i32) -> Map {
        if step < 4 {
            let side = |v0: i32| ((v0 + (n - 1) * step) >> 2) - (v0 >> 2) + 1;
            let (w, h) = (side(x0), side(z0));
            let map = self.quarters((x0 >> 2, z0 >> 2, w, h));
            let at = |i: i32, v0: i32| ((v0 + i * step) >> 2) - (v0 >> 2);
            let place = |i: i32| at(i / n, z0) * w + at(i % n, x0);
            return (0..n * n).map(|i| map[place(i) as usize]).collect();
        }
        // Örnek başına en çok 16 hücre hesaplansın.
        let level = [16, 64, 256].iter().filter(|s| step > **s).count();
        let shift = 2 + 2 * level as i32;
        let index = |v: i32| v >> shift;
        let (left, top) = (index(x0), index(z0));
        let side = |v0: i32| index(v0 + (n - 1) * step) - index(v0) + 1;
        let (w, h) = (side(x0), side(z0));
        let map = self.map(self.scales[level], (left, top, w, h));
        let place = |i: i32| (index(z0 + i / n * step) - top) * w + index(x0 + i % n * step) - left;
        (0..n * n).map(|i| map[place(i) as usize]).collect()
    }

    /// Tek bloğun biyomu. 1.14 ve öncesinde hücre sınırları blok blok oynatılır.
    pub fn block(&self, x: i32, z: i32) -> i32 {
        let Some((salt, start)) = self.voronoi else {
            return self.quarters((x >> 2, z >> 2, 1, 1))[0];
        };
        let (x, z) = (x - 2, z - 2);
        let (cx, cz) = (x >> 2, z >> 2);
        let corners = self.quarters((cx, cz, 2, 2));
        let away = |i: i32| {
            let (dx, dz) = (i & 1, i >> 1);
            let mut cell = cell(start, salt, (cx + dx) * 4, (cz + dz) * 4);
            let mut shift = |d: i32| i64::from((cell.next(1024) - 512) * 36 + d * 40 * 1024);
            let (px, pz) = (shift(dx), shift(dz));
            let (ox, oz) = (i64::from((x & 3) * 10_240), i64::from((z & 3) * 10_240));
            (ox - px).pow(2) + (oz - pz).pow(2)
        };
        let far = [0, 1, 2, 3].map(away);
        // Eşitlikte oyun son köşeyi seçer.
        let best = (0..3).find(|&i| (0..4).all(|k| k == i || far[i] < far[k]));
        corners[best.unwrap_or(3)]
    }

    /// 1.15'te yapıların sorduğu biyom: `block` gibi oynatılır, ama dosyaya böyle yazılmaz.
    pub fn moved_block(&self, x: i32, z: i32) -> i32 {
        if self.version < Version(1, 15, 0) {
            return self.block(x, z);
        }
        let at = [x - 2, -2, z - 2];
        let near = |i: i32| [i >> 2, i >> 1 & 1, i & 1];
        let away = |i: &i32| {
            let corner: [i32; 3] = std::array::from_fn(|k| (at[k] >> 2) + near(*i)[k]);
            let mut seed = self.hashed;
            for _ in 0..2 {
                seed = corner.iter().fold(seed, |s, v| step(s, *v as u64));
            }
            let mut sum = 0;
            for (at, side) in at.iter().zip(near(*i)) {
                let shift = (pick(seed, 1024) - 512) * 36;
                let part = (at & 3) * 10_240 - side * 40 * 1024;
                sum += i64::from(shift + part).pow(2);
                seed = step(seed, self.hashed);
            }
            sum
        };
        let [dx, _, dz] = near((0..8).min_by_key(away).unwrap_or(0));
        self.quarters(((at[0] >> 2) + dx, (at[2] >> 2) + dz, 1, 1))[0]
    }

    fn map(&self, index: usize, area: Area) -> Map {
        let layer = &self.list[index];
        let (x, z, w, h) = area;
        let below = |area| self.map(layer.below, area);
        let cell = |i: i32, j: i32| cell(layer.start, layer.salt, x + i, z + j);
        let old_family = self.version < Version(1, 16, 0);
        let similar = |a: i32, b: i32| {
            let plateau = |v| matches!(v, WOODED_BADLANDS | BADLANDS_PLATEAU);
            if old_family && plateau(a) {
                return plateau(b);
            }
            family(old_family, a) == family(old_family, b)
        };
        // Yerinde değiştirilen katmanlar.
        let each = |f: &dyn Fn(i32, &mut dyn FnMut() -> Cell) -> i32| {
            let mut map = below(area);
            for (at, value) in (0..).zip(&mut map) {
                *value = f(*value, &mut || cell(at % w, at / w));
            }
            map
        };
        match &layer.kind {
            Kind::Continent => {
                let land = |at: i32| {
                    let (i, j) = (at % w, at / w);
                    let center = x + i == 0 && z + j == 0;
                    i32::from(center || cell(i, j).one_in(10))
                };
                (0..w * h).map(land).collect()
            }
            Kind::Zoom { fuzzy } => self.zoom(layer, *fuzzy, area),
            Kind::Land => self.around(layer, area, |n, cell| {
                let corners = n.corners;
                if n.here == OCEAN {
                    if corners == [OCEAN; 4] {
                        return OCEAN;
                    }
                    let mut cell = cell();
                    let value = grow(&mut cell, corners);
                    if value == FOREST || cell.one_in(3) {
                        value
                    } else {
                        OCEAN
                    }
                } else if n.here != FOREST && corners.contains(&OCEAN) && cell().one_in(5) {
                    OCEAN
                } else {
                    n.here
                }
            }),
            Kind::LandOld => self.around(layer, area, |n, cell| {
                let corners = n.corners;
                let sink = |v| {
                    if v == SNOWY_TUNDRA {
                        FROZEN_OCEAN
                    } else {
                        OCEAN
                    }
                };
                if n.here != OCEAN {
                    let drowns = corners.contains(&OCEAN) && cell().one_in(5);
                    return if drowns { sink(n.here) } else { n.here };
                }
                if corners == [OCEAN; 4] {
                    return OCEAN;
                }
                let mut cell = cell();
                let value = grow(&mut cell, corners);
                if cell.one_in(3) { value } else { sink(value) }
            }),
            Kind::Island => self.around(layer, area, |n, cell| {
                let lonely = n.here == OCEAN && n.sides == [OCEAN; 4];
                if lonely && cell().one_in(2) {
                    1
                } else {
                    n.here
                }
            }),
            Kind::SnowOld => each(&|v, cell| match v {
                OCEAN => OCEAN,
                _ if cell().one_in(5) => SNOWY_TUNDRA,
                _ => PLAINS,
            }),
            Kind::Snow => each(&|v, cell| {
                if is_shallow(v) {
                    return v;
                }
                match cell().next(6) {
                    0 => FREEZING,
                    1 => COLD,
                    _ => WARM,
                }
            }),
            Kind::Cool => self.around(layer, area, |n, _| {
                let near = n.any_side(COLD) || n.any_side(FREEZING);
                if n.here == WARM && near { LUSH } else { n.here }
            }),
            Kind::Heat => self.around(layer, area, |n, _| {
                let near = n.any_side(WARM) || n.any_side(LUSH);
                if n.here == FREEZING && near {
                    COLD
                } else {
                    n.here
                }
            }),
            Kind::Special => each(&|v, cell| {
                if v == OCEAN {
                    return v;
                }
                let mut cell = cell();
                if cell.one_in(13) {
                    v | ((1 + cell.next(15)) << 8 & SPECIAL)
                } else {
                    v
                }
            }),
            Kind::Mushroom => self.around(layer, area, |n, cell| {
                let lonely = n.here == OCEAN && n.corners == [OCEAN; 4];
                if lonely && cell().one_in(100) {
                    MUSHROOM_FIELDS
                } else {
                    n.here
                }
            }),
            Kind::DeepOcean => self.around(layer, area, |n, _| {
                let open = is_shallow(n.here) && n.sides.iter().all(|v| is_shallow(*v));
                if open { deep(n.here) } else { n.here }
            }),
            Kind::Biome => each(&|v, cell| self.climate_to_biome(v, cell)),
            Kind::Bamboo => each(&|v, cell| {
                if v == JUNGLE && cell().one_in(10) {
                    BAMBOO_JUNGLE
                } else {
                    v
                }
            }),
            Kind::Noise => {
                let bound = if self.version < Version(1, 7, 0) {
                    2
                } else {
                    299_999
                };
                each(&|v, cell| if v > 0 { cell().next(bound) + 2 } else { 0 })
            }
            Kind::BiomeEdge => self.around(layer, area, |n, _| {
                let whole = |edge| {
                    let inner = n.sides.iter().all(|v| similar(*v, n.here));
                    if inner { n.here } else { edge }
                };
                match n.here {
                    WOODED_BADLANDS | BADLANDS_PLATEAU => whole(BADLANDS),
                    GIANT_TAIGA => whole(TAIGA),
                    DESERT if n.any_side(SNOWY_TUNDRA) => WOODED_MOUNTAINS,
                    SWAMP
                        if [DESERT, SNOWY_TAIGA, SNOWY_TUNDRA]
                            .iter()
                            .any(|v| n.any_side(*v)) =>
                    {
                        PLAINS
                    }
                    SWAMP if n.any_side(JUNGLE) || n.any_side(BAMBOO_JUNGLE) => JUNGLE_EDGE,
                    here => here,
                }
            }),
            Kind::Hills => {
                let river = self.map(layer.side, area);
                let noise = |i: i32, j: i32| river[(j * w + i) as usize];
                self.around_at(layer, area, |n, i, j| {
                    self.hill(n, noise(i, j), cell(i, j), &similar)
                })
            }
            Kind::River => {
                let old = self.version < Version(1, 7, 0);
                self.around(layer, area, |n, _| {
                    let reduce = |v: i32| if !old && v >= 2 { 2 + (v & 1) } else { v };
                    let here = reduce(n.here);
                    let still = n.sides.iter().all(|v| reduce(*v) == here);
                    if still && !(old && here == 0) {
                        -1
                    } else {
                        RIVER
                    }
                })
            }
            Kind::Smooth => self.around(layer, area, |n, cell| {
                let [up, right, down, left] = n.sides;
                match (left == right, up == down) {
                    (true, true) if left == up => left,
                    // İki yön de tutuyorsa üreteç seçer.
                    (true, true) => {
                        if cell().seed & (1 << 24) != 0 {
                            up
                        } else {
                            left
                        }
                    }
                    (true, false) => left,
                    (false, true) => up,
                    (false, false) => n.here,
                }
            }),
            Kind::Sunflower => each(&|v, cell| {
                if v == PLAINS && cell().one_in(57) {
                    PLAINS + VARIANT
                } else {
                    v
                }
            }),
            Kind::Shore => self.around(layer, area, |n, _| self.shore(n)),
            Kind::SwampRiver => each(&|v, cell| match v {
                SWAMP if cell().one_in(6) => RIVER,
                JUNGLE | JUNGLE_HILLS if cell().one_in(8) => RIVER,
                _ => v,
            }),
            Kind::RiverMix => {
                let old = self.version < Version(1, 7, 0);
                let river = self.map(layer.side, area);
                let mut map = below(area);
                for (value, river) in map.iter_mut().zip(river) {
                    let dry = *value != OCEAN && (old || !is_ocean(*value));
                    if river == RIVER && dry {
                        *value = match *value {
                            SNOWY_TUNDRA => FROZEN_RIVER,
                            MUSHROOM_FIELDS | MUSHROOM_SHORE => MUSHROOM_SHORE,
                            _ => RIVER,
                        };
                    }
                }
                map
            }
            Kind::OceanTemperature(noise) => {
                let heat = |at: i32| {
                    let point = [x + at % w, z + at / w].map(|v| f64::from(v) / 8.0);
                    match noise.exact([point[0], point[1], 0.0], false) {
                        t if t > 0.4 => WARM_OCEAN,
                        t if t > 0.2 => LUKEWARM_OCEAN,
                        t if t < -0.4 => FROZEN_OCEAN,
                        t if t < -0.2 => COLD_OCEAN,
                        _ => OCEAN,
                    }
                };
                (0..w * h).map(heat).collect()
            }
            Kind::OceanMix => {
                const REACH: i32 = 8;
                let ocean = self.map(layer.side, area);
                let sharp = ocean
                    .iter()
                    .any(|v| matches!(*v, WARM_OCEAN | FROZEN_OCEAN));
                let edge = if sharp { REACH } else { 0 };
                let land = below((x - edge, z - edge, w + 2 * edge, h + 2 * edge));
                let at = |i: i32, j: i32| land[((j + edge) * (w + 2 * edge) + i + edge) as usize];
                let mix = |k: i32| {
                    let (i, j) = (k % w, k / w);
                    let (land, ocean) = (at(i, j), ocean[k as usize]);
                    // Karaya yakın yerde en sıcak ve en soğuk deniz bir kademe yumuşar.
                    let softer = match ocean {
                        WARM_OCEAN => LUKEWARM_OCEAN,
                        FROZEN_OCEAN => COLD_OCEAN,
                        _ => return mix_ocean(land, ocean),
                    };
                    let steps = || (-REACH..=REACH).step_by(4);
                    let near = || steps().any(|dj| steps().any(|di| !is_ocean(at(i + di, j + dj))));
                    if is_ocean(land) && near() {
                        softer
                    } else {
                        mix_ocean(land, ocean)
                    }
                };
                (0..w * h).map(mix).collect()
            }
            Kind::OceanMixFar => {
                let ocean = self.map(layer.side, area);
                let land = below(area).into_iter();
                land.zip(ocean).map(|(l, o)| mix_ocean(l, o)).collect()
            }
        }
    }

    fn around(
        &self,
        layer: &Layer,
        area: Area,
        f: impl Fn(&Near, &dyn Fn() -> Cell) -> i32,
    ) -> Map {
        let (x, z, ..) = area;
        self.around_at(layer, area, |near, i, j| {
            f(near, &|| cell(layer.start, layer.salt, x + i, z + j))
        })
    }

    fn around_at(
        &self,
        layer: &Layer,
        (x, z, w, h): Area,
        f: impl Fn(&Near, i32, i32) -> i32,
    ) -> Map {
        let map = self.map(layer.below, (x - 1, z - 1, w + 2, h + 2));
        let row = |j: i32| &map[(j * (w + 2)) as usize..((j + 1) * (w + 2)) as usize];
        let mut out = Vec::with_capacity((w * h) as usize);
        for j in 0..h {
            let (up, middle, down) = (row(j), row(j + 1), row(j + 2));
            for i in 0..w as usize {
                let near = Near {
                    here: middle[i + 1],
                    sides: [up[i + 1], middle[i + 2], down[i + 1], middle[i]],
                    corners: [up[i], up[i + 2], down[i], down[i + 2]],
                };
                out.push(f(&near, i as i32, j));
            }
        }
        out
    }

    fn zoom(&self, layer: &Layer, fuzzy: bool, (x, z, w, h): Area) -> Map {
        let (px, pz) = (x >> 1, z >> 1);
        // Son hücrenin sağındaki ve altındaki komşusu da gerekir.
        let (pw, ph) = (((x + w - 1) >> 1) - px + 2, ((z + h - 1) >> 1) - pz + 2);
        let map = self.map(layer.below, (px, pz, pw, ph));
        let wide = (pw * 2) as usize;
        let mut buffer = vec![0; wide * (ph * 2) as usize];
        for j in 0..ph - 1 {
            for i in 0..pw - 1 {
                let at = (j * pw + i) as usize;
                let below = at + pw as usize;
                let (a, right, down, cross) = (map[at], map[at + 1], map[below], map[below + 1]);
                let to = (j * 2) as usize * wide + (i * 2) as usize;
                let four = if a == right && a == down && a == cross {
                    [a; 4]
                } else {
                    let mut cell = cell(layer.start, layer.salt, (px + i) * 2, (pz + j) * 2);
                    let lower = if cell.next(2) == 0 { a } else { down };
                    let side = if cell.next(2) == 0 { a } else { right };
                    let last = if fuzzy {
                        None
                    } else {
                        majority(a, right, down, cross)
                    };
                    let last =
                        last.unwrap_or_else(|| [a, right, down, cross][cell.next(4) as usize]);
                    [a, side, lower, last]
                };
                buffer[to..to + 2].copy_from_slice(&four[..2]);
                buffer[to + wide..to + wide + 2].copy_from_slice(&four[2..]);
            }
        }
        let mut out = Vec::with_capacity((w * h) as usize);
        for j in 0..h as usize {
            let from = (j + (z & 1) as usize) * wide + (x & 1) as usize;
            out.extend_from_slice(&buffer[from..from + w as usize]);
        }
        out
    }

    fn climate_to_biome(&self, value: i32, cell: &mut dyn FnMut() -> Cell) -> i32 {
        const OLD: [i32; 7] = [DESERT, FOREST, MOUNTAINS, SWAMP, PLAINS, TAIGA, JUNGLE];
        const HOT: [i32; 6] = [DESERT, DESERT, DESERT, SAVANNA, SAVANNA, PLAINS];
        const MILD: [i32; 6] = [FOREST, DARK_FOREST, MOUNTAINS, PLAINS, BIRCH_FOREST, SWAMP];
        const COOL: [i32; 4] = [FOREST, MOUNTAINS, TAIGA, PLAINS];
        const ICE: [i32; 4] = [SNOWY_TUNDRA, SNOWY_TUNDRA, SNOWY_TUNDRA, SNOWY_TAIGA];
        let special = value & SPECIAL != 0;
        let value = value & !SPECIAL;
        if value == MUSHROOM_FIELDS {
            return value;
        }
        if self.version < Version(1, 7, 0) {
            if value == OCEAN {
                return value;
            }
            let count = if self.version < Version(1, 2, 0) {
                6
            } else {
                7
            };
            let biome = OLD[cell().next(count) as usize];
            let keeps_taiga = biome == TAIGA && self.version >= Version(1, 3, 0);
            return if value == PLAINS || keeps_taiga {
                biome
            } else {
                SNOWY_TUNDRA
            };
        }
        if is_ocean(value) {
            return value;
        }
        let mut from = |list: &[i32]| list[cell().next(list.len() as i32) as usize];
        match (value, special) {
            (WARM, true) => from(&[BADLANDS_PLATEAU, WOODED_BADLANDS, WOODED_BADLANDS]),
            (WARM, false) => from(&HOT),
            (LUSH, true) => JUNGLE,
            (LUSH, false) => from(&MILD),
            (COLD, true) => GIANT_TAIGA,
            (COLD, false) => from(&COOL),
            (FREEZING, _) => from(&ICE),
            _ => MUSHROOM_FIELDS,
        }
    }

    /// Biyomun nadir çeşidi.
    fn variant(&self, id: i32) -> Option<i32> {
        // 1.9 ve 1.10'da huş ormanlarının ikisi karışmıştı (MC-98995).
        let mixed = (Version(1, 9, 0)..Version(1, 11, 0)).contains(&self.version);
        match id {
            BIRCH_FOREST if mixed => Some(BIRCH_HILLS + VARIANT),
            BIRCH_HILLS if mixed => None,
            PLAINS..=SWAMP
            | SNOWY_TUNDRA
            | JUNGLE
            | JUNGLE_EDGE
            | BIRCH_FOREST
            | BIRCH_HILLS
            | DARK_FOREST
            | SNOWY_TAIGA
            | GIANT_TAIGA..=BADLANDS_PLATEAU => Some(id + VARIANT),
            _ => None,
        }
    }

    fn hill(
        &self,
        near: &Near,
        noise: i32,
        mut cell: Cell,
        similar: &impl Fn(i32, i32) -> bool,
    ) -> i32 {
        let old = self.version < Version(1, 7, 0);
        let here = near.here;
        let noise_part = if old { -1 } else { (noise - 2) % 29 };
        if noise_part == 1 && noise >= 2 && !is_shallow(here) {
            return self.variant(here).unwrap_or(here);
        }
        if noise_part != 0 && !cell.one_in(3) {
            return here;
        }
        if noise_part == 0 {
            // Yukarıdaki sayı burada çekilmez ama üreteç yine ilerler.
            cell.next(3);
        }
        let mut hill = match here {
            DESERT => DESERT_HILLS,
            FOREST => WOODED_HILLS,
            BIRCH_FOREST => BIRCH_HILLS,
            DARK_FOREST => PLAINS,
            TAIGA => TAIGA_HILLS,
            GIANT_TAIGA => GIANT_TAIGA_HILLS,
            SNOWY_TAIGA => SNOWY_TAIGA_HILLS,
            PLAINS if old => FOREST,
            PLAINS if cell.one_in(3) => WOODED_HILLS,
            PLAINS => FOREST,
            SNOWY_TUNDRA => SNOWY_MOUNTAINS,
            JUNGLE => JUNGLE_HILLS,
            BAMBOO_JUNGLE => BAMBOO_JUNGLE_HILLS,
            OCEAN if !old => DEEP_OCEAN,
            MOUNTAINS if !old => WOODED_MOUNTAINS,
            SAVANNA => SAVANNA_PLATEAU,
            _ if similar(here, WOODED_BADLANDS) => BADLANDS,
            _ if is_deep(here) && cell.one_in(3) => {
                if cell.one_in(2) {
                    PLAINS
                } else {
                    FOREST
                }
            }
            _ => here,
        };
        if noise_part == 0 && hill != here {
            hill = self.variant(hill).unwrap_or(here);
        }
        let same = near.sides.iter().filter(|v| similar(**v, here)).count();
        if hill != here && same >= if old { 4 } else { 3 } {
            hill
        } else {
            here
        }
    }

    fn shore(&self, near: &Near) -> i32 {
        let here = near.here;
        let wet = near.sides.iter().any(|v| is_ocean(*v));
        if here == MUSHROOM_FIELDS {
            return if near.any_side(OCEAN) {
                MUSHROOM_SHORE
            } else {
                here
            };
        }
        if self.version < Version(1, 1, 0) {
            return here;
        }
        if self.version < Version(1, 7, 0) {
            return match here {
                MOUNTAINS if near.sides != [MOUNTAINS; 4] => MOUNTAIN_EDGE,
                MOUNTAINS | OCEAN | RIVER | SWAMP => here,
                _ if near.any_side(OCEAN) => BEACH,
                _ => here,
            };
        }
        let old_family = self.version < Version(1, 16, 0);
        match here {
            _ if family(old_family, here) == JUNGLE => {
                let suits = |v: i32| {
                    family(old_family, v) == JUNGLE || matches!(v, FOREST | TAIGA) || is_ocean(v)
                };
                if !near.sides.iter().all(|v| suits(*v)) {
                    JUNGLE_EDGE
                } else if wet {
                    BEACH
                } else {
                    here
                }
            }
            MOUNTAINS | WOODED_MOUNTAINS if wet => STONE_SHORE,
            MOUNTAINS | WOODED_MOUNTAINS => here,
            _ if is_snowy(here) => {
                if wet && !is_ocean(here) {
                    SNOWY_BEACH
                } else {
                    here
                }
            }
            BADLANDS | WOODED_BADLANDS => {
                if !wet && !near.sides.iter().all(|v| is_badlands(*v)) {
                    DESERT
                } else {
                    here
                }
            }
            OCEAN | DEEP_OCEAN | RIVER | SWAMP => here,
            _ if wet => BEACH,
            _ => here,
        }
    }
}

struct Near {
    here: i32,
    /// Üst, sağ, alt, sol.
    sides: [i32; 4],
    /// Sol üst, sağ üst, sol alt, sağ alt.
    corners: [i32; 4],
}

impl Near {
    fn any_side(&self, id: i32) -> bool {
        self.sides.contains(&id)
    }
}

fn cell(start: u64, salt: u64, x: i32, z: i32) -> Cell {
    let (x, z) = (x as u64, z as u64);
    let seed = [z, x, z].into_iter().fold(start.wrapping_add(x), step);
    Cell { seed, salt }
}

/// Kıyıya komşu köşelerden birinin karası yayılır; sonraki köşe gittikçe az şansla geçer.
fn grow(cell: &mut Cell, corners: [i32; 4]) -> i32 {
    let mut value = 1;
    for (count, corner) in (1..).zip(corners.into_iter().filter(|v| *v != OCEAN)) {
        if cell.one_in(count) {
            value = corner;
        }
    }
    value
}

/// Dört komşudan çoğunluğu alan; berabereyse `None`.
fn majority(a: i32, right: i32, down: i32, cross: i32) -> Option<i32> {
    let same = |x: i32, y: i32| i32::from(x == y);
    let own = same(a, right) + same(a, down) + same(a, cross);
    let side = same(right, down) + same(right, cross);
    let lower = same(down, cross);
    if own > side && own > lower {
        Some(a)
    } else if side > own {
        Some(right)
    } else if lower > own {
        Some(down)
    } else {
        None
    }
}

fn mix_ocean(land: i32, ocean: i32) -> i32 {
    match land {
        DEEP_OCEAN if ocean != WARM_OCEAN => deep(ocean),
        _ if is_ocean(land) => ocean,
        _ => land,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hash(map: impl IntoIterator<Item = i32>) -> u32 {
        map.into_iter().fold(0x811C_9DC5, |hash: u32, id| {
            (hash ^ id as u32).wrapping_mul(0x0100_0193)
        })
    }

    /// Özetler cubiomes'un aynı alandaki (−700, 350, 300×300 hücre, 60×60 blok)
    /// çıktısındandır.
    #[test]
    fn maps_match_cubiomes() {
        const SEED: i64 = -12_345_678_901;
        let known = [
            (Version(1, 0, 0), 0x3e3e_a87c, 0x3e3e_a87c, 0x5959_9d7c),
            (Version(1, 1, 0), 0x166f_45b0, 0x166f_45b0, 0x3bab_7989),
            (Version(1, 6, 4), 0xde0c_669e, 0x89aa_92ba, 0xbb5a_308b),
            (Version(1, 7, 10), 0x0586_0af8, 0xf7a8_f809, 0xc347_617d),
            (Version(1, 10, 2), 0xecc7_4173, 0x0903_3d92, 0xc347_617d),
            (Version(1, 12, 2), 0x0586_0af8, 0x0903_3d92, 0xc347_617d),
            (Version(1, 13, 2), 0x776b_2d40, 0x9263_7a8c, 0xd811_5725),
            (Version(1, 14, 4), 0x776b_2d40, 0x9263_7a8c, 0xd811_5725),
            (Version(1, 16, 5), 0x776b_2d40, 0x9263_7a8c, 0),
        ];
        for (version, normal, large, blocks) in known {
            let area = (-700, 350, 300, 300);
            let layers = Layers::new(version, SEED, false);
            assert_eq!(hash(layers.quarters(area)), normal, "{version:?}");
            let wide = Layers::new(version, SEED, true);
            assert_eq!(hash(wide.quarters(area)), large, "{version:?} büyük");
            if blocks != 0 {
                let one = |i: i32| layers.block(-700 + i % 60, 350 + i / 60);
                assert_eq!(hash((0..3600).map(one)), blocks, "{version:?} blok");
            }
        }
    }

    #[test]
    fn samples_match_the_map() {
        let layers = Layers::new(Version(1, 16, 5), 3, false);
        for step in [1, 3, 4, 8, 16] {
            let map = layers.sample([-77, 40], step, 20);
            for (i, id) in (0..).zip(map) {
                let (x, z) = (-77 + i % 20 * step, 40 + i / 20 * step);
                assert_eq!(id, layers.block(x, z), "adım {step}, {i}");
            }
        }
    }
}
