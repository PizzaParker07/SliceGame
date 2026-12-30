//! Yapıların yeri: oyunun yerleştirme kuralı ve başlangıç noktasındaki biyom.
//!
//! Oyun da önce yeri sayıyla bulur, sonra biyoma bakar; parçaları kurmak gerekmez. Yüksekliğe
//! bağlı birkaç yapı (çöl tapınağı, End şehri) ayrıca zemini yoklar.

use std::collections::HashSet;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::Value;
use slice_proto::Place;

use crate::Version;
use crate::random::{Legacy, Random};
use crate::rules::{Rules, full_name};

/// Yapıların sorduğu dünya.
pub trait Land {
    /// Bu boyuttaki biyomların adları; `biome` bunun içindeki yeri verir.
    fn biomes(&self) -> &[String];
    fn biome(&self, x: i32, y: i32, z: i32) -> u16;
    /// Dört blokluk hücrelerden kutu; köşe ve boy hücre sayısıdır. Sıra: y, z, x.
    fn cells(&self, corner: [i32; 3], size: [i32; 3]) -> Vec<u16>;
    /// En üstteki katı bloğun yaklaşık yüksekliği.
    fn ground(&self, x: i32, z: i32) -> i32;
    fn sea(&self) -> i32;
    /// Dört sütunun hepsinde `limit` ve üstünde katı blok var mı?
    fn reaches(&self, columns: [[i32; 2]; 4], limit: i32) -> bool;
}

pub struct Places {
    pub(crate) seed: i64,
    pub(crate) sets: Vec<Set>,
}

pub(crate) struct Set {
    pub placement: Placement,
    pub options: Vec<Choice>,
    pub order: Order,
}

/// Kümedeki yapılardan hangisi denenir?
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Order {
    /// Ağırlıkla biri; olmazsa kalanlardan biri.
    Retry,
    /// Ağırlıkla biri; olmazsa hiçbiri (1.18 ve 1.18.1).
    Once,
    /// `Once`, ama sayı yeri bulan üreteçten çekilir (1.16 ve 1.17).
    FromPlacement,
}

pub(crate) enum Placement {
    Spread(Spread),
    /// 1.15 ve öncesinin Nether kalesi: 16 chunk'lık karelerin üçte biri.
    OldFortress,
    Rings {
        distance: i32,
        spread: i32,
        count: i32,
        preferred: Vec<bool>,
        style: Rings,
        /// Kaleler sırayla bulunur ve pahalıdır; bir kez hesaplanır.
        found: OnceLock<Vec<[i32; 2]>>,
    },
}

/// Kale halkalarının sürüme göre değişen yanları.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Rings {
    /// 1.8 ve öncesi: tek halkada üç kale.
    Three,
    /// 1.9 – 1.12: biyom ararken sayaç yalnız yer değişince artar.
    Old,
    /// 1.13 – 1.19.2.
    Shared,
    /// 1.19.3'ten beri her kale, biyomunu kendi üreteciyle arar.
    Forked,
}

