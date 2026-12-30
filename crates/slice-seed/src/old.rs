//! 1.0 – 1.17 dünyası: katmanlı biyomlar, biyomdan yükseklik ve bilinen yapı kuralları.
//!
//! Yapı aralıkları ve biyom sınavları cubiomes'tan (MIT, bkz. `LICENSE-cubiomes`) alınmıştır.

use std::sync::atomic::{AtomicBool, Ordering};

use slice_proto::World as Dimension;

use crate::layers::{Layers, id};
use crate::places::{
    Choice, Land, Method, Order, Placement, Places, Probe, Rings, Set, Spread, Start,
};
use crate::{Preset, Sample, Version};

/// Eski biyom numaraları, adları, taban yüksekliği ve engebesi. Adlar 1.13–1.17'nindir.
const BIOMES: [(i32, &str, f32); 66] = [
    (0, "ocean", -1.0),
    (1, "plains", 0.125),
    (2, "desert", 0.125),
    (3, "mountains", 1.0),
    (4, "forest", 0.1),
    (5, "taiga", 0.2),
    (6, "swamp", -0.2),
    (7, "river", -0.5),
    (10, "frozen_ocean", -1.0),
    (11, "frozen_river", -0.5),
    (12, "snowy_tundra", 0.125),
    (13, "snowy_mountains", 0.45),
    (14, "mushroom_fields", 0.2),
    (15, "mushroom_field_shore", 0.0),
    (16, "beach", 0.0),
    (17, "desert_hills", 0.45),
    (18, "wooded_hills", 0.45),
    (19, "taiga_hills", 0.45),
    (20, "mountain_edge", 0.8),
    (21, "jungle", 0.1),
    (22, "jungle_hills", 0.45),
    (23, "jungle_edge", 0.1),
    (24, "deep_ocean", -1.8),
    (25, "stone_shore", 0.1),
    (26, "snowy_beach", 0.0),
    (27, "birch_forest", 0.1),
    (28, "birch_forest_hills", 0.45),
    (29, "dark_forest", 0.1),
    (30, "snowy_taiga", 0.2),
    (31, "snowy_taiga_hills", 0.45),
    (32, "giant_tree_taiga", 0.2),
    (33, "giant_tree_taiga_hills", 0.45),
    (34, "wooded_mountains", 1.0),
    (35, "savanna", 0.125),
    (36, "savanna_plateau", 1.5),
    (37, "badlands", 0.1),
    (38, "wooded_badlands_plateau", 1.5),
    (39, "badlands_plateau", 1.5),
    (44, "warm_ocean", -1.0),
    (45, "lukewarm_ocean", -1.0),
    (46, "cold_ocean", -1.0),
    (47, "deep_warm_ocean", -1.8),
    (48, "deep_lukewarm_ocean", -1.8),
    (49, "deep_cold_ocean", -1.8),
    (50, "deep_frozen_ocean", -1.8),
    (129, "sunflower_plains", 0.125),
    (130, "desert_lakes", 0.225),
    (131, "gravelly_mountains", 1.0),
    (132, "flower_forest", 0.1),
    (133, "taiga_mountains", 0.3),
    (134, "swamp_hills", -0.1),
    (140, "ice_spikes", 0.425),
    (149, "modified_jungle", 0.2),
    (151, "modified_jungle_edge", 0.2),
    (155, "tall_birch_forest", 0.2),
    (156, "tall_birch_hills", 0.55),
    (157, "dark_forest_hills", 0.2),
    (158, "snowy_taiga_mountains", 0.3),
    (160, "giant_spruce_taiga", 0.2),
    (161, "giant_spruce_taiga_hills", 0.2),
    (162, "modified_gravelly_mountains", 1.0),
    (163, "shattered_savanna", 0.3625),
    (164, "shattered_savanna_plateau", 1.05),
    (165, "eroded_badlands", 0.1),
    (166, "modified_wooded_badlands_plateau", 0.45),
    (167, "modified_badlands_plateau", 0.45),
];
const BAMBOO: [(i32, &str, f32); 2] = [
    (id::BAMBOO_JUNGLE, "bamboo_jungle", 0.1),
    (id::BAMBOO_JUNGLE_HILLS, "bamboo_jungle_hills", 0.45),
];
const SEA: i32 = 63;

