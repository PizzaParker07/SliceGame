//! 1.18 ve sonrası: biyom ve yüzey, oyunun kural dosyalarından.

use std::sync::atomic::{AtomicBool, Ordering};

use slice_proto::World as Dimension;

use crate::climate::{Climate, DEPTH, EROSION, Target, quantize};
use crate::graph::{Builder, Exact, Graph, Id, Level, Points};
use crate::places::Land;
use crate::rules::{Error, Result, Rules};
use crate::{Preset, Sample, Version};

pub struct Modern {
    graph: Graph,
    /// [`Target`] sırasıyla.
    climate_nodes: [Id; 6],
    /// Yüzeyi veren ucuz yoğunluk.
    ground: Id,
    dimension: Dimension,
    level: Option<Level>,
    climate: Option<Climate>,
    biomes: Vec<String>,
    /// Sürüm tek hassasiyetle mi hesaplıyor?
    single: bool,
    bottom: i32,
    top: i32,
    sea: i32,
    /// Bütün ayrıntılarıyla yoğunluk; pahalıdır, yalnız tek tek noktada sorulur.
    density: Option<Id>,
}

const END: [&str; 5] = [
    "minecraft:the_end",
    "minecraft:end_highlands",
    "minecraft:end_midlands",
    "minecraft:small_end_islands",
    "minecraft:end_barrens",
];

impl Modern {
    pub fn new(
        version: Version,
        seed: i64,
        dimension: Dimension,
        preset: Preset,
        rules: &Rules,
    ) -> Result<Self> {
        let name = match (dimension, preset) {
            (Dimension::Overworld, Preset::Normal) => "overworld",
            (Dimension::Overworld, Preset::LargeBiomes) => "large_biomes",
            (Dimension::Overworld, Preset::Amplified) => "amplified",
            (Dimension::Nether, _) => "nether",
            (Dimension::End, _) => "end",
        };
        let settings = rules
            .file("noise_settings", name)
            .ok_or_else(|| Error::new(format!("{name}: üretim ayarı yok")))?;
        let mut builder = Builder::new(rules, settings, seed);
        let mut nodes = [0; 6];
        let names = [
            "temperature",
            "vegetation",
            "continents",
            "erosion",
            "depth",
            "ridges",
        ];
        for (node, name) in nodes.iter_mut().zip(names) {
            *node = builder.router(name)?;
        }
        if dimension == Dimension::End && version < Version(1, 19, 0) {
            nodes[EROSION] = builder.end_islands()?;
        }
        let density = builder.router("final_density").ok();
        // Yüzey, mağarasız arazinin (`sloped_cheese`) gürültüsüz hâlidir. Onu değiştirmiş bir
        // veri paketinde derinlik de yeter.
        builder.smooth = true;
        let folder = match preset {
            Preset::Normal => "overworld",
            Preset::LargeBiomes => "overworld_large_biomes",
            Preset::Amplified => "overworld_amplified",
        };
        let ground = match dimension {
            // Adaların kalınlığını üst ve alt sınırlar belirler; onlar en dıştaki işlevdedir.
            Dimension::End => builder.router("final_density").unwrap_or(nodes[DEPTH]),
            Dimension::Nether => nodes[DEPTH],
            Dimension::Overworld => match builder.function(&format!("{folder}/sloped_cheese")) {
                Some(ground) => ground?,
                None if version < Version(1, 18, 2) => builder.router("final_density")?,
                None => nodes[DEPTH],
            },
        };
        let graph = std::mem::take(&mut builder.graph);
        let climate = if dimension == Dimension::End {
            None
        } else {
            let key = if dimension == Dimension::Nether {
                "nether"
            } else {
                "overworld"
            };
            let list = rules
                .biome_rules(key)
                .ok_or_else(|| Error::new(format!("{key}: biyom kuralları yok")))?;
            let width = match version {
                v if v < Version(1, 19, 3) => 10,
                v if v < Version(26, 3, 0) => 6,
                _ => 19,
            };
            Some(Climate::new(list, width, version >= Version(26, 4, 0)))
        };
        let biomes = climate
            .as_ref()
            .map_or_else(|| END.map(str::to_owned).to_vec(), |c| c.biomes.clone());
        let number = |value: &serde_json::Value| value.as_i64().map(|v| v as i32);
        let bottom = number(&settings["noise"]["min_y"]).unwrap_or(0);
        Ok(Self {
            climate_nodes: nodes,
            ground,
            dimension,
            level: graph.level(ground),
            graph,
            climate,
            biomes,
            single: version >= Version(26, 3, 0),
            bottom,
            top: bottom + number(&settings["noise"]["height"]).unwrap_or(256),
            sea: number(&settings["sea_level"]).unwrap_or(63),
            density,
        })
    }

