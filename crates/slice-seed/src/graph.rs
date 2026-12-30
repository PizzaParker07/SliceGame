//! Yoğunluk işlevleri: JSON'dan kurulan hesap ağı ve onu çok nokta için birden çalıştıran yer.
//!
//! Ağ kurulurken aynı alt işlev bir kez yazılır (oyunun `cache` düğümlerinin yaptığı iş), sabitler
//! toplanır, dünya karışması gibi hep aynı değeri veren düğümler düşer. Değerler tek hassasiyetli
//! tutulur: 26.3'ten beri oyun da öyle yapar, öncekilerde fark on binde birin altındadır.

use std::collections::HashMap;
use std::sync::Arc;

use serde_json::Value;

use crate::noise::{self, Blended, Fixed, Flat, Noise, Octaves, Simplex, lerp};
use crate::random::Named;
use crate::rules::{Error, Result, Rules, full_name};

pub type Id = usize;

enum Op {
    Const(f32),
    /// Tek eksende doğrusal, uçlarda sabit.
    Gradient {
        axis: usize,
        from: i32,
        low: i32,
        high: i32,
        value: f32,
        slope: f32,
    },
    Noise {
        noise: Arc<Noise>,
        scale: [f64; 2],
        shift: [Option<Id>; 3],
    },
    /// Yüksekliğe bakmayan gürültü.
    Flat {
        noise: Arc<Flat>,
        full: Arc<Noise>,
        scale: f64,
        shift: [Option<Id>; 2],
    },
    /// Kaydırma gürültüsü; `swap`, z yönündekidir.
    Shift {
        noise: Arc<Flat>,
        full: Arc<Noise>,
        swap: bool,
    },
    /// Üç eksende kaydırma gürültüsü.
    Shift3(Arc<Noise>),
    Blended(Arc<Blended>),
    EndIslands {
        noise: Arc<Simplex>,
        center: bool,
    },
    DistanceTo([i32; 3], Metric),
    Map(Map, Id),
    Clamp(Id, f32, f32),
    Pair(Pair, Id, Id),
    Lerp(Id, Id, Id),
    Choice {
        input: Id,
        low: f32,
        high: f32,
        inside: Id,
        outside: Id,
    },
    Select {
        input: Id,
        limits: Vec<f32>,
        options: Vec<Id>,
    },
    Spline(Box<Spline>),
    Rare {
        input: Id,
        noise: Arc<Noise>,
        flat: bool,
    },
    /// Hücre köşelerinde hesaplanıp aradaki noktalara doğrusal yayılır.
    Cells {
        input: Id,
        size: [i32; 3],
    },
    Slice {
        input: Id,
        axis: usize,
        at: i32,
    },
    Top {
        density: Id,
        upper: Id,
        lower: i32,
        step: i32,
    },
}

#[derive(Clone, Copy, Debug)]
enum Metric {
    Euclidean,
    Squared,
    Manhattan,
    Chebyshev,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Map {
    Abs,
    Square,
    Cube,
    Sqrt,
    /// Eksi değer bu sayıyla çarpılır.
    Leaky(f32),
    Reciprocal,
    Squeeze,
    Log,
    Sign,
    Floor,
    Ceil,
    Round,
    /// Oyunun bu adımı tek hassasiyetle yaptığını söyler; toplu yolda etkisizdir.
    Single,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Pair {
    Add,
    Sub,
    Mul,
    Div,
    Min,
    Max,
    Pow,
}

enum Spline {
    Const(f32),
    Points {
        input: Id,
        at: Vec<f32>,
        slopes: Vec<f32>,
        values: Vec<Spline>,
    },
}

struct Node {
    op: Op,
    /// Yüksekliğe bağlı mı?
    tall: bool,
}

#[derive(Default)]
pub struct Graph {
    nodes: Vec<Node>,
}

/// Bir ağın çalışma belleği: aynı anda hesaplanan noktalar ve düğümlerin değerleri.
pub struct Points {
    xs: Vec<i32>,
    ys: Vec<i32>,
    zs: Vec<i32>,
    values: Vec<Option<Vec<f32>>>,
    spare: Vec<Vec<f32>>,
    us: Vec<f64>,
    vs: Vec<f64>,
}

impl Points {
    pub fn new(xs: Vec<i32>, zs: Vec<i32>, y: i32) -> Self {
        Self {
            ys: vec![y; xs.len()],
            xs,
            zs,
            values: Vec::new(),
            spare: Vec::new(),
            us: Vec::new(),
            vs: Vec::new(),
        }
    }

    /// Yeni yer: bütün değerler unutulur, bellek yeniden kullanılır.
    pub fn move_to(&mut self, fill: impl Fn(usize) -> [i32; 2], y: i32) {
        for i in 0..self.xs.len() {
            [self.xs[i], self.zs[i]] = fill(i);
        }
        self.ys.fill(y);
        self.spare
            .extend(self.values.iter_mut().filter_map(Option::take));
    }

    /// Yalnız yükseklik değişir; yüksekliğe bakmayan düğümler yerinde kalır.
    pub fn set_heights(&mut self, graph: &Graph, height: impl Fn(usize) -> i32) {
        for (i, y) in self.ys.iter_mut().enumerate() {
            *y = height(i);
        }
        for (value, node) in self.values.iter_mut().zip(&graph.nodes) {
            if node.tall {
                self.spare.extend(value.take());
            }
        }
    }

    fn at(&self, i: usize) -> [i32; 3] {
        [self.xs[i], self.ys[i], self.zs[i]]
    }

    fn fresh(&mut self) -> Vec<f32> {
        let mut out = self.spare.pop().unwrap_or_default();
        out.clear();
        out.resize(self.xs.len(), 0.0);
        out
    }
}

/// Tek noktada, oyunun hassasiyetiyle hesap.
///
/// Toplu yol tek hassasiyettedir ve son basamakta oyundan ayrılabilir. Bu, biyomu on binlerce
/// hücrede bir değiştirir. Hücreleri sayarak yer seçen kaleler için o kadarı bile fazladır.
pub struct Exact<'g> {
    graph: &'g Graph,
    single: bool,
    at: [i32; 3],
    known: Vec<Option<f64>>,
}

impl<'g> Exact<'g> {
    /// `single`: sürüm 26.3 ya da sonrası mı?
    pub fn new(graph: &'g Graph, single: bool) -> Self {
        Self {
            graph,
            single,
            at: [0; 3],
            known: vec![None; graph.nodes.len()],
        }
    }

    pub fn move_to(&mut self, at: [i32; 3]) {
        self.at = at;
        self.known.fill(None);
    }

