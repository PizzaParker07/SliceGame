//! Oyuncular: gövdenin biçimi, görünüm dosyası olmayanın kıyafeti ve iki konum haberi arasındaki
//! hareketin yumuşatılması. Ekran kartı tarafı `crowd.rs`'tedir.

use std::{collections::HashMap, sync::Arc};

use glam::DVec3;
use image::{Rgba, RgbaImage};

/// Haritada gösterilecek bir oyuncu.
#[derive(Clone, Debug)]
pub struct Person {
    /// Aynı kişi her çağrıda aynı numarayı taşır; yürüyüşü ondan sürer.
    pub id: u64,
    /// Ayaklarının yeri.
    pub at: [f64; 3],
    /// Gövdenin baktığı yön, derece; 0 güney, saat yönünde. `None`: gidiş yönünden bulunur.
    pub yaw: Option<f32>,
    /// 64×64 Minecraft görünümü. `None`: `id`'ye göre sade bir kıyafet.
    pub skin: Option<Arc<RgbaImage>>,
    /// Kollar 3 piksel (Alex'in gövdesi).
    pub slim: bool,
    /// Seçili: çevresine parlak çizgi çekilir.
    pub picked: bool,
}

impl PartialEq for Person {
    fn eq(&self, other: &Self) -> bool {
        let same_skin = match (&self.skin, &other.skin) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        same_skin
            && (self.id, self.at, self.yaw, self.slim, self.picked)
                == (other.id, other.at, other.yaw, other.slim, other.picked)
    }
}

/// Oyuncunun boyu, blok.
pub const TALL: f64 = 1.8;
/// Bundan uzak sıçrama ışınlanmadır, blok.
const LEAP: f64 = 8.0;
/// Hızlı koşan ya da uçan da iki haber arasında `LEAP`'i aşabilir: bu hızın altı yürüyüştür.
const RUSH: f64 = 9.0;
/// Belirme ve kaybolma süresi, saniye.
const APPEAR: f64 = 0.35;
/// Sade kıyafet çeşidi.
pub const OUTFITS: usize = 8;

/// Gövdenin köşesi, model pikseli (32 piksel = `TALL`).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Corner {
    /// Yeri ve hangi uzuv olduğu: 0 gövde, 1 baş, 2 sağ kol, 3 sol kol, 4 sağ bacak, 5 sol bacak.
    pub at: [f32; 4],
    /// Dokudaki yer (piksel), yüz (0 -x, 1 +x, 2 -y, 3 +y, 4 -z, 5 +z) ve dış katman mı.
    pub skin: [f32; 4],
}

/// Gövdenin köşeleri: dört ardışık köşe bir dörtgen. Önce gövdenin kendisi, sonra dış katman.
/// Kişi +z'ye (güneye) bakar, sağı -x'tedir.
pub fn body(slim: bool) -> Vec<Corner> {
    let arm = if slim { 3.0 } else { 4.0 };
    // Uzuv, dokudaki köşe (iç, dış), modeldeki en küçük köşe, boy, dış katmanın payı.
    let parts = [
        (
            1.0,
            [0.0, 0.0],
            [32.0, 0.0],
            [-4.0, 24.0, -4.0],
            [8.0, 8.0, 8.0],
            0.5,
        ),
        (
            0.0,
            [16.0, 16.0],
            [16.0, 32.0],
            [-4.0, 12.0, -2.0],
            [8.0, 12.0, 4.0],
            0.25,
        ),
        (
            2.0,
            [40.0, 16.0],
            [40.0, 32.0],
            [-4.0 - arm, 12.0, -2.0],
            [arm, 12.0, 4.0],
            0.25,
        ),
        (
            3.0,
            [32.0, 48.0],
            [48.0, 48.0],
            [4.0, 12.0, -2.0],
            [arm, 12.0, 4.0],
            0.25,
        ),
        (
            4.0,
            [0.0, 16.0],
            [0.0, 32.0],
            [-4.0, 0.0, -2.0],
            [4.0, 12.0, 4.0],
            0.25,
        ),
        (
            5.0,
            [16.0, 48.0],
            [0.0, 48.0],
            [0.0, 0.0, -2.0],
            [4.0, 12.0, 4.0],
            0.25,
        ),
    ];
    let mut out = Vec::with_capacity(parts.len() * 48);
    for outer in [false, true] {
        for (limb, inner, over, low, size, pad) in parts {
            let from = if outer { over } else { inner };
            let pad = if outer { pad } else { 0.0 };
            block(&mut out, limb, from, low, size, pad, outer);
        }
    }
    out
}

