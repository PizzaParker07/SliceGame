//! Haritanın çizime hazır hâli: her uzaklık için küçültülmüş katmanlar.

use crate::file::{Grid, Line, LineKind, MapFile, splat};
use crate::topology;

/// Zemin hücresinin kanalları: önce [`splat`]'ın sekizi, sonra [`biome`](crate::biome)'un beşi.
pub const CHANNELS: usize = 16;
pub const BIOMES: usize = 8;
/// Ağaç sıklığı.
pub const FOREST: usize = 13;
pub const CLIFF: usize = 14;
/// Tatlı suyun payı: nehirde 255, denize yaklaştıkça 0.
pub const FRESH: usize = 15;
/// Nehrin rengi denize kavuşmadan bu kadar önce dönmeye başlar, metre.
const MOUTH: f32 = 130.0;

pub type Ground = [u8; CHANNELS];

/// Bir uzaklığın katmanları. Hücre kenarı bir öncekinin iki katıdır.
pub struct Level {
    /// Yükseklik ve su yüzeyi, oyunun adımıyla; köşelerdedir (kenar + 1).
    pub height: Grid<[i16; 2]>,
    pub ground: Grid<Ground>,
}

pub struct Terrain {
    pub size: f32,
    pub levels: Vec<Level>,
    pub lines: Vec<Line>,
}

impl Terrain {
    pub fn new(mut map: MapFile) -> Self {
        string_wires(&mut map);
        let mut ground = ground(&map);
        let water = surface(&map);
        sweeten(&map, &mut ground);
        let heights = map.ground.cells.iter().zip(&water);
        let height = Grid {
            side: map.ground.side,
            cells: heights.map(|(ground, water)| [*ground, *water]).collect(),
        };
        let mut levels = vec![Level { height, ground }];
        while let Some(last) = levels.last()
            && last.ground.side >= 64
            && last.height.side >= 65
        {
            let next = Level {
                height: smaller_corners(&last.height),
                ground: smaller_cells(&last.ground),
            };
            levels.push(next);
        }
        Self {
            size: map.size as f32,
            levels,
            lines: map.lines,
        }
    }

    /// Hücresi `metres`'ten küçük olan en kaba katman.
    pub fn level(&self, metres: f32) -> &Level {
        let fits = |l: &&Level| self.size / l.ground.side as f32 <= metres;
        self.levels
            .iter()
            .rev()
            .find(fits)
            .unwrap_or(&self.levels[0])
    }
}

impl Terrain {
    /// O noktanın en ayrıntılı zemin hücresi; `z` güneye.
    pub fn cell(&self, x: f64, z: f64) -> Ground {
        let grid = &self.levels[0].ground;
        let place = |v: f64| ((v / f64::from(self.size) + 0.5) * grid.side as f64).floor() as i64;
        grid.at(place(x), place(-z))
    }

    /// Su yüzeyi, metre; `z` güneye.
    pub fn water(&self, x: f64, z: f64) -> f32 {
        let grid = &self.levels[0].height;
        let long = (grid.side - 1) as f64;
        let place = |v: f64| ((v / f64::from(self.size) + 0.5) * long).round() as i64;
        MapFile::metres(f32::from(grid.at(place(x), place(-z))[1]))
    }

    /// Zeminin hücreler arası yumuşak yüksekliği; `z` KUZEYE.
    pub fn smooth_height(&self, x: f32, z: f32) -> f32 {
        let grid = &self.levels[0].height;
        let place = |v: f32| (v / self.size + 0.5) * (grid.side - 1) as f32;
        let (x, z) = (place(x), place(z));
        let (left, low) = (x.floor(), z.floor());
        let (a, b) = (x - left, z - low);
        let at = |dx, dz| f32::from(grid.at(left as i64 + dx, low as i64 + dz)[0]);
        let row = |dz| at(0, dz) * (1.0 - a) + at(1, dz) * a;
        MapFile::metres(row(0) * (1.0 - b) + row(1) * b)
    }
}

/// Dosyadaki elektrik hattı yol bulmanın ızgarasında zikzak çizer; tel ise direkten direğe gider.
/// Düğümlerin yerine o hattın direkleri konur.
fn string_wires(map: &mut MapFile) {
    for line in &mut map.lines {
        if line.kind != LineKind::Powerline {
            continue;
        }
        let ours = map.categories.iter().position(|c| *c == line.name);
        let poles = map
            .prefabs
            .iter()
            .filter(|p| Some(usize::from(p.category)) == ours);
        let order = |at: [f32; 3]| {
            let away = |n: &[f32; 3]| (n[0] - at[0]).hypot(n[2] - at[2]);
            let nodes = line.nodes.iter().map(away).enumerate();
            nodes.min_by(|a, b| a.1.total_cmp(&b.1)).map(|(i, _)| i)
        };
        let mut poles: Vec<_> = poles.map(|p| (order(p.at), p.at)).collect();
        poles.sort_by_key(|(place, _)| *place);
        line.nodes = poles.into_iter().map(|(_, at)| at).collect();
    }
}