    /// `None`: bu işlevin kesin yolu yok (iklimde kullanılmayanlar).
    pub fn value(&mut self, id: Id) -> Option<f64> {
        if let Some(value) = self.known[id] {
            return Some(value);
        }
        let value = noise::round(self.compute(id)?, self.single);
        self.known[id] = Some(value);
        Some(value)
    }

    fn moved(&mut self, shift: Option<Id>) -> Option<f64> {
        shift.map_or(Some(0.0), |id| self.value(id))
    }

    fn compute(&mut self, id: Id) -> Option<f64> {
        let graph = self.graph;
        let [x, y, z] = self.at.map(f64::from);
        Some(match &graph.nodes[id].op {
            Op::Const(value) => f64::from(*value),
            Op::Gradient {
                axis,
                from,
                low,
                high,
                value,
                slope,
            } => {
                let along = self.at[*axis].clamp(*low, *high) - from;
                f64::from(*value) + f64::from(along) * f64::from(*slope)
            }
            Op::Noise {
                noise,
                scale: [h, v],
                shift,
            } => {
                let at = [
                    x * h + self.moved(shift[0])?,
                    y * v + self.moved(shift[1])?,
                    z * h + self.moved(shift[2])?,
                ];
                noise.exact(at, self.single)
            }
            Op::Flat {
                full, scale, shift, ..
            } => {
                let at = [
                    x * scale + self.moved(shift[0])?,
                    0.0,
                    z * scale + self.moved(shift[1])?,
                ];
                full.exact(at, self.single)
            }
            Op::Shift { full, swap, .. } => {
                let at = if *swap { [z, x, 0.0] } else { [x, 0.0, z] };
                full.exact(at.map(|v| v * 0.25), self.single) * 4.0
            }
            Op::Shift3(noise) => noise.exact([x, y, z].map(|v| v * 0.25), self.single) * 4.0,
            Op::Map(map, input) => {
                let v = self.value(*input)?;
                match map {
                    Map::Single => f64::from(v as f32),
                    Map::Abs => v.abs(),
                    Map::Square => v * v,
                    Map::Cube => noise::round(v * v, self.single) * v,
                    Map::Leaky(factor) if v <= 0.0 => v * f64::from(*factor),
                    Map::Leaky(_) => v,
                    _ => return None,
                }
            }
            Op::Clamp(input, low, high) => {
                let v = self.value(*input)?;
                v.max(f64::from(*low)).min(f64::from(*high))
            }
            Op::Pair(pair, left, right) => {
                let (a, b) = (self.value(*left)?, self.value(*right)?);
                match pair {
                    Pair::Add => a + b,
                    Pair::Sub => a - b,
                    Pair::Mul => a * b,
                    Pair::Min => a.min(b),
                    Pair::Max => a.max(b),
                    Pair::Div | Pair::Pow => return None,
                }
            }
            Op::Choice {
                input,
                low,
                high,
                inside,
                outside,
            } => {
                let v = self.value(*input)?;
                let is_inside = v >= f64::from(*low) && v < f64::from(*high);
                self.value(if is_inside { *inside } else { *outside })?
            }
            Op::Spline(spline) => {
                let mut whole = true;
                spline.inputs(&mut |id| whole &= self.value(id).is_some());
                if !whole {
                    return None;
                }
                f64::from(spline.get(&|id| self.known[id].map_or(0.0, |v| v as f32)))
            }
            _ => return None,
        })
    }
}

impl Graph {
    /// Düğümün bu noktalardaki değerleri.
    pub fn values<'p>(&self, points: &'p mut Points, id: Id) -> &'p [f32] {
        self.fill(points, id);
        points.values[id].as_deref().unwrap_or(&[])
    }

    pub fn constant(&self, id: Id) -> Option<f32> {
        match self.nodes[id].op {
            Op::Const(value) => Some(value),
            _ => None,
        }
    }

    fn fill(&self, points: &mut Points, id: Id) {
        if points.values.len() < self.nodes.len() {
            points.values.resize_with(self.nodes.len(), || None);
        }
        if points.values[id].is_none() {
            let out = self.compute(points, id);
            points.values[id] = Some(out);
        }
    }

    /// `id`nin değerlerini `out`un üstüne işler.
    fn mix(&self, points: &mut Points, id: Id, out: &mut [f32], f: impl Fn(f32, f32) -> f32) {
        for (out, value) in out.iter_mut().zip(self.values(points, id)) {
            *out = f(*out, *value);
        }
    }

    fn copy(&self, points: &mut Points, id: Id) -> Vec<f32> {
        let mut out = points.fresh();
        out.copy_from_slice(self.values(points, id));
        out
    }

    fn compute(&self, points: &mut Points, id: Id) -> Vec<f32> {
        match &self.nodes[id].op {
            Op::Const(value) => {
                let mut out = points.fresh();
                out.fill(*value);
                out
            }
            Op::Gradient {
                axis,
                from,
                low,
                high,
                value,
                slope,
            } => {
                let mut out = points.fresh();
                let along = [&points.xs, &points.ys, &points.zs][*axis];
                for (out, at) in out.iter_mut().zip(along) {
                    *out = value + (at.clamp(low, high) - from) as f32 * slope;
                }
                out
            }
            Op::Flat {
                noise,
                scale,
                shift,
                ..
            } => {
                let mut out = points.fresh();
                let mut axes = [&mut points.us, &mut points.vs].map(std::mem::take);
                for (side, axis) in axes.iter_mut().enumerate() {
                    axis.clear();
                    let from = if side == 0 { &points.xs } else { &points.zs };
                    axis.extend(from.iter().map(|&v| f64::from(v) * scale));
                    if let Some(shift) = shift[side] {
                        for (at, by) in axis.iter_mut().zip(self.values(points, shift)) {
                            *at += f64::from(*by);
                        }
                    }
                }
                noise.add(&axes[0], &axes[1], 1.0, &mut out);
                [points.us, points.vs] = axes;
                out
            }
            Op::Shift { noise, swap, .. } => {
                let mut out = points.fresh();
                let quarter = |from: &[i32], to: &mut Vec<f64>| {
                    to.clear();
                    to.extend(from.iter().map(|&v| f64::from(v) * 0.25));
                };
                quarter(&points.xs, &mut points.us);
                quarter(&points.zs, &mut points.vs);
                let (us, vs) = if *swap {
                    (&points.vs, &points.us)
                } else {
                    (&points.us, &points.vs)
                };
                noise.add(us, vs, 4.0, &mut out);
                out
            }
            Op::Noise {
                noise,
                scale,
                shift,
            } => {
                for shift in shift.iter().flatten() {
                    self.fill(points, *shift);
                }
                let mut out = points.fresh();
                let by = shift.map(|id| id.and_then(|id| points.values[id].as_deref()));
                let at = (0..out.len()).map(|i| {
                    let [x, y, z] = points.at(i).map(f64::from);
                    let by = by.map(|by| by.map_or(0.0, |by| f64::from(by[i])));
                    [
                        x * scale[0] + by[0],
                        y * scale[1] + by[1],
                        z * scale[0] + by[2],
                    ]
                });
                noise.add(at, &mut out);
                out
            }
            Op::Shift3(noise) => self.each(points, |at| {
                noise.get(at.map(|v| f64::from(v) * 0.25)) * 4.0
            }),
            Op::Blended(noise) => self.each(points, |at| noise.get(at.map(f64::from))),
            Op::EndIslands { noise, center } => {
                let mut out = points.fresh();
                let square = |i: usize| [points.xs[i] / 8, points.zs[i] / 8];
                noise.islands((0..out.len()).map(square), &mut out);
                for (i, out) in out.iter_mut().enumerate() {
                    if *center {
                        let [x, z] = square(i).map(|v| v as f32);
                        let main = 100.0 - (x * x + z * z).sqrt() * 8.0;
                        *out = out.max(main.clamp(-100.0, 80.0));
                    }
                    *out = (*out - 8.0) / 128.0;
                }
                out
            }
            Op::DistanceTo(to, metric) => self.each(points, |at| {
                let [x, y, z] = [0, 1, 2].map(|i| (to[i] - at[i]) as f32);
                match metric {
                    Metric::Euclidean => (x * x + y * y + z * z).sqrt(),
                    Metric::Squared => x * x + y * y + z * z,
                    Metric::Manhattan => x.abs() + y.abs() + z.abs(),
                    Metric::Chebyshev => x.abs().max(y.abs()).max(z.abs()),
                }
            }),
            Op::Map(map, input) => {
                let mut out = self.copy(points, *input);
                map.apply(&mut out);
                out
            }
            Op::Clamp(input, low, high) => {
                let mut out = self.copy(points, *input);
                out.iter_mut().for_each(|v| *v = v.max(*low).min(*high));
                out
            }
            Op::Pair(pair, left, right) => {
                let mut out = self.copy(points, *left);
                match pair {
                    Pair::Add => self.mix(points, *right, &mut out, |a, b| a + b),
                    Pair::Sub => self.mix(points, *right, &mut out, |a, b| a - b),
                    // Dağsız yerde sivrilik sıfırdır; pahalı gürültüsü hiç hesaplanmaz.
                    Pair::Mul if out.iter().all(|v| *v == 0.0) => {}
                    Pair::Mul => self.mix(points, *right, &mut out, |a, b| a * b),
                    Pair::Div => {
                        self.mix(
                            points,
                            *right,
                            &mut out,
                            |a, b| {
                                if a == 0.0 { 0.0 } else { a / b }
                            },
                        )
                    }
                    Pair::Min => self.mix(points, *right, &mut out, f32::min),
                    Pair::Max => self.mix(points, *right, &mut out, f32::max),
                    Pair::Pow => self.mix(points, *right, &mut out, f32::powf),
                }
                out
            }
            Op::Lerp(t, a, b) => {
                let mut out = self.copy(points, *a);
                self.fill(points, *b);
                self.fill(points, *t);
                let (Some(t), Some(b)) = (&points.values[*t], &points.values[*b]) else {
                    return out;
                };
                for ((out, t), b) in out.iter_mut().zip(t).zip(b) {
                    *out = lerp(*t, *out, *b);
                }
                out
            }
            Op::Choice {
                input,
                low,
                high,
                inside,
                outside,
            } => {
                let pick = |v: f32| usize::from(!(v >= *low && v < *high));
                self.choose(points, *input, &[*inside, *outside], pick)
            }
            Op::Select {
                input,
                limits,
                options,
            } => {
                let pick = |v: f32| limits.iter().take_while(|limit| v >= **limit).count();
                self.choose(points, *input, options, pick)
            }
            Op::Spline(spline) => {
                spline.inputs(&mut |id| self.fill(points, id));
                let mut out = points.fresh();
                for (i, out) in out.iter_mut().enumerate() {
                    let input = |id: Id| points.values[id].as_ref().map_or(0.0, |v| v[i]);
                    *out = spline.get(&input);
                }
                out
            }
            Op::Rare { input, noise, flat } => {
                let mut out = self.copy(points, *input);
                for (i, out) in out.iter_mut().enumerate() {
                    let rarity = rarity(*out, *flat);
                    let at = points.at(i).map(|v| f64::from(v) / rarity);
                    *out = rarity as f32 * noise.get(at).abs();
                }
                out
            }
            Op::Cells { input, size } => self.cells(points, *input, *size),
            Op::Slice { input, axis, at } => {
                let mut moved = Points::new(points.xs.clone(), points.zs.clone(), 0);
                moved.ys.clone_from(&points.ys);
                [&mut moved.xs, &mut moved.ys, &mut moved.zs][*axis].fill(*at);
                self.values(&mut moved, *input).to_vec()
            }
            Op::Top {
                density,
                upper,
                lower,
                step,
            } => {
                let mut out = self.copy(points, *upper);
                for (i, out) in out.iter_mut().enumerate() {
                    let mut y = (*out / *step as f32).floor() as i32 * step;
                    let mut one = Points::new(vec![points.xs[i]], vec![points.zs[i]], y);
                    while y > *lower && self.values(&mut one, *density)[0] <= 0.0 {
                        y -= step;
                        one.set_heights(self, |_| y);
                    }
                    *out = y.max(*lower) as f32;
                }
                out
            }
        }
    }

    fn each(&self, points: &mut Points, f: impl Fn([i32; 3]) -> f32) -> Vec<f32> {
        let mut out = points.fresh();
        for (i, out) in out.iter_mut().enumerate() {
            *out = f(points.at(i));
        }
        out
    }

    /// Her noktada `pick`in gösterdiği seçenek. Kimsenin seçmediği seçenek hesaplanmaz.
    fn choose(
        &self,
        points: &mut Points,
        input: Id,
        options: &[Id],
        pick: impl Fn(f32) -> usize,
    ) -> Vec<f32> {
        let mut out = self.copy(points, input);
        let picks: Vec<usize> = out.iter().map(|v| pick(*v)).collect();
        for (k, &option) in options.iter().enumerate() {
            if picks.contains(&k) {
                let values = self.values(points, option);
                for (i, _) in picks.iter().enumerate().filter(|(_, pick)| **pick == k) {
                    out[i] = values[i];
                }
            }
        }
        out
    }

    fn cells(&self, points: &Points, input: Id, size: [i32; 3]) -> Vec<f32> {
        // Aynı hücredeki noktalar köşeleri paylaşır; her köşe bir kez hesaplanır.
        let mut known: HashMap<[i32; 3], usize> = HashMap::new();
        let mut moved = Points::new(Vec::new(), Vec::new(), 0);
        let mut parts = Vec::with_capacity(points.xs.len() * 8);
        for i in 0..points.xs.len() {
            let at = points.at(i);
            for corner in 0..8 {
                let mut weight = 1.0;
                let place = std::array::from_fn(|k| {
                    let side = corner >> k & 1;
                    let part = at[k].rem_euclid(size[k]) as f32 / size[k] as f32;
                    weight *= if side == 0 { 1.0 - part } else { part };
                    (at[k].div_euclid(size[k]) + side) * size[k]
                });
                if weight > 0.0 {
                    let index = *known.entry(place).or_insert_with(|| {
                        moved.xs.push(place[0]);
                        moved.ys.push(place[1]);
                        moved.zs.push(place[2]);
                        moved.xs.len() - 1
                    });
                    parts.push((i, index, weight));
                }
            }
        }
        let values = self.values(&mut moved, input);
        let mut out = vec![0.0; points.xs.len()];
        for (i, index, weight) in parts {
            out[i] += weight * values[index];
        }
        out
    }

    /// Yoğunluğu yükseklikle doğrusal azalan arazi. Öyleyse yüzey aranmaz, tek adımda bulunur.
    pub fn level(&self, id: Id) -> Option<Level> {
        let id = self.peel(id);
        let mut level = Level {
            parts: Vec::new(),
            slope: 0.0,
        };
        (self.split(id, &mut level) && level.slope < 0.0).then_some(level)
    }

    /// İşareti değiştirmeyen dış katmanları soyar.
    fn peel(&self, mut id: Id) -> Id {
        loop {
            id = match &self.nodes[id].op {
                Op::Map(Map::Leaky(_) | Map::Squeeze | Map::Cube | Map::Single, input) => *input,
                Op::Pair(Pair::Mul, left, right) if self.least(*right) > 0.0 => *left,
                Op::Pair(Pair::Mul, left, right) if self.least(*left) > 0.0 => *right,
                _ => return id,
            }
        }
    }

    /// Değerin inemeyeceği bir alt sınır.
    fn least(&self, id: Id) -> f32 {
        match &self.nodes[id].op {
            Op::Const(value) => *value,
            Op::Spline(spline) => spline.least(),
            Op::Map(Map::Single, input) => self.least(*input),
            Op::Pair(Pair::Add, left, right) => self.least(*left) + self.least(*right),
            _ => f32::MIN,
        }
    }

    fn split(&self, id: Id, level: &mut Level) -> bool {
        match &self.nodes[id].op {
            Op::Pair(Pair::Add, left, right) => {
                return self.split(*left, level) && self.split(*right, level);
            }
            Op::Gradient { axis: 1, slope, .. } => level.slope += slope,
            _ if self.nodes[id].tall => return false,
            _ => {}
        }
        level.parts.push(id);
        true
    }
}