/// Bir kutunun altı yüzü, oyunun doku düzeniyle.
fn block(
    out: &mut Vec<Corner>,
    limb: f32,
    [u, v]: [f32; 2],
    low: [f32; 3],
    [wide, tall, deep]: [f32; 3],
    pad: f32,
    outer: bool,
) {
    let a = low.map(|n| n - pad);
    let b = [low[0] + wide, low[1] + tall, low[2] + deep].map(|n| n + pad);
    let side = v + deep;
    // Yüz, dokudaki dikdörtgen (sol, üst, sağ, alt) ve köşeler: sol üst, sol alt, sağ alt, sağ üst.
    let faces = [
        // Kişinin sağı: solda sırtı, sağda önü.
        (
            0.0,
            [u, side, u + deep, side + tall],
            [
                [a[0], b[1], a[2]],
                [a[0], a[1], a[2]],
                [a[0], a[1], b[2]],
                [a[0], b[1], b[2]],
            ],
        ),
        // Önü: solda kişinin sağı.
        (
            5.0,
            [u + deep, side, u + deep + wide, side + tall],
            [
                [a[0], b[1], b[2]],
                [a[0], a[1], b[2]],
                [b[0], a[1], b[2]],
                [b[0], b[1], b[2]],
            ],
        ),
        // Solu.
        (
            1.0,
            [u + deep + wide, side, u + 2.0 * deep + wide, side + tall],
            [
                [b[0], b[1], b[2]],
                [b[0], a[1], b[2]],
                [b[0], a[1], a[2]],
                [b[0], b[1], a[2]],
            ],
        ),
        // Sırtı.
        (
            4.0,
            [
                u + 2.0 * deep + wide,
                side,
                u + 2.0 * (deep + wide),
                side + tall,
            ],
            [
                [b[0], b[1], a[2]],
                [b[0], a[1], a[2]],
                [a[0], a[1], a[2]],
                [a[0], b[1], a[2]],
            ],
        ),
        // Üstü: dokunun altı önde.
        (
            3.0,
            [u + deep, v, u + deep + wide, side],
            [
                [a[0], b[1], a[2]],
                [a[0], b[1], b[2]],
                [b[0], b[1], b[2]],
                [b[0], b[1], a[2]],
            ],
        ),
        // Altı: yine dokunun altı önde.
        (
            2.0,
            [u + deep + wide, v, u + deep + 2.0 * wide, side],
            [
                [a[0], a[1], a[2]],
                [a[0], a[1], b[2]],
                [b[0], a[1], b[2]],
                [b[0], a[1], a[2]],
            ],
        ),
    ];
    for (face, [left, top, right, bottom], corners) in faces {
        let spots = [[left, top], [left, bottom], [right, bottom], [right, top]];
        let mut four: [_; 4] = std::array::from_fn(|i| (corners[i], spots[i]));
        if face == 2.0 {
            // Alttan bakınca dönüş terstir.
            four.reverse();
        }
        for (at, [u, v]) in four {
            out.push(Corner {
                at: [at[0], at[1], at[2], limb],
                skin: [u, v, face, f32::from(u8::from(outer))],
            });
        }
    }
}