    fn target(&self, points: &mut Points, i: usize) -> Target {
        self.climate_nodes
            .map(|node| quantize(self.graph.values(points, node)[i]))
    }

    /// Hücrenin kuralı. Eşitlikte oyunun chunk'ı doldurma sırasındaki önceki hücresi belirler.
    fn leaf(&self, climate: &Climate, exact: &mut Exact, cell: [i32; 3]) -> u32 {
        let [x, y, z] = cell.map(|v| v * 4);
        let target = self.exact_target(exact, [x, y, z]).unwrap_or_else(|| {
            let mut points = Points::new(vec![x], vec![z], y);
            self.target(&mut points, 0)
        });
        let mut leaf = 0;
        climate.find(&target, &mut leaf);
        if climate.is_tied(&target, leaf) {
            // Bölüm bölüm aşağıdan yukarı; bölümde önce z, sonra y, sonra x artar.
            let [x, y, z] = cell;
            let before = match (x & 3, y & 3, z & 3) {
                (_, _, 1..) => [x, y, z - 1],
                (_, 1.., _) => [x, y - 1, z | 3],
                (1.., _, _) => [x - 1, y | 3, z | 3],
                _ => [x | 3, y - 1, z | 3],
            };
            if before[1] * 4 >= self.bottom {
                leaf = self.leaf(climate, exact, before);
                climate.find(&target, &mut leaf);
            }
        }
        leaf
    }

    fn exact_target(&self, exact: &mut Exact, at: [i32; 3]) -> Option<Target> {
        exact.move_to(at);
        let mut target = [0; 6];
        for (slot, node) in target.iter_mut().zip(self.climate_nodes) {
            *slot = quantize(exact.value(node)? as f32);
        }
        Some(target)
    }

    fn end_biome(&self, x: i32, z: i32) -> u16 {
        let (x, z) = (x >> 4, z >> 4);
        if i64::from(x) * i64::from(x) + i64::from(z) * i64::from(z) <= 4096 {
            return 0;
        }
        // Değer chunk'ın ortasında ölçülür.
        let mut points = Points::new(vec![x * 16 + 8], vec![z * 16 + 8], 0);
        Self::end_biome_at(self.graph.values(&mut points, self.climate_nodes[EROSION])[0])
    }

    fn end_biome_at(height: f32) -> u16 {
        match height {
            h if h > 0.25 => 1,
            h if h >= -0.0625 => 2,
            h if h < -0.21875 => 3,
            _ => 4,
        }
    }

    pub fn surface(
        &self,
        [x0, z0]: [i32; 2],
        step: i32,
        n: usize,
        stop: &AtomicBool,
    ) -> Option<Vec<Sample>> {
        let mut out = Vec::with_capacity(n * n);
        let mut points = Points::new(vec![0; n], vec![0; n], 0);
        let mut heights = vec![0; n];
        let mut last = 0;
        let overworld = self.dimension == Dimension::Overworld;
        for row in 0..n {
            if stop.load(Ordering::Relaxed) {
                return None;
            }
            let z = z0 + row as i32 * step;
            points.move_to(|i| [(x0 + i as i32 * step) & !3, z & !3], 0);
            self.heights(&mut points, &mut heights);
            let Some(climate) = &self.climate else {
                let chunk = |i: usize| [(x0 + i as i32 * step) >> 4, z >> 4];
                points.move_to(|i| chunk(i).map(|v| v * 16 + 8), 0);
                let islands = self.graph.values(&mut points, self.climate_nodes[EROSION]);
                out.extend((0..n).map(|i| {
                    let [x, z] = chunk(i).map(i64::from);
                    let main = x * x + z * z <= 4096;
                    Sample {
                        biome: if main {
                            0
                        } else {
                            Self::end_biome_at(islands[i])
                        },
                        height: heights[i] as i16,
                        water: false,
                    }
                }));
                continue;
            };
            points.set_heights(&self.graph, |i| heights[i] & !3);
            for node in self.climate_nodes {
                self.graph.values(&mut points, node);
            }
            for (i, height) in heights.iter().enumerate() {
                let target = self.target(&mut points, i);
                out.push(Sample {
                    biome: climate.find_surface(&target, &mut last),
                    height: *height as i16,
                    water: overworld && *height < self.sea - 1,
                });
            }
        }
        Some(out)
    }