/// Yüksekliği tek adımda bulunan arazi.
pub struct Level {
    /// Toplamı yoğunluğu veren düğümler; biri yükseklik eğimidir.
    pub parts: Vec<Id>,
    /// Blok başına değişim, eksi.
    pub slope: f32,
}

impl Map {
    fn apply(self, out: &mut [f32]) {
        let mut each = |f: fn(f32) -> f32| out.iter_mut().for_each(|v| *v = f(*v));
        match self {
            Self::Abs => each(f32::abs),
            Self::Square => each(|v| v * v),
            Self::Cube => each(|v| v * v * v),
            Self::Sqrt => each(f32::sqrt),
            Self::Leaky(factor) => {
                for v in out {
                    *v = if *v > 0.0 { *v } else { *v * factor };
                }
            }
            Self::Reciprocal => each(|v| 1.0 / v),
            Self::Squeeze => each(|v| {
                let v = v.clamp(-1.0, 1.0);
                v / 2.0 - v * v * v / 24.0
            }),
            Self::Log => each(f32::ln),
            Self::Sign => each(|v| if v == 0.0 { 0.0 } else { v.signum() }),
            Self::Floor => each(f32::floor),
            Self::Ceil => each(f32::ceil),
            Self::Round => each(f32::round),
            Self::Single => {}
        }
    }
}

