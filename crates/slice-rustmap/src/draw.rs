//! Tek karonun çizimi.
//!
//! Işık kuzeybatıdandır. Her şey dünyadaki yerine bağlıdır: komşu karolar dikişsiz birleşir.
//! Ayrıntı pikselden küçülünce çizilmez, yerine ortalaması kalır.

use crate::file::{LineKind, MapFile, biome, splat};
use crate::lines::{self, Frame, Near, Traces};
use crate::noise;
use crate::rocks::{Rock, Stone};
use crate::terrain::{BIOMES, CHANNELS, CLIFF, FOREST, FRESH, Terrain, resample, spots};

/// Karonun kenarı, piksel.
pub const SIDE: usize = 512;
/// Komşu piksele bakabilmek için bir piksel kenarlık.
const WIDE: usize = SIDE + 2;

type Rgb = [f32; 3];

const DEEP: Rgb = [16.0, 56.0, 74.0];
const SHELF: Rgb = [38.0, 98.0, 116.0];
const SHALLOW: Rgb = [74.0, 141.0, 147.0];
const RIVER: Rgb = [40.0, 92.0, 108.0];
const FOAM: Rgb = [226.0, 236.0, 232.0];
const ROCK: Rgb = [124.0, 118.0, 107.0];
const ASPHALT: Rgb = [84.0, 82.0, 81.0];
const TRACK: Rgb = [184.0, 146.0, 104.0];
const BALLAST: Rgb = [112.0, 103.0, 93.0];

/// Zemin türünün biyomlardaki rengi: kurak, ılıman, tundra, kutup, yağmur ormanı.
const GROUND: [[Rgb; 5]; 8] = [
    // Toprak.
    [
        [190.0, 150.0, 104.0],
        [156.0, 122.0, 82.0],
        [150.0, 122.0, 86.0],
        [150.0, 134.0, 116.0],
        [142.0, 106.0, 70.0],
    ],
    // Kar.
    [[233.0, 238.0, 244.0]; 5],
    // Kum.
    [
        [214.0, 197.0, 154.0],
        [208.0, 192.0, 150.0],
        [200.0, 186.0, 148.0],
        [206.0, 202.0, 186.0],
        [212.0, 196.0, 154.0],
    ],
    // Kaya.
    [
        [160.0, 140.0, 112.0],
        [122.0, 117.0, 105.0],
        [120.0, 114.0, 104.0],
        [128.0, 130.0, 132.0],
        [108.0, 108.0, 94.0],
    ],
    // Çim.
    [
        [144.0, 137.0, 84.0],
        [104.0, 112.0, 60.0],
        [122.0, 117.0, 68.0],
        [132.0, 133.0, 98.0],
        [86.0, 106.0, 50.0],
    ],
    // Orman zemini.
    [
        [108.0, 109.0, 56.0],
        [72.0, 84.0, 42.0],
        [90.0, 91.0, 50.0],
        [102.0, 106.0, 80.0],
        [58.0, 80.0, 36.0],
    ],
    // Taşlık.
    [
        [142.0, 134.0, 114.0],
        [112.0, 116.0, 106.0],
        [112.0, 112.0, 102.0],
        [130.0, 136.0, 140.0],
        [94.0, 106.0, 90.0],
    ],
    // Çakıl ve asfalt.
    [[94.0, 91.0, 87.0]; 5],
];

/// Ağaç tepelerinin biyomlardaki rengi.
const CROWNS: [Rgb; 5] = [
    [98.0, 104.0, 50.0],
    [64.0, 82.0, 36.0],
    [76.0, 82.0, 42.0],
    [66.0, 80.0, 66.0],
    [52.0, 82.0, 32.0],
];

fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

fn dim(c: Rgb, by: f32) -> Rgb {
    c.map(|v| v * by)
}