pub struct Old {
    layers: Layers,
    biomes: Vec<String>,
    numbers: Vec<i32>,
    depths: Vec<f32>,
    /// Eski numara → `biomes` içindeki yer.
    index: [u16; 256],
}

impl Old {
    pub fn new(version: Version, seed: i64, preset: Preset) -> Self {
        let all = || BIOMES.iter().chain(&BAMBOO);
        let mut index = [0; 256];
        for (at, (number, ..)) in (0..).zip(all()) {
            index[*number as usize] = at;
        }
        Self {
            layers: Layers::new(version, seed, preset == Preset::LargeBiomes),
            biomes: all().map(|b| format!("minecraft:{}", b.1)).collect(),
            numbers: all().map(|b| b.0).collect(),
            depths: all().map(|b| b.2).collect(),
            index,
        }
    }

    /// Dünya dosyasında bu blok için yazan biyom.
    pub fn stored(&self, x: i32, z: i32) -> u16 {
        self.known(self.layers.block(x, z))
    }

    pub fn numbers(&self) -> &[i32] {
        &self.numbers
    }

    fn known(&self, number: i32) -> u16 {
        self.index[(number & 255) as usize]
    }

    pub fn surface(
        &self,
        at: [i32; 2],
        step: i32,
        n: usize,
        stop: &AtomicBool,
    ) -> Option<Vec<Sample>> {
        if stop.load(Ordering::Relaxed) {
            return None;
        }
        let map = self.layers.sample(at, step, n as i32);
        if stop.load(Ordering::Relaxed) {
            return None;
        }
        let known: Vec<u16> = map.into_iter().map(|v| self.known(v)).collect();
        // Oyun yüksekliği iki hücre çevredeki biyomların ortalamasından bulur. Uzak bakışta
        // komşu örnek çevrenin dışındadır.
        let reach = (8 / step.max(1)).min(8) as usize;
        let sums = Sums::new(&known, &self.depths, n);
        let sample = |i: usize| {
            let height = height(sums.mean(i % n, i / n, reach));
            // Dar ırmağı kıyısı yükseltir, ama ırmak yine suyla doludur.
            let bed = self.depths[usize::from(known[i])] <= -0.5;
            let height = if bed { height.min(SEA - 4) } else { height };
            Sample {
                biome: known[i],
                height: height as i16,
                water: height < SEA - 1,
            }
        };
        Some((0..n * n).map(sample).collect())
    }
}

/// Biyomun taban değerinden ortalama zemin.
fn height(depth: f32) -> i32 {
    let level = (depth * 4.0 - 1.0) / 8.0 * 17.0 / 64.0;
    (128.0 * (0.531_25 + level)) as i32
}

/// Dikdörtgen toplamları dört okumayla veren tablo.
struct Sums {
    table: Vec<f64>,
    n: usize,
}

impl Sums {
    fn new(known: &[u16], depths: &[f32], n: usize) -> Self {
        let wide = n + 1;
        let mut table = vec![0.0; wide * wide];
        for z in 0..n {
            let mut row = 0.0;
            for x in 0..n {
                row += f64::from(depths[usize::from(known[z * n + x])]);
                table[(z + 1) * wide + x + 1] = table[z * wide + x + 1] + row;
            }
        }
        Self { table, n }
    }

