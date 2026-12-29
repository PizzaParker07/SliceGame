//! 3B parçalarda delik arar: yukarıdan ve dört yandan 45° gelen ışınlar bir yüze çarpmalı.
//! `examples/parca.rs --denetle` aynı denetimi gerçek dünyada yapar.
#![allow(dead_code)]

use slice_proto::solid::{Piece, Vertex};

pub struct Picture {
    pub width: usize,
    pub rgba: Vec<u8>,
}

/// Işının blok başına alçalırken x ve z'de gittiği yol.
pub const LOOKS: [[f32; 2]; 5] = [[0.0, 0.0], [1.0, 0.0], [-1.0, 0.0], [0.0, 1.0], [0.0, -1.0]];

/// `middle` köşeli 32×32 alandan, `level` yüksekliğinde geçen ışınlardan hiçbir yüze çarpmayanlar.
/// Saydam pikseller ve arkadan görünen yüzler sayılmaz. `pieces` alanın çevresini de içermeli.
pub fn holes(
    pieces: &[([i32; 2], Piece)],
    atlas: &Picture,
    middle: [i32; 2],
    level: f32,
    look: [f32; 2],
) -> Vec<[i32; 2]> {
    const FINE: i32 = 2;
    const WIDE: i32 = 32 * FINE;
    let mut seen = vec![false; (WIDE * WIDE) as usize];
    for (corner, piece) in pieces {
        for quad in piece.solid.as_chunks::<4>().0 {
            // Işın boyunca `level` düzlemine kaydır: sorun iki boyuta iner.
            let flat = quad.map(|v| {
                let [x, y, z] = v.at.map(|v| v as f32 / 16.0);
                let down = level - y;
                let x = x + (corner[0] - middle[0]) as f32 + look[0] * down;
                let z = z + (corner[1] - middle[1]) as f32 + look[1] * down;
                [x * FINE as f32, z * FINE as f32]
            });
            for [a, b, c] in [[0, 1, 2], [0, 2, 3]] {
                triangle(
                    [flat[a], flat[b], flat[c]],
                    [&quad[a], &quad[b], &quad[c]],
                    atlas,
                    &mut seen,
                );
            }
        }
    }
    let missed = (0..WIDE * WIDE).filter(|i| !seen[*i as usize]);
    missed
        .map(|i| [middle[0] + i % WIDE / FINE, middle[1] + i / WIDE / FINE])
        .collect()
}

fn triangle(p: [[f32; 2]; 3], v: [&Vertex; 3], atlas: &Picture, seen: &mut [bool]) {
    const WIDE: i32 = 64;
    let [a, b, c] = p;
    // Yukarıdan bakınca (z aşağı) saat yönünün tersi: önü bize dönük.
    let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
    if area > -1e-4 {
        return;
    }
    let range = |i: usize| {
        let low = a[i].min(b[i]).min(c[i]).floor().max(0.0) as i32;
        let high = a[i].max(b[i]).max(c[i]).ceil().min(WIDE as f32) as i32;
        low..high
    };
    for z in range(1) {
        for x in range(0) {
            // Kenarlara denk gelmeyen bir nokta.
            let q = [x as f32 + 0.43, z as f32 + 0.57];
            let side = |m: [f32; 2], n: [f32; 2]| {
                ((n[0] - m[0]) * (q[1] - m[1]) - (n[1] - m[1]) * (q[0] - m[0])) / area
            };
            let w = [side(b, c), side(c, a), side(a, b)];
            if w.iter().any(|w| *w < -1e-4) {
                continue;
            }
            let uv = [0, 1].map(|i| {
                let all = v.map(|v| v.uv[i] as f32);
                let at = w[0] * all[0] + w[1] * all[1] + w[2] * all[2];
                let low = all[0].min(all[1]).min(all[2]);
                let high = all[0].max(all[1]).max(all[2]) - 0.01;
                at.clamp(low, high.max(low)) as usize
            });
            if atlas.rgba[(uv[1] * atlas.width + uv[0]) * 4 + 3] > 127 {
                seen[(z * WIDE + x) as usize] = true;
            }
        }
    }
}