    /// En üstteki katı bloğun yaklaşık yüksekliği.
    fn heights(&self, points: &mut Points, out: &mut [i32]) {
        if let Some(level) = &self.level {
            let mut sum = vec![0.0; out.len()];
            for part in &level.parts {
                for (sum, value) in sum.iter_mut().zip(self.graph.values(points, *part)) {
                    *sum += value;
                }
            }
            for (out, sum) in out.iter_mut().zip(sum) {
                *out = ((sum / -level.slope) as i32).clamp(self.bottom, self.top - 1);
            }
            return;
        }
        if self.dimension == Dimension::Nether {
            // Mağaranın tabanı üç boyutlu gürültü ister; harita için lav denizinin yüksekliği yeter.
            out.fill(self.sea);
            return;
        }
        const STEP: i32 = 8;
        out.fill(NO_GROUND);
        let mut y = self.top - STEP;
        while y >= self.bottom && out.contains(&NO_GROUND) {
            points.set_heights(&self.graph, |_| y);
            for (out, value) in out.iter_mut().zip(self.graph.values(points, self.ground)) {
                if *out == NO_GROUND && *value > 0.0 {
                    *out = y;
                }
            }
            y -= STEP;
        }
        // Kaba adımın arasını ikiye bölerek bul.
        for half in [4, 2, 1] {
            points.set_heights(&self.graph, |i| out[i].max(self.bottom) + half);
            for (out, value) in out.iter_mut().zip(self.graph.values(points, self.ground)) {
                if *out != NO_GROUND && *value > 0.0 {
                    *out += half;
                }
            }
        }
    }
}

/// Altında hiç katı blok olmayan yer.
const NO_GROUND: i32 = i16::MIN as i32;

impl Land for Modern {
    fn biomes(&self) -> &[String] {
        &self.biomes
    }

    fn biome(&self, x: i32, y: i32, z: i32) -> u16 {
        let Some(climate) = &self.climate else {
            return self.end_biome(x, z);
        };
        let mut exact = Exact::new(&self.graph, self.single);
        climate.biome_of(self.leaf(climate, &mut exact, [x, y, z].map(|v| v >> 2)))
    }

    fn cells(&self, [x0, y0, z0]: [i32; 3], [w, h, d]: [i32; 3]) -> Vec<u16> {
        /// Toplu yolun yanılma payı, on binde bir biriminde.
        const DOUBT: f32 = 0.03;
        let count = w * d;
        let place = |i: i32| [(x0 + i % w) * 4, (z0 + i / w) * 4];
        let Some(climate) = &self.climate else {
            let one = |i| self.end_biome(place(i % count)[0], place(i % count)[1]);
            return (0..count * h).map(one).collect();
        };
        let (xs, zs) = (0..count).map(|i| (place(i)[0], place(i)[1])).unzip();
        let mut points = Points::new(xs, zs, y0 * 4);
        let mut exact = Exact::new(&self.graph, self.single);
        let mut last = 0;
        let mut out = Vec::with_capacity((count * h) as usize);
        for y in (y0..y0 + h).map(|y| y * 4) {
            points.set_heights(&self.graph, |_| y);
            for i in 0..count {
                let mut unsure = false;
                let mut target = self.climate_nodes.map(|node| {
                    let value = self.graph.values(&mut points, node)[i as usize];
                    let scaled = value * 10_000.0;
                    // Derinlik eğrilerden geçer, sapması büyür.
                    let doubt = if node == self.climate_nodes[DEPTH] {
                        5.0
                    } else {
                        1.0
                    };
                    unsure |= (scaled - scaled.round()).abs() < DOUBT * doubt;
                    quantize(value)
                });
                if unsure {
                    let [x, z] = place(i);
                    target = self.exact_target(&mut exact, [x, y, z]).unwrap_or(target);
                }
                out.push(climate.find(&target, &mut last));
            }
        }
        out
    }

    fn ground(&self, x: i32, z: i32) -> i32 {
        let mut height = [0];
        self.heights(&mut Points::new(vec![x], vec![z], 0), &mut height);
        height[0]
    }

