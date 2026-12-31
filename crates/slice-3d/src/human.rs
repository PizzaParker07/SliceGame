//! Rust oyuncusu: insan oranlarında, yumuşak hatlı kendi gövdemiz. Oyunun modeli değildir; biçimi
//! burada uzaklık işlevlerinden bir kez örülür, rengi ve ayrıntısı gölgelendiricide boyanır.
//!
//! Ölçü metredir, kişi +z'ye bakar, sağı -x'tedir. Kollar örülürken yandan biraz açıktır
//! (gövdeye yapışmasınlar), duruşu `human_pose.wgsl` verir.

use glam::{Vec3, vec3};

use crate::people::Corner;

/// Üstündekiler. Renkler sRGB.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wear {
    pub skin: [u8; 3],
    pub hair: [u8; 3],
    pub top: [u8; 3],
    pub legs: [u8; 3],
    /// Başlık ya da maske.
    pub head: [u8; 3],
    pub boots: [u8; 3],
    pub pack: [u8; 3],
    /// Göğüs zırhı ve dizlik.
    pub plate: [u8; 3],
    /// Aşağıdaki sabitlerin toplamı.
    pub gear: u32,
}

impl Wear {
    pub const HAIR: u32 = 1;
    pub const HELMET: u32 = 1 << 1;
    pub const MASK: u32 = 1 << 2;
    pub const PACK: u32 = 1 << 3;
    /// Göğüs zırhı.
    pub const PLATE: u32 = 1 << 4;
    /// Başı da örten tulum.
    pub const HOOD: u32 = 1 << 5;
    pub const BEARD: u32 = 1 << 6;
    pub const GLOVES: u32 = 1 << 7;
    pub const SHORT_SLEEVES: u32 = 1 << 8;
    pub const BARE_TOP: u32 = 1 << 9;
    pub const BARE_LEGS: u32 = 1 << 10;
    pub const BAREFOOT: u32 = 1 << 11;
    /// Dizlik ve kalça zırhı.
    pub const KILT: u32 = 1 << 12;

    pub(crate) fn row(&self) -> [[u32; 4]; 2] {
        let hex = |[r, g, b]: [u8; 3]| u32::from_be_bytes([0, r, g, b]);
        // Zırhın rengi öteki üçünün boş baytlarında gider.
        let [r, g, b] = self.plate.map(|c| u32::from(c) << 24);
        [
            [self.skin, self.hair, self.top, self.legs].map(hex),
            [
                hex(self.head) | r,
                hex(self.boots) | g,
                hex(self.pack) | b,
                self.gear,
            ],
        ]
    }
}

/// Eklemler; `human_pose.wgsl`'dekilerle aynı olmalı.
const SHOULDER: Vec3 = vec3(0.176, 1.412, -0.008);
const ELBOW: Vec3 = vec3(0.301, 1.157, -0.008);
const WRIST: Vec3 = vec3(0.399, 0.927, 0.015);
const HIP: Vec3 = vec3(0.090, 0.930, 0.0);
const KNEE: Vec3 = vec3(0.112, 0.500, 0.012);
const ANKLE: Vec3 = vec3(0.122, 0.090, -0.018);

const PELVIS: u32 = 0;
const CHEST: u32 = 1;
const HEAD: u32 = 2;
/// Sağ taraf; sol taraf iki fazlası.
const ARM: u32 = 3;
const LEG: u32 = 7;

/// Numarası, uzaklık işlevi, sardığı kutu ve örgünün sıklığı.
type Part = (u32, fn(Vec3) -> f32, [Vec3; 2], f32);

