//! Perlin gürültüsü ve onun oktavlarla toplanmış biçimleri.
//!
//! İki yol vardır. [`Noise::add`] her noktada üç boyutlu değeri verir. [`Flat`] ise iklim
//! gürültüleri gibi ekseni sabit olanlar içindir: komşu örnekler çoğunlukla aynı kafes hücresine
//! düştüğü için köşe eğimlerini bir kez hesaplar ve birkaç kat hızlıdır.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

use crate::random::{Legacy, Named, Random};

const GRADIENTS: [[f32; 3]; 16] = [
    [1.0, 1.0, 0.0],
    [-1.0, 1.0, 0.0],
    [1.0, -1.0, 0.0],
    [-1.0, -1.0, 0.0],
    [1.0, 0.0, 1.0],
    [-1.0, 0.0, 1.0],
    [1.0, 0.0, -1.0],
    [-1.0, 0.0, -1.0],
    [0.0, 1.0, 1.0],
    [0.0, -1.0, 1.0],
    [0.0, 1.0, -1.0],
    [0.0, -1.0, -1.0],
    [1.0, 1.0, 0.0],
    [0.0, -1.0, 1.0],
    [-1.0, 1.0, 0.0],
    [0.0, -1.0, -1.0],
];

/// Çift gürültünün ikinci yarısı, ızgaralar üst üste gelmesin diye bu kadar sıkıştırılır.
const SECOND: f64 = 1.018_126_888_217_522_7;
/// Oyun, bu genişlikte başa sarar; uzak yerde kesirler kaybolmasın diyedir.
const WRAP: f64 = 33_554_432.0;

fn wrap(x: f64) -> f64 {
    if x.abs() < WRAP / 2.0 {
        x
    } else {
        x - (x / WRAP + 0.5).floor() * WRAP
    }
}

/// `f64::floor`, SSE4.1'siz hedefte kitaplık çağrısıdır; bu yol çağrısızdır.
#[inline(always)]
fn floor(x: f64) -> i32 {
    let whole = x as i32;
    whole - i32::from(f64::from(whole) > x)
}

#[inline(always)]
fn smooth(x: f32) -> f32 {
    x * x * x * (x * (x * 6.0 - 15.0) + 10.0)
}

#[inline(always)]
pub fn lerp(t: f32, a: f32, b: f32) -> f32 {
    a + t * (b - a)
}

#[derive(Clone)]
pub struct Perlin {
    offset: [f64; 3],
    table: [u8; 256],
}

impl Perlin {
    pub fn new(random: &mut (impl Random + ?Sized)) -> Self {
        let offset = [(); 3].map(|()| random.next_double() * 256.0);
        let mut table: [u8; 256] = std::array::from_fn(|i| i as u8);
        for i in 0..256 {
            table.swap(i, i + random.next_int(256 - i as i32) as usize);
        }
        Self { offset, table }
    }

    #[inline(always)]
    fn at(&self, index: i32) -> i32 {
        i32::from(self.table[(index & 255) as usize])
    }

    /// Aynı değer, oyunun hassasiyetiyle: 26.3'ten beri tek, önceden çift. `single` tek demektir.
    pub fn exact(&self, at: [f64; 3], single: bool) -> f64 {
        if single {
            return f64::from(self.get(at, 0.0));
        }
        let at: [f64; 3] = std::array::from_fn(|i| wrap(at[i]) + self.offset[i]);
        let cell = at.map(floor);
        let part: [f64; 3] = std::array::from_fn(|i| at[i] - f64::from(cell[i]));
        let smooth = |x: f64| x * x * x * (x * (x * 6.0 - 15.0) + 10.0);
        let lerp = |t: f64, a: f64, b: f64| a + t * (b - a);
        let corner = |side: [i32; 3]| {
            let hash = side
                .iter()
                .zip(&cell)
                .fold(0, |h, (s, c)| self.at(h + c + s));
            let slope = GRADIENTS[(hash & 15) as usize];
            (0..3).fold(0.0, |sum, i| {
                sum + f64::from(slope[i]) * (part[i] - f64::from(side[i]))
            })
        };
        let row = |y, z| lerp(smooth(part[0]), corner([0, y, z]), corner([1, y, z]));
        let plane = |z| lerp(smooth(part[1]), row(0, z), row(1, z));
        lerp(smooth(part[2]), plane(0), plane(1))
    }

