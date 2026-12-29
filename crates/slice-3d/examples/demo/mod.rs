//! Deneme dünyası: arazi, atlas ve örme bütünüyle burada üretilir; oyunun hiçbir dosyası yoktur.
#![allow(dead_code)]

use std::collections::VecDeque;

use image::{Rgba, RgbaImage};
use slice_3d::World;
use slice_proto::solid::{Piece, Vertex};

pub const HEIGHT: i32 = 128;
pub const SEA: i32 = 50;

type Block = u8;
const AIR: Block = 0;
const GRASS: Block = 1;
const DIRT: Block = 2;
const STONE: Block = 3;
const SAND: Block = 4;
const WATER: Block = 5;
const LOG: Block = 6;
const LEAVES: Block = 7;
const PLANKS: Block = 8;
const COBBLE: Block = 9;
const GLASS: Block = 10;
const TORCH: Block = 11;
const LAMP: Block = 12;
const SNOW: Block = 13;
const ICE: Block = 14;
const FLOWER: Block = 15;
const FERN: Block = 16;
const ROOF: Block = 17;
const NETHERRACK: Block = 18;
const LAVA: Block = 19;
const END: Block = 20;
const PILLAR: Block = 21;
const PURPLE: Block = 22;
const PATH: Block = 23;
const GRASS_SIDE: u8 = 24;
const LOG_TOP: u8 = 25;

fn hash(x: i32, y: i32, seed: u32) -> f32 {
    let mut h = seed
        .wrapping_mul(0x9E37_79B9)
        .wrapping_add((x as u32).wrapping_mul(0x8DA6_B343))
        .wrapping_add((y as u32).wrapping_mul(0xD816_3841));
    h = (h ^ (h >> 13)).wrapping_mul(0x5BD1_E995);
    h = (h ^ (h >> 15)).wrapping_mul(0x27D4_EB2D);
    h ^= h >> 16;
    (h & 0xFFFF) as f32 / 65535.0
}

fn noise(x: f32, y: f32, seed: u32) -> f32 {
    let (i, j) = (x.floor(), y.floor());
    let (f, g) = (x - i, y - j);
    let (u, v) = (f * f * (3.0 - 2.0 * f), g * g * (3.0 - 2.0 * g));
    let (i, j) = (i as i32, j as i32);
    let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
    mix(
        mix(hash(i, j, seed), hash(i + 1, j, seed), u),
        mix(hash(i, j + 1, seed), hash(i + 1, j + 1, seed), u),
        v,
    )
}

fn fbm(x: f32, y: f32, octaves: u32, seed: u32) -> f32 {
    let (mut sum, mut amp, mut all, mut f) = (0.0, 1.0, 0.0, 1.0);
    for i in 0..octaves {
        sum += noise(x * f, y * f, seed + i) * amp;
        all += amp;
        amp *= 0.5;
        f *= 2.03;
    }
    sum / all
}

fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Sütunun yüksekliği, kuzeyliği ve köy düzlüğünden uzaklığı.
fn ground(p: f32, q: f32) -> (f32, f32, f32) {
    let hills = fbm(p * 0.011, q * 0.011, 5, 3);
    let ridge = 1.0 - (fbm(p * 0.008 + 40.0, q * 0.008, 4, 71) * 2.0 - 1.0).abs();
    let north = smooth(-10.0, -170.0, q + p * 0.25);
    let river = (fbm(p * 0.0062 + 9.0, q * 0.0062, 3, 131) - 0.47).abs();
    let carve = smooth(0.012, 0.075, river);
    // Köyün yeri düz.
    let home = smooth(26.0, 58.0, ((p - 6.0).powi(2) + (q - 8.0).powi(2)).sqrt());
    let land = 47.0 + hills * 22.0 + ridge.powi(4) * north * 44.0;
    let ground = 57.0 + (land - 57.0) * home;
    let h = 40.0 + (ground - 40.0) * (0.12 + 0.88 * carve.max(1.0 - home));
    (h, north, home)
}

