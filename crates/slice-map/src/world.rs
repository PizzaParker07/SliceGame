//! Sahte dünya: gerçek `.map` dosyası ve sunucu eklentisi gelene kadar haritayı besler.

use std::collections::VecDeque;

use glam::{Vec2, Vec3};

use crate::{Instance, Shape};

/// Haritanın yarı kenarı. 1 birim = 10 m, yani harita 4 km.
pub const HALF: f32 = 200.0;

/// Küçük, tekrarlanabilir rastgele sayı üreteci.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    pub fn unit(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }
    pub fn range(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.unit()
    }
    pub fn below(&mut self, n: usize) -> usize {
        ((self.unit() * n as f32) as usize).min(n - 1)
    }
}

fn hash(x: i32, y: i32, seed: u32) -> f32 {
    let mut h = seed
        .wrapping_add((x as u32).wrapping_mul(0x8DA6_B343))
        .wrapping_add((y as u32).wrapping_mul(0xD816_3841));
    h = (h ^ (h >> 13)).wrapping_mul(0x5BD1_E995);
    h ^= h >> 15;
    (h & 0xFFFF) as f32 / 65535.0
}

fn noise(p: Vec2, seed: u32) -> f32 {
    let cell = p.floor();
    let f = p - cell;
    let u = f * f * (Vec2::splat(3.0) - 2.0 * f);
    let (x, y) = (cell.x as i32, cell.y as i32);
    let top = hash(x, y, seed) + (hash(x + 1, y, seed) - hash(x, y, seed)) * u.x;
    let low = hash(x, y + 1, seed) + (hash(x + 1, y + 1, seed) - hash(x, y + 1, seed)) * u.x;
    top + (low - top) * u.y
}

fn fbm(p: Vec2, octaves: u32, seed: u32) -> f32 {
    let (mut sum, mut amp, mut freq, mut total) = (0.0, 1.0, 1.0, 0.0);
    for i in 0..octaves {
        sum += noise(p * freq, seed + i) * amp;
        total += amp;
        amp *= 0.5;
        freq *= 2.03;
    }
    sum / total
}

fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Bir adanın biçimi. Aynı değerler hep aynı adayı verir.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Terrain {
    pub seed: u32,
    /// Eksi değerler karı güneye, artı değerler çölü kuzeye yayar.
    pub climate: f32,
}

impl Default for Terrain {
    fn default() -> Self {
        Self {
            seed: 0,
            climate: 0.0,
        }
    }
}