#[derive(Clone)]
pub(crate) struct Spread {
    pub spacing: i32,
    pub separation: i32,
    pub triangular: bool,
    pub salt: i32,
    pub frequency: f32,
    pub method: Method,
    /// Bu kadar chunk yakında öteki kümenin yeri varsa yapı çıkmaz.
    pub exclusion: Option<(Box<Spread>, i32)>,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Method {
    Default,
    Outpost,
    Treasure,
    Mineshaft,
    /// 1.12 ve öncesi: başlangıç noktasına yakın yerde daha seyrektir.
    OldMineshaft,
}

pub(crate) struct Choice {
    pub kind: String,
    pub weight: i32,
    pub biomes: Vec<bool>,
    pub start: Start,
}

/// Eski sürümlerin biyom sınadığı nokta.
#[derive(Clone, Copy)]
pub(crate) enum Probe {
    /// Chunk'ın ortasındaki dört blokluk hücre.
    Cell,
    /// Chunk'ın köşesinden bu kadar içerideki blok.
    Block(i32),
}

/// Biyomun sorulduğu nokta.
pub(crate) enum Start {
    /// 1.17 ve öncesi: bütün noktalar uymalı ve çevredeki bütün hücreler listede olmalı.
    Old {
        probes: Vec<Probe>,
        around: Vec<(i32, Vec<bool>)>,
        /// 1.14 ve 1.15: bu kadar chunk yakında gerçekten çıkan bir köy varsa karakol çıkmaz.
        away: Option<(Box<Set>, i32)>,
    },
    /// Yeri zaten biyoma göre aranmıştır.
    Always,
    /// Chunk'ın ortası, zemin.
    Middle,
    /// `Middle`, ayrıca bu genişlikteki alanın köşeleri denizden yüksek olmalı.
    Dry([i32; 2]),
    /// Chunk'ın köşesi; yükseklik yoksa zemin.
    Corner(Option<i32>),
    /// Ortada derin deniz, 29 blok çevrede yalnız su.
    Monument(Vec<bool>),
    /// Zemini en az 60 olan dönük 5×5 alan. 1.19'dan önce End şehrinin yönü dünya tohumuna
    /// bakmazdı.
    High { old_turn: bool },
    /// Parça parça kurulan yapı: ilk parçanın ortası.
    Jigsaw {
        height: Height,
        /// Yükseklik zemine göredir.
        on_ground: bool,
        /// Başlangıç parçalarının ağırlıkla çoğaltılmış boyları.
        sizes: Vec<[i32; 2]>,
    },
}

#[derive(Clone, Copy)]
pub(crate) struct Height {
    low: i32,
    high: i32,
}

/// Yapının üretecini, oyunun yaptığı gibi tohum ve chunk'tan kurar.
fn large(seed: i64, x: i32, z: i32) -> Legacy {
    let mut random = Legacy::new(seed);
    let (a, b) = (random.next_long(), random.next_long());
    Legacy::new(i64::from(x).wrapping_mul(a) ^ i64::from(z).wrapping_mul(b) ^ seed)
}

fn salted(seed: i64, x: i32, z: i32, salt: i32) -> Legacy {
    let sum = i64::from(x)
        .wrapping_mul(341_873_128_712)
        .wrapping_add(i64::from(z).wrapping_mul(132_897_987_541))
        .wrapping_add(seed)
        .wrapping_add(i64::from(salt));
    Legacy::new(sum)
}

fn next_float(random: &mut Legacy) -> f32 {
    random.next(24) as f32 / (1 << 24) as f32
}

impl Spread {
    fn read(value: &Value, rules: &Rules, deep: bool) -> Option<Self> {
        let whole = |key: &str| value[key].as_i64().map(|v| v as i32);
        let zone = &value["exclusion_zone"];
        let other = zone["other_set"].as_str().filter(|_| deep);
        let other = other
            .and_then(|name| rules.file("structure_set", name))
            .and_then(|set| Self::read(&set["placement"], rules, false));
        let (spacing, separation) = (whole("spacing")?, whole("separation")?);
        (spacing > separation && separation >= 0 && spacing <= 4096).then(|| Self {
            spacing,
            separation,
            triangular: value["spread_type"] == "triangular",
            salt: whole("salt").unwrap_or(0),
            frequency: value["frequency"].as_f64().unwrap_or(1.0) as f32,
            method: match value["frequency_reduction_method"].as_str() {
                Some("legacy_type_1") => Method::Outpost,
                Some("legacy_type_2") => Method::Treasure,
                Some("legacy_type_3") => Method::Mineshaft,
                _ => Method::Default,
            },
            exclusion: other.map(|other| {
                let near = zone["chunk_count"].as_i64().unwrap_or(0).clamp(0, 16);
                (Box::new(other), near as i32)
            }),
        })
    }

    /// Izgaranın bu gözündeki tek aday chunk.
    fn candidate(&self, seed: i64, gx: i32, gz: i32) -> [i32; 2] {
        self.draw(seed, gx, gz).0
    }

    /// Aday ve onu bulan üretecin kaldığı yer.
    fn draw(&self, seed: i64, gx: i32, gz: i32) -> ([i32; 2], Legacy) {
        let mut random = salted(seed, gx, gz, self.salt);
        let limit = self.spacing - self.separation;
        let mut next = || {
            if self.triangular {
                (random.next_int(limit) + random.next_int(limit)) / 2
            } else {
                random.next_int(limit)
            }
        };
        let (dx, dz) = (next(), next());
        let at = [gx * self.spacing + dx, gz * self.spacing + dz];
        (at, random)
    }