    fn sea(&self) -> i32 {
        self.sea
    }

    fn reaches(&self, columns: [[i32; 2]; 4], limit: i32) -> bool {
        /// Ucuz yükseklik bundan fazla yanılmaz sayılır.
        const SURE: i32 = 16;
        const SPAN: i32 = 48;
        let Some(density) = self.density else {
            return columns.iter().all(|[x, z]| self.ground(*x, *z) >= limit);
        };
        columns.iter().all(|&[x, z]| {
            if self.level.is_some() {
                let quick = self.ground(x, z);
                if (quick - limit).abs() > SURE {
                    return quick > limit;
                }
            }
            let mut points = Points::new(vec![x; SPAN as usize], vec![z; SPAN as usize], 0);
            points.set_heights(&self.graph, |i| limit + i as i32);
            let values = self.graph.values(&mut points, density);
            values.iter().any(|v| *v > 0.0)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    /// Ucuz yüzeyi, oyunun bütün mağara ve gürültüleriyle hesaplanan yüzeyle karşılaştırır.
    fn compare(version: &str, dimension: Dimension) {
        let Some(root) = std::env::var_os("SLICE_SEED_RULES") else {
            return eprintln!("{version}: SLICE_SEED_RULES yok, atlandı");
        };
        let dir = Path::new(&root).join(version);
        if !dir.is_dir() {
            return eprintln!("{version}: klasörü yok, atlandı");
        }
        let rules = Rules::load(&dir.join("server.jar"), &dir.join("reports")).expect("kurallar");
        let parsed = Version::parse(version).expect("sürüm");
        let world = Modern::new(parsed, 12_345, dimension, Preset::Normal, &rules).expect("dünya");
        let n = 24_usize;
        let place = |i: usize| [(i % n) as i32 * 613 - 7000, (i / n) as i32 * 701 - 8000];
        let place = |i: usize| match dimension {
            // Adalar küçüktür; aynı sayıda nokta daha dar alanda.
            Dimension::End => place(i).map(|v| v / 8 + 3000),
            _ => place(i),
        };
        let mut points = Points::new(vec![0; n * n], vec![0; n * n], 0);
        points.move_to(place, 0);
        let mut quick = vec![0; n * n];
        world.heights(&mut points, &mut quick);
        let mut full = vec![i32::MIN; n * n];
        for up in (-40..64).rev() {
            points.set_heights(&world.graph, |i| quick[i].max(40) + up);
            let density = world
                .graph
                .values(&mut points, world.density.expect("yoğunluk"));
            for (i, full) in full.iter_mut().enumerate() {
                if *full == i32::MIN && density[i] > 0.0 {
                    *full = quick[i].max(40) + up;
                }
            }
        }
        let mut errors: Vec<i32> = Vec::new();
        let (mut wet, mut missing) = (0, 0);
        for (quick, full) in quick.iter().zip(&full) {
            if *quick == NO_GROUND || *full == i32::MIN {
                // Ada var mı yok mu, onu da sayıyoruz.
                missing += i32::from((*quick == NO_GROUND) != (*full == i32::MIN));
                continue;
            }
            errors.push(full - quick);
            wet += i32::from((*full < 62) != (*quick < 62));
        }
        errors.sort_unstable();
        let at = |part: usize| errors[errors.len() * part / 100];
        let mean = errors.iter().sum::<i32>() as f64 / errors.len() as f64;
        println!(
            "{version}: fark ortalama {mean:.1}, %5 {} %25 {} %50 {} %75 {} %95 {}; su {wet}, zemin {missing}/{}",
            at(5),
            at(25),
            at(50),
            at(75),
            at(95),
            n * n
        );
        assert!(at(25) >= -8 && at(75) <= 8);
    }

    #[test]
    fn heights_26_4_1() {
        compare("26.4.1", Dimension::Overworld);
    }

    #[test]
    fn heights_1_20_1() {
        compare("1.20.1", Dimension::Overworld);
    }

    #[test]
    fn heights_end() {
        compare("26.4.1", Dimension::End);
        compare("1.20.1", Dimension::End);
    }

    #[test]
    fn heights_26_3() {
        compare("26.3", Dimension::Overworld);
    }

    #[test]
    fn heights_26_1_2() {
        compare("26.1.2", Dimension::Overworld);
    }

    #[test]
    fn heights_1_18_2() {
        compare("1.18.2", Dimension::Overworld);
    }
}
