//! Haritadaki her şey bu birkaç birim şekilden kurulur (kenar uzunluğu 1, merkezde).

use std::{f32::consts::TAU, ops::Range};

use glam::Vec3;

use crate::Vertex;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u32)]
pub enum Shape {
    Cube,
    Cylinder,
    Cone,
    Sphere,
    /// Beli ince soğutma kulesi.
    Tower,
    /// Beşik çatı.
    Prism,
}

impl Shape {
    pub const ALL: [Self; 6] = [
        Self::Cube,
        Self::Cylinder,
        Self::Cone,
        Self::Sphere,
        Self::Tower,
        Self::Prism,
    ];
}

/// Dışa bakan üçgen: sıra yanlışsa çevirir (bütün şekiller dışbükeye yakın ve merkezde).
fn tri(out: &mut Vec<Vertex>, a: Vec3, b: Vec3, c: Vec3) {
    let n = (b - a).cross(c - a);
    if n.length_squared() < 1e-10 {
        return;
    }
    let n = n.normalize();
    let mid = (a + b + c) / 3.0;
    let (b, c, n) = if n.dot(mid) < 0.0 {
        (c, b, -n)
    } else {
        (b, c, n)
    };
    out.extend([a, b, c].map(|p| Vertex {
        pos: p.into(),
        normal: n.into(),
        color: [1.0; 3],
    }));
}

/// Dikey eksende döndürülen profil: (yarıçap, y) çiftleri, alttan üste.
fn lathe(out: &mut Vec<Vertex>, sides: usize, profile: &[(f32, f32)]) {
    let point = |(r, y): (f32, f32), i: usize| {
        let a = i as f32 / sides as f32 * TAU;
        Vec3::new(a.cos() * r, y, a.sin() * r)
    };
    for i in 0..sides {
        for pair in profile.windows(2) {
            let (a, b) = (point(pair[0], i), point(pair[0], i + 1));
            let (c, d) = (point(pair[1], i), point(pair[1], i + 1));
            tri(out, a, b, c);
            tri(out, b, d, c);
        }
        let (low, high) = (profile[0], profile[profile.len() - 1]);
        tri(out, Vec3::Y * low.1, point(low, i), point(low, i + 1));
        tri(out, Vec3::Y * high.1, point(high, i), point(high, i + 1));
    }
}

pub(crate) fn all() -> (Vec<Vertex>, Vec<Range<u32>>) {
    let mut out = Vec::new();
    let mut ranges = Vec::new();
    for shape in Shape::ALL {
        let start = out.len() as u32;
        match shape {
            Shape::Cube => {
                for axis in 0..3 {
                    for side in [-0.5, 0.5] {
                        let corner = |u: f32, v: f32| {
                            let mut p = [0.0; 3];
                            p[axis] = side;
                            p[(axis + 1) % 3] = u;
                            p[(axis + 2) % 3] = v;
                            Vec3::from(p)
                        };
                        let (a, b) = (corner(-0.5, -0.5), corner(0.5, -0.5));
                        let (c, d) = (corner(0.5, 0.5), corner(-0.5, 0.5));
                        tri(&mut out, a, b, c);
                        tri(&mut out, a, c, d);
                    }
                }
            }
            Shape::Cylinder => lathe(&mut out, 10, &[(0.5, -0.5), (0.5, 0.5)]),
            Shape::Cone => lathe(&mut out, 7, &[(0.5, -0.5), (0.0, 0.5)]),
            Shape::Sphere => {
                let ring = |i: usize| {
                    let a = (i as f32 / 7.0 - 0.5) * TAU * 0.5;
                    (a.cos() * 0.5, a.sin() * 0.5)
                };
                lathe(&mut out, 11, &(0..=7).map(ring).collect::<Vec<_>>());
            }
            Shape::Tower => {
                let profile = [
                    (0.5, -0.5),
                    (0.41, -0.2),
                    (0.34, 0.12),
                    (0.33, 0.3),
                    (0.37, 0.5),
                ];
                lathe(&mut out, 14, &profile);
            }
            Shape::Prism => {
                let p = |x: f32, y: f32, z: f32| Vec3::new(x, y, z) * 0.5;
                let (a, b, top) = (p(-1.0, -1.0, 1.0), p(1.0, -1.0, 1.0), p(0.0, 1.0, 1.0));
                let (c, d, back) = (p(-1.0, -1.0, -1.0), p(1.0, -1.0, -1.0), p(0.0, 1.0, -1.0));
                for [x, y, z] in [
                    [a, b, top],
                    [c, d, back],
                    [a, top, back],
                    [a, back, c],
                    [b, top, back],
                    [b, back, d],
                    [a, b, d],
                    [a, d, c],
                ] {
                    tri(&mut out, x, y, z);
                }
            }
        }
        ranges.push(start..out.len() as u32);
    }
    (out, ranges)
}