    /// `smear`, yüksekliği basamaklara böler; yalnız eski arazi gürültüsünde sıfırdan farklıdır.
    fn get(&self, [x, y, z]: [f64; 3], smear: f64) -> f32 {
        let raw = y;
        let [x, y, z] = [
            wrap(x) + self.offset[0],
            wrap(y) + self.offset[1],
            wrap(z) + self.offset[2],
        ];
        let (cx, cy, cz) = (floor(x), floor(y), floor(z));
        let fy = y - f64::from(cy);
        let (dx, dz) = ((x - f64::from(cx)) as f32, (z - f64::from(cz)) as f32);
        let mut dy = fy as f32;
        if smear != 0.0 {
            let limit = if raw >= 0.0 && raw < fy { raw } else { fy };
            dy = (fy - (limit / smear + f64::from(1.0e-7_f32)).floor() * smear) as f32;
        }
        let corner = |ix: i32, iy: i32, iz: i32| {
            let hash = self.at(self.at(self.at(cx + ix) + cy + iy) + cz + iz);
            let [gx, gy, gz] = GRADIENTS[(hash & 15) as usize];
            gx * (dx - ix as f32) + gy * (dy - iy as f32) + gz * (dz - iz as f32)
        };
        let (tx, ty, tz) = (smooth(dx), smooth(fy as f32), smooth(dz));
        let plane = |iz| {
            lerp(
                ty,
                lerp(tx, corner(0, 0, iz), corner(1, 0, iz)),
                lerp(tx, corner(0, 1, iz), corner(1, 1, iz)),
            )
        };
        lerp(tz, plane(0), plane(1))
    }
}

#[derive(Clone)]
struct Layer {
    perlin: Perlin,
    frequency: f64,
    amplitude: f64,
    smear: f64,
}

/// Oktavların toplamı.
pub struct Noise {
    layers: Vec<Layer>,
}

/// Gürültü dosyasındaki ayarlar; 26.3 öncesi ve sonrası yazılış buraya çevrilir.
#[derive(Clone, Debug, PartialEq)]
pub struct Octaves {
    /// İlk oktavın üssü.
    pub first: i32,
    /// Oktav başına son çarpan; sıfır olan oktav hiç üretilmez.
    pub amplitudes: Vec<f64>,
}

impl Octaves {
    /// 26.3 öncesi: `firstOctave` ve `amplitudes`.
    pub fn old(first: i32, modifiers: &[f64]) -> Self {
        let used = || (0..modifiers.len()).filter(|&i| modifiers[i] != 0.0);
        let span = match (used().next(), used().next_back()) {
            (Some(low), Some(high)) => (high - low) as f64,
            _ => 0.0,
        };
        let factor = 1.0 / 6.0 / (0.1 * (1.0 + 1.0 / (span + 1.0)));
        Self::scaled(first, modifiers, factor)
    }

    /// 26.3 ve sonrası: toplamın yayılması, hedef yayılmaya göre ayarlanır.
    pub fn new(first: i32, modifiers: &[f64], base: f64, normalize: bool) -> Self {
        /// Tek bir Perlin gürültüsünün standart sapması.
        const DEVIATION: f64 = 0.270_224_783_124_521_1;
        let mut out = Self::scaled(first, modifiers, base);
        if !normalize {
            let count = modifiers.len() as i32;
            let factor = (2_f64.powi(count) - 1.0) / 2_f64.powi(count - 1);
            out.amplitudes.iter_mut().for_each(|a| *a *= factor);
        }
        let sum: f64 = out.amplitudes.iter().map(|a| a.abs()).sum();
        let square: f64 = out.amplitudes.iter().map(|a| a * a).sum();
        if square > 0.0 {
            let factor = sum / 3.0 / (DEVIATION * square.sqrt() * 2_f64.sqrt());
            out.amplitudes.iter_mut().for_each(|a| *a *= factor);
        }
        out
    }