    fn mean(&self, x: usize, z: usize, reach: usize) -> f32 {
        let (x0, z0) = (x.saturating_sub(reach), z.saturating_sub(reach));
        let (x1, z1) = ((x + reach + 1).min(self.n), (z + reach + 1).min(self.n));
        let at = |x: usize, z: usize| self.table[z * (self.n + 1) + x];
        let sum = at(x1, z1) - at(x0, z1) - at(x1, z0) + at(x0, z0);
        (sum / ((x1 - x0) * (z1 - z0)) as f64) as f32
    }
}

impl Land for Old {
    fn biomes(&self) -> &[String] {
        &self.biomes
    }

    fn biome(&self, x: i32, _: i32, z: i32) -> u16 {
        self.known(self.layers.moved_block(x, z))
    }

    fn cells(&self, [x, _, z]: [i32; 3], [w, h, d]: [i32; 3]) -> Vec<u16> {
        let map = self.layers.quarters((x, z, w, d)).into_iter();
        map.map(|v| self.known(v))
            .collect::<Vec<_>>()
            .repeat(h as usize)
    }

    fn ground(&self, x: i32, z: i32) -> i32 {
        height(self.depths[usize::from(self.biome(x, 0, z))])
    }

    fn sea(&self) -> i32 {
        SEA
    }

    fn reaches(&self, columns: [[i32; 2]; 4], limit: i32) -> bool {
        columns.iter().all(|[x, z]| self.ground(*x, *z) >= limit)
    }
}

/// İklimi olmayan boyut: 1.15 ve öncesinin Nether'ı, 1.8 ve öncesinin End'i.
pub struct Single {
    biomes: [String; 1],
    end: bool,
}

impl Single {
    pub fn new(dimension: Dimension) -> Self {
        let end = dimension == Dimension::End;
        let name = if end { "the_end" } else { "nether_wastes" };
        Self {
            biomes: [format!("minecraft:{name}")],
            end,
        }
    }

    pub fn surface(&self, [x0, z0]: [i32; 2], step: i32, n: usize) -> Vec<Sample> {
        let at = |i: usize| [x0 + (i % n) as i32 * step, z0 + (i / n) as i32 * step];
        let sample = |i| Sample {
            biome: 0,
            height: self.ground(at(i)[0], at(i)[1]) as i16,
            water: false,
        };
        (0..n * n).map(sample).collect()
    }
}

impl Land for Single {
    fn biomes(&self) -> &[String] {
        &self.biomes
    }

    fn biome(&self, _: i32, _: i32, _: i32) -> u16 {
        0
    }

    fn cells(&self, _: [i32; 3], [w, h, d]: [i32; 3]) -> Vec<u16> {
        vec![0; (w * h * d) as usize]
    }

    fn ground(&self, x: i32, z: i32) -> i32 {
        const ISLAND: i64 = 92;
        let far = i64::from(x).pow(2) + i64::from(z).pow(2);
        match self.end {
            // O sürümlerde yalnız ortadaki ada vardır.
            true if far < ISLAND.pow(2) => 60,
            true => i32::from(Sample::NO_GROUND),
            false => self.sea(),
        }
    }

    fn sea(&self) -> i32 {
        if self.end { 0 } else { 32 }
    }

    fn reaches(&self, columns: [[i32; 2]; 4], limit: i32) -> bool {
        columns.iter().all(|[x, z]| self.ground(*x, *z) >= limit)
    }
}

