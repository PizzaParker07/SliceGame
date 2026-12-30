//! Yol, ray ve elektrik hatlarının karodaki izi: her pikselin en yakın çizgiye uzaklığı.

use crate::file::{Line, LineKind};

#[derive(Clone, Copy)]
pub struct Near {
    /// Çizginin kenarına uzaklık, metre; içeride eksi.
    pub edge: f32,
    /// Ortasına uzaklık, metre.
    pub middle: f32,
    /// Çizginin başından beri yol, metre.
    pub along: f32,
}

const FAR: Near = Near {
    edge: 1e9,
    middle: 1e9,
    along: 0.0,
};

/// Karonun gördüğü çizgiler, türüne göre. Hiç yoksa `None`.
#[derive(Default)]
pub struct Traces {
    pub asphalt: Option<Vec<Near>>,
    pub dirt: Option<Vec<Near>>,
    pub rail: Option<Vec<Near>>,
    pub power: Option<Vec<Near>>,
}

/// Karonun köşesi (z güneye artar), metre / piksel ve kenarı.
#[derive(Clone, Copy)]
pub struct Frame {
    pub x: f64,
    pub z: f64,
    pub metres: f64,
    pub side: usize,
}

/// Kaç metre yakını yazılsın: yolun kenarındaki toprak ve gölge için.
const REACH: f32 = 4.0;

pub fn trace(lines: &[Line], frame: Frame) -> Traces {
    let mut out = Traces::default();
    let metres = frame.metres as f32;
    for line in lines {
        // Yarı genişlik ve uzaktan bakınca en az kaç piksel kalacağı.
        let (layer, half, least) = match (line.kind, line.rank) {
            (LineKind::Road, 0 | 1) => (&mut out.asphalt, line.width / 2.0, 0.75),
            (LineKind::Road, _) => (&mut out.dirt, line.width / 2.0, 0.6),
            (LineKind::Rail, _) => (&mut out.rail, 2.2, 0.7),
            (LineKind::Powerline, _) if metres < 1.5 => (&mut out.power, 0.12, 0.3),
            _ => continue,
        };
        one(line, half.max(least * metres), frame, layer);
    }
    out
}

fn one(line: &Line, half: f32, frame: Frame, layer: &mut Option<Vec<Near>>) {
    let metres = frame.metres as f32;
    let place = |n: &[f32; 3]| {
        [
            ((f64::from(n[0]) - frame.x) / frame.metres) as f32 - 0.5,
            ((-f64::from(n[2]) - frame.z) / frame.metres) as f32 - 0.5,
        ]
    };
    let points: Vec<[f32; 2]> = line.nodes.iter().map(place).collect();
    let reach = (half + REACH) / metres + 1.0;
    let side = frame.side as f32;
    let straight = line.kind == LineKind::Powerline;
    let mut along = 0.0;
    for i in 1..points.len() {
        let (a, b) = (points[i - 1], points[i]);
        let long = distance(a, b);
        let margin = reach + long * 0.3;
        let out = |k: usize| a[k].max(b[k]) < -margin || a[k].min(b[k]) > side + margin;
        if out(0) || out(1) {
            along += long * metres;
            continue;
        }
        let before = points[i.saturating_sub(2)];
        let after = points[(i + 1).min(points.len() - 1)];
        // Düğümler ~8 metre arayla; arası yumuşak eğridir.
        let parts = (long / 6.0).ceil().clamp(1.0, 12.0) as usize;
        let mut from = a;
        for part in 1..=parts {
            let t = part as f32 / parts as f32;
            let to = if straight {
                [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
            } else {
                curve([before, a, b, after], t)
            };
            let layer = layer.get_or_insert_with(|| vec![FAR; frame.side * frame.side]);
            let pen = Pen {
                reach,
                half,
                metres,
                along,
            };
            segment(from, to, pen, frame.side, layer);
            along += distance(from, to) * metres;
            from = to;
        }
    }
}

fn distance(a: [f32; 2], b: [f32; 2]) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// Catmull-Rom: ikinci noktadan üçüncüye.
pub fn curve<const N: usize>(points: [[f32; N]; 4], t: f32) -> [f32; N] {
    std::array::from_fn(|i| {
        let [p, a, b, n] = points.map(|p| p[i]);
        let second = 2.0 * p - 5.0 * a + 4.0 * b - n;
        let third = 3.0 * (a - b) + n - p;
        a + 0.5 * t * (b - p + t * (second + t * third))
    })
}

struct Pen {
    /// Çizginin etki alanı, piksel.
    reach: f32,
    half: f32,
    metres: f32,
    along: f32,
}

fn segment(a: [f32; 2], b: [f32; 2], pen: Pen, side: usize, layer: &mut [Near]) {
    let span = |k: usize| {
        let low = (a[k].min(b[k]) - pen.reach).ceil().max(0.0) as usize;
        let high = (a[k].max(b[k]) + pen.reach + 1.0).clamp(0.0, side as f32) as usize;
        low..high
    };
    let way = [b[0] - a[0], b[1] - a[1]];
    let square = (way[0] * way[0] + way[1] * way[1]).max(1e-6);
    let long = square.sqrt() * pen.metres;
    for y in span(1) {
        for x in span(0) {
            let at = [x as f32 - a[0], y as f32 - a[1]];
            let t = ((at[0] * way[0] + at[1] * way[1]) / square).clamp(0.0, 1.0);
            let (dx, dy) = (at[0] - way[0] * t, at[1] - way[1] * t);
            let middle = (dx * dx + dy * dy).sqrt() * pen.metres;
            let near = &mut layer[y * side + x];
            if middle - pen.half < near.edge {
                *near = Near {
                    edge: middle - pen.half,
                    middle,
                    along: pen.along + t * long,
                };
            }
        }
    }
}