/// Aynı arazinin sonsuz, kaba hâli: `slice-mcmap`'in uzak parçası biçiminde.
pub fn far(tx: i32, tz: i32) -> Piece {
    let cell = |i: i32, j: i32| {
        let (x, z) = (tx * 128 + i * 4 + 2, tz * 128 + j * 4 + 2);
        let (p, q) = (x as f32, z as f32);
        let (h, _, home) = ground(p, q);
        let h = (h as i32).clamp(4, HEIGHT - 12);
        let rough = fbm(p * 0.05, q * 0.05, 3, 17);
        let wood = fbm(p * 0.02, q * 0.02, 2, 900);
        let snowy = h as f32 + rough * 16.0 > 92.0;
        let trees = home > 0.9 && hash(x, z, 77) > 1.0 - 0.5 * smooth(0.42, 0.62, wood);
        match h {
            _ if h < SEA => (SEA, [63, 118, 228], true),
            _ if snowy => (h, [240, 244, 250], false),
            _ if h > 78 => (h, [126, 127, 130], false),
            _ if h <= SEA + 1 => (h, [219, 206, 160], false),
            _ if trees => (h + 6, [50, 88, 34], false),
            _ => (h, [78, 118, 52], false),
        }
    };
    let mut piece = Piece::default();
    for zone in 0..16 {
        for n in 0..64 {
            let (i, j) = (zone % 4 * 8 + n % 8, zone / 4 * 8 + n / 8);
            let (h, tint, wet) = cell(i, j);
            let up = |h: i32, drop: i32| {
                [(0, 0), (0, 4), (4, 4), (4, 0)]
                    .map(|(a, b)| [(i * 4 + a) * 16, h * 16 - drop, (j * 4 + b) * 16])
            };
            let mut add = |at: [[i32; 3]; 4], face: u8, tint: [u8; 3], clear: bool| {
                let list = if clear {
                    &mut piece.clear
                } else {
                    &mut piece.solid
                };
                list.extend(at.map(|at| Vertex {
                    at: at.map(|v| v as i16),
                    // Boş kareler mor; kar karosu düz beyaza en yakın olanı.
                    uv: [u16::from(SNOW) * 16 + 8, 8],
                    tint,
                    face: face | 3 << 3,
                    light: 0xF0,
                    spare: u8::from(clear),
                }));
            };
            let bed = tint.map(|v: u8| (u32::from(v) * 4 / 5) as u8);
            add(
                up(h - i32::from(wet), 0),
                3,
                if wet { bed } else { tint },
                false,
            );
            if wet {
                add(up(h, 2), 3, tint, true);
            }
            for (di, dj, face) in [(-1, 0, 0), (1, 0, 1), (0, -1, 4), (0, 1, 5)] {
                let edge = (i + di).rem_euclid(8) != (i % 8 + di)
                    || (j + dj).rem_euclid(8) != (j % 8 + dj);
                let low = cell(i + di, j + dj).0.min(if edge { h - 20 } else { h });
                // Suyun yanı tabanından başlar, yüzeyi delmesin.
                let h = h - i32::from(wet);
                if low < h {
                    let (a, b) = (i + i32::from(di > 0), j + i32::from(dj > 0));
                    let (c, d) = (a + i32::from(di == 0), b + i32::from(dj == 0));
                    let side = [[a, low, b], [a, h, b], [c, h, d], [c, low, d]];
                    add(
                        side.map(|p| [p[0] * 64, p[1] * 16, p[2] * 64]),
                        face,
                        tint,
                        false,
                    );
                }
            }
        }
    }
    piece
}

/// Kare biçiminde, ortası (0, 0) olan bir dünya.
pub struct Demo {
    side: i32,
    blocks: Vec<Block>,
    sky: Vec<u8>,
    lamp: Vec<u8>,
}

fn opaque(b: Block) -> bool {
    !matches!(
        b,
        AIR | WATER | LEAVES | GLASS | TORCH | ICE | FLOWER | FERN
    )
}

fn is_clear(b: Block) -> bool {
    matches!(b, WATER | GLASS | ICE)
}

impl Demo {
    /// `pieces`: bir kenardaki parça sayısı, çift.
    pub fn new(world: World, pieces: i32) -> Self {
        let side = pieces * 32;
        let count = (side * side * HEIGHT) as usize;
        let mut demo = Self {
            side,
            blocks: vec![AIR; count],
            sky: vec![0; count],
            lamp: vec![0; count],
        };
        match world {
            World::Overworld => demo.overworld(),
            World::Nether => demo.nether(),
            World::End => demo.end(),
        }
        demo.light();
        demo
    }