/// Parça numaraları; ilki her zaman görünür, gerisi `Wear::gear`'e bağlıdır.
const BODY: u32 = 0;
const PARTS: [Part; 10] = [
    (
        BODY,
        torso_and_limbs,
        [vec3(-0.47, -0.02, -0.20), vec3(0.47, 1.60, 0.24)],
        0.0190,
    ),
    (
        BODY,
        hand,
        [vec3(0.34, 0.74, -0.04), vec3(0.54, 1.00, 0.12)],
        0.0085,
    ),
    (
        BODY,
        hand,
        [vec3(-0.54, 0.74, -0.04), vec3(-0.34, 1.00, 0.12)],
        0.0085,
    ),
    (
        BODY,
        head,
        [vec3(-0.12, 1.50, -0.14), vec3(0.12, 1.83, 0.17)],
        0.0100,
    ),
    (
        1,
        hair,
        [vec3(-0.13, 1.52, -0.17), vec3(0.13, 1.85, 0.15)],
        0.0095,
    ),
    (
        2,
        helmet,
        [vec3(-0.17, 1.55, -0.19), vec3(0.17, 1.88, 0.20)],
        0.0125,
    ),
    (
        3,
        mask,
        [vec3(-0.14, 1.52, -0.12), vec3(0.14, 1.83, 0.18)],
        0.0120,
    ),
    (
        4,
        pack,
        [vec3(-0.25, 0.98, -0.36), vec3(0.25, 1.60, -0.04)],
        0.0180,
    ),
    (
        5,
        plate,
        [vec3(-0.24, 1.00, -0.20), vec3(0.24, 1.52, 0.21)],
        0.0135,
    ),
    (
        6,
        hood,
        [vec3(-0.18, 1.42, -0.20), vec3(0.18, 1.88, 0.20)],
        0.0140,
    ),
];

/// Yumuşak birleşim: `k` genişliğinde kaynaşır.
fn melt(a: f32, b: f32, k: f32) -> f32 {
    let h = (k - (a - b).abs()).max(0.0) / k;
    a.min(b) - h * h * k * 0.25
}

fn egg(p: Vec3, center: Vec3, radii: Vec3) -> f32 {
    let p = p - center;
    let (near, far) = ((p / radii).length(), (p / (radii * radii)).length());
    if far < 1e-6 {
        return -radii.min_element();
    }
    near * (near - 1.0) / far
}

/// İki ucu ayrı kalınlıkta kol. `flat`: derinliği daraltır.
fn tube(p: Vec3, a: Vec3, b: Vec3, [ra, rb]: [f32; 2], flat: f32) -> f32 {
    let squash = vec3(1.0, 1.0, 1.0 / flat);
    let (p, a, b) = (p * squash, a * squash, b * squash);
    let (way, from) = (b - a, p - a);
    let t = (from.dot(way) / way.length_squared()).clamp(0.0, 1.0);
    ((from - way * t).length() - (ra + (rb - ra) * t)) * flat.min(1.0)
}

fn slab(p: Vec3, center: Vec3, half: Vec3, round: f32) -> f32 {
    let q = (p - center).abs() - half + Vec3::splat(round);
    q.max(Vec3::ZERO).length() + q.max_element().min(0.0) - round
}

/// Yumuşak kesim: ikisinin de içinde kalan.
fn carve(a: f32, b: f32, k: f32) -> f32 {
    -melt(-a, -b, k)
}

/// Sol tarafın simgesi: sağ taraf aynalanır.
fn mirrored(p: Vec3) -> Vec3 {
    vec3(p.x.abs(), p.y, p.z)
}

fn trunk(p: Vec3) -> f32 {
    let m = mirrored(p);
    let chest = egg(p, vec3(0.0, 1.300, -0.005), vec3(0.178, 0.205, 0.122));
    let waist = egg(p, vec3(0.0, 1.090, 0.004), vec3(0.150, 0.170, 0.108));
    let hips = egg(p, vec3(0.0, 0.955, -0.004), vec3(0.172, 0.112, 0.120));
    let yoke = tube(
        p,
        vec3(-0.150, 1.432, -0.012),
        vec3(0.150, 1.432, -0.012),
        [0.060; 2],
        0.95,
    );
    let neck = tube(
        p,
        vec3(0.0, 1.430, -0.016),
        vec3(0.0, 1.575, 0.000),
        [0.064, 0.054],
        1.0,
    );
    let slope = tube(
        m,
        vec3(0.035, 1.510, -0.022),
        vec3(0.150, 1.445, -0.014),
        [0.036, 0.048],
        1.0,
    );
    // Ceketin eteği gövdeden biraz ayrı durur.
    let hem = egg(p, vec3(0.0, 0.975, 0.0), vec3(0.184, 0.075, 0.133));
    let mut all = melt(chest, waist, 0.09);
    all = melt(all, hips, 0.08);
    all = melt(all, hem, 0.03);
    all = melt(all, yoke, 0.07);
    all = melt(all, slope, 0.04);
    melt(all, neck, 0.035)
}

