//! İnşaat yasağı olan yerler: önemli yerlerin görünmez engel hacimleri, yollar ve raylar.
//!
//! Oyun temeli 3×3 metrelik bir kutu sayar. Kutu bir engel hacmine değerse ya da ortası veya bir
//! köşesi yol ya da ray topolojisine düşerse oraya kurulmaz.
//!
//! Hacimlerin yeri dosyadaki prefab'lardan, ölçüleri `engeller.txt`'ten gelir.

use std::collections::HashMap;

use crate::file::{Grid, MapFile, Prefab, prefab_id};
use crate::terrain::Terrain;
use crate::topology;

const TABLE: &str = include_str!("engeller.txt");
/// Temelin yarı boyları ve ortasının zeminden yüksekliği, metre.
const BASE: [f32; 3] = [1.5, 1.0, 1.5];
const LIFT: f32 = 0.5;
/// Bundan derin suya temel kurulmaz: orada yasak ayrıca gösterilmez.
const SHALLOW: f32 = -1.5;

const FILL: [u8; 4] = [222, 62, 48, 66];
const STRIPE: [u8; 4] = [222, 62, 48, 116];
const EDGE: [u8; 4] = [240, 84, 66, 225];

#[derive(Clone, Copy)]
enum Shape {
    Ball(f32),
    /// Yarı boylar ve eksenler.
    Box([f32; 3], [[f32; 3]; 3]),
}

/// Doğu, yukarı, kuzey.
#[derive(Clone, Copy)]
struct Volume {
    middle: [f32; 3],
    shape: Shape,
    /// Bu kadar uzaktan sonrası etkilenmez.
    reach: f32,
}

pub struct NoBuild {
    volumes: Vec<Volume>,
    /// Yol ya da ray; tablo eksikse önemli yerlerin zemini de.
    roads: Grid<bool>,
    /// Önemli yerlerin hepsi tabloda mı.
    pub complete: bool,
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Unity'nin açı sırası: önce z, sonra x, sonra y ekseni.
fn turned(v: [f32; 3], turn: [f32; 3]) -> [f32; 3] {
    let [(sx, cx), (sy, cy), (sz, cz)] = turn.map(|a| a.to_radians().sin_cos());
    let [x, y, z] = v;
    let (x, y) = (x * cz - y * sz, x * sz + y * cz);
    let (y, z) = (y * cx - z * sx, y * sx + z * cx);
    let (x, z) = (x * cy + z * sy, z * cy - x * sy);
    [x, y, z]
}

/// Prefab kimliğinden hacimlerine.
fn table() -> HashMap<u32, Vec<Volume>> {
    let mut all: HashMap<u32, Vec<Volume>> = HashMap::new();
    let mut now = 0;
    for line in TABLE.lines().filter(|l| !l.starts_with('#')) {
        let (kind, rest) = line.split_once(' ').unwrap_or((line, ""));
        let numbers: Vec<f32> = rest.split(' ').filter_map(|n| n.parse().ok()).collect();
        let volume = match (kind, &numbers[..]) {
            ("kure", [x, y, z, radius]) => ([*x, *y, *z], Shape::Ball(*radius)),
            ("kutu", [x, y, z, a, b, c, axes @ ..]) if axes.len() == 9 => {
                let axis = |i: usize| [axes[i * 3], axes[i * 3 + 1], axes[i * 3 + 2]];
                let shape = Shape::Box([*a, *b, *c], [axis(0), axis(1), axis(2)]);
                ([*x, *y, *z], shape)
            }
            // Klasör adlarında boşluk olabilir ("power substations").
            _ => {
                now = prefab_id(&format!("assets/bundled/prefabs/autospawn/{line}.prefab"));
                all.entry(now).or_default();
                continue;
            }
        };
        let (middle, shape) = volume;
        all.entry(now).or_default().push(Volume {
            middle,
            shape,
            reach: 0.0,
        });
    }
    all
}

fn place(volume: &Volume, prefab: &Prefab) -> Volume {
    let scaled = |v: [f32; 3]| [0, 1, 2].map(|i| v[i] * prefab.scale[i]);
    let moved = turned(scaled(volume.middle), prefab.turn);
    let middle = [0, 1, 2].map(|i| prefab.at[i] + moved[i]);
    let largest = prefab.scale.iter().fold(0.0_f32, |a, b| a.max(b.abs()));
    let (shape, size) = match volume.shape {
        Shape::Ball(radius) => (Shape::Ball(radius * largest), radius * largest),
        Shape::Box(half, axes) => {
            // Engelli prefab'ların ölçeği tektir; ayrı ölçek burada eğilmez.
            let half = half.map(|v| v * largest);
            let axes = axes.map(|axis| turned(axis, prefab.turn));
            (Shape::Box(half, axes), dot(half, half).sqrt())
        }
    };
    Volume {
        middle,
        shape,
        reach: size + 2.4,
    }
}

impl Volume {
    /// Ortası `at`'te olan temele değiyor mu.
    fn touches(&self, at: [f32; 3]) -> bool {
        let away = [0, 1, 2].map(|i| at[i] - self.middle[i]);
        match self.shape {
            Shape::Ball(radius) => {
                let out = [0, 1, 2].map(|i| (away[i].abs() - BASE[i]).max(0.0));
                dot(out, out) <= radius * radius
            }
            Shape::Box(half, axes) => axes
                .iter()
                .zip(half)
                .all(|(axis, half)| dot(away, *axis).abs() <= half + dot(axis.map(f32::abs), BASE)),
        }
    }
}

impl NoBuild {
    pub fn new(map: &MapFile) -> Self {
        let table = table();
        let volumes = map.prefabs.iter().flat_map(|prefab| {
            let own = table.get(&prefab.id).into_iter().flatten();
            own.map(|volume| place(volume, prefab))
        });
        let mut monuments = map.prefabs.iter().filter(|p| map.category(p) == "Monument");
        // Deniz dibindeki laboratuvarın karaya etkisi yoktur.
        let complete = monuments.all(|p| table.contains_key(&p.id) || p.at[1] < -20.0);
        // Ölçüsü bilinmeyen önemli yerin hiç değilse düzlenmiş zemini gösterilir.
        let ground = if complete { 0 } else { topology::MONUMENT };
        let road = ground | topology::ROAD | topology::RAIL;
        let bits = map.topology.cells.iter().map(|bits| bits & road != 0);
        Self {
            volumes: volumes.collect(),
            complete,
            roads: Grid {
                side: map.topology.side,
                cells: bits.collect(),
            },
        }
    }