fn rarity(value: f32, flat: bool) -> f64 {
    let steps: &[(f32, f64)] = if flat {
        &[(-0.75, 0.5), (-0.5, 0.75), (0.5, 1.0), (0.75, 2.0)]
    } else {
        &[(-0.5, 0.75), (0.0, 1.0), (0.5, 1.5)]
    };
    let last = if flat { 3.0 } else { 2.0 };
    let found = steps.iter().find(|(limit, _)| value < *limit);
    found.map_or(last, |(_, rarity)| *rarity)
}

impl Spline {
    fn inputs(&self, visit: &mut impl FnMut(Id)) {
        if let Self::Points { input, values, .. } = self {
            visit(*input);
            values.iter().for_each(|value| value.inputs(visit));
        }
    }

    fn least(&self) -> f32 {
        match self {
            Self::Const(value) => *value,
            // Eğimler aradaki değeri uçların dışına taşırabilir; o zaman emin olunamaz.
            Self::Points { slopes, .. } if slopes.iter().any(|s| *s != 0.0) => f32::MIN,
            Self::Points { values, .. } => values.iter().map(Self::least).fold(f32::MAX, f32::min),
        }
    }

    /// Oyun, eğriyi her sürümde tek hassasiyetle hesaplar.
    fn get(&self, input_at: &impl Fn(Id) -> f32) -> f32 {
        let (input, at, slopes, values) = match self {
            Self::Const(value) => return *value,
            Self::Points {
                input,
                at,
                slopes,
                values,
            } => (input, at, slopes, values),
        };
        let x = input_at(*input);
        let next = at.iter().take_while(|at| **at <= x).count();
        let edge = |k: usize| values[k].get(input_at) + slopes[k] * (x - at[k]);
        if next == 0 {
            return edge(0);
        }
        if next == at.len() {
            return edge(next - 1);
        }
        let k = next - 1;
        let width = at[next] - at[k];
        let t = (x - at[k]) / width;
        let (a, b) = (values[k].get(input_at), values[next].get(input_at));
        let (p, q) = (slopes[k] * width - (b - a), (b - a) - slopes[next] * width);
        lerp(t, a, b) + t * (1.0 - t) * lerp(t, p, q)
    }
}