    /// Seyreltme ve komşu kümeden uzaklık.
    fn allows(&self, seed: i64, [x, z]: [i32; 2]) -> bool {
        let lucky = self.frequency >= 1.0
            || match self.method {
                Method::Default => next_float(&mut salted(seed, self.salt, x, z)) < self.frequency,
                Method::Outpost => {
                    let (cx, cz) = (x >> 4, z >> 4);
                    let mut random = Legacy::new(i64::from(cx ^ (cz << 4)) ^ seed);
                    random.next(32);
                    random.next_int((1.0 / self.frequency) as i32) == 0
                }
                Method::Treasure => {
                    next_float(&mut salted(seed, x, z, 10_387_320)) < self.frequency
                }
                Method::OldMineshaft => {
                    let mut random = large(seed, x, z);
                    random.next(32);
                    let far = x.abs().max(z.abs());
                    random.next_double() < f64::from(self.frequency)
                        && (far >= 80 || random.next_int(80) < far)
                }
                Method::Mineshaft => large(seed, x, z).next_double() < f64::from(self.frequency),
            };
        let Some((other, near)) = self.exclusion.as_ref().filter(|_| lucky) else {
            return lucky;
        };
        let cells =
            |v: i32| (v - near).div_euclid(other.spacing)..=(v + near).div_euclid(other.spacing);
        !cells(x).any(|gx| {
            cells(z).any(|gz| {
                let at = other.candidate(seed, gx, gz);
                let close = (at[0] - x).abs() <= *near && (at[1] - z).abs() <= *near;
                close && other.allows(seed, at)
            })
        })
    }
}

/// Biyom listesi: ad, `#etiket` ya da bunların dizisi.
fn biome_names(rules: &Rules, value: &Value, out: &mut HashSet<String>, depth: usize) {
    match value {
        Value::Array(list) => list.iter().for_each(|v| biome_names(rules, v, out, depth)),
        Value::Object(entry) => {
            if let Some(id) = entry.get("id") {
                biome_names(rules, id, out, depth);
            }
        }
        Value::String(name) => match name.strip_prefix('#') {
            Some(tag) if depth < 16 => {
                if let Some(tag) = rules.biome_tag(tag) {
                    biome_names(rules, &tag["values"], out, depth + 1);
                }
            }
            Some(_) => {}
            None => _ = out.insert(full_name(name)),
        },
        _ => {}
    }
}

impl Places {
    pub fn new(rules: &Rules, seed: i64, biomes: &[String], version: Version) -> Self {
        let allow = |value: &Value| -> Vec<bool> {
            let mut names = HashSet::new();
            biome_names(rules, value, &mut names, 0);
            biomes.iter().map(|b| names.contains(b)).collect()
        };
        let mut sets = Vec::new();
        for (_, set) in rules.folder("structure_set") {
            let list = set["structures"].as_array().into_iter().flatten();
            let options: Vec<Choice> = list
                .filter_map(|entry| {
                    let kind = full_name(entry["structure"].as_str()?);
                    let structure = rules.structure(&kind)?;
                    Some(Choice {
                        weight: entry["weight"].as_i64().unwrap_or(1).clamp(1, 1 << 16) as i32,
                        biomes: allow(&structure["biomes"]),
                        start: Start::read(rules, structure, &allow),
                        kind,
                    })
                })
                .collect();
            // Bu boyutta hiçbir biyomu olmayan küme başka boyutundur.
            if !options.iter().any(|o| o.biomes.contains(&true)) {
                continue;
            }
            let placement = &set["placement"];
            let kind = placement["type"].as_str().unwrap_or_default();
            let placement = match kind.strip_prefix("minecraft:").unwrap_or(kind) {
                "random_spread" => Spread::read(placement, rules, true).map(Placement::Spread),
                "concentric_rings" => {
                    let whole = |key: &str| placement[key].as_i64().unwrap_or(0) as i32;
                    let preferred = match placement.get("preferred_biomes") {
                        Some(list) => allow(list),
                        None => options[0].biomes.clone(),
                    };
                    Some(Placement::Rings {
                        distance: whole("distance").clamp(0, 1023),
                        spread: whole("spread").clamp(1, 1023),
                        count: whole("count").clamp(0, 4095),
                        preferred,
                        style: if version < Version(1, 19, 3) {
                            Rings::Shared
                        } else {
                            Rings::Forked
                        },
                        found: OnceLock::new(),
                    })
                }
                _ => None,
            };
            if let Some(placement) = placement {
                let order = if set["placement"]["once"] == Value::Bool(true) {
                    Order::Once
                } else {
                    Order::Retry
                };
                sets.push(Set {
                    placement,
                    options,
                    order,
                });
            }
        }
        Self { seed, sets }
    }