    fn scaled(first: i32, modifiers: &[f64], factor: f64) -> Self {
        let count = modifiers.len() as i32;
        let top = factor * 2_f64.powi(count - 1) / (2_f64.powi(count) - 1.0);
        let amplitudes = (0..).zip(modifiers).map(|(i, m)| m * top * 2_f64.powi(-i));
        Self {
            first,
            amplitudes: amplitudes.collect(),
        }
    }
}

impl Noise {
    /// Çift gürültü: aynı ayarlı iki toplam, ikincisi biraz sıkıştırılmış.
    pub fn normal(source: &Named, name: &str, octaves: &Octaves) -> Self {
        let halves = source.pair(name);
        let mut layers = Vec::new();
        // Sıra önemlidir: tek hassasiyette toplama sırası son basamağı değiştirir.
        for (octave, &amplitude) in (octaves.first..).zip(&octaves.amplitudes) {
            for (source, scale) in halves.iter().zip([1.0, SECOND]) {
                if amplitude != 0.0 {
                    layers.push(Layer {
                        perlin: source.with(&format!("octave_{octave}"), |r| Perlin::new(r)),
                        frequency: 2_f64.powi(octave) * scale,
                        amplitude,
                        smear: 0.0,
                    });
                }
            }
        }
        Self { layers }
    }

    /// Nether iklimi: oktavlar addan değil, tek üreteçten sırayla ve tersten alınır.
    pub fn nether(seed: i64, octaves: &Octaves) -> Self {
        let mut random = Legacy::new(seed);
        let mut layers = Vec::new();
        for scale in [1.0, SECOND] {
            let half = layers.len();
            for octave in (octaves.first..=0).rev() {
                let perlin = Perlin::new(&mut random);
                let index = (octave - octaves.first) as usize;
                if let Some(&amplitude) = octaves.amplitudes.get(index).filter(|a| **a != 0.0) {
                    layers.push(Layer {
                        perlin,
                        frequency: 2_f64.powi(octave) * scale,
                        amplitude,
                        smear: 0.0,
                    });
                }
            }
            layers[half..].reverse();
        }
        Self { layers }
    }

    /// Toplam gücün en çok yüzde 2'sini taşıyan en ince oktavlar olmadan.
    pub fn coarse(&self) -> Self {
        let sum = |layers: &[Layer]| layers.iter().map(|l| l.amplitude.abs()).sum::<f64>();
        let mut layers = self.layers.clone();
        layers.sort_by(|a, b| b.amplitude.abs().total_cmp(&a.amplitude.abs()));
        let limit = sum(&layers) * 0.02;
        let keep = (0..layers.len()).find(|&i| sum(&layers[i..]) <= limit);
        layers.truncate(keep.unwrap_or(layers.len()));
        Self { layers }
    }

    pub fn empty() -> Self {
        Self { layers: Vec::new() }
    }

    pub fn add(&self, points: impl Iterator<Item = [f64; 3]>, out: &mut [f32]) {
        for (point, out) in points.zip(out) {
            *out += self.get(point);
        }
    }

    /// Oyunun bulduğu değerin aynısı; yavaştır.
    pub fn exact(&self, point: [f64; 3], single: bool) -> f64 {
        self.layers.iter().fold(0.0, |sum, layer| {
            let at = point.map(|v| v * layer.frequency);
            let part = round(layer.amplitude, single) * layer.perlin.exact(at, single);
            round(sum + round(part, single), single)
        })
    }

    pub fn get(&self, point: [f64; 3]) -> f32 {
        let value = |layer: &Layer| {
            let at = point.map(|v| v * layer.frequency);
            layer.amplitude as f32 * layer.perlin.get(at, layer.smear)
        };
        self.layers.iter().map(value).sum()
    }
}

