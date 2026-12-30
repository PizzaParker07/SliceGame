//! Dünyaya bağlı, her karoda aynı olan rastgelelik.

use std::sync::OnceLock;

const SIDE: usize = 256;

/// 0..1, tam sayı konuma bağlı.
pub fn hash(x: i32, z: i32, salt: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x9E37_79B1) ^ (z as u32).wrapping_mul(0x85EB_CA77);
    h = (h ^ salt.wrapping_mul(0xC2B2_AE3D)).wrapping_mul(0x27D4_EB2F);
    h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
    h = (h ^ (h >> 12)).wrapping_mul(0x297A_2D39);
    ((h ^ (h >> 15)) >> 8) as f32 / 16_777_216.0
}

/// Yumuşak gürültünün bir satırı: `scale` metrede bir düğüm, sonuç -1..1. `x` ilk noktanın yeri,
/// `step` noktalar arası; metre.
pub fn row(out: &mut [f32], x: f64, step: f64, z: f64, scale: f64, salt: u32) {
    let table = table();
    let shift = f64::from(hash(salt as i32, 7, 1)) * SIDE as f64;
    let line = |z: usize| &table[z % SIDE * SIDE..][..SIDE];
    let z = (z / scale + shift * 0.7).rem_euclid(SIDE as f64);
    let low = z.floor();
    let b = fade((z - low) as f32);
    let (first, second) = (line(low as usize), line(low as usize + 1));
    let mut at = (x / scale + shift).rem_euclid(SIDE as f64);
    let step = step / scale;
    for out in out {
        let left = at.floor();
        let a = fade((at - left) as f32);
        let (i, j) = (left as usize % SIDE, (left as usize + 1) % SIDE);
        let top = first[i] + (first[j] - first[i]) * a;
        let bottom = second[i] + (second[j] - second[i]) * a;
        *out = top + (bottom - top) * b;
        at += step;
        if at >= SIDE as f64 {
            at -= SIDE as f64;
        }
    }
}

/// [`row`]'un tek noktası; `x` ve `z` düğüm biriminde.
pub fn point(x: f32, z: f32) -> f32 {
    let table = table();
    let (left, low) = (x.floor(), z.floor());
    let (a, b) = (fade(x - left), fade(z - low));
    let (i, k) = (left as i32 as usize % SIDE, low as i32 as usize % SIDE);
    let (j, m) = ((i + 1) % SIDE, (k + 1) % SIDE);
    let across = |k: usize| table[k * SIDE + i] + (table[k * SIDE + j] - table[k * SIDE + i]) * a;
    let (top, bottom) = (across(k), across(m));
    top + (bottom - top) * b
}

fn fade(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

fn table() -> &'static [f32] {
    static TABLE: OnceLock<Vec<f32>> = OnceLock::new();
    TABLE.get_or_init(|| {
        (0..SIDE * SIDE)
            .map(|i| hash((i % SIDE) as i32, (i / SIDE) as i32, 99) * 2.0 - 1.0)
            .collect()
    })
}