    /// `[x0, z0, x1, z1)` içindeki yapılar. `dense` değilse maden ocağı ve gömülü hazine gibi
    /// birkaç chunk'ta bir çıkanlar atlanır. `stop` yanarsa `None`.
    pub fn find(
        &self,
        land: &impl Land,
        area: [i32; 4],
        dense: bool,
        stop: &AtomicBool,
    ) -> Option<Vec<Place>> {
        /// Yapının ortası, başlangıç chunk'ından en çok bu kadar uzağa düşer.
        const MARGIN: i32 = 3;
        const MAX: usize = 200_000;
        let [x0, z0, x1, z1] = area;
        let chunks = [
            (x0 >> 4) - MARGIN,
            (z0 >> 4) - MARGIN,
            ((x1 - 1) >> 4) + MARGIN,
            ((z1 - 1) >> 4) + MARGIN,
        ];
        let mut out = Vec::new();
        let mut check = |set: &Set, at: [i32; 2]| {
            if let Some((kind, [x, z])) = self.choose(land, set, at)
                && (x0..x1).contains(&x)
                && (z0..z1).contains(&z)
                && out.len() < MAX
            {
                out.push(Place {
                    kind: kind.to_owned(),
                    x,
                    z,
                    guess: true,
                    name: None,
                });
            }
        };
        let inside = |[x, z]: [i32; 2]| {
            (chunks[0]..=chunks[2]).contains(&x) && (chunks[1]..=chunks[3]).contains(&z)
        };
        for set in &self.sets {
            match &set.placement {
                Placement::Spread(spread) if dense || spread.spacing > 4 => {
                    let cell = |v: i32| v.div_euclid(spread.spacing);
                    for gz in cell(chunks[1])..=cell(chunks[3]) {
                        if stop.load(Ordering::Relaxed) {
                            return None;
                        }
                        for gx in cell(chunks[0])..=cell(chunks[2]) {
                            let at = spread.candidate(self.seed, gx, gz);
                            if inside(at) && spread.allows(self.seed, at) {
                                check(set, at);
                            }
                        }
                    }
                }
                Placement::Spread(_) => {}
                Placement::OldFortress => {
                    for gz in chunks[1] >> 4..=chunks[3] >> 4 {
                        for gx in chunks[0] >> 4..=chunks[2] >> 4 {
                            let mut random = Legacy::new(i64::from(gx ^ (gz << 4)) ^ self.seed);
                            random.next(32);
                            if random.next_int(3) == 0 {
                                let mut near = |v: i32| v * 16 + 4 + random.next_int(8);
                                check(set, [near(gx), near(gz)]);
                            }
                        }
                    }
                }
                Placement::Rings { found, .. } => {
                    let found = found.get_or_init(|| self.rings(land, &set.placement));
                    let near = found.iter().filter(|at| inside(**at));
                    near.for_each(|at| check(set, *at));
                }
            }
        }
        Some(out)
    }

    /// Bu chunk'ta kümenin hangi yapısı çıkar ve nerede durur?
    fn choose<'s, L: Land>(
        &self,
        land: &L,
        set: &'s Set,
        at: [i32; 2],
    ) -> Option<(&'s str, [i32; 2])> {
        if let [only] = &set.options[..] {
            return Some((&only.kind, only.place(land, self, at)?));
        }
        let mut random = match (set.order, &set.placement) {
            (Order::FromPlacement, Placement::Spread(spread)) => {
                let [gx, gz] = at.map(|v| v.div_euclid(spread.spacing));
                spread.draw(self.seed, gx, gz).1
            }
            _ => large(self.seed, at[0], at[1]),
        };
        let mut options: Vec<&Choice> = set.options.iter().collect();
        while !options.is_empty() {
            let mut pick = random.next_int(options.iter().map(|o| o.weight).sum());
            let chosen = options.iter().position(|option| {
                pick -= option.weight;
                pick < 0
            });
            let option = options.remove(chosen?);
            if let Some(place) = option.place(land, self, at) {
                return Some((&option.kind, place));
            }
            if set.order != Order::Retry {
                break;
            }
        }
        None
    }

