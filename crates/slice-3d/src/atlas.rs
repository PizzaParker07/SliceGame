//! Atlasın küçültülmüş kopyaları. Dokular 16 piksellik karelere dizilidir; her kopya kareyi kendi
//! içinde küçültür, komşu dokular karışmaz.

use image::RgbaImage;

/// 16 → 1 piksel.
const LEVELS: usize = 5;
/// Yaprak gibi delikli dokular uzakta seyrelmesin diye korunan örtme sınırı.
const CUT: f32 = 0.5;

pub struct Level {
    pub size: (u32, u32),
    pub pixels: Vec<u8>,
}

type Texel = [f32; 4];

pub fn linear(byte: u8) -> f32 {
    let c = f32::from(byte) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

pub fn encoded(c: f32) -> u8 {
    let c = c.clamp(0.0, 1.0);
    let s = if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0).round() as u8
}

pub fn levels(atlas: &RgbaImage) -> Vec<Level> {
    let table: Vec<f32> = (0..=255).map(linear).collect();
    let (mut width, mut height) = atlas.dimensions();
    let mut texels: Vec<Texel> = atlas
        .pixels()
        .map(|p| {
            let [r, g, b, a] = p.0;
            let of = |c: u8| table[usize::from(c)];
            [of(r), of(g), of(b), f32::from(a) / 255.0]
        })
        .collect();
    let mut all = vec![Level {
        size: (width, height),
        pixels: atlas.as_raw().clone(),
    }];
    let coverage = tile_coverage(&texels, width, 16);
    let mut tile = 16;
    while all.len() < LEVELS && width % 2 == 0 && height % 2 == 0 {
        texels = halve(&texels, width, height);
        (width, height, tile) = (width / 2, height / 2, tile / 2);
        let mut shown = texels.clone();
        keep_coverage(&mut shown, width, tile, &coverage);
        let pixels = shown
            .iter()
            .flat_map(|t| {
                [
                    encoded(t[0]),
                    encoded(t[1]),
                    encoded(t[2]),
                    (t[3].clamp(0.0, 1.0) * 255.0).round() as u8,
                ]
            })
            .collect();
        all.push(Level {
            size: (width, height),
            pixels,
        });
    }
    all
}

/// Dörder pikseli birleştirir; saydam pikselin rengi karışmaz.
fn halve(from: &[Texel], width: u32, height: u32) -> Vec<Texel> {
    let (width, height) = (width as usize, height as usize);
    let mut out = Vec::with_capacity(from.len() / 4);
    for y in (0..height).step_by(2) {
        for x in (0..width).step_by(2) {
            let four = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(i, j)| from[(y + j) * width + x + i]);
            let alpha: f32 = four.iter().map(|t| t[3]).sum();
            let color = |c: usize| {
                if alpha > 0.0 {
                    four.iter().map(|t| t[c] * t[3]).sum::<f32>() / alpha
                } else {
                    four.iter().map(|t| t[c]).sum::<f32>() / 4.0
                }
            };
            out.push([color(0), color(1), color(2), alpha / 4.0]);
        }
    }
    out
}

/// Her karede sınırı geçen piksellerin oranı; yarı saydam (su, cam) kareler `None`.
fn tile_coverage(texels: &[Texel], width: u32, tile: usize) -> Vec<Option<f32>> {
    each_tile(texels.len(), width, tile)
        .map(|spots| {
            let alphas = || spots.iter().map(|i| texels[*i][3]);
            let cut = alphas().all(|a| !(0.02..=0.98).contains(&a));
            let shown = alphas().filter(|a| *a >= CUT).count();
            (cut && shown < spots.len()).then(|| shown as f32 / spots.len() as f32)
        })
        .collect()
}

/// Karelerin piksel yerleri, satır satır.
fn each_tile(count: usize, width: u32, tile: usize) -> impl Iterator<Item = Vec<usize>> {
    let width = width as usize;
    let (across, down) = (width / tile, count / width.max(1) / tile);
    (0..across * down).map(move |n| {
        let (x, y) = (n % across * tile, n / across * tile);
        (0..tile * tile)
            .map(|i| (y + i / tile) * width + x + i % tile)
            .collect()
    })
}

fn keep_coverage(texels: &mut [Texel], width: u32, tile: usize, wanted: &[Option<f32>]) {
    for (spots, wanted) in each_tile(texels.len(), width, tile).zip(wanted) {
        let Some(wanted) = wanted else { continue };
        if *wanted == 0.0 {
            continue;
        }
        let mut alphas: Vec<f32> = spots.iter().map(|i| texels[*i][3]).collect();
        alphas.sort_unstable_by(|a, b| b.total_cmp(a));
        // En az bir piksel kalsın: uzaktaki çiçek ve çit bütünüyle yok olmasın.
        let keep = (wanted * spots.len() as f32).round().max(1.0) as usize;
        let last = alphas[keep.min(alphas.len()) - 1].max(0.01);
        for i in spots {
            texels[i][3] = (texels[i][3] * CUT * 1.04 / last).min(1.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neighbours_never_mix_and_holes_stay_covered() {
        // Solda kırmızı düz, sağda yarısı delik yeşil.
        let atlas = RgbaImage::from_fn(32, 16, |x, y| {
            if x < 16 {
                image::Rgba([200, 0, 0, 255])
            } else if (x + y) % 2 == 0 {
                image::Rgba([0, 180, 0, 255])
            } else {
                image::Rgba([0, 0, 0, 0])
            }
        });
        let all = levels(&atlas);
        assert_eq!(all.len(), 5);
        assert_eq!(all[4].size, (2, 1));
        for level in &all[1..] {
            let half = level.size.0 / 2;
            for (i, p) in level.pixels.as_chunks::<4>().0.iter().enumerate() {
                if (i as u32 % level.size.0) < half {
                    assert_eq!(*p, [200, 0, 0, 255]);
                } else {
                    // Rengi delikten kararmaz, sınırı geçer.
                    assert_eq!((p[0], p[1], p[2]), (0, 180, 0));
                    assert!(p[3] >= 128);
                }
            }
        }
    }

    #[test]
    fn odd_sizes_do_not_panic() {
        assert_eq!(levels(&RgbaImage::new(1, 1)).len(), 1);
        assert_eq!(levels(&RgbaImage::new(20, 6)).len(), 2);
    }
}