    fn at(&self, x: i32, y: i32, z: i32) -> Option<usize> {
        let half = self.side / 2;
        let (x, z) = (x + half, z + half);
        let inside = |n: i32, most: i32| (0..most).contains(&n);
        (inside(x, self.side) && inside(z, self.side) && inside(y, HEIGHT))
            .then(|| ((y * self.side + z) * self.side + x) as usize)
    }

    fn get(&self, x: i32, y: i32, z: i32) -> Block {
        self.at(x, y, z).map_or(AIR, |i| self.blocks[i])
    }

    fn set(&mut self, x: i32, y: i32, z: i32, b: Block) {
        if let Some(i) = self.at(x, y, z) {
            self.blocks[i] = b;
        }
    }

    pub fn top(&self, x: i32, z: i32) -> i32 {
        (0..HEIGHT)
            .rev()
            .find(|y| self.get(x, *y, z) != AIR)
            .unwrap_or(0)
    }

    fn each_column(&self) -> impl Iterator<Item = (i32, i32)> + use<> {
        let half = self.side / 2;
        (-half..half).flat_map(move |z| (-half..half).map(move |x| (x, z)))
    }

    fn overworld(&mut self) {
        for (x, z) in self.each_column() {
            let (p, q) = (x as f32, z as f32);
            let (h, north, home) = ground(p, q);
            let h = (h as i32).clamp(4, HEIGHT - 12);
            let rough = fbm(p * 0.05, q * 0.05, 3, 17);
            for y in 0..=h {
                let deep = h - y;
                let snowy = h as f32 + rough * 16.0 > 92.0;
                let b = if deep > 3 || (h > 78 && !snowy) {
                    STONE
                } else if snowy {
                    if deep == 0 { SNOW } else { STONE }
                } else if h <= SEA + 1 {
                    SAND
                } else if deep == 0 {
                    GRASS
                } else {
                    DIRT
                };
                // Mağaralar.
                let hole = y > 3
                    && deep > 4
                    && (noise(p * 0.06 + y as f32 * 0.09, q * 0.06, 301) - 0.5).abs() < 0.07
                    && (noise(q * 0.06 - y as f32 * 0.08, p * 0.06, 302) - 0.5).abs() < 0.10;
                self.set(x, y, z, if hole { AIR } else { b });
            }
            for y in h + 1..=SEA {
                let icy = y == SEA && north > 0.75;
                self.set(x, y, z, if icy { ICE } else { WATER });
            }
            if self.get(x, h, z) == GRASS && home > 0.3 {
                let luck = hash(x, z, 5);
                if luck > 0.985 {
                    self.set(x, h + 1, z, FLOWER);
                } else if luck > 0.90 && rough > 0.45 {
                    self.set(x, h + 1, z, FERN);
                }
            }
        }
        for (x, z) in self.each_column() {
            let wood = fbm(x as f32 * 0.02, z as f32 * 0.02, 2, 900);
            let away = ((x - 6).pow(2) + (z - 8).pow(2)) as f32;
            if hash(x, z, 77) > 1.0 - 0.028 * smooth(0.42, 0.62, wood) && away > 1400.0 {
                self.tree(x, z);
            }
        }
        for (x, z, w, d, two) in [
            (-14, -6, 8, 6, false),
            (6, -14, 7, 9, true),
            (22, 2, 9, 7, false),
            (-8, 16, 9, 7, true),
            (14, 20, 7, 7, false),
        ] {
            self.house(x, z, w, d, two);
        }
        for i in -26..34 {
            for w in 0..3 {
                self.path(i, 6 + w);
                self.path(1 + w, i);
            }
            if i % 9 == 0 {
                for (x, z) in [(i, 4), (-1, i + 3)] {
                    let y = self.top(x, z);
                    if self.get(x, y, z) == GRASS {
                        self.set(x, y + 1, z, LOG);
                        self.set(x, y + 2, z, LOG);
                        self.set(x, y + 3, z, LAMP);
                    }
                }
            }
        }
    }

    fn path(&mut self, x: i32, z: i32) {
        let y = self.top(x, z);
        if self.get(x, y, z) == GRASS && hash(x, z, 8) > 0.12 {
            self.set(x, y, z, PATH);
        }
    }