fn arm(m: Vec3) -> f32 {
    let upper = tube(m, SHOULDER, ELBOW, [0.060, 0.047], 1.0);
    let lower = tube(m, ELBOW, WRIST, [0.050, 0.036], 1.0);
    let cuff = tube(
        m,
        ELBOW.lerp(WRIST, 0.90),
        ELBOW.lerp(WRIST, 0.97),
        [0.041; 2],
        1.0,
    );
    melt(melt(upper, lower, 0.03), cuff, 0.012)
}

fn hand(p: Vec3) -> f32 {
    let m = mirrored(p);
    let way = (WRIST - ELBOW).normalize();
    let palm = tube(
        m,
        WRIST + way * 0.030,
        WRIST + way * 0.075,
        [0.030, 0.034],
        1.0,
    );
    let bend = vec3(-0.020, 0.0, 0.028);
    let knuckle = WRIST + way * 0.095;
    let tip = WRIST + way * 0.155 + bend;
    let mut hand = palm;
    for i in 0..4 {
        let across = (i as f32 - 1.5) * 0.0165;
        let long = [0.92, 1.0, 0.97, 0.84][i];
        let from = knuckle + vec3(0.0, 0.0, across + 0.004);
        let finger = tube(
            m,
            from,
            from.lerp(tip + vec3(0.0, 0.0, across), long),
            [0.0115, 0.0090],
            1.0,
        );
        hand = melt(hand, finger, 0.012);
    }
    let base = WRIST + way * 0.040 + vec3(-0.008, 0.0, 0.026);
    let thumb = tube(
        m,
        base,
        base + way * 0.050 + vec3(-0.010, 0.0, 0.026),
        [0.0145, 0.0105],
        1.0,
    );
    let wrist = tube(m, WRIST - way * 0.030, WRIST + way * 0.040, [0.027; 2], 1.0);
    melt(melt(hand, thumb, 0.016), wrist, 0.016)
}

fn leg(m: Vec3) -> f32 {
    let thigh = tube(m, HIP, KNEE, [0.094, 0.064], 1.06);
    let shin = tube(m, KNEE, ANKLE + vec3(0.0, 0.10, 0.0), [0.062, 0.054], 1.05);
    let calf = egg(m, vec3(0.117, 0.365, -0.022), vec3(0.054, 0.115, 0.060));
    let boot = tube(m, vec3(0.121, 0.245, -0.014), ANKLE, [0.062, 0.056], 1.08);
    let foot = tube(
        m,
        ANKLE + vec3(0.0, -0.035, -0.012),
        vec3(0.137, 0.040, 0.135),
        [0.050, 0.041],
        1.0,
    );
    let sole = slab(
        m,
        vec3(0.129, 0.016, 0.055),
        vec3(0.050, 0.018, 0.145),
        0.016,
    );
    let mut all = melt(thigh, shin, 0.04);
    all = melt(all, calf, 0.03);
    all = melt(all, boot, 0.010);
    all = melt(all, foot, 0.035);
    // Taban düz olsun.
    melt(all, sole, 0.014).max(-m.y)
}

fn torso_and_limbs(p: Vec3) -> f32 {
    let m = mirrored(p);
    melt(melt(trunk(p), arm(m), 0.045), leg(m), 0.035)
}

fn head(p: Vec3) -> f32 {
    let m = mirrored(p);
    let skull = egg(p, vec3(0.0, 1.705, -0.012), vec3(0.076, 0.096, 0.095));
    let face = egg(p, vec3(0.0, 1.655, 0.026), vec3(0.060, 0.090, 0.066));
    let jaw = egg(p, vec3(0.0, 1.605, 0.034), vec3(0.045, 0.036, 0.052));
    let neck = tube(
        p,
        vec3(0.0, 1.500, -0.010),
        vec3(0.0, 1.610, 0.000),
        [0.054, 0.052],
        1.0,
    );
    let brow = tube(
        p,
        vec3(-0.036, 1.703, 0.076),
        vec3(0.036, 1.703, 0.076),
        [0.013; 2],
        1.0,
    );
    let cheek = egg(m, vec3(0.036, 1.655, 0.066), vec3(0.020, 0.018, 0.018));
    let nose = tube(
        p,
        vec3(0.0, 1.692, 0.088),
        vec3(0.0, 1.655, 0.104),
        [0.0085, 0.0135],
        1.0,
    );
    let lips = tube(
        p,
        vec3(-0.015, 1.623, 0.084),
        vec3(0.015, 1.623, 0.084),
        [0.008; 2],
        1.0,
    );
    let ear = egg(m, vec3(0.078, 1.675, -0.006), vec3(0.011, 0.030, 0.019));
    let socket = egg(m, vec3(0.030, 1.683, 0.098), vec3(0.018, 0.012, 0.012));
    let mut all = melt(skull, face, 0.05);
    all = melt(all, jaw, 0.04);
    all = melt(all, neck, 0.03);
    all = melt(all, brow, 0.018);
    all = melt(all, cheek, 0.022);
    // Göz çukuru.
    all = carve(all, -socket, 0.016);
    all = melt(all, nose, 0.014);
    all = melt(all, lips, 0.010);
    melt(all, ear, 0.010)
}