/// Su olmayan hücreye en yakın suyun yüzeyi, su uzaksa deniz yazılır: kıyı böylece hücre hücre
/// değil, yüzeyin zemini kestiği yerden geçer.
fn surface(map: &MapFile) -> Vec<i16> {
    let water = &map.water;
    let sea = MapFile::steps(0.0).round() as i16;
    let side = water.side;
    let mut now: Vec<i16> = water
        .cells
        .iter()
        .map(|w| if *w > 0 { *w } else { 0 })
        .collect();
    let mut rim: Vec<usize> = (0..now.len()).filter(|i| now[*i] > 0).collect();
    for _ in 0..3 {
        let mut found = Vec::new();
        for i in rim {
            for next in neighbours(i, side) {
                if now[next] == 0 {
                    now[next] = now[i];
                    found.push(next);
                }
            }
        }
        rim = found;
    }
    let salty = salty(map, sea);
    let cells = now.iter().zip(&salty).zip(&map.ground.cells);
    let level = cells.map(|((water, salty), ground)| {
        if *salty || *ground >= sea {
            (*water).max(sea)
        } else if *water > 0 {
            *water
        } else {
            // Kuru çukur: suyu zeminin bir metre altındadır.
            ground.saturating_sub(33)
        }
    });
    level.collect()
}

/// Denizin kapladığı köşeler: deniz topolojisinden, sıfırın altındaki zemin boyunca yayılır. Fırlatma
/// rampasının çukuru gibi denize bağlı olmayan alçak yerler kurudur.
fn salty(map: &MapFile, sea: i16) -> Vec<bool> {
    let side = map.ground.side;
    let low = |i: usize| map.ground.cells[i] < sea;
    let bits = |i: usize| {
        let scale = |v: usize| (v * map.topology.side / side) as i64;
        map.topology.at(scale(i % side), scale(i / side))
    };
    let start = |i: &usize| low(*i) && bits(*i) & topology::OCEAN != 0;
    let mut rim: Vec<usize> = (0..side * side).filter(start).collect();
    let mut seen = vec![false; side * side];
    rim.iter().for_each(|i| seen[*i] = true);
    while let Some(i) = rim.pop() {
        for next in neighbours(i, side) {
            if !seen[next] && low(next) {
                seen[next] = true;
                rim.push(next);
            }
        }
    }
    seen
}

fn neighbours(i: usize, side: usize) -> impl Iterator<Item = usize> {
    let (x, z) = (i % side, i / side);
    let near = [
        (x > 0).then(|| i - 1),
        (x + 1 < side).then(|| i + 1),
        (z > 0).then(|| i - side),
        (z + 1 < side).then(|| i + side),
    ];
    near.into_iter().flatten()
}

/// [`FRESH`]'i doldurur: denizden nehrin içine doğru adım adım.
fn sweeten(map: &MapFile, ground: &mut Grid<Ground>) {
    let side = ground.side;
    let sea = MapFile::steps(0.0) as i16;
    let scale = |v: usize| (v * (map.water.side - 1) / side) as i64;
    let salty = |i: usize| {
        let (x, z) = (scale(i % side), scale(i / side));
        map.water.at(x, z) <= sea && map.ground.at(x, z) < sea
    };
    let salty: Vec<bool> = (0..side * side).map(salty).collect();
    let steps = (MOUTH / (map.size as f32 / side as f32)).ceil().max(1.0) as usize;
    let mut seen = salty.clone();
    let mut rim: Vec<usize> = (0..side * side).filter(|i| salty[*i]).collect();
    for (i, cell) in ground.cells.iter_mut().enumerate() {
        cell[FRESH] = if salty[i] { 0 } else { 255 };
    }
    for step in 1..=steps {
        let mut found = Vec::new();
        for i in rim {
            for next in neighbours(i, side) {
                if !seen[next] {
                    seen[next] = true;
                    ground.cells[next][FRESH] = (step * 255 / steps) as u8;
                    found.push(next);
                }
            }
        }
        rim = found;
    }
}