    fn tree(&mut self, x: i32, z: i32) {
        let y = self.top(x, z);
        if self.get(x, y, z) != GRASS || y > 80 {
            return;
        }
        let tall = 5 + (hash(x, z, 6) * 3.0) as i32;
        for dy in -3..=1 {
            let r: i32 = if dy < 0 { 2 } else { 1 };
            for i in -r..=r {
                for j in -r..=r {
                    let corner = i.abs() == r && j.abs() == r;
                    if !(corner && hash(x + i * 3, z + j * 5 + dy, 9) < 0.6 || corner && dy == 1) {
                        self.set(x + i, y + tall + dy, z + j, LEAVES);
                    }
                }
            }
        }
        for i in 1..tall {
            self.set(x, y + i, z, LOG);
        }
    }

    fn house(&mut self, x: i32, z: i32, w: i32, d: i32, two: bool) {
        let y = 57;
        let tall = if two { 8 } else { 5 };
        for i in 0..w {
            for j in 0..d {
                self.set(x + i, y, z + j, COBBLE);
                for k in 1..HEIGHT - y {
                    self.set(x + i, y + k, z + j, AIR);
                }
                let wall = i == 0 || j == 0 || i == w - 1 || j == d - 1;
                let post = (i == 0 || i == w - 1) && (j == 0 || j == d - 1);
                for k in 1..tall {
                    if wall {
                        let window = k % 4 == 2 && !post && (i + j) % 3 != 0;
                        let b = if post {
                            LOG
                        } else if window {
                            GLASS
                        } else if k == 1 {
                            COBBLE
                        } else {
                            PLANKS
                        };
                        self.set(x + i, y + k, z + j, b);
                    }
                }
            }
        }
        // Beşik çatı.
        for j in -1..=d {
            for k in 0..=(w / 2 + 1) {
                for i in [k - 1, w - k] {
                    if i < w && i >= -1 {
                        self.set(x + i, y + tall + k - 1, z + j, ROOF);
                    }
                }
                if j == 0 || j == d - 1 {
                    for i in k..w - k {
                        self.set(x + i, y + tall + k - 1, z + j, PLANKS);
                    }
                }
            }
        }
        let door = x + w / 2;
        self.set(door, y + 1, z + d - 1, AIR);
        self.set(door, y + 2, z + d - 1, AIR);
        self.set(x + 1, y + 1, z + 1, LAMP);
        self.set(x + w - 2, y + 1, z + d - 2, TORCH);
        self.set(door - 1, y + 1, z + d, TORCH);
        self.set(door + 1, y + 1, z + d, TORCH);
    }

    fn nether(&mut self) {
        for (x, z) in self.each_column() {
            let (p, q) = (x as f32, z as f32);
            let floor = 18.0 + fbm(p * 0.018, q * 0.018, 4, 5) * 38.0;
            let roof = 122.0 - fbm(p * 0.02, q * 0.02, 4, 6).powi(2) * 62.0;
            let pillar = smooth(0.62, 0.70, fbm(p * 0.03, q * 0.03, 2, 7)) * 50.0;
            for y in 0..HEIGHT {
                let f = y as f32;
                if f < floor + pillar || f > roof - pillar {
                    self.set(x, y, z, NETHERRACK);
                } else if y < 34 {
                    self.set(x, y, z, LAVA);
                }
            }
            if hash(x, z, 12) > 0.9975 {
                let y = (roof - pillar) as i32;
                for k in 0..4 {
                    for i in -1..=1 {
                        for j in -1..=1 {
                            if hash(x + i, z + j, 40 + k as u32) > 0.3 {
                                self.set(x + i, y - k, z + j, LAMP);
                            }
                        }
                    }
                }
            }
        }
    }

    fn end(&mut self) {
        for (x, z) in self.each_column() {
            let (p, q) = (x as f32, z as f32);
            let away = (p * p + q * q).sqrt() + fbm(p * 0.03, q * 0.03, 3, 5) * 40.0;
            let thick = (1.0 - smooth(70.0, 130.0, away)) * 26.0;
            if thick > 1.0 {
                let top = 58.0 + fbm(p * 0.03, q * 0.03, 3, 8) * 7.0;
                for y in (top - thick) as i32..top as i32 {
                    self.set(x, y, z, END);
                }
            }
        }
        for i in 0..8 {
            let turn = i as f32 * std::f32::consts::TAU / 8.0;
            let (x, z) = ((turn.cos() * 46.0) as i32, (turn.sin() * 46.0) as i32);
            let tall = 74 + i * 4;
            for a in -3_i32..=3 {
                for b in -3_i32..=3 {
                    if a * a + b * b < 11 {
                        for y in 40..tall {
                            self.set(x + a, y, z + b, PILLAR);
                        }
                    }
                }
            }
            self.set(x, tall, z, LAMP);
        }
        for k in 0..9 {
            self.set(0, 60 + k, 0, PURPLE);
        }
        self.set(0, 69, 0, LAMP);
    }