/// JSON'dan ağ kurar.
pub struct Builder<'r> {
    rules: &'r Rules,
    settings: &'r Value,
    seed: i64,
    legacy: bool,
    named: Named,
    pub graph: Graph,
    /// Aynı işlev iki kez kurulmasın diye: yazılışı → düğüm.
    known: HashMap<String, Id>,
    named_nodes: HashMap<String, Id>,
    noises: HashMap<String, Arc<Noise>>,
    /// Üç boyutlu arazi gürültüsünü sıfır say: yüzeyin ucuz hâli.
    pub smooth: bool,
}

/// Kendini çağıran bozuk veri paketi yığını taşırmasın.
const MAX_DEPTH: usize = 200;

impl<'r> Builder<'r> {
    pub fn new(rules: &'r Rules, settings: &'r Value, seed: i64) -> Self {
        let legacy = settings["legacy_random_source"] == Value::Bool(true);
        Self {
            rules,
            settings,
            seed,
            legacy,
            named: Named::new(seed, legacy),
            graph: Graph::default(),
            known: HashMap::new(),
            named_nodes: HashMap::new(),
            noises: HashMap::new(),
            smooth: false,
        }
    }

    /// End biyomlarının baktığı ada yüksekliği. 1.19'a kadar iklim ayarında yazmaz.
    pub fn end_islands(&mut self) -> Result<Id> {
        self.build(&serde_json::json!({ "type": "end_islands" }), 0)
    }

    pub fn router(&mut self, name: &str) -> Result<Id> {
        match self.settings["noise_router"].get(name) {
            Some(value) => self.build(value, 0),
            None => Ok(self.number(0.0)),
        }
    }

    /// Kayıtlı bir işlev; yoksa `None`.
    pub fn function(&mut self, name: &str) -> Option<Result<Id>> {
        let value = self.rules.file("density_function", name)?;
        Some(self.build(value, 0))
    }

    fn push(&mut self, key: String, op: Op) -> Id {
        if let Some(id) = self.known.get(&key) {
            return *id;
        }
        let tall = self.is_tall(&op);
        self.graph.nodes.push(Node { op, tall });
        self.known.insert(key, self.graph.nodes.len() - 1);
        self.graph.nodes.len() - 1
    }

    fn is_tall(&self, op: &Op) -> bool {
        let tall = |id: &Id| self.graph.nodes[*id].tall;
        match op {
            Op::Const(_) | Op::Shift { .. } | Op::EndIslands { .. } | Op::Top { .. } => false,
            Op::Gradient { axis, .. } => *axis == 1,
            Op::Flat { shift, .. } => shift.iter().flatten().any(tall),
            Op::Slice { input, axis, .. } => *axis != 1 && tall(input),
            Op::Map(_, input) | Op::Clamp(input, ..) | Op::Cells { input, .. } => tall(input),
            Op::Pair(_, a, b) => tall(a) || tall(b),
            Op::Lerp(t, a, b) => tall(t) || tall(a) || tall(b),
            Op::Choice {
                input,
                inside,
                outside,
                ..
            } => tall(input) || tall(inside) || tall(outside),
            Op::Select { input, options, .. } => tall(input) || options.iter().any(tall),
            Op::Spline(spline) => {
                let mut any = false;
                spline.inputs(&mut |id| any |= tall(&id));
                any
            }
            Op::Noise { .. }
            | Op::Shift3(_)
            | Op::Blended(_)
            | Op::DistanceTo(..)
            | Op::Rare { .. } => true,
        }
    }

    fn number(&mut self, value: f32) -> Id {
        self.push(format!("{value:?}"), Op::Const(value))
    }

    fn noise(&mut self, name: &str) -> Result<Arc<Noise>> {
        let name = full_name(name);
        if let Some(noise) = self.noises.get(&name) {
            return Ok(noise.clone());
        }
        let noise = match name.strip_prefix("minecraft:") {
            // Nether, 1.16'daki dünyalar değişmesin diye iklimini eski yoldan üretir.
            Some("nether/temperature") => Noise::nether(self.seed, &self.octaves(&name)?),
            Some("nether/vegetation") => {
                Noise::nether(self.seed.wrapping_add(1), &self.octaves(&name)?)
            }
            // 26.1'den önce Nether'ın ayrı gürültü dosyası yoktu, değerleri kodda gömülüydü.
            Some("temperature") if self.legacy => {
                Noise::nether(self.seed, &Octaves::old(-7, &[1.0, 1.0]))
            }
            Some("vegetation") if self.legacy => {
                Noise::nether(self.seed.wrapping_add(1), &Octaves::old(-7, &[1.0, 1.0]))
            }
            Some("offset") if self.legacy => Noise::empty(),
            _ => Noise::normal(&self.named, &name, &self.octaves(&name)?),
        };
        let noise = Arc::new(noise);
        self.noises.insert(name, noise.clone());
        Ok(noise)
    }

    fn octaves(&self, name: &str) -> Result<Octaves> {
        let missing = || Error::new(format!("{name}: gürültü ayarı yok ya da bozuk"));
        let file = self.rules.file("noise", name).ok_or_else(missing)?;
        let list = |key: &str| -> Option<Vec<f64>> {
            let list = file[key].as_array()?;
            Some(list.iter().filter_map(Value::as_f64).collect())
        };
        let whole = |key: &str| file[key].as_i64().and_then(|v| i32::try_from(v).ok());
        let octaves = if let Some(first) = whole("base_octave") {
            let count = whole("octave_count").unwrap_or(1).clamp(1, 64) as usize;
            let mut modifiers = list("amplitude_modifiers").unwrap_or_default();
            modifiers.resize(count, 1.0);
            let base = file["base_amplitude"].as_f64().unwrap_or(1.0);
            match &file["normalize"] {
                Value::String(_) => {
                    let mut octaves = Octaves::old(first, &modifiers);
                    octaves.amplitudes.iter_mut().for_each(|a| *a *= base);
                    octaves
                }
                normalize => {
                    Octaves::new(first, &modifiers, base, *normalize != Value::Bool(false))
                }
            }
        } else {
            let first = whole("firstOctave").ok_or_else(missing)?;
            Octaves::old(first, &list("amplitudes").ok_or_else(missing)?)
        };
        let sane = (-64..=64).contains(&octaves.first) && octaves.amplitudes.len() <= 64;
        sane.then_some(octaves).ok_or_else(missing)
    }