/// Oyunun hassasiyetine yuvarlar.
#[inline(always)]
pub fn round(value: f64, single: bool) -> f64 {
    if single {
        f64::from(value as f32)
    } else {
        value
    }
}

/// Arazinin üç boyutlu, eskiden kalma karışık gürültüsü.
pub struct Blended {
    low: Noise,
    high: Noise,
    main: Noise,
    scale: [f64; 2],
    factor: [f64; 2],
}

impl Blended {
    /// `scale` ve `factor`: yatay, dikey.
    pub fn new(random: &mut dyn Random, scale: [f64; 2], factor: [f64; 2], smear: f64) -> Self {
        let scale = scale.map(|s| s * 684.412);
        let mut stack = |octaves: i32, smear: f64, value: f64| {
            let mut layers = Vec::new();
            for i in 0..octaves {
                let frequency = 2_f64.powi(-i);
                layers.push(Layer {
                    perlin: Perlin::new(random),
                    frequency,
                    amplitude: value / (2_f64.powi(octaves) - 1.0) * 2_f64.powi(i),
                    smear: smear * frequency,
                });
            }
            Noise { layers }
        };
        let smear = scale[1] * smear;
        let limit = f64::from(0.999_984_74_f32);
        Self {
            low: stack(16, smear, limit),
            high: stack(16, smear, limit),
            main: stack(8, smear / factor[1], 12.75),
            scale,
            factor,
        }
    }

    pub fn get(&self, [x, y, z]: [f64; 3]) -> f32 {
        let at = [x * self.scale[0], y * self.scale[1], z * self.scale[0]];
        let [h, v] = self.factor;
        let choice = self.main.get([at[0] / h, at[1] / v, at[2] / h]) + 0.5;
        if choice <= 0.0 {
            self.low.get(at)
        } else if choice >= 1.0 {
            self.high.get(at)
        } else {
            lerp(choice, self.low.get(at), self.high.get(at))
        }
    }
}

/// Bir ekseni hep sıfır olan gürültü.
pub struct Flat {
    layers: Vec<FlatLayer>,
}

struct FlatLayer {
    frequency: f64,
    offset: [f64; 2],
    amplitude: f32,
    /// Sabit eksen y ise iki yarı `lower`/`upper` ile ayrılır, z ise ikisi aynıdır.
    first: [[u8; 256]; 2],
    last: [[u8; 256]; 2],
    /// Sabit eksenin iki yanındaki eğim çifti için hazır `a*u + b*v + c` katsayıları.
    slopes: [[f32; 3]; 256],
}

/// [`Flat`] için hangi eksenin sabit olduğu.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fixed {
    Y,
    Z,
}

impl Flat {
    pub fn new(noise: &Noise, fixed: Fixed) -> Self {
        let layers = noise
            .layers
            .iter()
            .map(|layer| FlatLayer::new(layer, fixed));
        Self {
            layers: layers.collect(),
        }
    }

    /// Noktalardaki değeri `out`a ekler. `us` ve `vs`, sabit olmayan iki eksendir.
    pub fn add(&self, us: &[f64], vs: &[f64], factor: f32, out: &mut [f32]) {
        let far = us.iter().chain(vs).fold(0.0, |m: f64, v| m.max(v.abs()));
        for layer in &self.layers {
            let wraps = far * layer.frequency >= WRAP / 2.0;
            layer.add(us, vs, wraps, factor, out);
        }
    }
}

