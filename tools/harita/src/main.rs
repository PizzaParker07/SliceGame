//! Örnek arayüz için uydu görünümlü bir Rust haritası üretir.
//!
//! Gerçek sunucuda bu görüntü oyunun kendisinden gelecek; bu araç o güne kadar yerini tutar.
//! `cargo run --release -p harita -- crates/slice-app/assets/map`

use std::{collections::BinaryHeap, fmt::Write as _, thread};

const N: usize = 4096;
/// Yol arama ızgarası.
const G: usize = 256;

type P = (f32, f32);
type C = [f32; 3];

fn hash(x: i32, y: i32, s: u32) -> f32 {
    let mut h = s
        .wrapping_mul(0x9E37_79B9)
        .wrapping_add((x as u32).wrapping_mul(0x8DA6_B343))
        .wrapping_add((y as u32).wrapping_mul(0xD816_3841));
    h = (h ^ (h >> 13)).wrapping_mul(0x5BD1_E995);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    ((h ^ (h >> 12)) & 0xFFFF) as f32 / 65535.0
}
fn noise((x, y): P, s: u32) -> f32 {
    let (cx, cy) = (x.floor(), y.floor());
    let (fx, fy) = (x - cx, y - cy);
    let q = |t: f32| t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
    let (u, v) = (q(fx), q(fy));
    let (i, j) = (cx as i32, cy as i32);
    let a = hash(i, j, s) + (hash(i + 1, j, s) - hash(i, j, s)) * u;
    let b = hash(i, j + 1, s) + (hash(i + 1, j + 1, s) - hash(i, j + 1, s)) * u;
    a + (b - a) * v
}
/// Her katman döndürülür, yoksa ızgara yönleri görünür.
fn fbm((x, y): P, f: f32, oct: u32, s: u32) -> f32 {
    let (mut p, mut a, mut sum, mut tot) = ((x * f, y * f), 1.0, 0.0, 0.0);
    for i in 0..oct {
        sum += noise(p, s + i * 17) * a;
        tot += a;
        a *= 0.5;
        p = (
            (p.0 * 0.8 - p.1 * 0.6) * 2.03 + 7.3,
            (p.0 * 0.6 + p.1 * 0.8) * 2.03 - 3.1,
        );
    }
    sum / tot
}
fn ridge(p: P, f: f32, oct: u32, s: u32) -> f32 {
    let (mut q, mut a, mut sum, mut tot) = ((p.0 * f, p.1 * f), 1.0, 0.0, 0.0);
    for i in 0..oct {
        let r = 1.0 - (noise(q, s + i * 13) * 2.0 - 1.0).abs();
        sum += r * r * a;
        tot += a;
        a *= 0.52;
        q = (
            (q.0 * 0.8 - q.1 * 0.6) * 2.07 + 3.7,
            (q.0 * 0.6 + q.1 * 0.8) * 2.07 + 9.2,
        );
    }
    sum / tot
}
fn ss(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
fn mix(a: C, b: C, t: f32) -> C {
    let t = t.clamp(0.0, 1.0);
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}
fn hex(h: u32) -> C {
    [
        (h >> 16 & 255) as f32,
        (h >> 8 & 255) as f32,
        (h & 255) as f32,
    ]
}

/// Yükseklik; 0 deniz seviyesi. Koordinatlar metre, 0..4096.
fn height(p: P) -> f32 {
    let w = (fbm(p, 0.0011, 4, 11) - 0.5, fbm(p, 0.0011, 4, 57) - 0.5);
    let d = (
        (p.0 - 2048.0) / 2048.0 + w.0 * 0.62,
        (p.1 - 2048.0) / 2048.0 + w.1 * 0.62,
    );
    // Kareye yakın ada: harita alanını dolduran kıyı.
    let r = (d.0.abs().powf(2.6) + d.1.abs().powf(2.6)).powf(1.0 / 2.6);
    let land = 1.0 - ss(0.74, 0.93, r);
    let hills = fbm(p, 0.0016, 5, 5);
    let mount = ridge((p.0 + w.0 * 500.0, p.1 + w.1 * 500.0), 0.0011, 4, 91);
    let north = ss(2300.0, 500.0, p.1 + w.0 * 900.0);
    let h = 7.0 + (hills - 0.35) * 46.0 + mount.powi(3) * (24.0 + 120.0 * north);
    land * h.max(1.5) - (1.0 - land) * 26.0
}

struct Field {
    d: Vec<f32>,
}
impl Field {
    fn new() -> Self {
        Self {
            d: vec![1e9; N * N],
        }
    }
    /// Çizgiye uzaklık, `reach` piksele kadar.
    fn line(&mut self, pts: &[P], reach: f32) {
        for w in pts.windows(2) {
            let (a, b) = (w[0], w[1]);
            let lo = |u: f32, v: f32| (u.min(v) - reach).max(0.0) as usize;
            let hi = |u: f32, v: f32| ((u.max(v) + reach) as usize).min(N - 1);
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let len = (dx * dx + dy * dy).max(1e-6);
            for y in lo(a.1, b.1)..=hi(a.1, b.1) {
                for x in lo(a.0, b.0)..=hi(a.0, b.0) {
                    let (px, py) = (x as f32 - a.0, y as f32 - a.1);
                    let t = ((px * dx + py * dy) / len).clamp(0.0, 1.0);
                    let d = ((px - t * dx).powi(2) + (py - t * dy).powi(2)).sqrt();
                    let cell = &mut self.d[y * N + x];
                    *cell = cell.min(d);
                }
            }
        }
    }
}

fn path(cost: &[f32], from: P, to: P) -> Vec<P> {
    let s = N as f32 / G as f32;
    let cell = |p: P| ((p.1 / s) as usize).min(G - 1) * G + ((p.0 / s) as usize).min(G - 1);
    let (start, goal) = (cell(from), cell(to));
    let mut best = vec![f32::MAX; G * G];
    let mut back = vec![usize::MAX; G * G];
    let mut heap = BinaryHeap::new();
    best[start] = 0.0;
    heap.push((std::cmp::Reverse(0u64), start));
    while let Some((std::cmp::Reverse(c), at)) = heap.pop() {
        if at == goal {
            break;
        }
        if c as f32 / 1000.0 > best[at] + 0.01 {
            continue;
        }
        let (x, y) = ((at % G) as i32, (at / G) as i32);
        for (dx, dy) in [
            (1, 0),
            (-1, 0),
            (0, 1),
            (0, -1),
            (1, 1),
            (1, -1),
            (-1, 1),
            (-1, -1),
            (2, 1),
            (2, -1),
            (-2, 1),
            (-2, -1),
            (1, 2),
            (1, -2),
            (-1, 2),
            (-1, -2),
        ] {
            let (nx, ny) = (x + dx, y + dy);
            if nx < 0 || ny < 0 || nx >= G as i32 || ny >= G as i32 {
                continue;
            }
            let to = ny as usize * G + nx as usize;
            let c = best[at] + cost[to] * ((dx * dx + dy * dy) as f32).sqrt();
            if c < best[to] {
                best[to] = c;
                back[to] = at;
                heap.push((std::cmp::Reverse((c * 1000.0) as u64), to));
            }
        }
    }
    let mut out = vec![to];
    let mut at = goal;
    while back[at] != usize::MAX {
        at = back[at];
        out.push((((at % G) as f32 + 0.5) * s, ((at / G) as f32 + 0.5) * s));
    }
    out.push(from);
    out.reverse();
    // Seyrelt, sonra köşeleri yuvarla.
    let mut thin: Vec<P> = out.iter().copied().step_by(5).collect();
    thin.push(to);
    for _ in 0..4 {
        let mut next = vec![thin[0]];
        for w in thin.windows(2) {
            let l = |t: f32| {
                (
                    w[0].0 + (w[1].0 - w[0].0) * t,
                    w[0].1 + (w[1].1 - w[0].1) * t,
                )
            };
            next.push(l(0.25));
            next.push(l(0.75));
        }
        next.push(*thin.last().unwrap());
        thin = next;
    }
    thin
}

struct Rect {
    c: P,
    half: P,
    a: f32,
    color: C,
    lift: f32,
}
fn inside(r: &Rect, p: P, grow: f32) -> f32 {
    let (s, c) = r.a.sin_cos();
    let (x, y) = (p.0 - r.c.0, p.1 - r.c.1);
    let (u, v) = (
        (x * c + y * s).abs() - r.half.0 - grow,
        (-x * s + y * c).abs() - r.half.1 - grow,
    );
    1.0 - ss(-0.8, 0.8, u.max(v))
}

/// Çizgiyi sık noktalara böler ve iki ölçekte kıvırır; uçlar yerinde kalır.
fn meander(pts: &[P], big: f32, small: f32, s: u32) -> Vec<P> {
    let mut out = Vec::new();
    for w in pts.windows(2) {
        let n = ((w[1].0 - w[0].0).hypot(w[1].1 - w[0].1) / 6.0)
            .ceil()
            .max(1.0) as usize;
        for k in 0..n {
            let t = k as f32 / n as f32;
            out.push((
                w[0].0 + (w[1].0 - w[0].0) * t,
                w[0].1 + (w[1].1 - w[0].1) * t,
            ));
        }
    }
    out.push(*pts.last().unwrap());
    let last = out.len() as f32 - 1.0;
    out.iter()
        .enumerate()
        .map(|(i, p)| {
            let ends = ss(0.0, 0.12, i as f32 / last) * ss(1.0, 0.88, i as f32 / last);
            let off = |k: u32| {
                (fbm(*p, 0.0052, 2, s + k) - 0.5) * 2.0 * big
                    + (fbm(*p, 0.017, 2, s + k + 40) - 0.5) * 2.0 * small
            };
            (p.0 + off(0) * ends, p.1 + off(90) * ends)
        })
        .collect()
}

struct Monument {
    name: &'static str,
    p: P,
    r: f32,
    kind: u8,
}

fn main() {
    let dir = std::env::args().nth(1).unwrap_or_else(|| ".".into());
    // Kaba yükseklik ve eğim, yer seçimi ve yollar için.
    let s = N as f32 / G as f32;
    let at = |i: usize| (((i % G) as f32 + 0.5) * s, ((i / G) as f32 + 0.5) * s);
    let coarse: Vec<f32> = (0..G * G).map(|i| height(at(i))).collect();
    let slope = |i: usize| {
        let (x, y) = (i % G, i / G);
        if x == 0 || y == 0 || x == G - 1 || y == G - 1 {
            return 9.0;
        }
        ((coarse[i + 1] - coarse[i - 1]).powi(2) + (coarse[i + G] - coarse[i - G]).powi(2)).sqrt()
            / (2.0 * s)
    };
    // Nehir: kuzeyden güneye, alçaktan.
    let river_cost: Vec<f32> = coarse.iter().map(|h| 1.0 + h.max(0.0) * 0.16).collect();
    let river = meander(
        &path(&river_cost, (1500.0, 1250.0), (2350.0, 3900.0)),
        120.0,
        26.0,
        611,
    );
    let stream = meander(
        &path(&river_cost, (2900.0, 1500.0), river[river.len() * 6 / 10]),
        100.0,
        26.0,
        811,
    );
    let near_river = |p: P| {
        river
            .iter()
            .chain(&stream)
            .map(|q| (q.0 - p.0).hypot(q.1 - p.1))
            .fold(1e9, f32::min)
    };

    let wanted: [(&str, P, f32, u8); 15] = [
        ("Fırlatma Alanı", (3150.0, 2950.0), 210.0, 0),
        ("Hava Üssü", (1050.0, 2650.0), 200.0, 1),
        ("Enerji Santrali", (2650.0, 1250.0), 150.0, 0),
        ("Tren Garı", (1150.0, 1450.0), 150.0, 0),
        ("Su Arıtma", (3300.0, 1800.0), 150.0, 0),
        ("Kubbe", (1800.0, 3150.0), 80.0, 2),
        ("Karakol", (2150.0, 2150.0), 95.0, 0),
        ("Uydu Alanı", (2900.0, 2250.0), 75.0, 2),
        ("Hurdalık", (1450.0, 2050.0), 85.0, 2),
        ("Haydut Kampı", (2400.0, 3300.0), 90.0, 2),
        ("Taş Ocağı", (1900.0, 1550.0), 60.0, 3),
        ("Kükürt Ocağı", (2550.0, 2700.0), 60.0, 3),
        ("Süpermarket", (2300.0, 1750.0), 34.0, 0),
        ("Benzinlik", (1600.0, 2600.0), 34.0, 0),
        ("Liman", (650.0, 2050.0), 120.0, 0),
    ];
    // Her anıt istenen yerin yakınındaki en düz karaya oturur.
    let mut monuments: Vec<Monument> = Vec::new();
    for (name, p, r, kind) in wanted {
        let mut best = (1e9, p);
        for i in 0..G * G {
            let q = at(i);
            let far = (q.0 - p.0).hypot(q.1 - p.1);
            if far > 420.0 || coarse[i] < 3.0 || near_river(q) < r + 45.0 {
                continue;
            }
            let ring = (0..8).map(|k| {
                let a = k as f32 * 0.785;
                height((q.0 + a.cos() * r, q.1 + a.sin() * r))
            });
            let (lo, hi) = ring.fold((1e9f32, -1e9f32), |(l, h), v| (l.min(v), h.max(v)));
            let clash = monuments
                .iter()
                .any(|m| (m.p.0 - q.0).hypot(m.p.1 - q.1) < m.r + r + 60.0);
            if lo < 1.0 || clash {
                continue;
            }
            let score = (hi - lo) * 6.0 + far * 0.12;
            if score < best.0 {
                best = (score, q);
            }
        }
        monuments.push(Monument {
            name,
            p: best.1,
            r,
            kind,
        });
    }

    // Yol maliyeti: yamaç ve su pahalı.
    let cost: Vec<f32> = (0..G * G)
        .map(|i| {
            let wet = if coarse[i] < 2.0 { 60.0 } else { 0.0 };
            let brook = if near_river(at(i)) < 26.0 { 7.0 } else { 0.0 };
            1.0 + slope(i) * 14.0 + wet + brook + noise((at(i).0 * 0.006, at(i).1 * 0.006), 7) * 1.5
        })
        .collect();
    let find = |name: &str| monuments.iter().find(|m| m.name == name).unwrap().p;
    // Ana yol bir halka çizer, birkaç bağlantıyla.
    let ring = [
        "Liman",
        "Tren Garı",
        "Enerji Santrali",
        "Su Arıtma",
        "Fırlatma Alanı",
        "Haydut Kampı",
        "Kubbe",
        "Hava Üssü",
        "Liman",
    ];
    let mut asphalt: Vec<Vec<P>> = ring
        .windows(2)
        .map(|w| path(&cost, find(w[0]), find(w[1])))
        .collect();
    asphalt.push(path(&cost, find("Tren Garı"), find("Karakol")));
    asphalt.push(path(&cost, find("Karakol"), find("Fırlatma Alanı")));
    asphalt.push(path(&cost, find("Karakol"), find("Su Arıtma")));
    let mut dirt: Vec<Vec<P>> = [
        ("Taş Ocağı", "Süpermarket"),
        ("Hurdalık", "Benzinlik"),
        ("Uydu Alanı", "Kükürt Ocağı"),
        ("Benzinlik", "Kubbe"),
        ("Hurdalık", "Tren Garı"),
        ("Kükürt Ocağı", "Haydut Kampı"),
        ("Süpermarket", "Enerji Santrali"),
        ("Uydu Alanı", "Su Arıtma"),
        ("Benzinlik", "Karakol"),
    ]
    .iter()
    .map(|(a, b)| path(&cost, find(a), find(b)))
    .collect();
    for (a, b) in [
        ((1000.0, 1000.0), "Tren Garı"),
        ((3500.0, 2500.0), "Su Arıtma"),
        ((1300.0, 3500.0), "Kubbe"),
        ((3000.0, 800.0), "Enerji Santrali"),
        ((3600.0, 3400.0), "Fırlatma Alanı"),
    ] {
        dirt.push(path(&cost, a, find(b)));
    }
    let rail_cost: Vec<f32> = cost
        .iter()
        .enumerate()
        .map(|(i, c)| c * 0.6 + 1.0 + noise((at(i).0 * 0.004, at(i).1 * 0.004), 77) * 3.0)
        .collect();
    let rail: Vec<Vec<P>> = [
        ("Tren Garı", "Hava Üssü"),
        ("Hava Üssü", "Fırlatma Alanı"),
        ("Fırlatma Alanı", "Enerji Santrali"),
    ]
    .iter()
    .map(|(a, b)| path(&rail_cost, find(a), find(b)))
    .collect();

    let asphalt: Vec<Vec<P>> = asphalt.iter().map(|p| meander(p, 30.0, 6.0, 901)).collect();
    let dirt: Vec<Vec<P>> = dirt.iter().map(|p| meander(p, 46.0, 14.0, 951)).collect();
    let (mut f_road, mut f_dirt, mut f_rail, mut f_river) =
        (Field::new(), Field::new(), Field::new(), Field::new());
    asphalt.iter().for_each(|p| f_road.line(p, 34.0));
    dirt.iter().for_each(|p| f_dirt.line(p, 22.0));
    rail.iter().for_each(|p| f_rail.line(p, 16.0));
    f_river.line(&river, 80.0);
    f_river.line(&stream, 60.0);

    // Yapılar.
    let mut rects: Vec<Rect> = Vec::new();
    let roofs = [
        0x8D8C86, 0xA3A199, 0x74736E, 0x8A5A44, 0x6C7A80, 0xB5B1A4, 0x5E5D59,
    ];
    let mut seed = 1;
    let mut rnd = |a: f32, b: f32| {
        seed += 1;
        a + (b - a) * hash(seed, seed * 7, 401)
    };
    for m in &monuments {
        let turn = rnd(0.0, 1.57);
        if m.kind == 1 {
            // Pistler.
            for k in [-1.0, 1.0f32] {
                let (s, c) = turn.sin_cos();
                rects.push(Rect {
                    c: (m.p.0 - s * k * 52.0, m.p.1 + c * k * 52.0),
                    half: (m.r * 1.02, 17.0),
                    a: turn,
                    color: hex(0x55544F),
                    lift: 0.0,
                });
                rects.push(Rect {
                    c: (m.p.0 - s * k * 52.0, m.p.1 + c * k * 52.0),
                    half: (m.r * 0.94, 0.9),
                    a: turn,
                    color: hex(0xB9B6A8),
                    lift: 0.0,
                });
            }
        }
        if m.kind == 3 {
            continue;
        }
        let count = (m.r / 9.0) as usize;
        for _ in 0..count {
            let (a, d) = (
                rnd(0.0, std::f32::consts::TAU),
                rnd(0.0, 1.0).sqrt() * 0.72 * m.r,
            );
            let big = if rnd(0.0, 1.0) > 0.7 { 1.9 } else { 1.0 };
            let c = roofs[(rnd(0.0, 6.99)) as usize];
            let swap = if rnd(0.0, 1.0) > 0.5 { 1.571 } else { 0.0 };
            rects.push(Rect {
                c: (m.p.0 + a.cos() * d, m.p.1 + a.sin() * d),
                half: (rnd(5.0, 11.0) * big, rnd(3.5, 7.0) * big),
                a: turn + swap,
                color: hex(c),
                lift: rnd(2.5, 6.0) * big,
            });
        }
    }
    // Oyuncu üsleri: küçük, dağınık çatılar.
    let mut bases: Vec<P> = Vec::new();
    for _ in 0..9000 {
        let p = (rnd(350.0, 3750.0), rnd(350.0, 3750.0));
        let i = (p.1 / s) as usize * G + (p.0 / s) as usize;
        let clear = monuments
            .iter()
            .all(|m| (m.p.0 - p.0).hypot(m.p.1 - p.1) > m.r + 60.0);
        let road = f_road.d[p.1 as usize * N + p.0 as usize]
            .min(f_dirt.d[p.1 as usize * N + p.0 as usize]);
        if bases.len() < 90
            && coarse[i] > 4.0
            && slope(i) < 0.32
            && clear
            && road > 21.0
            && near_river(p) > 40.0
            && bases.iter().all(|b| (b.0 - p.0).hypot(b.1 - p.1) > 90.0)
        {
            bases.push(p);
            let a = rnd(0.0, 1.57);
            let c = hex(roofs[rnd(0.0, 6.99) as usize]);
            let k = rnd(3.2, 7.5);
            rects.push(Rect {
                c: p,
                half: (k, k * rnd(0.6, 1.0)),
                a,
                color: c,
                lift: 3.0,
            });
            rects.push(Rect {
                c: (p.0 + a.cos() * k, p.1 + a.sin() * k),
                half: (k * 0.5, k * 0.5),
                a,
                color: mix(c, hex(0x3C3B38), 0.25),
                lift: 2.0,
            });
        }
    }

    // Boyama.
    let mut img = vec![0u8; N * N * 3];
    let jobs = thread::available_parallelism().map_or(4, |n| n.get());
    let rows = N.div_ceil(jobs);
    thread::scope(|scope| {
        for (part, chunk) in img.chunks_mut(rows * N * 3).enumerate() {
            let (road, dirt, rail, river, rects, monuments) = (
                &f_road.d, &f_dirt.d, &f_rail.d, &f_river.d, &rects, &monuments,
            );
            scope.spawn(move || {
                for (k, px) in chunk.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                    let i = part * rows * N + k;
                    let p = ((i % N) as f32, (i / N) as f32);
                    *px = pixel(p, road[i], dirt[i], rail[i], river[i], rects, monuments)
                        .map(|v| v.clamp(0.0, 255.0) as u8);
                }
            });
        }
    });
    let full = image::RgbImage::from_raw(N as u32, N as u32, img).unwrap();
    let save = |img: &image::RgbImage, name: &str, q: u8| {
        let file = std::fs::File::create(format!("{dir}/{name}")).unwrap();
        image::codecs::jpeg::JpegEncoder::new_with_quality(file, q)
            .encode_image(img)
            .unwrap();
    };
    save(&full, "ada.jpg", 86);
    save(
        &image::imageops::resize(&full, 1536, 1536, image::imageops::FilterType::Triangle),
        "ada-kucuk.jpg",
        86,
    );

    // Oyuncuların yürüyebileceği yerler ve adlar.
    let walk = image::GrayImage::from_fn(G as u32, G as u32, |x, y| {
        let i = y as usize * G + x as usize;
        image::Luma([if coarse[i] > 2.5 && slope(i) < 0.6 {
            255
        } else {
            0
        }])
    });
    walk.save(format!("{dir}/yurunur.png")).unwrap();
    let mut text = String::new();
    for m in &monuments {
        writeln!(
            text,
            "anit;{:.4};{:.4};{}",
            m.p.0 / N as f32,
            m.p.1 / N as f32,
            m.name
        )
        .unwrap();
    }
    for b in &bases {
        writeln!(text, "us;{:.4};{:.4};", b.0 / N as f32, b.1 / N as f32).unwrap();
    }
    std::fs::write(format!("{dir}/yerler.txt"), text).unwrap();
}

