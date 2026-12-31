//! Oyuncular: gövdenin biçimi, görünüm dosyası olmayanın kıyafeti, yürüyüşü ve dönüşü. Nerede
//! olduklarını `track.rs` söyler. Ekran kartı tarafı `crowd.rs`'tedir.

use std::{collections::HashMap, sync::Arc, time::Instant};

use glam::DVec3;
use image::{Rgba, RgbaImage};

use crate::{human::Wear, track::Track};

/// Haritada gösterilecek bir oyuncu.
#[derive(Clone, Debug)]
pub struct Person {
    /// Aynı kişi her çağrıda aynı numarayı taşır; yürüyüşü ondan sürer.
    pub id: u64,
    /// Ayaklarının yolu ve gövdenin baktığı yön (derece; 0 güney, saat yönünde). Yön
    /// bilinmiyorsa gidiş yönünden bulunur.
    pub track: Track,
    /// 64×64 Minecraft görünümü. `None`: `id`'ye göre sade bir kıyafet.
    pub skin: Option<Arc<RgbaImage>>,
    /// Kollar 3 piksel (Alex'in gövdesi).
    pub slim: bool,
    /// Rust oyuncusu: insan gövdesi ve üstündekiler. Varsa `skin` ve `slim`'e bakılmaz.
    pub wear: Option<Wear>,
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
            && (self.id, self.slim, self.picked) == (other.id, other.slim, other.picked)
            && self.wear == other.wear
            && self.track == other.track
    }
}

