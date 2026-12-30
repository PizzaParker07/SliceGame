//! 1.18 ve sonrası: biyom ve yüzey, oyunun kural dosyalarından.

use std::sync::atomic::{AtomicBool, Ordering};

use slice_proto::World as Dimension;

use crate::climate::{Climate, DEPTH, Target, quantize};
use crate::graph::{Builder, Graph, Id, Level, Points};
use crate::rules::{Error, Result, Rules};
use crate::{Preset, Sample, Version};

pub struct Modern {
    graph: Graph,
    /// [`Target`] sırasıyla.
    climate_nodes: [Id; 6],
    /// Yüzeyi veren ucuz yoğunluk.
    ground: Id,
    level: Option<Level>,
    climate: Option<Climate>,
    biomes: Vec<String>,
    bottom: i32,
    top: i32,
    sea: i32,
    #[cfg(test)]
    density: Id,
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
        #[cfg(test)]
        let density = builder.router("final_density")?;
        // Yüzey, mağarasız arazinin (`sloped_cheese`) gürültüsüz hâlidir. Onu değiştirmiş bir
        // veri paketinde derinlik de yeter.
        builder.smooth = true;
        let folder = match preset {
            _ if dimension != Dimension::Overworld => name,
            Preset::Normal => "overworld",
            Preset::LargeBiomes => "overworld_large_biomes",
            Preset::Amplified => "overworld_amplified",
        };
        let ground = match builder.function(&format!("{folder}/sloped_cheese")) {
            Some(ground) => ground?,
            None if version < Version(1, 18, 2) => builder.router("final_density")?,
            None => nodes[DEPTH],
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
            Some(Climate::new(list, version >= Version(26, 4, 0)))
        };
        let biomes = climate
            .as_ref()
            .map_or_else(|| END.map(str::to_owned).to_vec(), |c| c.biomes.clone());
        let number = |value: &serde_json::Value| value.as_i64().map(|v| v as i32);
        let bottom = number(&settings["noise"]["min_y"]).unwrap_or(0);
        Ok(Self {
            climate_nodes: nodes,
            ground,
            level: graph.level(ground),
            graph,
            climate,
            biomes,
            bottom,
            top: bottom + number(&settings["noise"]["height"]).unwrap_or(256),
            sea: number(&settings["sea_level"]).unwrap_or(63),
            #[cfg(test)]
            density,
        })
    }

    pub fn biomes(&self) -> &[String] {
        &self.biomes
    }

    fn target(&self, points: &mut Points, i: usize) -> Target {
        self.climate_nodes
            .map(|node| quantize(self.graph.values(points, node)[i]))
    }

    /// Dört blokluk hücrenin biyomu.
    pub fn biome(&self, x: i32, y: i32, z: i32) -> u16 {
        let Some(climate) = &self.climate else {
            return self.end_biome(x, z);
        };
        let mut points = Points::new(vec![x & !3], vec![z & !3], y & !3);
        climate.find(&self.target(&mut points, 0), &mut 0)
    }

    fn end_biome(&self, x: i32, z: i32) -> u16 {
        let (x, z) = (x >> 4, z >> 4);
        if i64::from(x) * i64::from(x) + i64::from(z) * i64::from(z) <= 4096 {
            return 0;
        }
        // Değer chunk'ın ortasında ölçülür.
        let mut points = Points::new(vec![x * 16 + 8], vec![z * 16 + 8], 0);
        let height = self.graph.values(&mut points, self.climate_nodes[3])[0];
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
        for row in 0..n {
            if stop.load(Ordering::Relaxed) {
                return None;
            }
            let z = z0 + row as i32 * step;
            points.move_to(|i| [(x0 + i as i32 * step) & !3, z & !3], 0);
            self.heights(&mut points, &mut heights);
            let Some(climate) = &self.climate else {
                out.extend((0..n).map(|i| Sample {
                    biome: self.end_biome(x0 + i as i32 * step, z),
                    height: heights[i] as i16,
                    water: false,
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
                    water: *height < self.sea - 1,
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
        const STEP: i32 = 8;
        out.fill(self.bottom);
        let mut y = self.top - STEP;
        while y >= self.bottom && out.contains(&self.bottom) {
            points.set_heights(&self.graph, |_| y);
            for (out, value) in out.iter_mut().zip(self.graph.values(points, self.ground)) {
                if *out == self.bottom && *value > 0.0 {
                    *out = y;
                }
            }
            y -= STEP;
        }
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
        let mut points = Points::new(vec![0; n * n], vec![0; n * n], 0);
        points.move_to(place, 0);
        let mut quick = vec![0; n * n];
        world.heights(&mut points, &mut quick);
        let mut full = vec![i32::MIN; n * n];
        for up in (-40..64).rev() {
            points.set_heights(&world.graph, |i| quick[i] + up);
            let density = world.graph.values(&mut points, world.density);
            for (i, full) in full.iter_mut().enumerate() {
                if *full == i32::MIN && density[i] > 0.0 {
                    *full = quick[i] + up;
                }
            }
        }
        let mut errors: Vec<i32> = Vec::new();
        let mut wet = 0;
        for (quick, full) in quick.iter().zip(&full) {
            errors.push(full.max(&(quick - 41)) - quick);
            wet += i32::from((*full < 62) != (*quick < 62));
        }
        errors.sort_unstable();
        let at = |part: usize| errors[errors.len() * part / 100];
        let mean = errors.iter().sum::<i32>() as f64 / errors.len() as f64;
        println!(
            "{version}: fark ortalama {mean:.1}, %5 {} %25 {} %50 {} %75 {} %95 {}; su {wet}/{}",
            at(5),
            at(25),
            at(50),
            at(75),
            at(95),
            errors.len()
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