    fn build(&mut self, value: &Value, depth: usize) -> Result<Id> {
        if depth > MAX_DEPTH {
            return Err(Error::new("yoğunluk işlevleri çok derin ya da döngülü"));
        }
        if let Some(number) = value.as_f64() {
            return Ok(self.number(number as f32));
        }
        if let Some(name) = value.as_str() {
            let name = format!("{}{}", full_name(name), if self.smooth { "~" } else { "" });
            if let Some(id) = self.named_nodes.get(&name) {
                return Ok(*id);
            }
            let file = self
                .rules
                .file("density_function", name.trim_end_matches('~'));
            let file = file.ok_or_else(|| Error::new(format!("{name}: yoğunluk işlevi yok")))?;
            let id = self.build(file, depth + 1)?;
            self.named_nodes.insert(name, id);
            return Ok(id);
        }
        let kind = value["type"].as_str().unwrap_or_default();
        let kind = kind.strip_prefix("minecraft:").unwrap_or(kind);
        let input = |b: &mut Self, keys: &[&str]| -> Result<Id> {
            let found = keys.iter().find_map(|key| value.get(key));
            let missing = || Error::new(format!("{kind}: {} eksik", keys[0]));
            b.build(found.ok_or_else(missing)?, depth + 1)
        };
        const ONE: &[&str] = &["input", "argument"];
        let number = |key: &str| value[key].as_f64().unwrap_or(0.0) as f32;
        let whole = |key: &str| value[key].as_i64().unwrap_or(0) as i32;
        let pair = |b: &mut Self, pair: Pair| -> Result<Id> {
            let left = input(b, &["left", "argument1", "base"])?;
            let right = input(b, &["right", "argument2", "exponent"])?;
            Ok(b.pair(pair, left, right))
        };
        let map = |b: &mut Self, map: Map| -> Result<Id> {
            let input = input(b, ONE)?;
            Ok(b.map(map, input))
        };
        match kind {
            "constant" => {
                let value = value.get("value").or(value.get("argument"));
                let value = value.and_then(Value::as_f64).unwrap_or(0.0);
                Ok(self.number(value as f32))
            }
            // Eski dünyayla karışma ve yapıların altını doldurma burada yoktur.
            "blend_alpha" => Ok(self.number(1.0)),
            "blend_offset" | "beardifier" => Ok(self.number(0.0)),
            "blend_density" | "cache" | "cache_2d" | "cache_once" | "cache_all_in_cell"
            | "flat_cache" => input(self, ONE),
            "add" => pair(self, Pair::Add),
            "sub" => pair(self, Pair::Sub),
            "mul" => pair(self, Pair::Mul),
            "div" => pair(self, Pair::Div),
            "min" => pair(self, Pair::Min),
            "max" => pair(self, Pair::Max),
            "pow" => pair(self, Pair::Pow),
            "abs" => map(self, Map::Abs),
            "square" => map(self, Map::Square),
            "cube" => map(self, Map::Cube),
            "sqrt" => map(self, Map::Sqrt),
            "half_negative" => map(self, Map::Leaky(0.5)),
            "quarter_negative" => map(self, Map::Leaky(0.25)),
            "reciprocal" | "invert" => map(self, Map::Reciprocal),
            "squeeze" => map(self, Map::Squeeze),
            "log" => map(self, Map::Log),
            "sign" => map(self, Map::Sign),
            "floor" => map(self, Map::Floor),
            "ceil" => map(self, Map::Ceil),
            "round" => map(self, Map::Round),
            "negate" => {
                let input = input(self, ONE)?;
                let zero = self.number(0.0);
                Ok(self.pair(Pair::Sub, zero, input))
            }
            "clamp" => {
                let input = input(self, ONE)?;
                let (low, high) = (number("min"), number("max"));
                if let Some(value) = self.graph.constant(input) {
                    return Ok(self.number(value.max(low).min(high)));
                }
                let key = format!("clamp {input} {low} {high}");
                Ok(self.push(key, Op::Clamp(input, low, high)))
            }
            "lerp" => {
                let t = input(self, &["alpha"])?;
                match self.graph.constant(t) {
                    Some(0.0) => return input(self, &["first"]),
                    Some(1.0) => return input(self, &["second"]),
                    _ => {}
                }
                let (a, b) = (input(self, &["first"])?, input(self, &["second"])?);
                Ok(self.push(format!("lerp {t} {a} {b}"), Op::Lerp(t, a, b)))
            }
            "y_clamped_gradient" => {
                let (from, to) = (whole("from_y"), whole("to_y"));
                Ok(self.gradient(1, from, to, number("from_value"), number("to_value")))
            }
            "gradient" => {
                let axis = ["x", "y", "z"].iter().position(|a| value["axis"] == **a);
                let tiled = value.get("tiling").and_then(Value::as_str);
                let ends = (
                    self.coordinate(&value["from_coordinate"]),
                    self.coordinate(&value["to_coordinate"]),
                );
                match (axis, ends, tiled) {
                    (Some(axis), (Some(from), Some(to)), None | Some("clamp_to_edge")) => {
                        Ok(self.gradient(axis, from, to, number("from_value"), number("to_value")))
                    }
                    _ => Err(Error::new("gradient: bu biçimi bilinmiyor")),
                }
            }
            "range_choice" => {
                let at = input(self, ONE)?;
                let inside = input(self, &["when_in_range"])?;
                let outside = input(self, &["when_out_of_range"])?;
                let (low, high) = (number("min_inclusive"), number("max_exclusive"));
                let key = format!("choice {at} {low} {high} {inside} {outside}");
                let op = Op::Choice {
                    input: at,
                    low,
                    high,
                    inside,
                    outside,
                };
                Ok(self.push(key, op))
            }
            "interval_select" => {
                let at = input(self, ONE)?;
                let list = |key: &str| value[key].as_array().into_iter().flatten();
                let limits: Vec<f32> = list("thresholds")
                    .map(|v| v.as_f64().unwrap_or(0.0) as f32)
                    .collect();
                let options: Vec<Id> = list("functions")
                    .map(|option| self.build(option, depth + 1))
                    .collect::<Result<_>>()?;
                if options.len() != limits.len() + 1 {
                    return Err(Error::new("interval_select: sınır sayısı tutmuyor"));
                }
                let key = format!("select {at} {limits:?} {options:?}");
                let op = Op::Select {
                    input: at,
                    limits,
                    options,
                };
                Ok(self.push(key, op))
            }
            "noise" | "shifted_noise" => self.sampled(value, depth),
            "shift_a" | "shift_b" | "shift" => {
                let name = value.get("noise").or(value.get("argument"));
                let name = full_name(name.and_then(Value::as_str).unwrap_or("offset"));
                let noise = self.noise(&name)?;
                let op = match kind {
                    "shift_a" => Op::Shift {
                        noise: Arc::new(Flat::new(&noise, Fixed::Y)),
                        full: noise,
                        swap: false,
                    },
                    "shift_b" => Op::Shift {
                        noise: Arc::new(Flat::new(&noise, Fixed::Z)),
                        full: noise,
                        swap: true,
                    },
                    _ => Op::Shift3(noise),
                };
                Ok(self.push(format!("{kind} {name}"), op))
            }
            "weird_scaled_sampler" => {
                let at = input(self, ONE)?;
                let name = value["noise"].as_str().unwrap_or_default();
                let noise = self.noise(name)?;
                let flat = value["rarity_value_mapper"] == "type_2";
                let key = format!("rare {at} {name} {flat}");
                let op = Op::Rare {
                    input: at,
                    noise,
                    flat,
                };
                Ok(self.push(key, op))
            }
            "old_blended_noise" => {
                if self.smooth {
                    return Ok(self.number(0.0));
                }
                Ok(self.blended(value))
            }
            "end_islands" | "end_outer_islands" => {
                let op = Op::EndIslands {
                    noise: Arc::new(Simplex::end(self.seed)),
                    center: kind == "end_islands",
                };
                Ok(self.push(kind.to_owned(), op))
            }
            "distance_to_point" => {
                let at = value["point"].as_array().map(Vec::as_slice).unwrap_or(&[]);
                let at = [0, 1, 2].map(|i| at.get(i).and_then(Value::as_i64).unwrap_or(0) as i32);
                let metric = match value["metric"].as_str() {
                    Some("euclidean_squared") => Metric::Squared,
                    Some("manhattan") => Metric::Manhattan,
                    Some("chebyshev") => Metric::Chebyshev,
                    _ => Metric::Euclidean,
                };
                let key = format!("distance {at:?} {metric:?}");
                Ok(self.push(key, Op::DistanceTo(at, metric)))
            }
            "spline" => {
                let spline = self.spline(&value["spline"], None, depth)?;
                Ok(self.push_spline(spline))
            }
            "terrain_shaper_spline" => {
                // 1.18.2: eğri `noise_settings` içinde, girdileri burada durur.
                let which = value["spline"].as_str().unwrap_or_default();
                let shaper = &self.settings["noise"]["terrain_shaper"][which];
                let spline = self.spline(shaper, Some(value), depth)?;
                let spline = self.push_spline(spline);
                // Bu sabit sonraki sürümlerde JSON'a yazıldı.
                let base = self.number(if which == "offset" { -0.503_75 } else { 0.0 });
                let sum = self.pair(Pair::Add, spline, base);
                Ok(self.map(Map::Single, sum))
            }
            "interpolated" => {
                let input = input(self, ONE)?;
                let noise = &self.settings["noise"];
                let size = |key: &str| noise[key].as_i64().unwrap_or(1).clamp(1, 4) as i32 * 4;
                let (wide, high) = (size("size_horizontal"), size("size_vertical"));
                Ok(self.cells(input, [wide, high, wide]))
            }
            "upscale" => {
                let input = input(self, ONE)?;
                let mut size = [1; 3];
                for (size, axis) in size.iter_mut().zip(["x", "y", "z"]) {
                    let axis = &value[axis];
                    let own = axis["cell_size"].as_i64().unwrap_or(1).clamp(1, 64) as i32;
                    if own > 1 && axis["mode"] != "interpolate_linear" {
                        return Err(Error::new("upscale: bu yayma biçimi bilinmiyor"));
                    }
                    *size = own;
                }
                Ok(self.cells(input, size))
            }
            // 1.18.2: yoğunluğu dünyanın tepesinde ve tabanında hedef değere çeker.
            "slide" => {
                let mut out = input(self, ONE)?;
                let noise = &self.settings["noise"];
                let of = |v: &Value| v.as_i64().unwrap_or(0) as i32;
                let cell = of(&noise["size_vertical"]) * 4;
                let (bottom, top) = (
                    of(&noise["min_y"]),
                    of(&noise["min_y"]) + of(&noise["height"]),
                );
                for (key, edge, cell) in [("top_slide", top, -cell), ("bottom_slide", bottom, cell)]
                {
                    let (slide, size) = (&noise[key], of(&noise[key]["size"]));
                    if size > 0 {
                        let from = edge + of(&slide["offset"]) * cell;
                        let t = self.gradient(1, from, from + size * cell, 0.0, 1.0);
                        let target = slide["target"].as_f64().unwrap_or(0.0) as f32;
                        let target = self.number(target);
                        let key = format!("lerp {t} {target} {out}");
                        out = self.push(key, Op::Lerp(t, target, out));
                    }
                }
                Ok(out)
            }
            "slice" => {
                let input = input(self, ONE)?;
                let axis = ["x", "y", "z"].iter().position(|a| value["axis"] == **a);
                let (axis, at) = (axis.unwrap_or(1), whole("coordinate"));
                let op = Op::Slice { input, axis, at };
                Ok(self.push(format!("slice {input} {axis} {at}"), op))
            }
            "find_top_surface" => {
                let (density, upper) = (input(self, &["density"])?, input(self, &["upper_bound"])?);
                let (lower, step) = (whole("lower_bound"), whole("cell_height").max(1));
                let op = Op::Top {
                    density,
                    upper,
                    lower,
                    step,
                };
                Ok(self.push(format!("top {density} {upper} {lower} {step}"), op))
            }
            _ => Err(Error::new(format!("{kind}: bilinmeyen yoğunluk işlevi"))),
        }
    }