fn smooth(low: f32, high: f32, v: f32) -> f32 {
    let t = ((v - low) / (high - low)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub struct Tile<'a> {
    terrain: &'a Terrain,
    rocks: &'a [Rock],
    frame: Frame,
    /// Metre / piksel.
    metres: f32,
    colours: Vec<Rgb>,
    /// 1 kara, 0 su: ağaç ve gölge suya taşmasın.
    land: Vec<f32>,
}

/// Karonun satırlarını dolduran gürültü katmanı.
struct Noise {
    scale: f64,
    salt: u32,
    /// Piksele göre küçükse 0'a iner.
    strength: f32,
    row: Vec<f32>,
}

impl Noise {
    fn new(scale: f64, salt: u32, frame: &Frame) -> Self {
        Self {
            scale,
            salt,
            strength: smooth(1.2, 3.0, (scale / frame.metres) as f32),
            row: vec![0.0; WIDE],
        }
    }

    fn fill(&mut self, frame: &Frame, row: usize) {
        if self.strength > 0.0 {
            let place = |i: usize, from: f64| from + (i as f64 - 0.5) * frame.metres;
            let (x, z) = (place(0, frame.x), place(row, frame.z));
            let step = frame.metres;
            noise::row(&mut self.row, x, step, z, self.scale, self.salt);
            self.row.iter_mut().for_each(|v| *v *= self.strength);
        }
    }
}

impl<'a> Tile<'a> {
    pub fn new(terrain: &'a Terrain, rocks: &'a [Rock], x: f64, z: f64, metres: f64) -> Self {
        Self {
            terrain,
            rocks,
            frame: Frame {
                x,
                z,
                metres,
                side: SIDE,
            },
            metres: metres as f32,
            colours: Vec::with_capacity(SIDE * SIDE),
            land: Vec::with_capacity(SIDE * SIDE),
        }
    }

    /// Bitmiş karo, RGB.
    pub fn paint(mut self) -> Vec<u8> {
        self.ground();
        let traces = lines::trace(&self.terrain.lines, self.frame);
        self.roads(&traces);
        self.stamps();
        self.wires(&traces);
        let bytes = self.colours.iter().flatten();
        bytes.map(|v| (v + 0.5).clamp(0.0, 255.0) as u8).collect()
    }

    fn ground(&mut self) {
        let frame = self.frame;
        let level = self.terrain.level(self.metres * 0.8);
        let size = f64::from(self.terrain.size);
        // Kenarlıkla birlikte piksel ortaları.
        let east = |i: usize| (frame.x + (i as f64 - 0.5) * frame.metres) / size + 0.5;
        let north = |i: usize| 0.5 - (frame.z + (i as f64 - 0.5) * frame.metres) / size;
        let corners = |side: usize| {
            let long = (side - 1) as f64;
            let xs = spots((0..WIDE).map(|i| east(i) * long), side);
            (xs, spots((0..WIDE).map(|i| north(i) * long), side))
        };
        let (xs, zs) = corners(level.height.side);
        let mut heights: Vec<[f32; 2]> = resample(&level.height, &xs, &zs);
        for pair in &mut heights {
            *pair = pair.map(MapFile::metres);
        }
        // Çevresinden alçak yer karanlık, yüksek yer aydınlıktır.
        let broad = self.terrain.level((self.metres * 6.0).max(14.0));
        let (xs, zs) = corners(broad.height.side);
        let around: Vec<[f32; 2]> = resample(&broad.height, &xs, &zs);
        let long = level.ground.side as f64;
        let xs = spots((0..WIDE).map(|i| east(i) * long - 0.5), level.ground.side);
        let zs = spots((0..WIDE).map(|i| north(i) * long - 0.5), level.ground.side);
        let cover: Vec<[f32; CHANNELS]> = resample(&level.ground, &xs, &zs);

        let mut patches = Noise::new(38.0, 1, &frame);
        let mut coarse = Noise::new(9.0, 2, &frame);
        let mut middle = Noise::new(3.1, 3, &frame);
        let mut fine = Noise::new(1.1, 4, &frame);
        let mut grain = Noise::new(0.42, 5, &frame);
        let mut swell = Noise::new(23.0, 6, &frame);
        let mut rough = Vec::with_capacity(WIDE * WIDE);
        let mut mixed: Vec<Rgb> = Vec::with_capacity(SIDE * SIDE);
        // Önce renk ve küçük kabartı, sonra ışık: ışık komşu piksellerin yüksekliğini ister.
        for row in 0..WIDE {
            for noise in [
                &mut coarse,
                &mut middle,
                &mut fine,
                &mut patches,
                &mut grain,
            ] {
                noise.fill(&frame, row);
            }
            for i in 0..WIDE {
                let cover = &cover[row * WIDE + i];
                let [p, c, m, f, g] = [&patches, &coarse, &middle, &fine, &grain].map(|n| n.row[i]);
                let rock = ((cover[splat::ROCK] + cover[CLIFF] * 0.6) / 255.0).min(1.0);
                rough.push(rock * (m * 0.55 + f * 0.22) + (c * 0.12 + f * 0.03));
                if (1..=SIDE).contains(&i) && (1..=SIDE).contains(&row) {
                    mixed.push(soil(cover, [p, c, m, f, g]));
                }
            }
        }
        // Uzaktan bakınca yamaçlar pikselde erir; kabartıyı biraz büyüt.
        let boost = 1.15 + 0.35 * smooth(0.5, 8.0, self.metres);
        let span = 2.0 * self.metres;
        for row in 0..SIDE {
            swell.fill(&frame, row + 1);
            coarse.fill(&frame, row + 1);
            for i in 0..SIDE {
                let at = (row + 1) * WIDE + i + 1;
                let height = |at: usize| heights[at][0] + rough[at];
                let east = (height(at + 1) - height(at - 1)) / span * boost;
                let south = (height(at + WIDE) - height(at - WIDE)) / span * boost;
                let long = (1.0 + east * east + south * south).sqrt();
                // Güneş kuzeybatıda, 45 derecede.
                let light = (0.72 + 0.49 * (east + south)) / long;
                let [ground, water] = heights[at];
                let hollow = (MapFile::metres(around[at][0]) - ground) / 9.0;
                let hollow = 1.0 - 0.16 * hollow.clamp(-0.7, 1.0);
                let light = (0.36 + 0.88 * light.clamp(0.0, 1.25)) * hollow;
                // Gölge mavimsi, güneş sarımsıdır.
                let warm = (light - 1.0).clamp(-0.6, 0.4);
                let c = mixed[row * SIDE + i];
                let c = [
                    c[0] * (light + warm * 0.05),
                    c[1] * light,
                    c[2] * (light - warm * 0.10),
                ];
                let depth = water - ground;
                let slope = (heights[at + 1][0] - heights[at - 1][0]).abs()
                    + (heights[at + WIDE][0] - heights[at - WIDE][0]).abs();
                // Kıyı pikselinin ne kadarı su.
                let wet = (depth / (slope / 2.0).max(0.02) + 0.5).clamp(0.0, 1.0);
                // Deniz yüzeyindeki su, kıyıdan uzak olsa da denizdir.
                let fresh = cover[at][FRESH] / 255.0 * smooth(0.02, 0.3, water.abs());
                let waves = [swell.row[i + 1], coarse.row[i + 1]];
                let colour = if wet > 0.0 {
                    mix(c, sea(c, depth.max(0.0), fresh, waves), wet)
                } else {
                    // Islak kum.
                    let damp = smooth(0.9, 0.0, -depth) * (1.0 - smooth(0.3, 0.5, water));
                    dim(c, 1.0 - 0.16 * damp)
                };
                self.colours.push(colour);
                self.land.push(1.0 - wet);
            }
        }
    }

    fn roads(&mut self, traces: &Traces) {
        if traces.asphalt.is_none() && traces.dirt.is_none() && traces.rail.is_none() {
            return;
        }
        let metres = self.metres;
        let (colours, land) = (&mut self.colours, &self.land);
        // Çizginin pikseldeki payı.
        let cover = |edge: f32| (0.5 - edge / metres).clamp(0.0, 1.0);
        let near = |layer: &Option<Vec<Near>>, i: usize| -> Option<Near> {
            layer.as_ref().map(|l| l[i]).filter(|n| n.edge < 4.0)
        };
        let dust = |i: usize, scale: f32, salt| {
            let place = |v: usize| (v as f32 * metres / scale) as i32;
            noise::hash(place(i % SIDE), place(i / SIDE), salt)
        };
        for i in 0..SIDE * SIDE {
            // Köprünün altındaki su yolu örtmez; denizin içindeki yol çizilmez.
            let mut c = colours[i];
            if let Some(n) = near(&traces.dirt, i) {
                let light = luminance(c, 118.0);
                let track = dim(TRACK, light * (0.97 + 0.06 * dust(i, 0.5, 11)));
                // Tekerlek izleri.
                let rut = smooth(0.35, 0.1, (n.middle - 0.95).abs()) * smooth(1.0, 0.4, metres);
                c = mix(c, dim(c, 0.86), 0.7 * smooth(0.9, 0.0, n.edge));
                c = mix(c, dim(track, 1.0 - 0.13 * rut), cover(n.edge) * 0.92);
            }
            if let Some(n) = near(&traces.rail, i) {
                c = mix(c, dim(BALLAST, luminance(c, 118.0)), cover(n.edge));
                let close = smooth(0.8, 0.4, metres);
                if close > 0.0 && n.edge < 0.0 {
                    let tie = (n.along / 0.8).fract() < 0.42 && n.middle < 1.35;
                    let tie = if tie { close * 0.55 } else { 0.0 };
                    c = mix(c, [66.0, 54.0, 44.0], tie);
                    let rail = smooth(0.24, 0.08, (n.middle - 0.75).abs());
                    c = mix(c, [176.0, 172.0, 166.0], rail * close * 0.85);
                } else if n.edge < 0.0 {
                    c = mix(c, [70.0, 62.0, 56.0], (1.0 - close) * 0.55);
                }
            }
            if let Some(n) = near(&traces.asphalt, i) {
                let shoulder = smooth(2.2, 0.0, n.edge) * land[i];
                c = mix(
                    c,
                    dim([140.0, 126.0, 104.0], luminance(c, 118.0)),
                    shoulder * 0.55,
                );
                let road = dim(ASPHALT, 0.96 + 0.07 * dust(i, 0.4, 12));
                c = mix(c, road, cover(n.edge));
                let close = smooth(1.1, 0.5, metres);
                if close > 0.0 && n.edge < 0.0 {
                    // Orta şerit kesik, kenarlar soluk sürekli.
                    let dash = n.along.rem_euclid(9.0) < 5.0;
                    let line = if dash {
                        smooth(0.26, 0.10, n.middle)
                    } else {
                        0.0
                    };
                    c = mix(c, [206.0, 178.0, 96.0], line * close * 0.7);
                    let side = smooth(0.2, 0.05, (n.edge + 0.55).abs());
                    c = mix(c, [168.0, 166.0, 160.0], side * close * 0.35);
                }
            }
            colours[i] = c;
        }
    }

    /// Kayalar ve ağaçlar, gölgeleriyle.
    fn stamps(&mut self) {
        let mut stamps = Vec::new();
        self.find_rocks(&mut stamps);
        self.find_trees(&mut stamps);
        let metres = self.metres;
        for stamp in &stamps {
            // Gölge güneydoğuya düşer.
            let shift = stamp.tall / metres * 0.7;
            // Karda gölge açık, küçülen damgada soluktur.
            let deep = 0.42 * (1.0 - stamp.snow * 0.45) * smooth(0.8, 3.0, stamp.long / metres);
            self.each(stamp, shift, |_, inside, _, land| {
                ([20.0, 26.0, 30.0], smooth(0.0, 0.4, inside) * deep * land)
            });
        }
        for stamp in &stamps {
            let size = stamp.long / metres;
            let pixel = 1.2 / size.max(0.5);
            // Uçurumun önü baktığı yere göre aydınlık ya da karanlıktır.
            let front = (stamp.way[0] - stamp.way[1]) * -0.7;
            self.each(stamp, 0.0, |at, inside, lump, land| {
                let [x, y] = [
                    at[0] * stamp.way[0] - at[1] * stamp.way[1] * stamp.wide / stamp.long,
                    at[0] * stamp.way[1] + at[1] * stamp.way[0] * stamp.wide / stamp.long,
                ];
                let mut light = match stamp.kind {
                    // Kubbe: kuzeybatısı aydınlık, dibi karanlık.
                    Kind::Tree => 0.80 - 0.30 * (x + y) + 0.30 * smooth(0.0, 0.7, inside),
                    Kind::Rock => 0.94 - 0.26 * (x + y),
                    Kind::Cliff => 0.94 - 0.22 * front * smooth(0.5, -0.4, at[1]),
                };
                light += lump * stamp.lumps;
                let mut c = dim(stamp.colour, light);
                if stamp.snow > 0.0 {
                    let top = smooth(0.30, 0.62, inside + lump * 0.5 + at[1] * stamp.back());
                    c = mix(
                        c,
                        dim([232.0, 237.0, 244.0], 0.88 + 0.12 * light),
                        top * stamp.snow,
                    );
                }
                let mut share = smooth(0.0, pixel, inside);
                if stamp.kind == Kind::Tree {
                    share *= land;
                } else {
                    // Küçülen kaya noktaya dönüşmeden silinir.
                    share *= smooth(1.0, 3.6, size);
                }
                if stamp.kind == Kind::Cliff {
                    share *= smooth(0.75, 0.1, at[1] + lump * 0.5);
                }
                if stamp.sunk {
                    share *= 1.0 - 0.82 * (1.0 - land);
                }
                (c, share)
            });
        }
    }

    /// Damganın her pikseline `paint(kendi eksenlerinde yer -1..1, kenardan içeri, pürüz, kara)`;
    /// sonucu renk ve payı.
    fn each(
        &mut self,
        stamp: &Stamp,
        shift: f32,
        paint: impl Fn([f32; 2], f32, f32, f32) -> (Rgb, f32),
    ) {
        let place = |world: f64, corner: f64| ((world - corner) / self.frame.metres) as f32;
        let x = place(stamp.x, self.frame.x) + shift - 0.5;
        let y = place(stamp.z, self.frame.z) + shift - 0.5;
        let (long, wide) = (stamp.long / self.metres, stamp.wide / self.metres);
        let reach = long.max(wide) * 1.25 + 1.0;
        let span = |v: f32| {
            let low = (v - reach).ceil().clamp(0.0, SIDE as f32) as usize;
            low..(v + reach + 1.0).clamp(0.0, SIDE as f32) as usize
        };
        // Çok küçük damga pikselin arasında kaybolmasın.
        let (long, wide) = (long.max(0.6), wide.max(0.6));
        let detail = smooth(3.0, 8.0, long);
        for py in span(y) {
            for px in span(x) {
                let (dx, dy) = (px as f32 - x, py as f32 - y);
                let u = (dx * stamp.way[0] + dy * stamp.way[1]) / long;
                let v = (dy * stamp.way[0] - dx * stamp.way[1]) / wide;
                let away = if stamp.kind == Kind::Tree {
                    (u * u + v * v).sqrt()
                } else {
                    // Kaya köşelidir.
                    (u * u * u * u + v * v * v * v).sqrt().sqrt()
                };
                if away > 1.3 {
                    continue;
                }
                let lump = if detail > 0.0 {
                    // Pürüz metreye bağlı: büyük kayada daha çok çatlak.
                    let grid = stamp.rough;
                    let at = [u * stamp.long / grid + stamp.phase, v * stamp.wide / grid];
                    let small = noise::point(at[0] * 2.3 + 9.0, at[1] * 2.3 + 90.0);
                    (noise::point(at[0] + 40.0, at[1] + 40.0) + 0.5 * small) * detail
                } else {
                    0.0
                };
                let inside = 1.0 + lump * stamp.ragged() - away;
                if inside <= 0.0 {
                    continue;
                }
                let at = py * SIDE + px;
                let (colour, share) = paint([u, v], inside, lump, self.land[at]);
                self.colours[at] = mix(self.colours[at], colour, share);
            }
        }
    }

    fn find_rocks(&self, out: &mut Vec<Stamp>) {
        let long = self.frame.metres * SIDE as f64;
        for rock in self.rocks {
            // Büyükten küçüğe sıralı: bundan sonrakiler pikselden küçük.
            if rock.long < self.metres {
                break;
            }
            let (x, z) = (f64::from(rock.at[0]), -f64::from(rock.at[1]));
            let reach = f64::from(rock.long.max(rock.wide)) * 2.5;
            let near = |v: f64, corner: f64| v > corner - reach && v < corner + long + reach;
            if !near(x, self.frame.x) || !near(z, self.frame.z) {
                continue;
            }
            let (px, pz) = (rock.at[0].round() as i32, rock.at[1].round() as i32);
            let chance = noise::hash(px, pz, 21);
            let climate = self.cell(x, z);
            let arid = f32::from(climate[BIOMES + biome::ARID]) / 255.0;
            let snow = f32::from(climate[splat::SNOW]) / 255.0;
            let (colour, snow) = match rock.stone {
                Stone::Grey => {
                    let dry = mix(ROCK, [168.0, 146.0, 114.0], arid);
                    (mix(dry, [134.0, 136.0, 140.0], snow), snow)
                }
                Stone::Sand => ([176.0, 148.0, 110.0], 0.0),
                Stone::Snowy => (ROCK, 1.0),
                Stone::Ice => ([196.0, 222.0, 232.0], 0.6),
            };
            let ice = rock.stone == Stone::Ice;
            out.push(Stamp {
                x,
                z,
                long: rock.long,
                wide: rock.wide,
                way: rock.way,
                tall: if ice { 0.4 } else { rock.wide * 0.45 },
                colour: dim(colour, 0.90 + chance * 0.14),
                phase: chance * 200.0,
                lumps: if ice { 0.10 } else { 0.30 },
                rough: (rock.wide * 0.6).max(1.2),
                snow,
                kind: if rock.cliff { Kind::Cliff } else { Kind::Rock },
                // Nehir kayalarının tabanı su yüzeyinin ~2 metre altında.
                sunk: !ice && rock.base < self.water(x, z) - 1.0,
            });
        }
    }

    /// Oyunun ağaçları dosyada yoktur, sunucu açılınca dikilir: burada orman zeminine bizim
    /// dağıttığımız tepeler çizilir. Tek tek yerleri gerçek değildir, ormanın yeri gerçektir.
    fn find_trees(&self, out: &mut Vec<Stamp>) {
        const APART: f64 = 5.2;
        if self.metres > 2.1 {
            return;
        }
        let long = self.frame.metres * SIDE as f64;
        let span = |corner: f64| {
            let low = ((corner - 9.0) / APART).floor() as i32;
            low..=((corner + long + 9.0) / APART).ceil() as i32
        };
        for gz in span(self.frame.z) {
            for gx in span(self.frame.x) {
                let chance = |salt| noise::hash(gx, gz, salt);
                let x = (f64::from(gx) + 0.1 + 0.8 * f64::from(chance(31))) * APART;
                let z = (f64::from(gz) + 0.1 + 0.8 * f64::from(chance(32))) * APART;
                let cell = self.cell(x, z);
                let wood = f32::from(cell[FOREST]) / 255.0;
                if wood < 0.12 || chance(33) > wood * 1.25 {
                    continue;
                }
                let mut colour = [0.0; 3];
                for (crown, share) in CROWNS.iter().zip(&cell[BIOMES..FOREST]) {
                    let share = f32::from(*share) / 255.0;
                    (0..3).for_each(|i| colour[i] += crown[i] * share);
                }
                let size = 1.7 + 2.3 * chance(34) * chance(38).max(0.4);
                let tone = 0.80 + 0.34 * chance(35);
                let yellow = chance(36) * 12.0;
                out.push(Stamp {
                    x,
                    z,
                    long: size,
                    wide: size,
                    way: [1.0, 0.0],
                    tall: 2.2,
                    colour: [
                        colour[0] * tone + yellow,
                        colour[1] * tone + yellow * 0.6,
                        colour[2] * tone,
                    ],
                    phase: chance(37) * 200.0,
                    lumps: 0.26,
                    rough: 0.8,
                    snow: f32::from(cell[splat::SNOW]) / 255.0 * 0.75,
                    kind: Kind::Tree,
                    sunk: false,
                });
            }
        }
    }

    /// O noktanın en ayrıntılı zemin hücresi; `z` güneye.
    fn cell(&self, x: f64, z: f64) -> [u8; CHANNELS] {
        let grid = &self.terrain.levels[0].ground;
        let place = |v: f64| ((v / f64::from(self.terrain.size) + 0.5) * grid.side as f64) as i64;
        grid.at(place(x), place(-z))
    }

    /// Su yüzeyi, metre; `z` güneye.
    fn water(&self, x: f64, z: f64) -> f32 {
        let grid = &self.terrain.levels[0].height;
        let long = (grid.side - 1) as f64;
        let place = |v: f64| ((v / f64::from(self.terrain.size) + 0.5) * long).round() as i64;
        MapFile::metres(f32::from(grid.at(place(x), place(-z))[1]))
    }

    /// Elektrik hattı her şeyin üstündedir.
    fn wires(&mut self, traces: &Traces) {
        let Some(power) = &traces.power else {
            return;
        };
        let metres = self.metres;
        for (c, near) in self.colours.iter_mut().zip(power) {
            let share = (0.5 - near.edge / metres).clamp(0.0, 1.0);
            if share > 0.0 {
                *c = mix(*c, [30.0, 30.0, 32.0], share * 0.55);
            }
        }
        let terrain = self.terrain;
        let lines = terrain.lines.iter();
        for line in lines.filter(|l| l.kind == LineKind::Powerline) {
            for pole in &line.nodes {
                self.pole(pole);
            }
        }
    }

    /// Direk: koyu kare ve açık çerçevesi.
    fn pole(&mut self, at: &[f32; 3]) {
        let place = |world: f64, corner: f64| ((world - corner) / self.frame.metres) as f32 - 0.5;
        let x = place(f64::from(at[0]), self.frame.x);
        let y = place(-f64::from(at[2]), self.frame.z);
        let half = (1.5 / self.metres).max(1.2);
        let span = |v: f32| {
            let low = (v - half - 2.0).clamp(0.0, SIDE as f32) as usize;
            low..(v + half + 3.0).clamp(0.0, SIDE as f32) as usize
        };
        for py in span(y) {
            for px in span(x) {
                let away = (px as f32 - x).abs().max((py as f32 - y).abs());
                let at = py * SIDE + px;
                let share = (half + 0.5 - away).clamp(0.0, 1.0);
                let core = (half * 0.6 + 0.5 - away).clamp(0.0, 1.0);
                let c = mix(self.colours[at], [52.0, 52.0, 54.0], share * 0.9);
                self.colours[at] = mix(c, [150.0, 150.0, 148.0], core * 0.8);
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Tree,
    Rock,
    Cliff,
}

struct Stamp {
    x: f64,
    /// Güneye.
    z: f64,
    long: f32,
    wide: f32,
    way: [f32; 2],
    tall: f32,
    colour: Rgb,
    phase: f32,
    lumps: f32,
    /// Üstündeki karın payı.
    snow: f32,
    /// Pürüzün boyu, metre.
    rough: f32,
    kind: Kind,
    /// Suyun içinde kalır, altından belli olur.
    sunk: bool,
}

impl Stamp {
    /// Kenarının girinti payı.
    fn ragged(&self) -> f32 {
        if self.kind == Kind::Tree { 0.26 } else { 0.13 }
    }

    /// Uçurumun karı arkasındaki düzlükte, başkasınınki tepesindedir.
    fn back(&self) -> f32 {
        if self.kind == Kind::Cliff { 0.6 } else { 0.0 }
    }
}

/// Altındaki zeminin ışığı, düz zemine göre: yol da aynı yamaçta gölgede kalsın.
fn luminance(c: Rgb, level: f32) -> f32 {
    ((c[0] * 0.3 + c[1] * 0.59 + c[2] * 0.11) / level).clamp(0.72, 1.12)
}

/// Zeminin ışıksız rengi.
fn soil(cover: &[f32; CHANNELS], [patches, coarse, middle, fine, grain]: [f32; 5]) -> Rgb {
    // Türlerin sınırı bulanık değil, girintili çıkıntılı olsun: gürültü ağırlıkları iter.
    let push = coarse * 0.30 + middle * 0.26 + fine * 0.16;
    const LEAN: [f32; 8] = [-0.6, 1.0, -1.0, 1.0, 0.5, 1.0, -0.8, 0.2];
    let mut weights: [f32; 8] = std::array::from_fn(|i| {
        let w = cover[i] / 255.0;
        let w = (w * (1.0 + push * LEAN[i] * 1.6)).max(0.0);
        w * w
    });
    let rocky = cover[CLIFF] / 255.0 * (0.45 + 0.8 * middle + 0.5 * coarse).clamp(0.0, 1.0);
    let sum: f32 = weights.iter().sum::<f32>().max(1e-4);
    weights
        .iter_mut()
        .for_each(|w| *w = *w / sum * (1.0 - rocky * 0.6));
    weights[splat::ROCK] += rocky * 0.6;

    let climate: [f32; 5] = std::array::from_fn(|i| cover[BIOMES + i] / 255.0);
    let mut out = [0.0; 3];
    for (kind, weight) in weights.iter().enumerate().filter(|(_, w)| **w > 0.004) {
        let mut colour = [0.0; 3];
        for (tone, share) in GROUND[kind].iter().zip(climate) {
            (0..3).for_each(|i| colour[i] += tone[i] * share);
        }
        let by = match kind {
            splat::GRASS => {
                // Kuru ve taze yerler.
                let dry = patches * 0.6 + coarse * 0.4;
                colour[0] *= 1.0 + dry * 0.10;
                colour[2] *= 1.0 - dry * 0.06;
                1.0 + middle * 0.06 + fine * 0.07 + grain * 0.09
            }
            splat::FOREST => 1.0 + coarse * 0.08 + fine * 0.12 + grain * 0.08,
            splat::SNOW => 1.0 + coarse * 0.015 + fine * 0.012,
            splat::SAND => 1.0 + patches * 0.03 + middle * 0.025 + grain * 0.04,
            splat::ROCK => 1.0 + middle * 0.12 + fine * 0.14 + grain * 0.06,
            splat::STONES => 1.0 + fine * 0.16 + grain * 0.14,
            splat::DIRT => 1.0 + middle * 0.05 + fine * 0.05 + grain * 0.06,
            _ => 1.0 + fine * 0.03 + grain * 0.05,
        };
        (0..3).for_each(|i| out[i] += colour[i] * by * weight);
    }
    out
}

/// Suyun rengi. `ground` altındaki aydınlatılmış zemin, `inland` tatlı suyun payı:
/// nehir ağzında renk yavaşça denize döner.
fn sea(ground: Rgb, depth: f32, inland: f32, [swell, ripple]: [f32; 2]) -> Rgb {
    let shine = 1.0 + swell * 0.012 + ripple * 0.012;
    let fresh = dim(mix(RIVER, ground, (-depth * 0.9).exp() * 0.55), shine);
    if inland >= 1.0 {
        return fresh;
    }
    let body = if depth < 5.0 {
        mix(SHALLOW, SHELF, smooth(0.0, 5.0, depth))
    } else {
        mix(SHELF, DEEP, smooth(5.0, 34.0, depth))
    };
    let clear = (-depth * 0.75).exp() * 0.75;
    let water = dim(mix(body, ground, clear), shine);
    // Kıyı köpüğü iki ince çizgidir.
    let lap = depth + ripple * 0.16;
    let foam = smooth(0.30, 0.06, lap) * 0.6 + smooth(0.16, 0.0, (lap - 0.75).abs()) * 0.2;
    mix(mix(water, FOAM, foam), fresh, inland)
}
