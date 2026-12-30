//! Giydirme: `spare`'i 3 olan yüzlere serilen 2B harita karoları.
//!
//! Karolar iki ortak dizide durur. Uzaktakiler yarı boydur; tam boy yalnızca kameranın
//! çevresinde tutulur. Bellek böylece karo sayısıyla büyümez: en çok ~90 + 67 MB. İlk karo
//! gelene kadar (Minecraft'ta hiç) yer ayrılmaz.

use std::collections::HashMap;

use glam::DVec3;
use image::RgbaImage;

use crate::scene::{FAR_SIDE, Place};

/// Tam boy karonun kenarı, piksel.
pub const TEXELS: u32 = 512;
const HALF: u32 = TEXELS / 2;
/// Tam boy tutulan karo.
const SHARP: u32 = 48;
/// Bu uzaklığa kadar tam boy istenir, blok. Ötesinde ekran pikseli zaten karonunkinden büyüktür.
const SHARP_REACH: f64 = 440.0;
/// Dizinin en çok katmanı; bütün kartlarda bu kadarı kesindir.
const MOST: u32 = 256;
/// Bu yarıçaptaki karolar (daire içinde 253) `MOST`'a sığar.
pub const REACH: i32 = 9;

/// Küçültülmüş kopyalarıyla hazır karo: her basamak RGBA.
pub struct Sheet(Vec<Vec<u8>>);

impl Sheet {
    /// `None`: boş resim, orada karo yok.
    pub fn new(image: &RgbaImage) -> Option<Self> {
        if image.width() == 0 || image.height() == 0 {
            return None;
        }
        let resized;
        let image = if image.dimensions() == (TEXELS, TEXELS) {
            image
        } else {
            let filter = image::imageops::FilterType::Triangle;
            resized = image::imageops::resize(image, TEXELS, TEXELS, filter);
            &resized
        };
        // Işık doğrusal toplanır: yarısı kar yarısı kaya, gözün gördüğü grinin aynısıdır.
        let linear: Vec<f32> = (0..=255).map(crate::atlas::linear).collect();
        let back: Vec<u8> = (0..=4095)
            .map(|i| crate::atlas::encoded(i as f32 / 4095.0))
            .collect();
        let mut levels = vec![image.as_raw().clone()];
        let of = |v: &u8| linear[usize::from(*v)];
        let mut light: Vec<[f32; 3]> = image
            .pixels()
            .map(|p| [0, 1, 2].map(|c| of(&p.0[c])))
            .collect();
        let mut side = TEXELS as usize;
        while side > 1 {
            let half = side / 2;
            let mut next = Vec::with_capacity(half * half);
            for y in 0..half {
                for x in 0..half {
                    let at = y * 2 * side + x * 2;
                    let four = [at, at + 1, at + side, at + side + 1];
                    next.push(
                        [0, 1, 2].map(|c| four.iter().map(|i| light[*i][c]).sum::<f32>() * 0.25),
                    );
                }
            }
            let byte = |v: f32| back[(v * 4095.0 + 0.5) as usize];
            levels.push(
                next.iter()
                    .flat_map(|t| [byte(t[0]), byte(t[1]), byte(t[2]), 255])
                    .collect(),
            );
            (light, side) = (next, half);
        }
        Some(Self(levels))
    }
}

/// Aynı boydaki karoların dizisi.
struct Pool {
    texture: wgpu::Texture,
    free: Vec<u32>,
}

impl Pool {
    fn new(device: &wgpu::Device, side: u32, layers: u32) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("giydirme"),
            size: wgpu::Extent3d {
                width: side,
                height: side,
                depth_or_array_layers: layers,
            },
            mip_level_count: side.ilog2() + 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        Self {
            texture,
            free: (0..layers).rev().collect(),
        }
    }

    fn write(&self, queue: &wgpu::Queue, layer: u32, levels: &[Vec<u8>]) {
        for (i, pixels) in levels.iter().enumerate() {
            let side = self.texture.width() >> i;
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.texture,
                    mip_level: i as u32,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: 0,
                        z: layer,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                pixels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(side * 4),
                    rows_per_image: None,
                },
                wgpu::Extent3d {
                    width: side,
                    height: side,
                    depth_or_array_layers: 1,
                },
            );
        }
    }
}

/// Karonun bir dizideki yeri ve belirişi.
#[derive(Clone, Copy)]
struct Seat {
    layer: u32,
    age: f32,
}

#[derive(Clone, Copy, Default)]
struct Held {
    half: Option<Seat>,
    sharp: Option<Seat>,
}

/// Karonun ortasından göze uzaklık, blok.
fn away(place: Place, eye: DVec3) -> f64 {
    let side = f64::from(FAR_SIDE);
    let x = (f64::from(place.0) + 0.5) * side - eye.x;
    let z = (f64::from(place.1) + 0.5) * side - eye.z;
    // Yükseklik deniz düzeyine göre; arazinin boyu bu ölçüde önemsizdir.
    (x * x + z * z + eye.y * eye.y).sqrt()
}

/// Karo bu gözden tam boy görülmeli mi.
pub fn is_close(place: Place, eye: DVec3) -> bool {
    away(place, eye) < SHARP_REACH
}

#[derive(Default)]
pub struct Drapes {
    pools: Option<[Pool; 2]>,
    held: HashMap<Place, Held>,
}