    fn on_road(&self, size: f32, x: f32, z: f32) -> bool {
        let side = self.roads.side as f32;
        let place = |v: f32| ((v / size + 0.5) * side).floor() as i64;
        let near = [
            (0.0, 0.0),
            (-1.5, -1.5),
            (-1.5, 1.5),
            (1.5, -1.5),
            (1.5, 1.5),
        ];
        let mut near = near.iter();
        near.any(|(dx, dz)| self.roads.at(place(x + dx), place(z + dz)))
    }

    /// Kare alanın saydam RGBA resmi; hiç yasak yoksa `None`. `x` ve `z` köşe, z güneye.
    pub fn paint(
        &self,
        terrain: &Terrain,
        [x, z]: [f64; 2],
        metres: f64,
        side: usize,
    ) -> Option<Vec<u8>> {
        // Kenar çizgisi komşuya bakar: bir piksel kenarlık.
        let wide = side + 2;
        let long = wide as f64 * metres;
        let near = |v: &&Volume| {
            let away = |at: f64, corner: f64| {
                at + f64::from(v.reach) > corner && at - f64::from(v.reach) < corner + long
            };
            away(v.middle[0].into(), x - metres) && away(-f64::from(v.middle[2]), z - metres)
        };
        let half = terrain.size / 2.0;
        let east = |i: usize| (x + (i as f64 - 0.5) * metres) as f32;
        let north = |row: usize| -(z + (row as f64 - 0.5) * metres) as f32;
        // Temelin ortasının yüksekliği; kurulamayacak kadar derinde ya da dünyanın dışında `None`.
        let mut base = Vec::with_capacity(wide * wide);
        let mut closed = Vec::with_capacity(wide * wide);
        for row in 0..wide {
            for i in 0..wide {
                let (px, pz) = (east(i), north(row));
                let inside = px.abs() < half && pz.abs() < half;
                let ground = inside.then(|| terrain.smooth_height(px, pz));
                let dry = |ground: &f32| {
                    *ground >= SHALLOW || terrain.water(px.into(), -f64::from(pz)) < *ground
                };
                let ground = ground.filter(dry);
                closed.push(ground.is_some() && self.on_road(terrain.size, px, pz));
                base.push(ground.map(|ground| ground + LIFT));
            }
        }
        for volume in self.volumes.iter().filter(near) {
            let span = |middle: f64, corner: f64| {
                let place = |v: f64| ((v - corner) / metres + 0.5).clamp(0.0, wide as f64);
                let reach = f64::from(volume.reach);
                place(middle - reach) as usize..(place(middle + reach).ceil() as usize)
            };
            for row in span(-f64::from(volume.middle[2]), z) {
                for i in span(volume.middle[0].into(), x) {
                    let at = row * wide + i;
                    if let Some(height) = base[at]
                        && !closed[at]
                    {
                        closed[at] = volume.touches([east(i), height, north(row)]);
                    }
                }
            }
        }
        if !closed.contains(&true) {
            return None;
        }
        let mut out = Vec::with_capacity(side * side * 4);
        // Çizgiler dünyaya bağlı değil piksele bağlıdır: her uzaklıkta aynı sıklıkta. Karo kenarı
        // aralığın katı olduğundan komşuda sürer.
        const APART: usize = 16;
        for row in 1..=side {
            for i in 1..=side {
                let at = row * wide + i;
                let colour = if !closed[at] {
                    [0; 4]
                } else if [at - 1, at + 1, at - wide, at + wide]
                    .iter()
                    .any(|n| !closed[*n])
                {
                    EDGE
                } else if (row + i) % APART < 4 {
                    STRIPE
                } else {
                    FILL
                };
                out.extend(colour);
            }
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turns_like_the_game() {
        let near = |a: [f32; 3], b: [f32; 3]| (0..3).all(|i| (a[i] - b[i]).abs() < 1e-5);
        // Yukarıdan bakınca saat yönünde: kuzeye bakan doğuya döner.
        assert!(near(
            turned([0.0, 0.0, 1.0], [0.0, 90.0, 0.0]),
            [1.0, 0.0, 0.0]
        ));
        assert!(near(
            turned([0.0, 0.0, 1.0], [90.0, 0.0, 0.0]),
            [0.0, -1.0, 0.0]
        ));
        assert!(near(
            turned([1.0, 0.0, 0.0], [0.0, 0.0, 90.0]),
            [0.0, 1.0, 0.0]
        ));
    }

    #[test]
    fn the_table_is_whole() {
        let table = table();
        let rows = TABLE
            .lines()
            .filter(|l| l.starts_with("kure ") || l.starts_with("kutu "));
        assert_eq!(rows.count(), table.values().map(Vec::len).sum::<usize>());
        let harbor = prefab_id("assets/bundled/prefabs/autospawn/monument/harbor/harbor_1.prefab");
        assert!(table[&harbor].len() >= 4);
    }
}