/// `inner` kabuğunun `thick` dışı, içi boşaltılmadan; altı ve yüzü kesilir.
fn hair(p: Vec3) -> f32 {
    let lumps = 0.0035 * ((p.x * 90.0).sin() + (p.z * 75.0 + p.y * 40.0).sin());
    let cap = egg(p, vec3(0.0, 1.712, -0.018), vec3(0.086, 0.104, 0.104)) + lumps;
    // Alın çizgisi önden arkaya iner.
    let line = (1.735 - p.y) - ((0.045 - p.z).max(0.0) * 1.15).min(0.145);
    carve(cap, line * 0.75, 0.012)
}

fn helmet(p: Vec3) -> f32 {
    let bowl = egg(p, vec3(0.0, 1.705, -0.010), vec3(0.108, 0.128, 0.126));
    let bowl = bowl.max(1.690 - p.y - (0.02 - p.z).clamp(0.0, 0.06));
    // Siperi ve kenarı.
    let rim = egg(p, vec3(0.0, 1.698, -0.006), vec3(0.118, 0.013, 0.137));
    let peak = slab(p, vec3(0.0, 1.703, 0.128), vec3(0.070, 0.006, 0.036), 0.006);
    melt(melt(bowl, rim, 0.012), peak, 0.014)
}

fn mask(p: Vec3) -> f32 {
    let shell = egg(p, vec3(0.0, 1.668, 0.006), vec3(0.093, 0.130, 0.116));
    let ridge = tube(
        p,
        vec3(0.0, 1.76, 0.095),
        vec3(0.0, 1.58, 0.098),
        [0.012, 0.016],
        1.0,
    );
    melt(shell, ridge, 0.02).max(-0.012 - p.z)
}

fn pack(p: Vec3) -> f32 {
    let bag = slab(
        p,
        vec3(0.0, 1.255, -0.205),
        vec3(0.142, 0.182, 0.078),
        0.045,
    );
    let pocket = slab(
        p,
        vec3(0.0, 1.180, -0.285),
        vec3(0.098, 0.078, 0.034),
        0.024,
    );
    let roll = tube(
        p,
        vec3(-0.165, 1.478, -0.195),
        vec3(0.165, 1.478, -0.195),
        [0.058; 2],
        1.0,
    );
    let sides = slab(
        mirrored(p),
        vec3(0.150, 1.170, -0.195),
        vec3(0.030, 0.070, 0.048),
        0.022,
    );
    melt(melt(melt(bag, pocket, 0.010), roll, 0.010), sides, 0.010)
}

fn plate(p: Vec3) -> f32 {
    let shell = trunk(p) - 0.017;
    let cut = (1.045 - p.y)
        .max(p.y - 1.445 + p.x.abs() * 0.10)
        .max(p.x.abs() - 0.150 - (1.30 - p.y).max(0.0) * 0.16);
    carve(shell, cut, 0.010)
}

fn hood(p: Vec3) -> f32 {
    let bag = egg(p, vec3(0.0, 1.690, -0.012), vec3(0.112, 0.138, 0.130));
    let neck = tube(
        p,
        vec3(0.0, 1.475, -0.012),
        vec3(0.0, 1.600, -0.004),
        [0.108, 0.088],
        1.0,
    );
    let frame = egg(p, vec3(0.0, 1.680, 0.080), vec3(0.080, 0.078, 0.052));
    let filter = tube(
        p,
        vec3(0.0, 1.590, 0.095),
        vec3(0.0, 1.578, 0.135),
        [0.030, 0.027],
        1.0,
    );
    melt(melt(melt(bag, neck, 0.05), frame, 0.016), filter, 0.010)
}