fn ground(map: &MapFile) -> Grid<Ground> {
    let side = map.splat.side;
    let mut cells = Vec::with_capacity(side * side);
    for z in 0..side {
        for x in 0..side {
            // Katmanların boyu bugün aynı; değişirse en yakın hücre okunur.
            let near = |other: usize| (x * other / side, z * other / side);
            let mut out = [0; CHANNELS];
            let splat = map.splat.cells[z * side + x];
            out[..8].copy_from_slice(&splat);
            let (bx, bz) = near(map.biome.side);
            out[BIOMES..FOREST].copy_from_slice(&map.biome.cells[bz * map.biome.side + bx]);
            let (tx, tz) = near(map.topology.side);
            let bits = map.topology.cells[tz * map.topology.side + tx];
            let share = |bit: u32| if bits & bit != 0 { 255 } else { 0 };
            // Orman zemini olan yer ormanın kendisidir; topoloji yalnızca sık yerleri söyler.
            let wood = u16::from(splat[splat::FOREST]);
            let wood = wood * if bits & topology::FOREST != 0 { 3 } else { 2 } / 3;
            let bare = topology::ROAD | topology::RAIL | topology::MONUMENT | topology::RIVER;
            out[FOREST] = if bits & bare != 0 { 0 } else { wood as u8 };
            out[CLIFF] = share(topology::CLIFF);
            cells.push(out);
        }
    }
    Grid { side, cells }
}

fn smaller_cells(from: &Grid<Ground>) -> Grid<Ground> {
    let side = from.side / 2;
    let mut cells = Vec::with_capacity(side * side);
    for z in 0..side {
        let rows = [0, 1].map(|dz| &from.cells[(z * 2 + dz) * from.side..][..from.side]);
        for x in 0..side {
            let four = [
                rows[0][x * 2],
                rows[0][x * 2 + 1],
                rows[1][x * 2],
                rows[1][x * 2 + 1],
            ];
            cells.push(std::array::from_fn(|i| {
                let sum: u16 = four.iter().map(|c| u16::from(c[i])).sum();
                ((sum + 2) / 4) as u8
            }));
        }
    }
    Grid { side, cells }
}

/// Köşeler çakışır: ortası ağır basan 3×3 ortalama.
fn smaller_corners(from: &Grid<[i16; 2]>) -> Grid<[i16; 2]> {
    let side = (from.side - 1) / 2 + 1;
    let mut cells = Vec::with_capacity(side * side);
    for z in 0..side as i64 {
        for x in 0..side as i64 {
            let mut sum = [8_i32; 2];
            for (dz, dx, weight) in [
                (0, 0, 4),
                (0, -1, 2),
                (0, 1, 2),
                (-1, 0, 2),
                (1, 0, 2),
                (-1, -1, 1),
                (-1, 1, 1),
                (1, -1, 1),
                (1, 1, 1),
            ] {
                let cell = from.at(x * 2 + dx, z * 2 + dz);
                (0..2).for_each(|i| sum[i] += i32::from(cell[i]) * weight);
            }
            cells.push(sum.map(|s| (s >> 4) as i16));
        }
    }
    Grid { side, cells }
}

/// Bir eksendeki noktaların okuyacağı dört hücre ve ağırlıkları.
pub struct Spot {
    cells: [usize; 4],
    weights: [f32; 4],
}

/// `places`: hücre biriminde konumlar. Düzgün üçüncü derece eğri (B-spline): köşe bırakmaz, hiçbir
/// yerde ağırlıklar eksi olmaz.
pub fn spots(places: impl Iterator<Item = f64>, side: usize) -> Vec<Spot> {
    let last = side as i64 - 1;
    places
        .map(|place| {
            let left = place.floor();
            let t = (place - left) as f32;
            let s = 1.0 - t;
            Spot {
                cells: [-1, 0, 1, 2].map(|d| (left as i64 + d).clamp(0, last) as usize),
                weights: [
                    s * s * s,
                    3.0 * t * t * t - 6.0 * t * t + 4.0,
                    3.0 * s * s * s - 6.0 * s * s + 4.0,
                    t * t * t,
                ]
                .map(|w| w / 6.0),
            }
        })
        .collect()
}

/// Katmanı `xs` × `zs` noktalarında okur, satır satır.
pub fn resample<T: Copy + Into<f32>, const N: usize>(
    grid: &Grid<[T; N]>,
    xs: &[Spot],
    zs: &[Spot],
) -> Vec<[f32; N]> {
    let used = zs.iter().flat_map(|s| s.cells);
    let first = used.clone().min().unwrap_or(0);
    let last = used.max().unwrap_or(0);
    let mut rows = Vec::with_capacity((last - first + 1) * xs.len());
    for z in first..=last {
        let line = &grid.cells[z * grid.side..][..grid.side];
        rows.extend(xs.iter().map(|spot| {
            let mut out = [0.0; N];
            for (cell, weight) in spot.cells.iter().zip(spot.weights) {
                let cell = &line[*cell];
                (0..N).for_each(|i| out[i] += cell[i].into() * weight);
            }
            out
        }));
    }
    let wide = xs.len();
    let mut out = Vec::with_capacity(wide * zs.len());
    for spot in zs {
        let four = spot.cells.map(|z| &rows[(z - first) * wide..][..wide]);
        out.extend((0..wide).map(|x| {
            let mut out = [0.0; N];
            for (row, weight) in four.iter().zip(spot.weights) {
                (0..N).for_each(|i| out[i] += row[x][i] * weight);
            }
            out
        }));
    }
    out
}