/// Kendi çizdiğimiz sade kıyafet: ten, saç, kazak, pantolon, ayakkabı. Oyunun dosyası değildir.
pub fn outfit(which: usize) -> RgbaImage {
    const SHIRTS: [[u8; 3]; OUTFITS] = [
        [74, 120, 186],
        [186, 84, 72],
        [92, 150, 88],
        [206, 160, 70],
        [128, 96, 170],
        [70, 150, 156],
        [196, 116, 60],
        [120, 126, 138],
    ];
    const SKINS: [[u8; 3]; 4] = [
        [226, 180, 146],
        [190, 138, 102],
        [140, 96, 68],
        [240, 204, 176],
    ];
    const HAIR: [[u8; 3]; 4] = [[70, 48, 34], [38, 34, 36], [150, 106, 58], [104, 58, 40]];
    let shirt = SHIRTS[which % OUTFITS];
    let (skin, hair) = (SKINS[which % 4], HAIR[(which / 2 + which) % 4]);
    let (trousers, shoes) = ([58, 64, 84], [44, 42, 46]);
    RgbaImage::from_fn(64, 64, |x, y| {
        let color = match (x, y) {
            // Baş: üstü ve arkası saç, önünde göz.
            (8..16, 0..8) => hair,
            (16..24, 0..8) => skin,
            (0..32, 8..16) => match (x, y) {
                (_, 8..10) => hair,
                (24..32, _) => hair,
                (0..=7 | 16..=23, 10..=12) if x % 8 < 5 => hair,
                (9 | 14, 12) => [250, 250, 250],
                (10 | 13, 12) => [52, 70, 110],
                (11 | 12, 14) => skin.map(|c| c - 28),
                _ => skin,
            },
            // Bacaklar.
            (0..16, 16..32) | (16..32, 48..64) => {
                if y % 16 >= 13 || (x % 16 >= 8 && y % 16 < 4) {
                    shoes
                } else {
                    trousers
                }
            }
            // Gövde: belinde kemer.
            (16..40, 16..32) => {
                if y == 31 {
                    shoes
                } else {
                    shirt
                }
            }
            // Kollar: kısa kol, el tenden.
            (40..56, 16..32) | (32..48, 48..64) => {
                let hand = (x - if y < 32 { 40 } else { 32 }) >= 8 && y % 16 < 4;
                if hand || y % 16 >= 9 { skin } else { shirt }
            }
            _ => return Rgba([0; 4]),
        };
        // Düz renk plastik durmasın: iki piksellik hafif ton.
        let shade = 1.0 - 0.05 * f32::from(u8::from((x / 2 + y / 2) % 2 == 0));
        let [r, g, b] = color.map(|c: u8| (f32::from(c) * shade) as u8);
        Rgba([r, g, b, 255])
    })
}

/// Bir kişinin ekrandaki hâli.
#[derive(Clone, Debug)]
pub struct Walker {
    pub person: Person,
    pub at: DVec3,
    speed: DVec3,
    /// Radyan; `Person::yaw` ile aynı yön.
    pub yaw: f64,
    /// Yürüyüşün evresi (radyan) ve salınımın gücü, 0..=1.
    pub phase: f64,
    pub swing: f64,
    /// Belirişi, 0..=1; giderken azalır.
    pub shown: f64,
    /// Gök ve blok ışığı, 0..=1, yumuşatılmış.
    pub light: [f64; 2],
    leaving: bool,
    /// Son konum haberinden beri geçen süre ve haberlerin arası, saniye.
    since: f64,
    gap: f64,
}

impl Walker {
    fn new(person: Person) -> Self {
        Self {
            at: person.at.into(),
            speed: DVec3::ZERO,
            yaw: person.yaw.map_or(0.0, |y| f64::from(y).to_radians()),
            phase: 0.0,
            swing: 0.0,
            shown: 0.0,
            light: [1.0, 0.0],
            leaving: false,
            since: 0.0,
            gap: 1.2,
            person,
        }
    }

    fn hear(&mut self, person: Person) {
        self.leaving = false;
        let to = DVec3::from(person.at);
        if person.at != self.person.at {
            // Uzun bekleyişten sonraki ilk adım bekleyiş kadar sürmesin.
            let gap = self.since.clamp(0.25, 2.2);
            let step = to.distance(self.person.at.into());
            if step > LEAP && step / gap > RUSH {
                self.at = to;
                self.speed = DVec3::ZERO;
                self.swing = 0.0;
                self.shown = 0.0;
                self.light = [-1.0, 0.0];
            }
            self.gap = gap;
            self.since = 0.0;
        }
        self.person = person;
    }