    fn rings(&self, land: &impl Land, placement: &Placement) -> Vec<[i32; 2]> {
        let Placement::Rings {
            distance,
            spread,
            count,
            preferred,
            style,
            ..
        } = placement
        else {
            return Vec::new();
        };
        let (distance, mut spread) = (f64::from(*distance), *spread);
        let mut random = Legacy::new(self.seed);
        let mut angle = random.next_double() * std::f64::consts::TAU;
        let (mut on_ring, mut ring) = (0, 0);
        let mut found = Vec::new();
        for i in 0..*count {
            let far = if *style == Rings::Three {
                (1.25 + random.next_double()) * distance
            } else {
                4.0 * distance
                    + distance * f64::from(ring) * 6.0
                    + (random.next_double() - 0.5) * (distance * 2.5)
            };
            let first = [angle.cos(), angle.sin()].map(|v| (v * far + 0.5).floor() as i32);
            let near = if *style == Rings::Forked {
                let mut own = Legacy::new(random.next_long());
                search(land, first, preferred, &mut own, false)
            } else {
                let old = matches!(style, Rings::Three | Rings::Old);
                search(land, first, preferred, &mut random, old)
            };
            found.push(near.unwrap_or(first));
            angle += std::f64::consts::TAU / f64::from(spread);
            on_ring += 1;
            if on_ring == spread {
                (ring, on_ring) = (ring + 1, 0);
                spread += 2 * spread / (ring + 1);
                spread = spread.min(count - i);
                angle += random.next_double() * std::f64::consts::TAU;
            }
        }
        found
    }
}

/// Chunk'ın çevresindeki uygun hücrelerden rastgele biri.
fn search(
    land: &impl Land,
    chunk: [i32; 2],
    allowed: &[bool],
    random: &mut Legacy,
    old: bool,
) -> Option<[i32; 2]> {
    const RADIUS: i32 = 28;
    const SIDE: i32 = RADIUS * 2 + 1;
    let [x, z] = chunk.map(|v| v * 4 + 2 - RADIUS);
    let cells = land.cells([x, 0, z], [SIDE, 1, SIDE]);
    let mut found = None;
    let mut count = 0;
    for (i, biome) in (0..).zip(cells) {
        if allowed[usize::from(biome)] {
            let taken = found.is_none() || random.next_int(count + 1) == 0;
            if taken {
                found = Some([(x + i % SIDE) >> 2, (z + i / SIDE) >> 2]);
            }
            count += i32::from(taken || !old);
        }
    }
    found
}

impl Start {
    fn read(rules: &Rules, structure: &Value, allow: &dyn Fn(&Value) -> Vec<bool>) -> Self {
        let kind = structure["type"].as_str().unwrap_or_default();
        // 1.18.2 ayrıntıları `config` içinde tutar.
        let config = structure.get("config").unwrap_or(structure);
        let jigsaw = |height: Height, on_ground: bool| Self::Jigsaw {
            height,
            on_ground,
            // Adlı bir bağlantıya göre oturan yapının ortası, köşesinin birkaç blok yakınıdır.
            sizes: match structure.get("start_jigsaw_name") {
                Some(_) => Vec::new(),
                None => rules.start_sizes(&config["start_pool"]),
            },
        };
        match kind.strip_prefix("minecraft:").unwrap_or(kind) {
            "desert_pyramid" => Self::Dry([21, 21]),
            "jungle_temple" | "jungle_pyramid" => Self::Dry([12, 15]),
            "stronghold" => Self::Always,
            "fortress" => Self::Corner(Some(64)),
            "mineshaft" if config["mineshaft_type"] == "mesa" || config["type"] == "mesa" => {
                Self::Middle
            }
            // Parçalar deniz altına kaydırılır; tam yeri parçalar kurulmadan bilinmez. Çorak
            // toprakta bu yüzden iki türden yanlışı yazılabilir (gerçek dünyada 20 ocakta 3).
            "mineshaft" => Self::Corner(Some(0)),
            "nether_fossil" => Self::Corner(Some(64)),
            "ruined_portal" => Self::Corner(None),
            "ocean_monument" | "monument" => {
                let around = "required_ocean_monument_surrounding";
                let around = match rules.biome_tag(around) {
                    Some(tag) => allow(&tag["values"]),
                    None => allow(&Value::from(vec!["#is_ocean", "#is_river"])),
                };
                Self::Monument(around)
            }
            "woodland_mansion" | "mansion" => Self::High { old_turn: false },
            "end_city" | "endcity" => Self::High {
                old_turn: structure.get("config").is_some(),
            },
            "village" | "pillager_outpost" => jigsaw(Height { low: 0, high: 0 }, true),
            "bastion_remnant" => jigsaw(Height { low: 33, high: 33 }, false),
            "jigsaw" => jigsaw(
                Height::read(&structure["start_height"]),
                structure.get("project_start_to_heightmap").is_some(),
            ),
            _ => Self::Middle,
        }
    }
}