impl FlatLayer {
    fn new(layer: &Layer, fixed: Fixed) -> Self {
        let Perlin { offset, table } = &layer.perlin;
        let at = |i: usize| usize::from(table[i & 255]);
        let (axis, u, v) = match fixed {
            Fixed::Y => (1, 0, 2),
            Fixed::Z => (2, 0, 1),
        };
        let cell = offset[axis].floor();
        let d = (offset[axis] - cell) as f32;
        let (cell, t) = (cell as usize, smooth(d));
        let by = |f: &dyn Fn(usize) -> usize| std::array::from_fn(|i| f(i) as u8);
        let (first, last) = match fixed {
            Fixed::Y => (
                [by(&|x| at(at(x) + cell)), by(&|x| at(at(x) + cell + 1))],
                [by(&at), by(&at)],
            ),
            Fixed::Z => (
                [by(&at), by(&at)],
                [by(&|h| at(at(h) + cell)), by(&|h| at(at(h) + cell + 1))],
            ),
        };
        let slopes = std::array::from_fn(|pair| {
            let (near, far) = (GRADIENTS[pair & 15], GRADIENTS[pair >> 4]);
            [
                lerp(t, near[u], far[u]),
                lerp(t, near[v], far[v]),
                lerp(t, near[axis] * d, far[axis] * (d - 1.0)),
            ]
        });
        Self {
            frequency: layer.frequency,
            offset: [offset[u], offset[v]],
            amplitude: layer.amplitude as f32,
            first,
            last,
            slopes,
        }
    }

    fn slope(&self, u: i32, v: i32) -> [f32; 3] {
        let hash = |side: usize| {
            let first = i32::from(self.first[side][(u & 255) as usize]);
            usize::from(self.last[side][((first + v) & 255) as usize] & 15)
        };
        self.slopes[hash(0) | (hash(1) << 4)]
    }

    /// Hücrenin dört köşesi. Kaydırma katsayıların içindedir: her köşe `a*du + b*dv + c`.
    fn corners(&self, [u, v]: [i32; 2]) -> [f32; 12] {
        let mut out = [0.0; 12];
        for (i, out) in out.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let (right, down) = (i & 1, i >> 1);
            let [a, b, c] = self.slope(u + right as i32, v + down as i32);
            *out = [a, b, c - a * right as f32 - b * down as f32];
        }
        out
    }

    /// Noktalar öbek öbek işlenir; derleyici öbeği vektör komutlarına çevirir.
    fn add(&self, us: &[f64], vs: &[f64], wraps: bool, factor: f32, out: &mut [f32]) {
        let amplitude = self.amplitude * factor;
        let mut corners = [0.0; 12];
        let mut last = [i32::MIN; 2];
        // Köşeler, öbeğin noktaları boyunca yan yana.
        let mut wide = [[0.0_f32; LANES]; 12];
        let mut wide_cell = None;
        let blocks = us.chunks(LANES).zip(vs.chunks(LANES));
        for ((us, vs), out) in blocks.zip(out.chunks_mut(LANES)) {
            let (cu, du) = self.split(us, 0, wraps);
            let (cv, dv) = self.split(vs, 1, wraps);
            let first = [cu[0], cv[0]];
            let same = cu.iter().fold(0, |d, c| d | (c ^ first[0]))
                | cv.iter().fold(0, |d, c| d | (c ^ first[1]))
                == 0;
            if !same || wide_cell != Some(first) {
                for k in 0..LANES {
                    let cell = [cu[k], cv[k]];
                    if cell != last {
                        last = cell;
                        corners = self.corners(cell);
                    }
                    for (wide, one) in wide.iter_mut().zip(&corners) {
                        wide[k] = *one;
                    }
                }
                wide_cell = same.then_some(first);
            }
            let mut block = [0.0_f32; LANES];
            for k in 0..LANES {
                let (du, dv) = (du[k], dv[k]);
                let corner = |i: usize| wide[i][k] * du + wide[i + 1][k] * dv + wide[i + 2][k];
                let tu = smooth(du);
                let (near, far) = (
                    lerp(tu, corner(0), corner(3)),
                    lerp(tu, corner(6), corner(9)),
                );
                block[k] = amplitude * lerp(smooth(dv), near, far);
            }
            for (out, value) in out.iter_mut().zip(block) {
                *out += value;
            }
        }
    }

    /// Bir öbeğin hücreleri ve hücre içindeki yerleri. Kısa öbeğin boşu son noktayla dolar.
    #[inline(always)]
    fn split(&self, from: &[f64], side: usize, wraps: bool) -> ([i32; LANES], [f32; LANES]) {
        /// Bununla toplanan sayının tam kısmı alt 32 bite düşer (yuvarlayarak).
        const ROUND: f64 = 6_755_399_441_055_744.0;
        let mut at = [0.0; LANES];
        if let Ok(from) = <&[f64; LANES]>::try_from(from) {
            at = *from;
        } else {
            at.fill(from[from.len() - 1]);
            at[..from.len()].copy_from_slice(from);
        }
        at.iter_mut().for_each(|v| *v *= self.frequency);
        if wraps {
            at.iter_mut().for_each(|v| *v = wrap(*v));
        }
        let mut cells = [0; LANES];
        let mut parts = [0.0; LANES];
        for k in 0..LANES {
            let x = at[k] + self.offset[side];
            // Tam sayıda bir önceki hücrenin ucu da çıkabilir; gürültü orada süreklidir.
            let whole = x - 0.5 + ROUND;
            cells[k] = whole.to_bits() as i32;
            parts[k] = (x - (whole - ROUND)) as f32;
        }
        (cells, parts)
    }
}