    /// Kıpırdayan bir şey varsa `true`.
    fn step(&mut self, dt: f64) -> bool {
        self.since += dt;
        let before = self.shown;
        let way = if self.leaving { -1.0 } else { 1.0 };
        self.shown = (self.shown + way * dt / APPEAR).clamp(0.0, 1.0);

        // Sonraki haber gelene kadar yolda kal: varış, haber aralığından biraz sonraya düşer.
        let to = DVec3::from(self.person.at) - self.at;
        let left = (self.gap * 1.15 - self.since).max(0.14);
        let want = to / left;
        self.speed += (want - self.speed) * (1.0 - (-9.0 * dt).exp());
        let there = to.length() < 0.012 && self.speed.length() < 0.08;
        if there {
            self.at = self.person.at.into();
            self.speed = DVec3::ZERO;
        } else {
            self.at += self.speed * dt;
        }

        let pace = self.speed.x.hypot(self.speed.z);
        // Oyundaki oran: bir blokta 2,66 radyan; tam salınım koşarken.
        self.phase = (self.phase + pace * dt * 2.66) % (std::f64::consts::TAU * 64.0);
        let swing = (pace / 5.0).min(1.0);
        self.swing += (swing - self.swing) * (1.0 - (-8.0 * dt).exp());
        if self.swing < 0.004 {
            self.swing = 0.0;
        }

        let heading = match self.person.yaw {
            Some(yaw) => Some(f64::from(yaw).to_radians()),
            // Yön bilinmiyorsa gittiği yere bakar; dururken son baktığı yerde kalır.
            None => (pace > 0.4).then(|| (-self.speed.x).atan2(self.speed.z)),
        };
        let turn = heading.map_or(0.0, |to| {
            use std::f64::consts::{PI, TAU};
            (to - self.yaw + PI).rem_euclid(TAU) - PI
        });
        self.yaw += turn * (1.0 - (-9.0 * dt).exp());
        !there || self.swing > 0.0 || turn.abs() > 0.004 || self.shown != before
    }
}

/// Haritadaki herkes.
#[derive(Debug, Default)]
pub struct Crowd {
    walkers: HashMap<u64, Walker>,
}

impl Crowd {
    /// Listede olmayan sönerek gider.
    pub fn set(&mut self, people: Vec<Person>) {
        for walker in self.walkers.values_mut() {
            walker.leaving = true;
        }
        for person in people {
            match self.walkers.get_mut(&person.id) {
                Some(walker) => walker.hear(person),
                None => {
                    self.walkers.insert(person.id, Walker::new(person));
                }
            }
        }
    }