impl Height {
    fn read(value: &Value) -> Self {
        let absolute = |v: &Value| v["absolute"].as_i64().map(|v| v as i32);
        let one = absolute(value).or_else(|| absolute(&value["value"]));
        let low = one
            .or_else(|| absolute(&value["min_inclusive"]))
            .unwrap_or(0);
        let high = one.or_else(|| absolute(&value["max_inclusive"]));
        Self {
            low,
            high: high.unwrap_or(low).max(low),
        }
    }
}

impl Choice {
    /// Yapı bu chunk'ta çıkıyorsa haritadaki yeri.
    fn place(&self, land: &impl Land, places: &Places, [cx, cz]: [i32; 2]) -> Option<[i32; 2]> {
        let seed = places.seed;
        let (x, z) = (cx.wrapping_mul(16), cz.wrapping_mul(16));
        let middle = [x + 8, z + 8];
        let fits = |[x, z]: [i32; 2], y: Option<i32>| {
            // Su da zemin sayılır; deniz üstündeki ile dibindeki biyom aynıdır.
            let y = y.unwrap_or_else(|| land.ground(x, z));
            self.biomes[usize::from(land.biome(x, y, z))]
        };
        let corners =
            |[x, z]: [i32; 2], [w, d]: [i32; 2]| [[x, z], [x, z + d], [x + w, z], [x + w, z + d]];
        match &self.start {
            Start::Always => Some(middle),
            Start::Old {
                probes,
                around,
                away,
            } => {
                let fits = probes.iter().all(|probe| {
                    let biome = match *probe {
                        Probe::Cell => land.cells([cx * 4 + 2, 0, cz * 4 + 2], [1; 3])[0],
                        Probe::Block(at) => land.biome(x + at, 0, z + at),
                    };
                    self.biomes[usize::from(biome)]
                });
                let inside = |(reach, allowed): &(i32, Vec<bool>)| {
                    let low = middle.map(|v| (v - reach) >> 2);
                    let high = middle.map(|v| (v + reach) >> 2);
                    let size = [high[0] - low[0] + 1, 1, high[1] - low[1] + 1];
                    let cells = land.cells([low[0], 0, low[1]], size);
                    cells.iter().all(|biome| allowed[usize::from(*biome)])
                };
                let lonely = || {
                    let Some((set, near)) = away else {
                        return true;
                    };
                    let Placement::Spread(spread) = &set.placement else {
                        return true;
                    };
                    let cells = |v: i32| {
                        (v - near).div_euclid(spread.spacing)
                            ..=(v + near).div_euclid(spread.spacing)
                    };
                    !cells(cz).any(|gz| {
                        cells(cx).any(|gx| {
                            let at = spread.candidate(seed, gx, gz);
                            (at[0] - cx).abs() <= *near
                                && (at[1] - cz).abs() <= *near
                                && places.choose(land, set, at).is_some()
                        })
                    })
                };
                (fits && around.iter().all(inside) && lonely()).then_some(middle)
            }
            Start::Middle => fits(middle, None).then_some(middle),
            Start::Corner(y) => fits([x, z], *y).then_some(middle),
            Start::Dry(size) => (fits(middle, None)
                && land.reaches(corners([x, z], *size), land.sea()))
            .then_some(middle),
            Start::High { old_turn } => {
                let at = [x + 7, z + 7];
                let side = |negative: bool| if negative { -5 } else { 5 };
                let turn = if *old_turn {
                    let mixed = cx.wrapping_add(cz.wrapping_mul(10_387_313));
                    Legacy::new(i64::from(mixed)).next_int(4)
                } else {
                    large(seed, cx, cz).next_int(4)
                };
                let size = [side(turn == 1 || turn == 2), side(turn == 2 || turn == 3)];
                (fits(at, None) && land.reaches(corners(at, size), 60)).then_some(middle)
            }
            Start::Monument(around) => {
                let sea = land.sea();
                let wet = |y: i32, high: i32| {
                    let [x0, z0] = [(x + 9 - 29) >> 2, (z + 9 - 29) >> 2];
                    let size = [
                        ((x + 9 + 29) >> 2) - x0 + 1,
                        high,
                        ((z + 9 + 29) >> 2) - z0 + 1,
                    ];
                    let cells = land.cells([x0, y, z0], size);
                    cells.iter().all(|biome| around[usize::from(*biome)])
                };
                let (low, high) = ((sea - 29) >> 2, (sea + 29) >> 2);
                // Önce ucuz kat: yüzeyde kara varsa gerisine bakılmaz.
                (fits(middle, None) && wet(sea >> 2, 1) && wet(low, high - low + 1))
                    .then_some(middle)
            }
            Start::Jigsaw {
                height,
                on_ground,
                sizes,
            } => {
                let mut random = large(seed, cx, cz);
                let mut y = height.low;
                if height.high > height.low {
                    y += random.next_int(height.high - height.low + 1);
                }
                let turn = random.next_int(4);
                let mut at = [x, z];
                if !sizes.is_empty() {
                    let [w, d] = sizes[random.next_int(sizes.len() as i32) as usize];
                    if w == 0 {
                        return None;
                    }
                    let (w, d) = (w - 1, d - 1);
                    // Parça köşesinden döner; ortası buna göre kayar.
                    let [dx, dz] = [[w, d], [-d, w], [-w, -d], [d, -w]][turn as usize];
                    at = [(2 * x + dx) / 2, (2 * z + dz) / 2];
                }
                if *on_ground {
                    y += land.ground(at[0], at[1]).max(land.sea() - 1) + 1;
                }
                fits(at, Some(y)).then_some(at)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spread(spacing: i32, separation: i32, salt: i32) -> Spread {
        Spread {
            spacing,
            separation,
            triangular: false,
            salt,
            frequency: 1.0,
            method: Method::Default,
            exclusion: None,
        }
    }

    /// Yerler cubiomes'un `getStructurePos` işlevinden, 1.20 ve 12345 tohumuyla.
    #[test]
    fn candidates_match_cubiomes() {
        let villages = spread(34, 8, 10_387_312);
        let monuments = Spread {
            triangular: true,
            ..spread(32, 5, 10_387_313)
        };
        let at =
            |set: &Spread| [[0, 0], [-1, 3], [250, -77]].map(|[x, z]| set.candidate(12_345, x, z));
        assert_eq!(at(&villages), [[21, 5], [-22, 116], [8523, -2606]]);
        assert_eq!(at(&monuments), [[3, 19], [-15, 112], [8019, -2454]]);
    }

    #[test]
    fn exclusion_looks_around() {
        let other = spread(34, 8, 10_387_312);
        let mut outposts = spread(32, 8, 165_745_296);
        outposts.exclusion = Some((Box::new(other.clone()), 10));
        let village = other.candidate(7, 2, 2);
        assert!(!outposts.allows(7, [village[0] + 10, village[1] - 10]));
        assert!(
            outposts.allows(7, village.map(|v| v + 11)) || {
                // Komşu gözün köyü de yakın olabilir.
                let near = other.candidate(7, 3, 3);
                near.iter()
                    .zip(village)
                    .all(|(a, b)| (a - b - 11).abs() <= 10)
            }
        );
    }
}