fn rgb(hex: u32) -> Vec3 {
    let c = |s: u32| (((hex >> s) & 255) as f32 / 255.0).powf(2.2);
    Vec3::new(c(16), c(8), c(0))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Biome {
    Arctic,
    Temperate,
    Desert,
}

/// Oyundaki gibi kare adı: soldan sağa harf, yukarıdan aşağı sayı.
pub fn grid_name(pos: Vec3) -> String {
    let cell = |v: f32| (((v + HALF) / (2.0 * HALF) * 26.0) as i32).clamp(0, 25);
    format!("{}{}", (b'A' + cell(pos.x) as u8) as char, cell(pos.z))
}

impl Terrain {
    fn fbm(&self, p: Vec2, octaves: u32, layer: u32) -> f32 {
        fbm(p, octaves, layer + self.seed * 1009)
    }

    /// Deniz seviyesi 0. Kuzey (−z) karlı dağlar, güney çöl.
    pub fn height(&self, p: Vec2) -> f32 {
        let warp =
            Vec2::new(self.fbm(p * 0.012, 3, 11), self.fbm(p * 0.012, 3, 29)) - Vec2::splat(0.5);
        let shore = ((p + warp * 90.0) / HALF).length();
        let land = 1.0 - smooth(0.60, 0.93, shore);
        let hills = self.fbm(p * 0.016, 4, 3);
        let ridge = 1.0 - (self.fbm(p * 0.0115 + warp, 3, 71) * 2.0 - 1.0).abs();
        let north = smooth(40.0, -120.0, p.y);
        let mountain = ridge.powi(4) * (0.12 + 0.88 * north) * 38.0;
        let river = smooth(0.0, 0.035, (self.fbm(p * 0.0085, 3, 131) - 0.5).abs());
        let ground = 2.2 + hills * 9.0 + mountain;
        let h = land * ground * (0.12 + 0.88 * river) - (1.0 - land) * 9.0;
        h - (1.0 - river) * land * 2.6
    }

    /// Işının araziye ya da denize ilk değdiği yer.
    pub fn pick(&self, origin: Vec3, dir: Vec3) -> Option<Vec3> {
        let surface = |p: Vec3| self.height(Vec2::new(p.x, p.z)).max(0.0);
        let (mut t, step) = (0.0, 0.8);
        while t < 1400.0 {
            let p = origin + dir * t;
            if p.y <= surface(p) {
                let inside = p.x.abs() < HALF && p.z.abs() < HALF;
                return inside.then(|| Vec3::new(p.x, surface(p), p.z));
            }
            t += step + (p.y - 50.0).max(0.0) * 0.5;
        }
        None
    }

    fn slope(&self, p: Vec2) -> f32 {
        let e = 0.8;
        let dx = self.height(p + Vec2::X * e) - self.height(p - Vec2::X * e);
        let dz = self.height(p + Vec2::Y * e) - self.height(p - Vec2::Y * e);
        Vec2::new(dx, dz).length() / (2.0 * e)
    }

    pub fn biome(&self, p: Vec2) -> Biome {
        let line = p.y + self.climate + (self.fbm(p * 0.02, 3, 53) - 0.5) * 70.0;
        if line < -72.0 {
            Biome::Arctic
        } else if line > 88.0 {
            Biome::Desert
        } else {
            Biome::Temperate
        }
    }

    fn ground_color(&self, p: Vec2, h: f32, steep: f32) -> Vec3 {
        let speck = 0.90 + 0.20 * hash((p.x * 3.0) as i32, (p.y * 3.0) as i32, 5);
        let base = if h < -0.4 {
            rgb(0x9C9A78).lerp(rgb(0x1E4A55), smooth(-0.4, -5.0, h))
        } else if h < 0.9 {
            rgb(0xC9B88D)
        } else {
            let flat = match self.biome(p) {
                Biome::Arctic => rgb(0xDDE4E8),
                Biome::Temperate => rgb(0x62773F).lerp(rgb(0x7D8549), self.fbm(p * 0.05, 3, 91)),
                Biome::Desert => rgb(0xC09A6B),
            };
            let rock = match self.biome(p) {
                Biome::Arctic => rgb(0x7C828A),
                Biome::Temperate => rgb(0x7A7468),
                Biome::Desert => rgb(0xA8744E),
            };
            let mut c = flat.lerp(rock, smooth(0.55, 1.0, steep));
            c = c.lerp(
                rgb(0xF2F6F8),
                smooth(27.0, 33.0, h) * (1.0 - smooth(0.9, 1.5, steep)),
            );
            c
        };
        base * speck
    }

    /// Üçgen başına düz renkli arazi: (konum, normal, renk).
    pub fn mesh(&self, cells: usize) -> Vec<[Vec3; 3]> {
        let step = 2.0 * HALF * 1.12 / cells as f32;
        let at = |i: usize, j: usize| {
            let p = Vec2::new(i as f32, j as f32) * step - Vec2::splat(HALF * 1.12);
            Vec3::new(p.x, self.height(p), p.y)
        };
        let row = |j: usize| (0..=cells).map(|i| at(i, j)).collect::<Vec<_>>();
        let mut out = Vec::with_capacity(cells * cells * 6);
        let mut near = row(0);
        for j in 0..cells {
            let far = row(j + 1);
            for i in 0..cells {
                let (a, b, c, d) = (near[i], near[i + 1], far[i], far[i + 1]);
                let tris = if (i + j) % 2 == 0 {
                    [[a, c, d], [a, d, b]]
                } else {
                    [[a, c, b], [b, c, d]]
                };
                for tri in tris {
                    let n = (tri[1] - tri[0]).cross(tri[2] - tri[0]).normalize();
                    let mid = (tri[0] + tri[1] + tri[2]) / 3.0;
                    let steep = (1.0 - n.y * n.y).sqrt() / n.y.max(0.05);
                    let color = self.ground_color(Vec2::new(mid.x, mid.z), mid.y, steep);
                    out.extend(tri.map(|p| [p, n, color]));
                }
            }
            near = far;
        }
        out
    }
}

pub struct Monument {
    pub name: &'static str,
    pub pos: Vec3,
}

pub struct Base {
    pub owner: &'static str,
    pub pos: Vec3,
}

#[derive(Clone)]
pub struct Player {
    pub name: &'static str,
    pub pos: Vec3,
    pub heading: f32,
    pub online: bool,
    /// Son bir dakikada geçtiği yerler, eskiden yeniye.
    pub trail: VecDeque<Vec3>,
    goal: Vec2,
    speed: f32,
}

pub struct World {
    pub terrain: Terrain,
    pub statics: Vec<Instance>,
    /// `statics` içinde üslerin başladığı yer; üs katmanı kapanınca buradan kesilir.
    pub bases_from: usize,
    pub monuments: Vec<Monument>,
    pub bases: Vec<Base>,
    pub players: Vec<Player>,
    rng: Rng,
}

fn dry_spot(land: &Terrain, rng: &mut Rng, min: f32, max: f32, max_slope: f32) -> Vec2 {
    let mut p = Vec2::ZERO;
    for _ in 0..400 {
        p = Vec2::new(rng.range(-150.0, 150.0), rng.range(-150.0, 150.0));
        let h = land.height(p);
        if h > min && h < max && land.slope(p) < max_slope {
            break;
        }
    }
    p
}

/// Çevresindeki yükseklik farkı; anıtlar düz yere kurulsun diye.
fn roughness(land: &Terrain, p: Vec2, r: f32) -> f32 {
    let around = (0..12).map(|i| {
        let a = i as f32 * std::f32::consts::TAU / 12.0;
        land.height(p + Vec2::new(a.cos(), a.sin()) * r)
    });
    let (low, high) = around.fold((f32::MAX, f32::MIN), |(l, h), v| (l.min(v), h.max(v)));
    // Suya taşan yer de olmaz.
    if low < 0.5 { f32::MAX } else { high - low }
}

fn ground(land: &Terrain, p: Vec2) -> Vec3 {
    Vec3::new(p.x, land.height(p), p.y)
}

struct Builder {
    out: Vec<Instance>,
    origin: Vec3,
    yaw: f32,
}

impl Builder {
    fn add(&mut self, shape: Shape, at: [f32; 3], scale: [f32; 3], color: u32, turn: f32) {
        let (s, c) = self.yaw.sin_cos();
        let p = Vec3::from(at);
        let world = self.origin + Vec3::new(c * p.x + s * p.z, p.y, -s * p.x + c * p.z);
        self.out.push(Instance::new(
            shape,
            world,
            self.yaw + turn,
            scale.into(),
            rgb(color),
        ));
    }
    fn at(&mut self, origin: Vec3, yaw: f32) {
        self.origin = origin;
        self.yaw = yaw;
    }
}

fn monuments(land: &Terrain, b: &mut Builder, rng: &mut Rng) -> Vec<Monument> {
    use Shape::*;
    let mut list: Vec<Monument> = Vec::new();
    let mut place = |rng: &mut Rng, name, min: f32, max: f32| {
        // Rastgele adaylar arasından diğerlerine uzak ve en düz olanı.
        let mut best = (f32::MAX, dry_spot(land, rng, min, max, 0.35));
        for _ in 0..160 {
            let p = dry_spot(land, rng, min, max, 0.35);
            let clear = list
                .iter()
                .all(|m: &Monument| Vec2::new(m.pos.x, m.pos.z).distance(p) > 52.0);
            // Fener kıyıda durur, düzlük aranmaz.
            let rough = if max < 3.0 {
                0.0
            } else {
                roughness(land, p, 13.0)
            };
            if clear && rough < best.0 {
                best = (rough, p);
            }
        }
        let best = best.1;
        let pos = ground(land, best);
        list.push(Monument { name, pos });
        pos
    };
    const CONCRETE: u32 = 0xA9A69C;
    const DARK: u32 = 0x5D5F60;
    const RUST: u32 = 0xA65A3A;

    // Fırlatma Alanı: rampa, roket ve hangar.
    b.at(place(rng, "Fırlatma Alanı", 1.5, 9.0), 0.5);
    b.add(Cube, [0.0, 0.1, 0.0], [26.0, 1.6, 18.0], CONCRETE, 0.0);
    b.add(Cube, [-6.0, 4.6, 0.0], [8.0, 8.0, 11.0], 0xC9C5B8, 0.0);
    b.add(Cube, [-6.0, 9.0, 0.0], [8.6, 0.8, 11.6], DARK, 0.0);
    b.add(Cylinder, [6.0, 8.6, 0.0], [2.0, 15.0, 2.0], 0xE8E4DA, 0.0);
    b.add(Cone, [6.0, 17.7, 0.0], [2.0, 3.4, 2.0], RUST, 0.0);
    for i in 0..3 {
        let a = i as f32 * 2.09;
        b.add(
            Cube,
            [6.0 + a.cos() * 1.5, 2.2, a.sin() * 1.5],
            [1.6, 2.6, 0.25],
            RUST,
            -a,
        );
    }
    b.add(Cube, [9.4, 8.0, 0.0], [1.1, 14.6, 1.1], RUST, 0.0);
    b.add(Cube, [8.2, 13.0, 0.0], [2.4, 0.4, 0.8], DARK, 0.0);

    // Kubbe: büyük küre depo.
    b.at(place(rng, "Kubbe", 1.5, 12.0), 0.2);
    b.add(Cylinder, [0.0, 0.2, 0.0], [15.0, 1.2, 15.0], CONCRETE, 0.0);
    b.add(Sphere, [0.0, 6.6, 0.0], [12.5, 12.5, 12.5], 0xB9B2A4, 0.0);
    for i in 0..10 {
        let a = i as f32 * 0.628;
        b.add(
            Cube,
            [a.cos() * 6.4, 3.0, a.sin() * 6.4],
            [0.45, 6.0, 0.45],
            RUST,
            -a,
        );
    }

    // Enerji Santrali: soğutma kuleleri.
    b.at(place(rng, "Enerji Santrali", 1.5, 12.0), -0.4);
    b.add(Cube, [0.0, 0.1, 0.0], [24.0, 1.2, 16.0], CONCRETE, 0.0);
    for x in [-6.5, 2.0] {
        b.add(Tower, [x, 5.6, 2.0], [7.2, 11.0, 7.2], 0xCDC8BB, 0.0);
    }
    b.add(Cube, [8.5, 2.6, -2.0], [5.0, 4.4, 8.0], 0x8E9A96, 0.0);
    b.add(Cube, [-2.0, 1.8, -5.5], [11.0, 2.6, 3.4], RUST, 0.0);

    // Hava Üssü: pist, kule ve hangarlar.
    b.at(place(rng, "Hava Üssü", 1.5, 9.0), 1.1);
    b.add(Cube, [0.0, 0.1, 0.0], [34.0, 1.2, 6.0], DARK, 0.0);
    for i in 0..8 {
        b.add(
            Cube,
            [-14.0 + i as f32 * 4.0, 0.75, 0.0],
            [1.8, 0.06, 0.3],
            0xE8E4DA,
            0.0,
        );
    }
    for x in [-9.0, -1.5, 6.0] {
        b.add(Cylinder, [x, 0.9, 6.6], [6.0, 5.6, 5.2], 0x9FA59B, 0.0);
    }
    b.add(Cube, [13.0, 4.0, 5.5], [1.8, 8.0, 1.8], CONCRETE, 0.0);
    b.add(Cube, [13.0, 8.6, 5.5], [3.2, 1.6, 3.2], 0x5E8C92, 0.0);

    // Karakol: güvenli bölge.
    b.at(place(rng, "Karakol", 1.5, 12.0), 0.9);
    b.add(Cube, [0.0, 0.1, 0.0], [13.0, 1.0, 13.0], CONCRETE, 0.0);
    for (x, z, w, d) in [
        (0.0, 6.2, 13.0, 0.6),
        (0.0, -6.2, 13.0, 0.6),
        (6.2, 0.0, 0.6, 13.0),
        (-6.2, 0.0, 0.6, 7.0),
    ] {
        b.add(Cube, [x, 1.8, z], [w, 2.6, d], RUST, 0.0);
    }
    for (x, z) in [(-3.0, 2.5), (2.6, 3.0), (2.8, -2.8)] {
        b.add(Cube, [x, 1.8, z], [3.2, 2.6, 3.0], 0xD8B26A, 0.0);
        b.add(Prism, [x, 3.7, z], [3.8, 1.4, 3.6], DARK, 0.0);
    }

    // Deniz feneri: kıyıya yakın.
    b.at(place(rng, "Deniz Feneri", 0.6, 2.2), 0.0);
    b.add(Cylinder, [0.0, 0.8, 0.0], [5.0, 1.6, 5.0], 0x8A857A, 0.0);
    b.add(Tower, [0.0, 6.4, 0.0], [2.8, 11.0, 2.8], 0xEDE8DC, 0.0);
    b.add(Cylinder, [0.0, 12.4, 0.0], [2.0, 1.4, 2.0], 0xF2C14E, 0.0);
    b.add(Cone, [0.0, 13.8, 0.0], [2.6, 1.6, 2.6], RUST, 0.0);
    list
}

fn base(b: &mut Builder, rng: &mut Rng, pos: Vec3) {
    use Shape::*;
    let wall = [0x9B9488, 0x9B9488, 0x7E5F45, 0x6F7F86, 0x4D5357][rng.below(5)];
    let roof = if wall == 0x7E5F45 { 0x5E4633 } else { 0x6E685E };
    let (w, d, floors) = (1 + rng.below(3), 1 + rng.below(3), 1 + rng.below(4));
    let cell = 1.5;
    b.at(pos + Vec3::Y * 0.1, rng.range(0.0, std::f32::consts::TAU));
    let left = |n: usize| -(n as f32) * cell * 0.5;
    for floor in 0..floors {
        // Üst katlar biraz daralır.
        let (fw, fd) = if floor >= 2 {
            (w.max(2) - 1, d.max(2) - 1)
        } else {
            (w, d)
        };
        let y = floor as f32 * 1.35;
        for i in 0..fw {
            for j in 0..fd {
                let x = left(fw) + (i as f32 + 0.5) * cell;
                let z = left(fd) + (j as f32 + 0.5) * cell;
                b.add(Cube, [x, y, z], [cell * 0.98, 0.22, cell * 0.98], roof, 0.0);
                b.add(
                    Cube,
                    [x, y + 0.68, left(fd)],
                    [cell * 0.96, 1.2, 0.14],
                    wall,
                    0.0,
                );
                b.add(
                    Cube,
                    [x, y + 0.68, -left(fd)],
                    [cell * 0.96, 1.2, 0.14],
                    wall,
                    0.0,
                );
                b.add(
                    Cube,
                    [left(fw), y + 0.68, z],
                    [0.14, 1.2, cell * 0.96],
                    wall,
                    0.0,
                );
                b.add(
                    Cube,
                    [-left(fw), y + 0.68, z],
                    [0.14, 1.2, cell * 0.96],
                    wall,
                    0.0,
                );
            }
        }
        if floor + 1 == floors {
            let size = [fw as f32 * cell + 0.2, 0.2, fd as f32 * cell + 0.2];
            b.add(Cube, [0.0, y + 1.38, 0.0], size, roof, 0.0);
        }
    }
    // Yüksek dış duvarlar.
    if rng.unit() > 0.55 {
        let r = 3.6 + w.max(d) as f32 * 0.8;
        let n = 14;
        for i in 1..n {
            let a = i as f32 / n as f32 * std::f32::consts::TAU;
            b.add(
                Cube,
                [a.cos() * r, 0.6, a.sin() * r],
                [0.25, 2.2, r * 0.44],
                0x8C8579,
                -a,
            );
        }
    }
}

impl World {
    pub fn demo(land: Terrain, names: &[&'static str], extra_parts: usize) -> Self {
        let mut rng = Rng::new(20261229 + land.seed as u64);
        let land = &land;
        let mut b = Builder {
            out: Vec::new(),
            origin: Vec3::ZERO,
            yaw: 0.0,
        };
        let monuments = monuments(land, &mut b, &mut rng);
        let clear = |p: Vec2, r: f32| {
            monuments
                .iter()
                .all(|m| Vec2::new(m.pos.x, m.pos.z).distance(p) > r)
        };

        let owners = [
            "Demir Klan",
            "Kaya",
            "Kuzey 6",
            "Solo",
            "Turuncu",
            "Gece Vardiyası",
        ];
        let mut bases: Vec<Base> = Vec::new();
        while bases.len() < 74 {
            let p = dry_spot(land, &mut rng, 1.4, 20.0, 0.38);
            if clear(p, 24.0)
                && bases
                    .iter()
                    .all(|o| Vec2::new(o.pos.x, o.pos.z).distance(p) > 13.0)
            {
                bases.push(Base {
                    owner: owners[bases.len() % owners.len()],
                    pos: ground(land, p),
                });
            }
        }

        // Ağaç, kaktüs ve kayalar.
        for _ in 0..9000 {
            let p = Vec2::new(rng.range(-185.0, 185.0), rng.range(-185.0, 185.0));
            let h = land.height(p);
            let built = bases
                .iter()
                .any(|o| Vec2::new(o.pos.x, o.pos.z).distance(p) < 7.0);
            if h < 1.3 || h > 26.0 || land.slope(p) > 0.75 || built || !clear(p, 17.0) {
                continue;
            }
            let grove = land.fbm(p * 0.045, 3, 211);
            let size = rng.range(0.75, 1.35);
            b.at(ground(land, p), rng.range(0.0, std::f32::consts::TAU));
            match land.biome(p) {
                Biome::Desert if rng.unit() > 0.93 => {
                    b.add(
                        Shape::Cylinder,
                        [0.0, 0.9, 0.0],
                        [0.4, 1.9 * size, 0.4],
                        0x5F7F4C,
                        0.0,
                    );
                    b.add(
                        Shape::Cube,
                        [0.4, 1.1, 0.0],
                        [0.7, 0.25, 0.25],
                        0x5F7F4C,
                        0.0,
                    );
                }
                Biome::Desert if rng.unit() > 0.9 => {
                    b.add(
                        Shape::Sphere,
                        [0.0, 0.3, 0.0],
                        [size * 1.9, size * 1.2, size * 1.5],
                        0xA8744E,
                        0.0,
                    );
                }
                Biome::Desert => {}
                kind if grove > 0.50 => {
                    let leaf = if kind == Biome::Arctic {
                        [0x8FA7A6, 0xC9D8DA][rng.below(2)]
                    } else {
                        [0x3F6B3A, 0x4E7A3C, 0x5F8440][rng.below(3)]
                    };
                    b.add(
                        Shape::Cylinder,
                        [0.0, 0.4, 0.0],
                        [0.24, 1.0, 0.24],
                        0x5E4633,
                        0.0,
                    );
                    b.add(
                        Shape::Cone,
                        [0.0, 1.7 * size, 0.0],
                        [1.9 * size, 2.4 * size, 1.9 * size],
                        leaf,
                        0.0,
                    );
                    b.add(
                        Shape::Cone,
                        [0.0, 2.9 * size, 0.0],
                        [1.3 * size, 1.9 * size, 1.3 * size],
                        leaf,
                        0.5,
                    );
                }
                _ if rng.unit() > 0.9 => {
                    b.add(
                        Shape::Sphere,
                        [0.0, 0.2, 0.0],
                        [size * 1.7, size * 1.1, size * 1.4],
                        0x7A7468,
                        0.0,
                    );
                }
                _ => {}
            }
        }

        let bases_from = b.out.len();
        for base_info in &bases {
            base(&mut b, &mut rng, base_info.pos);
        }
        // Performans denemesi için ek yapı parçaları.
        let target = b.out.len() + extra_parts;
        while b.out.len() < target {
            let p = dry_spot(land, &mut rng, 1.2, 24.0, 0.6);
            base(&mut b, &mut rng, ground(land, p));
        }

        let players = names
            .iter()
            .map(|name| {
                let p = dry_spot(land, &mut rng, 1.0, 18.0, 0.5);
                Player {
                    name,
                    pos: ground(land, p),
                    heading: 0.0,
                    online: true,
                    trail: VecDeque::new(),
                    goal: dry_spot(land, &mut rng, 1.0, 18.0, 0.5),
                    speed: rng.range(0.5, 1.1),
                }
            })
            .collect();
        let mut world = Self {
            terrain: *land,
            statics: b.out,
            bases_from,
            monuments,
            bases,
            players,
            rng,
        };
        // İzler açılışta boş görünmesin.
        for _ in 0..400 {
            world.step(0.25);
        }
        world
    }

    /// Oyuncuları `dt` saniye yürütür. Suya girecek olan yeni hedef seçer.
    pub fn step(&mut self, dt: f32) {
        let land = &self.terrain;
        for player in &mut self.players {
            if !player.online {
                continue;
            }
            let at = Vec2::new(player.pos.x, player.pos.z);
            let way = player.goal - at;
            let next = at + way.normalize_or_zero() * player.speed * dt;
            if way.length() < 1.0 || land.height(next) < 0.2 {
                let near = Vec2::new(self.rng.range(-25.0, 25.0), self.rng.range(-25.0, 25.0));
                player.goal = at + near;
                continue;
            }
            player.heading = way.x.atan2(way.y);
            player.pos = ground(land, next);
            if player
                .trail
                .back()
                .is_none_or(|last| last.distance(player.pos) > 0.9)
            {
                player.trail.push_back(player.pos);
                if player.trail.len() > 80 {
                    player.trail.pop_front();
                }
            }
        }
    }

    /// Oyuncular `color` ile, seçili olan beyaz parlar.
    pub fn player_instances(
        &self,
        selected: Option<usize>,
        distance: f32,
        color: Vec3,
    ) -> Vec<Instance> {
        // Uzaktan da seçilsinler diye mesafeyle büyürler.
        let size = (distance / 190.0).clamp(0.45, 1.2);
        let mut out = Vec::with_capacity(self.players.len() * 2);
        for (i, p) in self.players.iter().enumerate().filter(|(_, p)| p.online) {
            let color = if selected == Some(i) {
                Vec3::splat(1.25)
            } else {
                color
            };
            let grow = if selected == Some(i) { 1.45 } else { 1.0 } * size;
            let mut add = |shape, y: f32, s: Vec3| {
                let mut instance = Instance::new(
                    shape,
                    p.pos + Vec3::Y * y * grow,
                    p.heading,
                    s * grow,
                    color,
                );
                instance.scale_glow[3] = 1.0;
                out.push(instance);
            };
            add(Shape::Cone, 1.0, Vec3::new(1.5, 2.2, 1.5));
            add(Shape::Sphere, 2.35, Vec3::splat(1.15));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn island_is_surrounded_by_water() {
        for i in 0..64 {
            let t = i as f32 / 64.0 * std::f32::consts::TAU;
            let edge = Vec2::new(t.cos(), t.sin()) * HALF * 1.12;
            assert!(
                Terrain::default().height(edge) < 0.0,
                "kenar suyun üstünde: {edge}"
            );
        }
    }

    #[test]
    fn picking_straight_down_hits_the_ground_below() {
        let hit = Terrain::default()
            .pick(Vec3::new(10.0, 200.0, 5.0), Vec3::NEG_Y)
            .unwrap();
        assert_eq!((hit.x, hit.z), (10.0, 5.0));
        assert!(
            Terrain::default()
                .pick(Vec3::new(0.0, 100.0, 0.0), Vec3::Y)
                .is_none()
        );
    }

    #[test]
    fn grid_names_match_the_corners() {
        assert_eq!(grid_name(Vec3::new(-HALF, 0.0, -HALF)), "A0");
        assert_eq!(grid_name(Vec3::new(HALF, 0.0, HALF)), "Z25");
    }

    #[test]
    fn players_stay_on_land() {
        let mut world = World::demo(Terrain::default(), &["a", "b", "c", "d"], 0);
        for _ in 0..2000 {
            world.step(0.1);
        }
        for p in &world.players {
            assert!(p.pos.y >= 0.0, "{} suda: {}", p.name, p.pos);
        }
    }

    #[test]
    fn other_seeds_are_islands_too() {
        for seed in 1..6 {
            let land = Terrain { seed, climate: 0.0 };
            assert!(land.height(Vec2::new(HALF * 1.1, 0.0)) < 0.0);
            assert_eq!(World::demo(land, &["a"], 0).monuments.len(), 6);
        }
    }

    #[test]
    fn same_seed_gives_the_same_world() {
        let (a, b) = (
            World::demo(Terrain::default(), &["a"], 0),
            World::demo(Terrain::default(), &["a"], 0),
        );
        assert_eq!(a.statics.len(), b.statics.len());
        assert_eq!(a.players[0].pos, b.players[0].pos);
        assert_eq!(a.monuments.len(), 6);
    }
}