    fn coordinate(&self, value: &Value) -> Option<i32> {
        let whole = |v: &Value| v.as_i64().map(|v| v as i32);
        let (bottom, height) = (
            whole(&self.settings["noise"]["min_y"]).unwrap_or(0),
            whole(&self.settings["noise"]["height"]).unwrap_or(256),
        );
        whole(value)
            .or_else(|| whole(&value["absolute"]))
            .or_else(|| Some(bottom + whole(&value["above_bottom"])?))
            .or_else(|| Some(bottom + height - 1 - whole(&value["below_top"])?))
    }

    fn gradient(&mut self, axis: usize, from: i32, to: i32, start: f32, end: f32) -> Id {
        let to = if from == to { from + 1 } else { to };
        let op = Op::Gradient {
            axis,
            from,
            low: from.min(to),
            high: from.max(to),
            value: start,
            slope: (end - start) / (to - from) as f32,
        };
        self.push(format!("gradient {axis} {from} {to} {start} {end}"), op)
    }

    fn cells(&mut self, input: Id, size: [i32; 3]) -> Id {
        // Ucuz yüzeyde keskin bir şey kalmaz; ara değerlemenin farkı bir bloğu bulmaz.
        if self.smooth || self.graph.constant(input).is_some() {
            return input;
        }
        self.push(format!("cells {input} {size:?}"), Op::Cells { input, size })
    }