    fn light(&mut self) {
        let mut sky = VecDeque::new();
        let mut lamp = VecDeque::new();
        for (x, z) in self.each_column() {
            for y in (0..HEIGHT).rev() {
                let i = self.at(x, y, z).unwrap();
                if self.blocks[i] != AIR && self.blocks[i] != GLASS {
                    break;
                }
                self.sky[i] = 15;
            }
        }
        for (x, z) in self.each_column() {
            for y in 0..HEIGHT {
                let i = self.at(x, y, z).unwrap();
                if self.sky[i] == 15 {
                    let edge = [(1, 0), (-1, 0), (0, 1), (0, -1)]
                        .iter()
                        .any(|(a, b)| self.at(x + a, y, z + b).is_some_and(|j| self.sky[j] == 0));
                    if edge || y > 0 && self.sky[self.at(x, y - 1, z).unwrap()] == 0 {
                        sky.push_back((x, y, z));
                    }
                }
                let glow = match self.blocks[i] {
                    TORCH => 14,
                    LAMP | LAVA => 15,
                    _ => 0,
                };
                if glow > 0 {
                    self.lamp[i] = glow;
                    lamp.push_back((x, y, z));
                }
            }
        }
        for (mut queue, which) in [(sky, 0), (lamp, 1)] {
            while let Some((x, y, z)) = queue.pop_front() {
                let i = self.at(x, y, z).unwrap();
                let now = [self.sky[i], self.lamp[i]][which];
                for (a, b, c) in [
                    (1, 0, 0),
                    (-1, 0, 0),
                    (0, 1, 0),
                    (0, -1, 0),
                    (0, 0, 1),
                    (0, 0, -1),
                ] {
                    let Some(j) = self.at(x + a, y + b, z + c) else {
                        continue;
                    };
                    if opaque(self.blocks[j]) {
                        continue;
                    }
                    let loss = if matches!(self.blocks[j], WATER | LEAVES | ICE) {
                        2
                    } else {
                        1
                    };
                    let level = if which == 0 {
                        &mut self.sky
                    } else {
                        &mut self.lamp
                    };
                    let next = now.saturating_sub(loss);
                    if level[j] < next {
                        level[j] = next;
                        queue.push_back((x + a, y + b, z + c));
                    }
                }
            }
        }
    }

    fn levels(&self, x: i32, y: i32, z: i32) -> (u8, u8) {
        self.at(x, y, z)
            .map_or((15, 0), |i| (self.sky[i], self.lamp[i]))
    }

    /// Kenardaki parçaların adresleri dahil bütün parçalar.
    pub fn places(&self) -> Vec<(i32, i32)> {
        let half = self.side / 64;
        (-half..half)
            .flat_map(|x| (-half..half).map(move |z| (x, z)))
            .collect()
    }

    pub fn piece(&self, px: i32, pz: i32) -> Piece {
        let mut piece = Piece::default();
        for y in 0..HEIGHT {
            for z in 0..32 {
                for x in 0..32 {
                    let b = self.get(px * 32 + x, y, pz * 32 + z);
                    if b != AIR {
                        self.block(&mut piece, [px * 32 + x, y, pz * 32 + z], [x, y, z], b);
                    }
                }
            }
        }
        piece
    }