impl Drapes {
    /// İlk karoda dizileri kurar; kurulduysa `true` (bağlar yenilenmeli).
    pub fn ready(&mut self, device: &wgpu::Device) -> bool {
        if self.pools.is_some() {
            return false;
        }
        self.pools = Some([
            Pool::new(device, HALF, MOST),
            Pool::new(device, TEXELS, SHARP),
        ]);
        true
    }

    /// Dizilerin görünümleri: yarı boy, tam boy.
    pub fn views(&self) -> Option<[wgpu::TextureView; 2]> {
        let view = |pool: &Pool| {
            pool.texture.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2Array),
                ..Default::default()
            })
        };
        self.pools
            .as_ref()
            .map(|[half, sharp]| [view(half), view(sharp)])
    }

    /// Karoyu yerleştirir. Tam boyu tutulduysa `true`.
    pub fn put(&mut self, queue: &wgpu::Queue, place: Place, sheet: &Sheet, eye: DVec3) -> bool {
        let half = self.seat(place, eye, 0);
        let sharp = self.seat(place, eye, 1);
        let Some(pools) = &self.pools else {
            return false;
        };
        for (pool, seat, levels) in [
            (&pools[0], half, &sheet.0[1..]),
            (&pools[1], sharp, &sheet.0[..]),
        ] {
            if let Some(seat) = seat {
                pool.write(queue, seat.layer, levels);
            }
        }
        if half.is_some() || sharp.is_some() {
            self.held.insert(place, Held { half, sharp });
        }
        sharp.is_some()
    }

    /// Dizide yer: karonun eskisi, boş bir katman ya da daha uzaktaki bir karonunki.
    fn seat(&mut self, place: Place, eye: DVec3, which: usize) -> Option<Seat> {
        fn part(held: &mut Held, which: usize) -> &mut Option<Seat> {
            if which == 0 {
                &mut held.half
            } else {
                &mut held.sharp
            }
        }
        if let Some(seat) = self.held.get_mut(&place).and_then(|h| *part(h, which)) {
            return Some(seat);
        }
        let pool = &mut self.pools.as_mut()?[which];
        if let Some(layer) = pool.free.pop() {
            return Some(Seat { layer, age: 0.0 });
        }
        let (far, seat) = self
            .held
            .iter_mut()
            .map(|(at, held)| (away(*at, eye), part(held, which)))
            .filter(|(_, seat)| seat.is_some())
            .max_by(|a, b| a.0.total_cmp(&b.0))?;
        // Az farkla sırayı bozma: iki karo birbirini kovalamasın.
        if far < away(place, eye) + 64.0 {
            return None;
        }
        let layer = seat.take()?.layer;
        Some(Seat { layer, age: 0.0 })
    }

    pub fn drop(&mut self, place: Place) {
        if let (Some(held), Some([half, sharp])) = (self.held.remove(&place), &mut self.pools) {
            half.free.extend(held.half.map(|s| s.layer));
            sharp.free.extend(held.sharp.map(|s| s.layer));
        }
    }

    pub fn clear(&mut self) {
        let all: Vec<Place> = self.held.keys().copied().collect();
        for place in all {
            self.drop(place);
        }
    }

    pub fn places(&self) -> impl Iterator<Item = Place> {
        self.held.keys().copied()
    }

    /// Karo burada ama tam boyu yok.
    pub fn lost_sharp(&self, place: Place) -> bool {
        self.held.get(&place).is_some_and(|h| h.sharp.is_none())
    }

    /// Belirişleri ilerletir; sürüyorsa `true`.
    pub fn grow(&mut self, step: f32) -> bool {
        let mut busy = false;
        for held in self.held.values_mut() {
            for seat in [&mut held.half, &mut held.sharp].into_iter().flatten() {
                busy |= seat.age < 1.0;
                seat.age = (seat.age + step).min(1.0);
            }
        }
        busy
    }

    /// Gölgelendiricinin okuduğu dört değer: yarı boyun katmanı ve belirişi, tam boyunki.
    /// Katman yoksa -1.
    pub fn row(&self, place: Place) -> [f32; 4] {
        let held = self.held.get(&place).copied().unwrap_or_default();
        let two = |seat: Option<Seat>| {
            seat.map_or([-1.0, 0.0], |s| {
                [s.layer as f32, s.age * s.age * (3.0 - 2.0 * s.age)]
            })
        };
        let ([a, b], [c, d]) = (two(held.half), two(held.sharp));
        [a, b, c, d]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sheets_shrink_in_linear_light() {
        let image = RgbaImage::from_fn(TEXELS, TEXELS, |x, _| {
            image::Rgba(if x % 2 == 0 {
                [255, 255, 255, 255]
            } else {
                [0, 0, 0, 255]
            })
        });
        let sheet = Sheet::new(&image).unwrap();
        assert_eq!(sheet.0.len(), 10);
        assert_eq!(sheet.0[1].len(), (HALF * HALF * 4) as usize);
        // Yarı beyaz yarı siyah: sRGB'de 188, 128 değil.
        assert_eq!(sheet.0[9], [188, 188, 188, 255]);
        assert!(Sheet::new(&RgbaImage::new(0, 0)).is_none());
        // Başka boydaki karo da uyar.
        assert_eq!(Sheet::new(&RgbaImage::new(64, 32)).unwrap().0.len(), 10);
    }

    #[test]
    fn the_drape_circle_fits_the_array() {
        let count = (-REACH..=REACH)
            .flat_map(|x| (-REACH..=REACH).map(move |z| x * x + z * z))
            .filter(|d| *d <= REACH * REACH)
            .count();
        assert!(count <= MOST as usize, "{count}");
    }
}