fn ease(low: f32, high: f32, x: f32) -> f32 {
    let t = ((x - low) / (high - low)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Noktayı taşıyan iki kemik ve ikincinin payı.
fn bones(part: u32, p: Vec3) -> (u32, u32, f32) {
    match part {
        1..=3 => return (HEAD, HEAD, 0.0),
        4 | 5 => return (CHEST, CHEST, 0.0),
        6 => return (CHEST, HEAD, ease(1.50, 1.60, p.y)),
        _ => {}
    }
    let m = mirrored(p);
    let left = 2 * u32::from(p.x > 0.0);
    let (body, arms, legs) = (trunk(p), arm(m).min(hand(p)), leg(m));
    if arms < body && arms < legs {
        let upper = (ELBOW - SHOULDER).normalize();
        let bend = (upper + (WRIST - ELBOW).normalize()).normalize();
        let past = (m - ELBOW).dot(bend);
        return if past > -0.055 {
            (ARM + left, ARM + left + 1, ease(-0.055, 0.055, past))
        } else {
            let out = (m - SHOULDER).dot(upper);
            (CHEST, ARM + left, ease(-0.045, 0.085, out))
        };
    }
    if p.y < 0.60 {
        return (LEG + left, LEG + left + 1, 1.0 - ease(0.44, 0.56, p.y));
    }
    if p.y < 1.0 {
        // Ortada iki bacak birbirini çekmesin.
        let share = (1.0 - ease(0.80, 0.98, p.y)) * ease(0.0, 0.045, m.x);
        return (PELVIS, LEG + left, share);
    }
    if p.y < 1.25 {
        return (PELVIS, CHEST, ease(1.0, 1.22, p.y));
    }
    (CHEST, HEAD, ease(1.485, 1.575, p.y))
}

/// Örülmüş gövde. `coarse` 1 yakındaki içindir, büyüdükçe seyrekleşir.
pub fn body(coarse: f32) -> (Vec<Corner>, Vec<u32>) {
    let (mut corners, mut order) = (Vec::new(), Vec::new());
    for (part, shape, [low, high], step) in PARTS {
        let base = corners.len() as u32;
        let (points, faces) = net(shape, low, high, step * coarse);
        corners.extend(points.into_iter().map(|(p, n)| {
            let (a, b, share) = bones(part, p);
            Corner {
                at: [p.x, p.y, p.z, (a + 16 * b + 256 * part) as f32],
                skin: [n.x, n.y, n.z, share],
            }
        }));
        order.extend(faces.into_iter().map(|i| base + i));
    }
    (corners, order)
}

/// Uzaklık işlevinin sıfır yüzeyi: işaret değiştiren her kübe bir köşe, her kenara bir dörtgen.
fn net(shape: fn(Vec3) -> f32, low: Vec3, high: Vec3, step: f32) -> (Vec<(Vec3, Vec3)>, Vec<u32>) {
    let low = low - Vec3::splat(step);
    let size = ((high - low) / step).ceil().as_uvec3() + 2;
    let [nx, ny, nz] = size.to_array().map(|n| n as usize);
    let at = |x: usize, y: usize, z: usize| x + nx * (y + ny * z);
    let spot = |x: usize, y: usize, z: usize| low + vec3(x as f32, y as f32, z as f32) * step;
    let mut far = vec![0.0_f32; nx * ny * nz];
    for z in 0..nz {
        for y in 0..ny {
            for x in 0..nx {
                far[at(x, y, z)] = shape(spot(x, y, z));
            }
        }
    }
    let slope = |p: Vec3| {
        let e = 0.0025;
        let along = |a: Vec3| shape(p + a * e) - shape(p - a * e);
        vec3(along(Vec3::X), along(Vec3::Y), along(Vec3::Z)).normalize_or(Vec3::Y)
    };
    const NONE: u32 = u32::MAX;
    let mut names = vec![NONE; far.len()];
    let (mut points, mut order) = (Vec::new(), Vec::new());
    let corner = |i: usize| [i & 1, i >> 1 & 1, i >> 2];
    for z in 0..nz - 1 {
        for y in 0..ny - 1 {
            for x in 0..nx - 1 {
                let have: [f32; 8] = std::array::from_fn(|i| {
                    let [a, b, c] = corner(i);
                    far[at(x + a, y + b, z + c)]
                });
                let inside = have.iter().filter(|d| **d < 0.0).count();
                if inside == 0 || inside == 8 {
                    continue;
                }
                let (mut sum, mut count) = (Vec3::ZERO, 0.0);
                for i in 0..8 {
                    for bit in [1, 2, 4] {
                        let j = i | bit;
                        if i == j || (have[i] < 0.0) == (have[j] < 0.0) {
                            continue;
                        }
                        let t = have[i] / (have[i] - have[j]);
                        let [a, b] = [i, j].map(|i| {
                            let [a, b, c] = corner(i);
                            spot(x + a, y + b, z + c)
                        });
                        sum += a.lerp(b, t);
                        count += 1.0;
                    }
                }
                let mut p = sum / count;
                // Yüzeye oturt.
                for _ in 0..2 {
                    p -= slope(p) * shape(p).clamp(-0.5 * step, 0.5 * step);
                }
                names[at(x, y, z)] = points.len() as u32;
                points.push((p, slope(p)));
            }
        }
    }
    let mut quad = |cells: [usize; 4]| {
        let [a, b, c, d] = cells.map(|i| names[i]);
        if [a, b, c, d].contains(&NONE) {
            return;
        }
        let spot = |i: u32| points[i as usize].0;
        let out: Vec3 = [a, b, c, d].map(|i| points[i as usize].1).into_iter().sum();
        let turn = (spot(c) - spot(a)).cross(spot(d) - spot(b));
        if turn.dot(out) > 0.0 {
            order.extend([a, b, c, a, c, d]);
        } else {
            order.extend([a, c, b, a, d, c]);
        }
    };
    for z in 1..nz - 1 {
        for y in 1..ny - 1 {
            for x in 1..nx - 1 {
                let here = far[at(x, y, z)] < 0.0;
                if here != (far[at(x + 1, y, z)] < 0.0) {
                    quad([
                        at(x, y, z),
                        at(x, y - 1, z),
                        at(x, y - 1, z - 1),
                        at(x, y, z - 1),
                    ]);
                }
                if here != (far[at(x, y + 1, z)] < 0.0) {
                    quad([
                        at(x, y, z),
                        at(x - 1, y, z),
                        at(x - 1, y, z - 1),
                        at(x, y, z - 1),
                    ]);
                }
                if here != (far[at(x, y, z + 1)] < 0.0) {
                    quad([
                        at(x, y, z),
                        at(x - 1, y, z),
                        at(x - 1, y - 1, z),
                        at(x, y - 1, z),
                    ]);
                }
            }
        }
    }
    (points, order)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    #[test]
    fn the_body_is_closed_and_human_sized() {
        for coarse in [1.0, 2.4] {
            let (corners, order) = body(coarse);
            assert!(order.len() / 3 < 50_000, "{} üçgen", order.len() / 3);
            let own = |part: u32| corners.iter().filter(move |c| c.at[3] as u32 / 256 == part);
            let top = own(BODY).map(|c| c.at[1]).fold(0.0, f32::max);
            let low = own(BODY).map(|c| c.at[1]).fold(9.0, f32::min);
            assert!(
                (1.77..1.83).contains(&top) && low.abs() < 0.02,
                "{low} {top}"
            );
            for part in 0..7 {
                assert!(own(part).count() > 40, "{part}. parça yok");
            }
            // Her kenarı iki üçgen paylaşır, ters yönlerde.
            let mut edges = HashMap::new();
            for t in order.chunks(3) {
                for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                    *edges.entry((a, b)).or_insert(0) += 1;
                }
            }
            let open = edges.keys().filter(|(a, b)| !edges.contains_key(&(*b, *a)));
            let share = open.count() as f32 / edges.len() as f32;
            assert!(share < 0.002, "açık kenar: {share}");
        }
    }

    #[test]
    fn the_bones_hold_the_right_flesh() {
        let holds = |p: Vec3| {
            let (a, b, share) = bones(BODY, p);
            if share > 0.5 { b } else { a }
        };
        for (p, bone) in [
            (vec3(0.0, 1.30, 0.12), CHEST),
            (vec3(0.0, 1.68, 0.09), HEAD),
            (vec3(-0.41, 0.90, 0.02), ARM + 1),
            (vec3(0.41, 0.90, 0.02), ARM + 3),
            (vec3(-0.12, 0.05, 0.05), LEG + 1),
            (vec3(0.10, 0.70, 0.05), LEG + 2),
            (vec3(0.0, 0.95, 0.11), PELVIS),
        ] {
            assert_eq!(holds(p), bone, "{p}");
        }
        let (corners, _) = body(2.4);
        assert!(corners.iter().all(|c| (0.0..=1.0).contains(&c.skin[3])));
    }
}