    pub fn clear(&mut self) {
        self.walkers.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.walkers.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &Walker> {
        self.walkers.values()
    }

    /// `light`: verilen yerin gök ve blok ışığı. Sürüyorsa `true`.
    pub fn step(&mut self, dt: f64, light: impl Fn(DVec3) -> [f64; 2]) -> bool {
        let mut busy = false;
        for walker in self.walkers.values_mut() {
            busy |= walker.step(dt);
            let now = light(walker.at);
            for (have, want) in walker.light.iter_mut().zip(now) {
                let gap = want - *have;
                // İlk karede ve ışınlanınca ışık beklemez.
                if walker.shown < 0.3 || gap.abs() < 0.01 {
                    *have = want;
                } else {
                    *have += gap * (1.0 - (-6.0 * dt).exp());
                    busy = true;
                }
            }
        }
        self.walkers.retain(|_, w| !(w.leaving && w.shown <= 0.0));
        busy
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn person(id: u64, at: [f64; 3]) -> Person {
        Person {
            id,
            at,
            yaw: None,
            skin: None,
            slim: false,
            picked: false,
        }
    }

    fn day(_: DVec3) -> [f64; 2] {
        [1.0, 0.0]
    }

    fn walker(crowd: &Crowd) -> &Walker {
        crowd.iter().next().unwrap()
    }

    #[test]
    fn the_body_has_the_games_measures() {
        for slim in [false, true] {
            let corners = body(slim);
            assert_eq!(corners.len(), 12 * 6 * 4);
            let inner = &corners[..corners.len() / 2];
            assert!(inner.iter().all(|c| c.skin[3] == 0.0));
            let reach = |axis: usize| {
                let all = || inner.iter().map(|c| c.at[axis]);
                (all().fold(9.0, f32::min), all().fold(-9.0, f32::max))
            };
            assert_eq!(reach(1), (0.0, 32.0));
            let arm = if slim { 7.0 } else { 8.0 };
            assert_eq!(reach(0), (-arm, arm));
            for quad in corners.as_chunks::<4>().0 {
                // Dokudaki alan yüzün alanıdır ve dosyanın içindedir.
                assert!(
                    quad.iter()
                        .all(|c| c.skin[..2].iter().all(|v| (0.0..=64.0).contains(v)))
                );
                let long = |i: usize, j: usize| {
                    let d = |k: usize| (quad[i].at[k] - quad[j].at[k]).abs();
                    let pad = if quad[0].skin[3] == 0.0 {
                        0.0
                    } else if quad[0].at[3] == 1.0 {
                        1.0
                    } else {
                        0.5
                    };
                    d(0) + d(1) + d(2) - pad
                };
                for (i, j) in [(0, 1), (1, 2)] {
                    let span = |k: usize| (quad[i].skin[k] - quad[j].skin[k]).abs();
                    assert_eq!(span(0) + span(1), long(i, j));
                }
                // Dışarıdan bakınca saat yönünün tersi.
                let at = |i: usize| glam::Vec3::from_slice(&quad[i].at[..3]);
                let normal = (at(1) - at(0)).cross(at(2) - at(0)).normalize();
                let axis = quad[0].skin[2] as usize;
                let want = if axis % 2 == 1 { 1.0 } else { -1.0 };
                assert!((normal[axis / 2] - want).abs() < 1e-5, "yüz {axis}");
            }
        }
    }

    #[test]
    fn walks_between_two_reports_and_rests_after() {
        let mut crowd = Crowd::default();
        let mut x = 0.0;
        crowd.set(vec![person(7, [x, 64.0, 0.0])]);
        let mut slowest = f64::MAX;
        for second in 0..12 {
            for frame in 0..60 {
                let before = walker(&crowd).at.x;
                assert!(crowd.step(1.0 / 60.0, day) || second < 2 || frame > 0);
                if second > 3 {
                    slowest = slowest.min((walker(&crowd).at.x - before) * 60.0);
                }
            }
            x += 4.3;
            crowd.set(vec![person(7, [x, 64.0, 0.0])]);
        }
        // Haberler saniyede bir gelirken durup kalkmaz.
        assert!(slowest > 2.5, "{slowest}");
        let w = walker(&crowd);
        assert!(w.swing > 0.6);
        // Doğuya giden doğuya bakar (güneyden saat yönünün tersine 90 derece).
        assert!(
            (w.yaw.to_degrees() + 90.0).abs() < 3.0,
            "{}",
            w.yaw.to_degrees()
        );
        let mut steps = 0;
        while crowd.step(1.0 / 60.0, day) {
            steps += 1;
            assert!(steps < 400, "durmadı");
        }
        let w = walker(&crowd);
        assert_eq!((w.at.x, w.swing), (x, 0.0));
    }

    #[test]
    fn long_leaps_teleport_and_runners_do_not() {
        let mut crowd = Crowd::default();
        crowd.set(vec![person(1, [0.0, 64.0, 0.0])]);
        (0..120).for_each(|_| {
            crowd.step(1.0 / 60.0, day);
        });
        // İki saniyede 12 blok: koşuyor.
        crowd.set(vec![person(1, [12.0, 64.0, 0.0])]);
        assert_eq!(walker(&crowd).at.x, 0.0);
        (0..60).for_each(|_| {
            crowd.step(1.0 / 60.0, day);
        });
        crowd.set(vec![person(1, [300.0, 64.0, 0.0])]);
        assert_eq!((walker(&crowd).at.x, walker(&crowd).shown), (300.0, 0.0));
    }

    #[test]
    fn those_not_listed_fade_away() {
        let mut crowd = Crowd::default();
        crowd.set(vec![person(1, [0.0; 3]), person(2, [5.0; 3])]);
        (0..60).for_each(|_| {
            crowd.step(1.0 / 60.0, day);
        });
        crowd.set(vec![person(2, [5.0; 3])]);
        crowd.step(1.0 / 60.0, day);
        assert_eq!(crowd.iter().count(), 2);
        (0..60).for_each(|_| {
            crowd.step(1.0 / 60.0, day);
        });
        assert_eq!(crowd.iter().map(|w| w.person.id).collect::<Vec<_>>(), [2]);
    }

    #[test]
    fn outfits_are_whole_and_differ() {
        let corners = body(false);
        for which in 0..OUTFITS {
            let skin = outfit(which);
            for quad in corners[..corners.len() / 2].as_chunks::<4>().0 {
                let least = |k: usize| quad.iter().map(|c| c.skin[k] as u32).min().unwrap();
                let (u, v) = (least(0), least(1));
                assert_eq!(skin.get_pixel(u, v).0[3], 255, "{which}: {u} {v}");
            }
        }
        assert_ne!(outfit(0), outfit(1));
    }
}