const LANES: usize = 8;

/// End adalarının yerini belirleyen iki boyutlu simpleks gürültüsü.
pub struct Simplex {
    table: [u8; 256],
    /// 16×16 chunk'lık bloklardaki adalar; komşu noktalar aynı blokları sorar.
    blocks: Mutex<HashMap<[i32; 2], Vec<Island>>>,
}

#[derive(Clone, Copy)]
struct Island {
    /// Ortasının chunk'ı.
    at: [i32; 2],
    /// Yükseklik, ortadan uzaklaştıkça bununla çarpılarak düşer.
    slope: f32,
}

impl Simplex {
    /// Bundan çok blok birikirse baştan başlanır (~1 MB).
    const MAX_BLOCKS: usize = 1 << 14;

    /// Dış adaların 8 blokluk karelerdeki yüksekliği (-100 … 80).
    pub fn islands(&self, squares: impl Iterator<Item = [i32; 2]>, out: &mut [f32]) {
        let mut blocks = self.blocks.lock().unwrap_or_else(PoisonError::into_inner);
        let mut last = ([i32::MIN; 2], 0.0);
        for (square, out) in squares.zip(out) {
            if last.0 != square {
                last = (square, self.island(&mut blocks, square));
            }
            *out = last.1;
        }
    }

    fn island(&self, blocks: &mut HashMap<[i32; 2], Vec<Island>>, square: [i32; 2]) -> f32 {
        const NEAR: i32 = 12;
        // Oyundaki gibi sıfıra doğru böler; eksi tarafta da böyledir.
        let ([cx, cz], [sx, sz]) = (square.map(|v| v / 2), square.map(|v| v % 2));
        let mut best = -100.0_f32;
        for bz in (cz - NEAR) >> 4..=(cz + NEAR) >> 4 {
            for bx in (cx - NEAR) >> 4..=(cx + NEAR) >> 4 {
                if blocks.len() >= Self::MAX_BLOCKS {
                    blocks.clear();
                }
                for island in blocks.entry([bx, bz]).or_insert_with(|| self.block(bx, bz)) {
                    let (dx, dz) = (island.at[0] - cx, island.at[1] - cz);
                    if dx.abs() <= NEAR && dz.abs() <= NEAR {
                        let (x, z) = ((sx - dx * 2) as f32, (sz - dz * 2) as f32);
                        let height = 100.0 - (x * x + z * z).sqrt() * island.slope;
                        best = best.max(height.min(80.0));
                    }
                }
            }
        }
        best
    }