fn pixel(
    p: P,
    road: f32,
    dirt: f32,
    rail: f32,
    river: f32,
    rects: &[Rect],
    monuments: &[Monument],
) -> C {
    let h = height(p);
    // Aşınmış kabartma: büyük biçim yükseklikten, ince damarlar ayrı gürültüden.
    let rough = |q: P| {
        let w = (fbm(q, 0.006, 3, 301) - 0.5) * 60.0;
        height(q) * 1.0
            + (ridge((q.0 + w, q.1 - w), 0.0062, 3, 311) - 0.4) * 13.0
            + fbm(q, 0.030, 3, 331) * 2.6
    };
    let e = 3.0;
    let r0 = rough(p);
    let (gx, gy) = (
        (rough((p.0 + e, p.1)) - r0) / e,
        (rough((p.0, p.1 + e)) - r0) / e,
    );
    let steep = (gx * gx + gy * gy).sqrt();
    // Işık kuzeybatıdan.
    let light = ((gx * 0.72 + gy * 0.69) * 0.95).clamp(-0.75, 0.75);

    // Alan sınırları dalgalansın, gürültünün kareleri görünmesin.
    let bend = (
        (fbm(p, 0.0045, 4, 501) - 0.5) * 420.0,
        (fbm(p, 0.0045, 4, 541) - 0.5) * 420.0,
    );
    let q = (p.0 + bend.0, p.1 + bend.1);
    let mid = fbm(q, 0.0034, 4, 21);
    let fine = fbm(p, 0.09, 3, 41);
    let grain = hash(p.0 as i32, p.1 as i32, 3) - 0.5;
    let cold = ss(1130.0, 780.0, p.1 + (fbm(p, 0.003, 4, 61) - 0.5) * 900.0);
    let hot = ss(
        3080.0,
        3260.0,
        p.1 + (fbm(p, 0.003, 4, 71) - 0.5) * 1000.0 - (p.0 - 2048.0) * 0.12,
    );

    // Ilıman bölge: zeytin yeşili çayır, kuru lekeler.
    let mut c = mix(hex(0x6F7347), hex(0x7F7D52), ss(0.42, 0.66, mid));
    c = mix(c, hex(0x5E6A35), ss(0.52, 0.34, mid) * 0.8);
    // Orman: doygun koyu yeşil, kenarı düzensiz, içi taneli.
    let grove = fbm((q.0 + 900.0, q.1), 0.0029, 5, 101) + (fine - 0.5) * 0.10;
    let forest = ss(0.535, 0.585, grove) * (1.0 - ss(0.75, 1.25, steep)) * (1.0 - hot);
    let crowns = ss(0.30, 0.70, fbm(p, 0.13, 3, 111));
    let wood = mix(hex(0x33451A), hex(0x566B28), crowns);
    c = mix(c, wood, forest * 0.88);
    // Çöl ve kar.
    let sand = mix(hex(0xA98A62), hex(0xBC9D74), mid);
    c = mix(
        c,
        mix(
            sand,
            hex(0x8C6B49),
            ss(0.55, 0.72, fbm(p, 0.008, 4, 121)) * 0.55,
        ),
        hot,
    );
    let snow = mix(hex(0xB9BDBB), hex(0xD5D8D6), fine);
    c = mix(c, mix(snow, hex(0x5F6B58), forest * 0.55), cold);
    // Yamaçta kaya.
    let rock = mix(
        mix(hex(0x6B6857), hex(0x7F7965), fine),
        hex(0x8E9190),
        cold * 0.7,
    );
    c = mix(c, rock, ss(0.55, 1.05, steep) * 0.75);
    // Tepeye yakın kar.
    c = mix(c, snow, ss(62.0, 84.0, h) * (1.0 - hot) * 0.85);

    // Kıyı kumu, nehir yatağı.
    let bank = river - 3.0 - fbm(p, 0.006, 2, 171) * 16.0 - (fine - 0.5) * 7.0;
    let beach = ss(5.2, 2.4, h + (fine - 0.5) * 2.4).max(ss(13.0, 3.0, bank) * 0.75);
    c = mix(c, mix(hex(0xB39B74), hex(0xC4AE88), fine), beach);
    let shade = 1.0 + light * mix([1.0; 3], [0.65; 3], beach)[0];
    for v in &mut c {
        *v = *v * shade + grain * 5.0;
    }
    // Su.
    let deep = ss(0.0, -20.0, h);
    let sea = mix(hex(0x5C8088), hex(0x24414E), deep.powf(0.7));
    let ripple = (fbm(p, 0.022, 3, 141) - 0.5) * 7.0;
    let wet = ss(1.0, 0.0, h);
    let brook = ss(1.5, -2.5, bank);
    c = mix(c, sea.map(|v| v + ripple), wet);
    c = mix(
        c,
        mix(hex(0x5F7470), hex(0x43595A), ss(0.0, -13.0, bank)).map(|v| v + ripple),
        brook * (1.0 - wet),
    );

    // Anıt zeminleri.
    for m in monuments {
        let d = (p.0 - m.p.0).hypot(p.1 - m.p.1);
        if d > m.r * 1.6 {
            continue;
        }
        let edge = d / m.r + (fbm(p, 0.018, 4, 151) - 0.5) * 0.85;
        let soil = mix(hex(0xA7825E), hex(0xB8956E), fine);
        let bare = ss(1.12, 0.94, edge);
        c = mix(c, soil.map(|v| v * (1.0 + light * 0.4)), bare * 0.92);
        if m.kind == 3 {
            // Ocak: koyu kenarlı çukur.
            let rim = ss(0.18, 0.0, (edge - 0.92).abs());
            c = mix(c, hex(0x57482F), rim * 0.75 * (0.5 + fine));
            c = mix(c, hex(0xC29E74), ss(0.62, 0.3, edge) * 0.7);
        } else {
            let slab = edge + (fbm(p, 0.03, 2, 161) - 0.5) * 0.5;
            c = mix(
                c,
                mix(hex(0x5B5852), hex(0x6B6862), fine),
                ss(0.80, 0.70, slab) * if m.kind == 2 { 0.35 } else { 0.92 },
            );
        }
    }

    // Demiryolu, toprak yol, asfalt.
    let dry = 1.0 - wet;
    c = mix(c, hex(0x4A463C), ss(5.5, 3.5, rail) * 0.45 * dry);
    c = mix(
        c,
        hex(0x3A3732),
        ss(1.3, 0.4, (rail - 2.4).abs()) * 0.85 * dry,
    );
    let track = dirt + (fine - 0.5) * 2.2;
    c = mix(c, hex(0x5F5636), ss(7.5, 4.0, track) * 0.5 * dry);
    c = mix(
        c,
        mix(hex(0xA38C60), hex(0xB59D70), fine),
        ss(4.2, 2.6, track) * 0.95 * dry,
    );
    let lane = road + (fine - 0.5) * 1.4;
    c = mix(c, hex(0x6C6646), ss(12.0, 7.0, lane) * 0.55 * dry);
    c = mix(
        c,
        mix(hex(0x504F4B), hex(0x5C5B56), fine),
        ss(7.2, 5.8, lane) * dry,
    );

    // Yapılar ve gölgeleri.
    for r in rects {
        if (r.c.0 - p.0).abs() > 240.0 || (r.c.1 - p.1).abs() > 240.0 {
            continue;
        }
        if r.lift > 0.0 {
            let cast = inside(r, (p.0 - r.lift, p.1 - r.lift), 0.5);
            c = c.map(|v| v * (1.0 - cast * 0.45));
        }
    }
    for r in rects {
        if (r.c.0 - p.0).abs() > 240.0 || (r.c.1 - p.1).abs() > 240.0 {
            continue;
        }
        let on = inside(r, p, 0.0);
        if on > 0.0 {
            let edge = 1.0 - inside(r, p, -1.4);
            c = mix(
                c,
                r.color.map(|v| v * (1.0 - edge * 0.18) + grain * 8.0),
                on,
            );
        }
    }
    // Oyunun haritası gibi hafif soluk ve koyu.
    let l = c[0] * 0.3 + c[1] * 0.59 + c[2] * 0.11;
    c.map(|v| (l + (v - l) * 0.90) * 0.90)
}