    fn sampled(&mut self, value: &Value, depth: usize) -> Result<Id> {
        let name = full_name(value["noise"].as_str().unwrap_or_default());
        let noise = self.noise(&name)?;
        let scale = ["xz_scale", "y_scale"].map(|key| value[key].as_f64().unwrap_or(0.0));
        let mut shift = [None; 3];
        for (slot, key) in shift.iter_mut().zip(["shift_x", "shift_y", "shift_z"]) {
            if let Some(value) = value.get(key) {
                let id = self.build(value, depth + 1)?;
                *slot = (self.graph.constant(id) != Some(0.0)).then_some(id);
            }
        }
        let mut key = format!("noise {name} {scale:?} {shift:?}");
        // Yalnız yüksekliğe giren sivrilik gürültüsünün ince oktavları bir bloğu bulmaz.
        let noise = if self.smooth && !self.known.contains_key(&key) {
            key.push('~');
            Arc::new(noise.coarse())
        } else {
            noise
        };
        let op = if scale[1] == 0.0 && shift[1].is_none() {
            Op::Flat {
                noise: Arc::new(Flat::new(&noise, Fixed::Y)),
                full: noise,
                scale: scale[0],
                shift: [shift[0], shift[2]],
            }
        } else {
            Op::Noise {
                noise,
                scale,
                shift,
            }
        };
        Ok(self.push(key, op))
    }

    fn blended(&mut self, value: &Value) -> Id {
        let number = |key: &str, other: f64| value[key].as_f64().unwrap_or(other);
        let noise = &self.settings["noise"];
        let (scale, factor, smear) = if value.get("xz_scale").is_some() {
            (
                [number("xz_scale", 1.0), number("y_scale", 1.0)],
                [number("xz_factor", 80.0), number("y_factor", 160.0)],
                number("smear_scale_multiplier", 8.0),
            )
        } else {
            // 1.18.2: ölçüler hücre başınadır ve `noise_settings` içindedir.
            let of = |key: &str| noise["sampling"][key].as_f64().unwrap_or(1.0);
            let cell = |key: &str| noise[key].as_f64().unwrap_or(1.0) * 4.0;
            let (wide, high) = (cell("size_horizontal"), cell("size_vertical"));
            (
                [of("xz_scale") / wide, of("y_scale") / high],
                [of("xz_factor"), of("y_factor")],
                high,
            )
        };
        let make = |random: &mut dyn crate::random::Random| {
            Arc::new(Blended::new(random, scale, factor, smear))
        };
        let noise = if self.legacy {
            make(&mut crate::random::Legacy::new(self.seed))
        } else {
            self.named.with("minecraft:terrain", make)
        };
        self.push(
            format!("blended {scale:?} {factor:?} {smear}"),
            Op::Blended(noise),
        )
    }

    fn map(&mut self, map: Map, input: Id) -> Id {
        if let Some(value) = self.graph.constant(input) {
            let mut value = [value];
            map.apply(&mut value);
            return self.number(value[0]);
        }
        self.push(format!("{map:?} {input}"), Op::Map(map, input))
    }

    fn pair(&mut self, pair: Pair, left: Id, right: Id) -> Id {
        let (a, b) = (self.graph.constant(left), self.graph.constant(right));
        match (pair, a, b) {
            (Pair::Add, Some(a), Some(b)) => self.number(a + b),
            (Pair::Sub, Some(a), Some(b)) => self.number(a - b),
            (Pair::Mul, Some(a), Some(b)) => self.number(a * b),
            (Pair::Mul, Some(0.0), _) | (Pair::Mul, _, Some(0.0)) => self.number(0.0),
            (Pair::Add | Pair::Sub, _, Some(0.0)) | (Pair::Mul | Pair::Div, _, Some(1.0)) => left,
            (Pair::Add, Some(0.0), _) | (Pair::Mul, Some(1.0), _) => right,
            _ => self.push(
                format!("{pair:?} {left} {right}"),
                Op::Pair(pair, left, right),
            ),
        }
    }

    /// Tuhaflıktan vadi ve doruk değeri: `-3 * (||w| - 2/3| - 1/3)`.
    fn fold(&mut self, ridges: Id) -> Id {
        let two_thirds = self.number(-0.666_666_7);
        let third = self.number(-0.333_333_34);
        let factor = self.number(-3.0);
        let mut out = self.map(Map::Abs, ridges);
        out = self.pair(Pair::Add, out, two_thirds);
        out = self.map(Map::Abs, out);
        out = self.pair(Pair::Add, out, third);
        self.pair(Pair::Mul, out, factor)
    }

    fn push_spline(&mut self, spline: Spline) -> Id {
        if let Spline::Const(value) = spline {
            return self.number(value);
        }
        let mut key = String::from("spline ");
        spline.write(&mut key);
        self.push(key, Op::Spline(Box::new(spline)))
    }

    /// `shaper`: 1.18.2'nin eğrileri girdilerini kısa adla yazar; karşılıkları bu düğümdedir.
    fn spline(&mut self, value: &Value, shaper: Option<&Value>, depth: usize) -> Result<Spline> {
        if let Some(number) = value.as_f64() {
            return Ok(Spline::Const(number as f32));
        }
        let bad = || Error::new("spline: eksik ya da bozuk");
        if depth > MAX_DEPTH {
            return Err(bad());
        }
        let coordinate = &value["coordinate"];
        let input = match (shaper, coordinate.as_str()) {
            (Some(shaper), Some("continents")) => self.build(&shaper["continentalness"], depth)?,
            (Some(shaper), Some("ridges")) => {
                let ridges = self.build(&shaper["weirdness"], depth)?;
                self.fold(ridges)
            }
            (Some(shaper), Some(name)) => self.build(&shaper[name], depth)?,
            _ => self.build(coordinate, depth + 1)?,
        };
        let mut out = (Vec::new(), Vec::new(), Vec::new());
        for point in value["points"].as_array().ok_or_else(bad)? {
            let number = |key: &str| point[key].as_f64().map(|v| v as f32);
            out.0.push(number("location").ok_or_else(bad)?);
            out.1.push(number("derivative").unwrap_or(0.0));
            out.2.push(self.spline(&point["value"], shaper, depth + 1)?);
        }
        if out.0.is_empty() {
            return Err(bad());
        }
        Ok(Spline::Points {
            input,
            at: out.0,
            slopes: out.1,
            values: out.2,
        })
    }
}

impl Spline {
    fn write(&self, out: &mut String) {
        use std::fmt::Write;
        match self {
            Self::Const(value) => _ = write!(out, "{value} "),
            Self::Points {
                input,
                at,
                slopes,
                values,
            } => {
                _ = write!(out, "[{input} {at:?} {slopes:?} ");
                values.iter().for_each(|value| value.write(out));
                out.push(']');
            }
        }
    }
}