/// Oyuncunun boyu, blok.
pub const TALL: f64 = 1.8;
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
/// Yüzü (8, 8) – (16, 16) karesidir; başka yüz isteyen üstüne çizer.
pub fn outfit(which: usize, skin: [u8; 3], hair: [u8; 3]) -> RgbaImage {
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
    let shirt = SHIRTS[which % OUTFITS];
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

/// `skin` verilmeyen kişinin kıyafeti.
pub fn plain(which: usize) -> RgbaImage {
    const SKINS: [[u8; 3]; 4] = [
        [226, 180, 146],
        [190, 138, 102],
        [140, 96, 68],
        [240, 204, 176],
    ];
    const HAIR: [[u8; 3]; 4] = [[70, 48, 34], [38, 34, 36], [150, 106, 58], [104, 58, 40]];
    outfit(which, SKINS[which % 4], HAIR[(which / 2 + which) % 4])
}

/// Bir kişinin ekrandaki hâli.
#[derive(Clone, Debug)]
pub struct Walker {
    pub person: Person,
    pub at: DVec3,
    /// Radyan; sıfırı ve yönü bildirilenle aynı.
    pub yaw: f64,
    /// Yürüyüşün evresi (radyan) ve salınımın gücü, 0..=1.
    pub phase: f64,
    pub swing: f64,
    /// Belirişi, 0..=1; giderken azalır.
    pub shown: f64,
    /// Gök ve blok ışığı, 0..=1, yumuşatılmış.
    pub light: [f64; 2],
    /// Görüş alanında ya da hemen dışında.
    pub near: bool,
    leaving: bool,
}

/// Verilen hızdaki adımın temposu (blok/sn) ve salınımı. Uçan, düşen ve araçtaki adım atmaz.
fn gait(speed: DVec3) -> (f64, f64) {
    let pace = speed.x.hypot(speed.z);
    let climb = speed.y.abs();
    if pace < 0.6 && (0.5..4.0).contains(&climb) {
        // Merdiven, sarmaşık, suda yükselme.
        return (climb, 0.35);
    }
    let gliding = ((pace - 9.0) / 4.0).clamp(0.0, 1.0);
    let falling = ((-speed.y - 9.0) / 4.0).clamp(0.0, 1.0);
    // Tam salınım koşarken.
    let swing = (pace / 5.0).min(1.0) * (1.0 - gliding) * (1.0 - falling);
    (pace.min(9.0), swing)
}

impl Walker {
    fn new(person: Person, now: Instant) -> Self {
        let start = person.track.at(now);
        Self {
            at: start.at.into(),
            yaw: start.yaw.map_or(0.0, |y| f64::from(y).to_radians()),
            phase: 0.0,
            swing: 0.0,
            shown: 0.0,
            light: [1.0, 0.0],
            near: true,
            leaving: false,
            person,
        }
    }

    fn hear(&mut self, person: Person) {
        self.leaving = false;
        if person.track.leaps() != self.person.track.leaps() {
            // Işınlandı: gittiği yerde yeniden belirir.
            self.swing = 0.0;
            self.shown = 0.0;
            self.light = [-1.0, 0.0];
        }
        self.person = person;
    }

    /// Kıpırdayan bir şey varsa `true`.
    fn step(&mut self, dt: f64, now: Instant) -> bool {
        let before = self.shown;
        let way = if self.leaving { -1.0 } else { 1.0 };
        self.shown = (self.shown + way * dt / APPEAR).clamp(0.0, 1.0);

        let moment = self.person.track.at(now);
        self.at = moment.at.into();
        let speed = DVec3::from(moment.speed);
        let (tempo, swing) = gait(speed);
        // Oyundaki oran: bir blokta 2,66 radyan.
        self.phase = (self.phase + tempo * dt * 2.66) % (std::f64::consts::TAU * 64.0);
        self.swing += (swing - self.swing) * (1.0 - (-8.0 * dt).exp());
        if self.swing < 0.004 {
            self.swing = 0.0;
        }

        let heading = match moment.yaw {
            Some(yaw) => Some(f64::from(yaw).to_radians()),
            // Yön bilinmiyorsa gittiği yere bakar; dururken son baktığı yerde kalır.
            None => (speed.x.hypot(speed.z) > 0.4).then(|| (-speed.x).atan2(speed.z)),
        };
        let turn = heading.map_or(0.0, |to| {
            use std::f64::consts::{PI, TAU};
            (to - self.yaw + PI).rem_euclid(TAU) - PI
        });
        // Canlı yolun yönü zaten yumuşaktır; seyrek bildirimde birden döner.
        let haste = if self.person.track.is_live(now) {
            22.0
        } else {
            9.0
        };
        self.yaw += turn * (1.0 - (-haste * dt).exp());
        !moment.still || self.swing > 0.0 || turn.abs() > 0.004 || self.shown != before
    }
}

/// Haritadaki herkes.
#[derive(Debug, Default)]
pub struct Crowd {
    walkers: HashMap<u64, Walker>,
}

impl Crowd {
    /// Listede olmayan sönerek gider. `sees`: iki yeri birlikte saran kutu görüş alanında mı?
    /// Görünen bir şey değiştiyse `true`.
    pub fn set(
        &mut self,
        people: Vec<Person>,
        now: Instant,
        sees: impl Fn(DVec3, DVec3) -> bool,
    ) -> bool {
        let mut stale = false;
        let mut gone: Vec<u64> = self.walkers.keys().copied().collect();
        for person in people {
            gone.retain(|id| *id != person.id);
            // Şimdiki yerinden son bildirilene giden yol.
            let (at, to) = (person.track.at(now).at, person.track.told());
            let (at, to) = (DVec3::from(at), DVec3::from(to));
            match self.walkers.get_mut(&person.id) {
                Some(walker) if walker.person == person && !walker.leaving => {}
                Some(walker) => {
                    stale |= walker.near || sees(at.min(to), at.max(to));
                    walker.hear(person);
                }
                None => {
                    let mut walker = Walker::new(person, now);
                    walker.near = sees(at.min(to), at.max(to));
                    stale |= walker.near;
                    self.walkers.insert(walker.person.id, walker);
                }
            }
        }
        for id in gone {
            if let Some(walker) = self.walkers.get_mut(&id) {
                stale |= walker.near;
                walker.leaving = true;
            }
        }
        // Ekranın dışında sönecek kare yoktur.
        self.walkers.retain(|_, w| w.near || !w.leaving);
        stale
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

    /// `light`: verilen yerin gök ve blok ışığı; `sees`: [`Crowd::set`]'teki. Görünen biri
    /// kıpırdıyorsa `true`.
    pub fn step(
        &mut self,
        dt: f64,
        now: Instant,
        light: impl Fn(DVec3) -> [f64; 2],
        sees: impl Fn(DVec3, DVec3) -> bool,
    ) -> bool {
        let mut all_busy = false;
        for walker in self.walkers.values_mut() {
            let mut busy = walker.step(dt, now);
            walker.near = sees(walker.at, walker.at);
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
            all_busy |= busy && walker.near;
        }
        self.walkers
            .retain(|_, w| !w.leaving || w.near && w.shown > 0.0);
        all_busy
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    /// Kendi saatiyle ilerleyen kalabalık; doğudaki 1000 bloktan ötesi görünmez.
    struct Scene {
        crowd: Crowd,
        now: Instant,
    }

    fn sees(low: DVec3, _: DVec3) -> bool {
        low.x < 1000.0
    }

    impl Scene {
        fn new() -> Self {
            let (crowd, now) = (Crowd::default(), Instant::now());
            Self { crowd, now }
        }
        fn person(&self, id: u64, at: [f64; 3]) -> Person {
            Person {
                id,
                track: Track::new(at, None, self.now),
                skin: None,
                wear: None,
                slim: false,
                picked: false,
            }
        }
        fn set(&mut self, people: &[&Person]) -> bool {
            let people = people.iter().map(|p| (*p).clone()).collect();
            self.crowd.set(people, self.now, sees)
        }
        fn step(&mut self) -> bool {
            self.now += Duration::from_micros(16_667);
            (self.crowd).step(1.0 / 60.0, self.now, |_| [1.0, 0.0], sees)
        }
        fn walker(&self) -> &Walker {
            self.crowd.iter().next().unwrap()
        }
        /// Duruluncaya kadar ilerler.
        fn rest(&mut self) {
            let count = (0..400).take_while(|_| self.step()).count();
            assert!(count < 400, "durmadı");
        }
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
    fn walks_live_and_rests_after() {
        let mut scene = Scene::new();
        let mut who = scene.person(7, [0.0, 64.0, 0.0]);
        scene.set(&[&who]);
        scene.rest();
        let mut slowest = f64::MAX;
        for i in 1..=40 {
            let now = scene.now;
            who.track.go([f64::from(i) * 0.43, 64.0, 0.0], None, now);
            assert!(scene.set(&[&who]));
            for _ in 0..6 {
                let before = scene.walker().at.x;
                assert!(scene.step());
                if i > 6 {
                    slowest = slowest.min((scene.walker().at.x - before) * 60.0);
                }
            }
        }
        assert!(slowest > 3.0, "{slowest}");
        let w = scene.walker();
        assert!(w.swing > 0.6);
        // Doğuya giden doğuya bakar (güneyden saat yönünün tersine 90 derece).
        assert!((w.yaw.to_degrees() + 90.0).abs() < 3.0);
        scene.rest();
        let w = scene.walker();
        assert_eq!((w.at.x, w.swing), (40.0 * 0.43, 0.0));
    }

    #[test]
    fn only_walking_looks_like_walking() {
        let swing = |x: f64, y: f64| gait(DVec3::new(x, y, 0.0)).1;
        assert!(swing(4.3, 0.0) > 0.8 && swing(5.6, 0.0) == 1.0);
        // Elytra, kayık, düşüş.
        assert_eq!((swing(30.0, -2.0), swing(0.2, -40.0)), (0.0, 0.0));
        // Merdiven.
        assert!(swing(0.0, 2.35) > 0.3);
    }

    #[test]
    fn leaps_and_other_worlds_appear_anew() {
        let mut scene = Scene::new();
        let mut who = scene.person(1, [0.0, 64.0, 0.0]);
        scene.set(&[&who]);
        scene.rest();
        who.track.go([300.0, 64.0, 0.0], None, scene.now);
        scene.set(&[&who]);
        assert_eq!(scene.walker().shown, 0.0);
        scene.step();
        assert_eq!(scene.walker().at.x, 300.0);
        scene.rest();
        // Başka dünyada yolu baştan başlar.
        let there = scene.person(1, [300.0, 70.0, 0.0]);
        scene.set(&[&there]);
        assert_eq!(scene.walker().shown, 0.0);
    }

    #[test]
    fn those_out_of_sight_ask_for_no_frames() {
        let mut scene = Scene::new();
        let mut who = scene.person(1, [2000.0, 64.0, 0.0]);
        assert!(!scene.set(&[&who]));
        assert!(!scene.step());
        for i in 1..=5 {
            who.track
                .go([2000.0 + f64::from(i), 64.0, 0.0], None, scene.now);
            assert!(!scene.set(&[&who]));
            assert!(!scene.step());
        }
        // Görünür yere geldi.
        who.track.go([900.0, 64.0, 0.0], None, scene.now);
        assert!(scene.set(&[&who]) && scene.step());
        // Aynı liste bir şey değiştirmez.
        assert!(!scene.set(&[&who.clone()]));
    }

    #[test]
    fn those_not_listed_fade_away() {
        let mut scene = Scene::new();
        let (one, two) = (scene.person(1, [0.0; 3]), scene.person(2, [5.0; 3]));
        scene.set(&[&one, &two]);
        scene.rest();
        assert!(scene.set(&[&two]));
        scene.step();
        assert_eq!(scene.crowd.iter().count(), 2);
        scene.rest();
        let left: Vec<_> = scene.crowd.iter().map(|w| w.person.id).collect();
        assert_eq!(left, [2]);
    }

    #[test]
    fn outfits_are_whole_and_differ() {
        let corners = body(false);
        for which in 0..OUTFITS {
            let skin = plain(which);
            for quad in corners[..corners.len() / 2].as_chunks::<4>().0 {
                let least = |k: usize| quad.iter().map(|c| c.skin[k] as u32).min().unwrap();
                let (u, v) = (least(0), least(1));
                assert_eq!(skin.get_pixel(u, v).0[3], 255, "{which}: {u} {v}");
            }
        }
        assert_ne!(plain(0), plain(1));
    }
}