/// 1.17 ve öncesinin yapıları.
pub fn places(version: Version, seed: i64, dimension: Dimension, biomes: &[String]) -> Places {
    let v = |minor| version >= Version(1, minor, 0);
    let named = |wanted: &dyn Fn(&str) -> bool| -> Vec<bool> {
        let short = |b: &String| wanted(b.trim_start_matches("minecraft:"));
        biomes.iter().map(short).collect()
    };
    let any = || named(&|_| true);
    let list = |names: &'static [&str]| named(&|b| names.contains(&b));
    // Biyom noktası 1.16'da bloktan hücreye geçti.
    let probe = || if v(16) { Probe::Cell } else { Probe::Block(9) };
    let old = |probes: Vec<Probe>, around: Vec<(i32, Vec<bool>)>| Start::Old {
        probes,
        around,
        away: None,
    };
    let spread = |spacing, separation, salt| Spread {
        spacing,
        separation,
        triangular: false,
        salt,
        frequency: 1.0,
        method: Method::Default,
        exclusion: None,
    };
    let set = |spread: Spread, kind: &str, biomes: Vec<bool>, start: Start| Set {
        placement: Placement::Spread(spread),
        options: vec![Choice {
            kind: format!("minecraft:{kind}"),
            weight: 1,
            biomes,
            start,
        }],
        order: Order::Once,
    };
    let mut sets = Vec::new();
    match dimension {
        Dimension::Overworld => {
            let ocean = || named(&|b| b.ends_with("ocean"));
            let wet = || named(&|b| b.ends_with("ocean") || b.ends_with("river"));
            let deep = || named(&|b| b.starts_with("deep_"));
            let temple = |own: i32| if v(13) { 14_357_617 + own } else { 14_357_617 };
            let mut temples = |own, kind, names| {
                let spread = spread(32, 8, temple(own));
                sets.push(set(
                    spread,
                    kind,
                    list(names),
                    old(vec![probe()], Vec::new()),
                ));
            };
            if v(3) {
                temples(0, "desert_pyramid", &["desert", "desert_hills"]);
                let jungles = &[
                    "jungle",
                    "jungle_hills",
                    "bamboo_jungle",
                    "bamboo_jungle_hills",
                ];
                temples(2, "jungle_pyramid", jungles);
            }
            if v(4) {
                temples(3, "swamp_hut", &["swamp"]);
            }
            if v(9) {
                temples(1, "igloo", &["snowy_tundra", "snowy_taiga"]);
            }
            let village = || {
                let probes = match () {
                    // 1.10'dan önce köyün ilk parçası da kendi biyomuna bakardı.
                    () if !v(10) => vec![Probe::Cell, Probe::Block(2)],
                    () if v(15) && !v(16) => vec![Probe::Block(9)],
                    () => vec![Probe::Cell],
                };
                let biomes = named(&|b| match b {
                    "plains" | "desert" | "savanna" => true,
                    "taiga" => v(10),
                    "snowy_tundra" => v(14),
                    _ => false,
                });
                set(
                    spread(32, 8, 10_387_312),
                    "village",
                    biomes,
                    old(probes, Vec::new()),
                )
            };
            sets.push(village());
            if v(8) {
                let deep_part = if v(9) { vec![(16, deep())] } else { Vec::new() };
                let around = [deep_part, vec![(29, wet())]].concat();
                let spread = Spread {
                    triangular: true,
                    ..spread(32, 5, 10_387_313)
                };
                let start = old(vec![Probe::Block(8)], around);
                sets.push(set(spread, "monument", deep(), start));
            }
            if v(11) {
                let forest = || list(&["dark_forest", "dark_forest_hills"]);
                let spread = Spread {
                    triangular: true,
                    ..spread(80, 20, 10_387_319)
                };
                let start = old(Vec::new(), vec![(32, forest())]);
                sets.push(set(spread, "mansion", forest(), start));
            }
            if v(13) {
                let (ruin, wreck) = if v(16) {
                    (spread(20, 8, 14_357_621), spread(24, 4, 165_745_295))
                } else {
                    (spread(16, 8, 14_357_621), spread(16, 8, 165_745_295))
                };
                let start = || old(vec![probe()], Vec::new());
                sets.push(set(ruin, "ocean_ruin", ocean(), start()));
                let coast = named(&|b| b.ends_with("ocean") || b.ends_with("beach"));
                sets.push(set(wreck, "shipwreck", coast, start()));
                let treasure = Spread {
                    frequency: 0.01,
                    method: Method::Treasure,
                    ..spread(1, 0, 0)
                };
                let beach = list(&["beach", "snowy_beach"]);
                sets.push(set(treasure, "buried_treasure", beach, start()));
            }
            if v(14) {
                let mut spread = Spread {
                    frequency: 0.2,
                    method: Method::Outpost,
                    ..spread(32, 8, 165_745_296)
                };
                let village = village();
                let biomes = village.options[0].biomes.clone();
                let mut away = None;
                if v(16) {
                    if let Placement::Spread(village) = village.placement {
                        spread.exclusion = Some((Box::new(village), 10));
                    }
                } else {
                    away = Some((Box::new(village), 10));
                }
                let start = Start::Old {
                    probes: vec![probe()],
                    around: Vec::new(),
                    away,
                };
                sets.push(set(spread, "pillager_outpost", biomes, start));
            }
            if v(16) {
                let spread = spread(40, 15, 34_222_645);
                sets.push(set(spread, "ruined_portal", any(), Start::Always));
            }
            let mineshaft = Spread {
                frequency: 0.004,
                method: if v(13) {
                    Method::Mineshaft
                } else {
                    Method::OldMineshaft
                },
                ..spread(1, 0, 0)
            };
            sets.push(set(mineshaft, "mineshaft", any(), Start::Always));
            sets.push(strongholds(version, named));
        }
        Dimension::Nether if !v(16) => {
            let mut fortress = set(spread(16, 8, 0), "fortress", any(), Start::Always);
            fortress.placement = Placement::OldFortress;
            sets.push(fortress);
        }
        Dimension::Nether => {
            let bastions = named(&|b| b != "basalt_deltas");
            let mut complexes = set(spread(27, 4, 30_084_232), "fortress", any(), Start::Always);
            complexes.order = Order::FromPlacement;
            complexes.options[0].weight = 2;
            complexes.options.push(Choice {
                kind: "minecraft:bastion_remnant".to_owned(),
                weight: 3,
                biomes: bastions,
                start: old(vec![Probe::Cell], Vec::new()),
            });
            sets.push(complexes);
            let portal = spread(25, 10, 34_222_645);
            sets.push(set(portal, "ruined_portal", any(), Start::Always));
            let fossil = spread(2, 1, 14_357_921);
            let start = old(vec![Probe::Cell], Vec::new());
            sets.push(set(
                fossil,
                "nether_fossil",
                list(&["soul_sand_valley"]),
                start,
            ));
        }
        Dimension::End if v(9) => {
            let spread = Spread {
                triangular: true,
                ..spread(20, 11, 10_387_313)
            };
            let biomes = list(&["end_highlands", "end_midlands"]);
            let start = Start::High { old_turn: true };
            sets.push(set(spread, "endcity", biomes, start));
        }
        Dimension::End => {}
    }
    Places { seed, sets }
}

fn strongholds(version: Version, named: impl Fn(&dyn Fn(&str) -> bool) -> Vec<bool>) -> Set {
    let v = |minor| version >= Version(1, minor, 0);
    let preferred = named(&|b| match b {
        "river" | "frozen_river" | "beach" | "snowy_beach" | "swamp_hills" => false,
        "plains" | "mushroom_fields" | "taiga_hills" => v(7),
        "swamp" => !v(7),
        "mushroom_field_shore" => v(13),
        // 1.16'da bambu ormanı listeden düşmüştü (MC-199298).
        "bamboo_jungle" | "bamboo_jungle_hills" => !v(16),
        _ => !b.ends_with("ocean"),
    });
    Set {
        placement: Placement::Rings {
            distance: 32,
            spread: 3,
            count: if v(9) { 128 } else { 3 },
            style: match () {
                () if !v(9) => Rings::Three,
                () if !v(13) => Rings::Old,
                () => Rings::Shared,
            },
            preferred,
            found: Default::default(),
        },
        options: vec![Choice {
            kind: "minecraft:stronghold".to_owned(),
            weight: 1,
            biomes: Vec::new(),
            start: Start::Always,
        }],
        order: Order::Once,
    }
}