    fn block(&self, piece: &mut Piece, w: [i32; 3], l: [i32; 3], b: Block) {
        let tint = match b {
            GRASS | FERN => [126, 188, 84],
            LEAVES => [96, 164, 66],
            WATER => [63, 118, 228],
            _ => [255; 3],
        };
        if matches!(b, FLOWER | FERN) {
            let (sky, lamp) = self.levels(w[0], w[1], w[2]);
            for (a, c) in [([1, 1], [15, 15]), ([1, 15], [15, 1])] {
                let spots = [
                    [a[0], 16, a[1]],
                    [a[0], 0, a[1]],
                    [c[0], 0, c[1]],
                    [c[0], 16, c[1]],
                ];
                push(
                    &mut piece.solid,
                    l,
                    spots,
                    b,
                    tint,
                    6,
                    [3; 4],
                    [(sky, lamp); 4],
                );
            }
            return;
        }
        // Meşale ince bir çubuktur; suyun üstü biraz alçaktır.
        let (low, high) = match b {
            TORCH => ([7, 0, 7], [9, 10, 9]),
            WATER | LAVA if self.get(w[0], w[1] + 1, w[2]) != b => ([0; 3], [16, 14, 16]),
            _ => ([0; 3], [16; 3]),
        };
        for face in 0..6_usize {
            let axis = face / 2;
            let sign = if face % 2 == 1 { 1 } else { -1 };
            let mut n = w;
            n[axis] += sign;
            if self.at(n[0], n[1], n[2]).is_none() && face != 3 {
                continue;
            }
            let beside = self.get(n[0], n[1], n[2]);
            let hidden = opaque(beside) || beside == b && b != LEAVES && b != TORCH;
            if hidden && b != TORCH && !(face == 3 && high[1] < 16) {
                continue;
            }
            let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
            let mut spots = [[0; 3]; 4];
            let mut shade = [3_u8; 4];
            let mut light = [(0, 0); 4];
            for (i, (a, c)) in [(0, 0), (1, 0), (1, 1), (0, 1)].into_iter().enumerate() {
                let i = if sign > 0 { i } else { 3 - i };
                spots[i][axis] = if sign > 0 { high[axis] } else { low[axis] };
                spots[i][u] = [low[u], high[u]][a];
                spots[i][v] = [low[v], high[v]][c];
                let near = |da: i32, dc: i32| {
                    let mut p = if b == TORCH { w } else { n };
                    p[u] += da * (a as i32 * 2 - 1);
                    p[v] += dc * (c as i32 * 2 - 1);
                    p
                };
                let all = [near(0, 0), near(1, 0), near(0, 1), near(1, 1)];
                let solid = all.map(|p| opaque(self.get(p[0], p[1], p[2])));
                let dark = u8::from(solid[1]) + u8::from(solid[2]) + u8::from(solid[3]);
                shade[i] = if solid[1] && solid[2] { 0 } else { 3 - dark };
                let (mut sky, mut lamp, mut count) = (0_u32, 0_u32, 0);
                for (p, solid) in all.iter().zip(solid) {
                    if !solid {
                        let (s, l) = self.levels(p[0], p[1], p[2]);
                        sky += u32::from(s);
                        lamp += u32::from(l);
                        count += 1;
                    }
                }
                let of = |sum: u32| ((sum + count / 2) / count.max(1)) as u8;
                light[i] = (of(sky), of(lamp));
                if matches!(b, TORCH | LAMP | LAVA) {
                    light[i].1 = 15;
                    shade[i] = 3;
                }
            }
            let tile = match (b, face) {
                (GRASS, 2) => DIRT,
                (GRASS, 0 | 1 | 4 | 5) => GRASS_SIDE,
                (LOG, 2 | 3) => LOG_TOP,
                _ => b,
            };
            let tint = if tile == b { tint } else { [255; 3] };
            let list = if is_clear(b) {
                &mut piece.clear
            } else {
                &mut piece.solid
            };
            push(list, l, spots, tile, tint, face as u8, shade, light);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn push(
    list: &mut Vec<Vertex>,
    at: [i32; 3],
    spots: [[i32; 3]; 4],
    tile: u8,
    tint: [u8; 3],
    face: u8,
    shade: [u8; 4],
    light: [(u8, u8); 4],
) {
    let (left, top) = (i32::from(tile) % 16 * 16, i32::from(tile) / 16 * 16);
    // Köşegen, gölgesi benzer köşeler arasından geçsin; yoksa gölge kırık görünür.
    let turn = usize::from(shade[0] + shade[2] < shade[1] + shade[3]);
    for i in 0..4 {
        let i = (i + turn) % 4;
        let s = spots[i];
        let (u, v) = match face {
            0 | 1 => (s[2], 16 - s[1]),
            2 | 3 => (s[0], s[2]),
            _ => (s[0], 16 - s[1]),
        };
        list.push(Vertex {
            at: [0, 1, 2].map(|k| (at[k] * 16 + s[k]) as i16),
            uv: [(left + u) as u16, (top + v) as u16],
            tint,
            face: face | shade[i] << 3,
            light: light[i].0 << 4 | light[i].1,
            spare: 0,
        });
    }
}

/// 16×16 karelik kendi dokularımız.
pub fn atlas() -> RgbaImage {
    RgbaImage::from_fn(256, 256, |x, y| {
        let tile = (y / 16 * 16 + x / 16) as u8;
        let (i, j) = ((x % 16) as i32, (y % 16) as i32);
        let seed = 1000 + u32::from(tile);
        let speck = hash(i, j, seed);
        let soft = noise(i as f32 * 0.35, j as f32 * 0.35, seed);
        let shade = |c: [f32; 3], amount: f32| {
            let k = 1.0 + (speck * 0.6 + soft * 0.4 - 0.5) * amount;
            let of = |v: f32| (v * k).clamp(0.0, 255.0) as u8;
            Rgba([of(c[0]), of(c[1]), of(c[2]), 255])
        };
        let none = Rgba([0; 4]);
        let brick = |w: i32, h: i32| {
            let row = j / h;
            j % h == 0 || (i + row % 2 * w / 2) % w == 0
        };
        match tile {
            GRASS => shade([158.0, 160.0, 152.0], 0.30),
            DIRT => shade([134.0, 96.0, 67.0], 0.32),
            STONE => shade([126.0, 127.0, 130.0], 0.20),
            SAND => shade([219.0, 206.0, 160.0], 0.12),
            WATER => Rgba([190, 200, 215, 170]),
            LOG if i % 4 == 0 => shade([78.0, 58.0, 36.0], 0.2),
            LOG => shade([108.0, 84.0, 52.0], 0.2),
            LOG_TOP => {
                let ring = (i - 8).abs().max((j - 8).abs());
                shade(
                    if ring % 3 == 0 {
                        [140.0, 112.0, 68.0]
                    } else {
                        [176.0, 144.0, 90.0]
                    },
                    0.1,
                )
            }
            LEAVES if speck < 0.22 => none,
            LEAVES => shade([150.0, 156.0, 144.0], 0.50),
            PLANKS if j % 4 == 0 => shade([128.0, 100.0, 62.0], 0.1),
            PLANKS => shade([172.0, 138.0, 86.0], 0.12),
            COBBLE if brick(8, 4) => shade([88.0, 88.0, 92.0], 0.2),
            COBBLE => shade([134.0, 134.0, 138.0], 0.25),
            GLASS if i == 0 || j == 0 || i == 15 || j == 15 => Rgba([214, 236, 240, 235]),
            GLASS => Rgba([210, 236, 244, 34]),
            TORCH if j < 10 => shade([255.0, 214.0, 120.0], 0.1),
            TORCH => shade([128.0, 96.0, 56.0], 0.1),
            LAMP => shade([250.0, 206.0, 128.0], 0.22),
            SNOW => shade([244.0, 248.0, 252.0], 0.05),
            ICE => Rgba([150, 190, 245, 170]),
            FLOWER if j < 8 && (i - 8).abs() + (j - 5).abs() < 4 => shade([226.0, 62.0, 58.0], 0.2),
            FLOWER if (i == 7 || i == 8) && j >= 8 => shade([70.0, 130.0, 50.0], 0.2),
            FERN if j as f32 > 15.0 * hash(i, 0, 55) && i % 2 == 0 => {
                shade([176.0, 186.0, 160.0], 0.4)
            }
            FLOWER | FERN => none,
            ROOF if brick(8, 4) => shade([112.0, 46.0, 36.0], 0.1),
            ROOF => shade([156.0, 70.0, 52.0], 0.15),
            NETHERRACK => shade([112.0, 48.0, 46.0], 0.42),
            LAVA => shade([252.0, 126.0, 30.0], 0.5),
            END => shade([220.0, 222.0, 164.0], 0.14),
            PILLAR => shade([34.0, 24.0, 50.0], 0.5),
            PURPLE => shade([170.0, 124.0, 170.0], 0.15),
            PATH => shade([160.0, 132.0, 78.0], 0.16),
            GRASS_SIDE if j < 3 || j == 3 && speck > 0.45 => shade([82.0, 122.0, 52.0], 0.25),
            GRASS_SIDE => shade([134.0, 96.0, 67.0], 0.32),
            _ => Rgba([255, 0, 255, 255]),
        }
    })
}