    fn block(&self, bx: i32, bz: i32) -> Vec<Island> {
        let mut found = Vec::new();
        for i in 0..256 {
            let (x, z) = (bx * 16 + i % 16, bz * 16 + i / 16);
            let far = i64::from(x) * i64::from(x) + i64::from(z) * i64::from(z) > 4096;
            if far && self.get(f64::from(x), f64::from(z)) < -0.9 {
                let (ax, az) = ((x as f32).abs(), (z as f32).abs());
                found.push(Island {
                    at: [x, z],
                    slope: (ax * 3439.0 + az * 147.0) % 13.0 + 9.0,
                });
            }
        }
        found
    }

    /// End, dünya tohumundan bu kadar sayı atladıktan sonra başlar.
    pub fn end(seed: i64) -> Self {
        let mut random = Legacy::new(seed);
        random.skip(17_292);
        Self {
            table: Perlin::new(&mut random).table,
            blocks: Mutex::default(),
        }
    }

    fn at(&self, index: i32) -> i32 {
        i32::from(self.table[(index & 255) as usize])
    }

    fn get(&self, x: f64, y: f64) -> f32 {
        let root = 3_f64.sqrt();
        let (skew, unskew) = (0.5 * (root - 1.0), (3.0 - root) / 6.0);
        let s = (x + y) * skew;
        let (i, j) = ((x + s).floor() as i32, (y + s).floor() as i32);
        let t = f64::from(i.wrapping_add(j)) * unskew;
        let (x0, y0) = (x - (f64::from(i) - t), y - (f64::from(j) - t));
        let (i1, j1) = if x0 > y0 { (1, 0) } else { (0, 1) };
        let corner = |di: i32, dj: i32, x: f64, y: f64| {
            let hash = self.at((i & 255) + di + self.at((j & 255) + dj)) % 12;
            let [gx, gy, _] = GRADIENTS[hash as usize];
            let fall = 0.5 - x * x - y * y;
            if fall < 0.0 {
                0.0
            } else {
                fall.powi(4) * (f64::from(gx) * x + f64::from(gy) * y)
            }
        };
        let sum = corner(0, 0, x0, y0)
            + corner(
                i1,
                j1,
                x0 - f64::from(i1) + unskew,
                y0 - f64::from(j1) + unskew,
            )
            + corner(1, 1, x0 - 1.0 + 2.0 * unskew, y0 - 1.0 + 2.0 * unskew);
        (70.0 * sum) as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flat_equals_full() {
        let source = Named::new(77, false);
        let octaves = Octaves::old(-5, &[1.0, 0.0, 2.0, 1.0]);
        let noise = Noise::normal(&source, "minecraft:deneme", &octaves);
        let us: Vec<f64> = (0..500).map(|i| f64::from(i) * 1.7 - 300.0).collect();
        let vs: Vec<f64> = (0..500).map(|i| f64::from(i % 37) * -9.3).collect();
        for fixed in [Fixed::Y, Fixed::Z] {
            let mut fast = vec![0.0; 500];
            Flat::new(&noise, fixed).add(&us, &vs, 1.0, &mut fast);
            for i in 0..500 {
                let full = noise.get(match fixed {
                    Fixed::Y => [us[i], 0.0, vs[i]],
                    Fixed::Z => [us[i], vs[i], 0.0],
                });
                assert!(
                    (full - fast[i]).abs() < 1e-5,
                    "{fixed:?} {i}: {full} {}",
                    fast[i]
                );
            }
        }
    }

    #[test]
    fn both_spellings_agree() {
        // Aynı gürültünün 26.1 ve 26.3'teki yazılışı.
        let old = Octaves::old(-10, &[1.5, 0.0, 1.0, 0.0, 0.0, 0.0]);
        let new = Octaves::new(
            -10,
            &[1.5, 0.0, 1.0, 0.0, 0.0, 0.0],
            1.245_300_792_671_347_3,
            true,
        );
        for (a, b) in old.amplitudes.iter().zip(&new.amplitudes) {
            assert!((a - b).abs() < 1e-9, "{a} {b}");
        }
    }
}
