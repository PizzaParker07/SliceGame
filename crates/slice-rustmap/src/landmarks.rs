//! Tanınan önemli yerlerin kaba siluetleri.
//!
//! Biçimler bizim çizimimizdir: silindir, kutu ve kiriş. Oyunun modeli okunmaz. Yalnızca büyük
//! yapıların yeri ve yüksekliği gerçek sunucudan ışınla ölçüldü (sürüm 2638), ki siluet kendi
//! zemininde dursun. Listede olmayan yer boş kalır.
//!
//! Konumlar önemli yerin kendi eksenindedir: sağ, yukarı, ileri; metre.

use slice_proto::solid::{UNIT, Vertex};

use crate::draw::{Rgb, dim};
use crate::file::{Prefab, prefab_id};
use crate::models::{WHITE as WHITE_SKIN, facet, unit};

type Point = [f32; 3];
/// Eksen boyunca yer ve yarıçap.
type Profile<'a> = &'a [(f32, f32)];

const CONCRETE: Rgb = [170.0, 165.0, 154.0];
const DARK: Rgb = [84.0, 86.0, 88.0];
const STEEL: Rgb = [124.0, 130.0, 134.0];
const RUST: Rgb = [146.0, 98.0, 68.0];
const YELLOW: Rgb = [198.0, 156.0, 76.0];
const WHITE: Rgb = [212.0, 212.0, 206.0];
const RED: Rgb = [170.0, 74.0, 60.0];
const TAN: Rgb = [180.0, 164.0, 138.0];
const ROOF: Rgb = [116.0, 124.0, 122.0];

const UP: Point = [0.0, 1.0, 0.0];
/// Bir yerin en uzak parçası; metre.
const REACH: f32 = 330.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Dome,
    Dishes,
    Lighthouse,
    LargeRig,
    SmallRig,
    PowerPlant,
    LaunchSite,
    Airfield,
    Excavator,
    FirstHarbor,
    SecondHarbor,
}

const KINDS: [(&str, Kind); 11] = [
    ("small/sphere_tank", Kind::Dome),
    ("small/satellite_dish", Kind::Dishes),
    ("lighthouse/lighthouse", Kind::Lighthouse),
    ("offshore/oilrig_1", Kind::LargeRig),
    ("offshore/oilrig_2", Kind::SmallRig),
    ("large/powerplant_1", Kind::PowerPlant),
    ("xlarge/launch_site_1", Kind::LaunchSite),
    ("large/airfield_1", Kind::Airfield),
    ("large/excavator_1", Kind::Excavator),
    ("harbor/harbor_1", Kind::FirstHarbor),
    ("harbor/harbor_2", Kind::SecondHarbor),
];

pub struct Landmark {
    kind: Kind,
    /// Doğu, yukarı, kuzey.
    at: Point,
    /// Kuzeyden saat yönünde, radyan.
    turn: f32,
}

pub fn find(prefabs: &[Prefab]) -> Vec<Landmark> {
    let known = KINDS.map(|(name, kind)| {
        let path = format!("assets/bundled/prefabs/autospawn/monument/{name}.prefab");
        (prefab_id(&path), kind)
    });
    let found = prefabs.iter().filter_map(|prefab| {
        let (_, kind) = known.iter().find(|(id, _)| *id == prefab.id)?;
        Some(Landmark {
            kind: *kind,
            at: prefab.at,
            turn: prefab.turn[1].to_radians(),
        })
    });
    found.collect()
}

/// Köşesi `origin` (doğu, güney), kenarı `side` metre olan parçaya düşen yüzler. Her yüz tek bir 32
/// metrelik karenindir; uzak ve yakın parça aynı kareye aynı yüzleri koyar.
pub fn draw(out: &mut Vec<Vertex>, landmarks: &[Landmark], origin: [f64; 2], side: usize) {
    let side = side as f32;
    for landmark in landmarks {
        let x = (f64::from(landmark.at[0]) - origin[0]) as f32;
        let z = (-f64::from(landmark.at[2]) - origin[1]) as f32;
        let near = |v: f32| v > -REACH && v < side + REACH;
        if !near(x) || !near(z) {
            continue;
        }
        let mut pen = Pen {
            out: Vec::new(),
            at: [x, landmark.at[1], z],
            turn: landmark.turn.sin_cos(),
        };
        pen.landmark(landmark.kind);
        let ours = |quad: &&[Vertex; 4]| {
            let low = |axis: usize, outward: u8| {
                let all = quad.map(|v| v.at[axis]);
                let (low, high) = (all.into_iter().min(), all.into_iter().max());
                // slice-3d'nin kare kuralı: kenardaki düz yüz, arkasındaki karenindir.
                let flat = low == high && quad[0].face & 7 == outward;
                low.unwrap_or(0) - i16::from(flat)
            };
            let inside = |v: i16| v >= 0 && f32::from(v) < side * f32::from(UNIT);
            inside(low(0, 1)) && inside(low(2, 5))
        };
        let quads = pen.out.as_chunks::<4>().0;
        out.extend(quads.iter().filter(ours).flatten());
    }
}

fn cross(a: Point, b: Point) -> Point {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

struct Pen {
    out: Vec<Vertex>,
    /// Önemli yerin parçadaki yeri: doğu, yukarı, güney.
    at: Point,
    turn: (f32, f32),
}

impl Pen {
    fn place(&self, [x, y, z]: Point) -> Point {
        let (sin, cos) = self.turn;
        [
            self.at[0] + x * cos + z * sin,
            self.at[1] + y,
            self.at[2] - (z * cos - x * sin),
        ]
    }

    /// `inner`: biçimin içindeki bir nokta; yüz ondan dışarı bakar.
    fn face(&mut self, quad: [Point; 4], inner: Point, colour: Rgb) {
        let quad = quad.map(|p| self.place(p));
        // Parçanın sayıları 16 bittir: ±2047 metre, hep içeride.
        let inner = self.place(inner);
        facet(
            &mut self.out,
            quad.map(|p| (p, colour)),
            Some(inner),
            WHITE_SKIN,
        );
    }

    /// Eksen çevresinde dönel biçim. Dört kenarlısı kare kiriştir.
    fn turned(&mut self, from: Point, axis: Point, sides: usize, profile: Profile, colour: Rgb) {
        let axis = unit(axis);
        let help = if axis[1].abs() > 0.9 {
            [1.0, 0.0, 0.0]
        } else {
            UP
        };
        let u = unit(cross(help, axis));
        let v = cross(axis, u);
        let spot = |(along, wide): (f32, f32), side: usize| -> Point {
            let angle = (side as f32 + 0.5) / sides as f32 * std::f32::consts::TAU;
            let (sin, cos) = angle.sin_cos();
            [0, 1, 2].map(|i| from[i] + axis[i] * along + (u[i] * cos + v[i] * sin) * wide)
        };
        for pair in profile.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let middle = (a.0 + b.0) / 2.0;
            // Dışa açılan ağız da içe bakan taban da doğru yöne baksın.
            let inner = [0, 1, 2].map(|i| from[i] + axis[i] * middle);
            for side in 0..sides {
                let quad = [
                    spot(a, side),
                    spot(a, side + 1),
                    spot(b, side + 1),
                    spot(b, side),
                ];
                self.face(quad, inner, colour);
            }
        }
    }

    fn beam(&mut self, from: Point, to: Point, wide: f32, colour: Rgb) {
        let axis = [0, 1, 2].map(|i| to[i] - from[i]);
        let long = axis.iter().map(|v| v * v).sum::<f32>().sqrt();
        let half = wide * std::f32::consts::FRAC_1_SQRT_2;
        self.turned(from, axis, 4, &[(0.0, half), (long, half)], colour);
    }

    /// Yatay kutu; tabanı `middle[1]`'de. `top` tepenin tabana oranı: 0 ise beşik çatı.
    fn block(&mut self, middle: Point, [wide, tall, deep]: Point, top: [f32; 2], colour: Rgb) {
        let [x, y, z] = middle;
        let ring = |[a, b]: [f32; 2], y: f32| {
            [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]]
                .map(|[i, j]| [x + i * wide * a, y, z + j * deep * b])
        };
        let (low, high) = (ring([1.0; 2], y), ring(top, y + tall));
        let inner = [x, y + tall * 0.4, z];
        for i in 0..4 {
            let j = (i + 1) % 4;
            self.face([low[i], low[j], high[j], high[i]], inner, colour);
        }
        if top[0] * top[1] > 0.0 {
            self.face(high, inner, dim(colour, 0.96));
        }
    }

    /// Düz duvarlı bina; `roof` çatının yüksekliği.
    fn house(&mut self, middle: Point, [wide, tall, deep]: Point, roof: f32, colour: Rgb) {
        self.block(middle, [wide, tall, deep], [1.0; 2], colour);
        if roof > 0.0 {
            let eave = [middle[0], middle[1] + tall, middle[2]];
            let size = [wide * 1.04, roof, deep * 1.04];
            let top = if wide < deep { [0.0, 1.0] } else { [1.0, 0.0] };
            self.block(eave, size, top, ROOF);
        }
    }

    /// Kafes kule yerine incelen dört ayaklı direk.
    fn mast(&mut self, foot: Point, tall: f32, wide: f32, colour: Rgb) {
        let half = tall * 0.55;
        self.turned(
            foot,
            UP,
            4,
            &[(-2.0, wide), (half, wide * 0.55), (tall, wide * 0.18)],
            colour,
        );
    }

    fn landmark(&mut self, kind: Kind) {
        match kind {
            Kind::Dome => self.dome(),
            Kind::Dishes => {
                self.house([0.0, -1.0, -5.0], [9.0, 8.0, 9.0], 0.0, CONCRETE);
                self.dish([-55.0, 0.0, -12.0], [0.25, 0.9, 0.35], 15.0);
                self.dish([57.0, 0.0, -7.0], [-0.75, 0.55, 0.3], 15.0);
            }
            Kind::Lighthouse => self.lighthouse(),
            Kind::LargeRig => {
                self.rig([0.0, -2.0], [18.0, 41.0], [24.0, 36.0], [27.0, 5.0]);
                // Sondaj kulesi, bacası ve üst kat.
                self.mast([1.0, 36.0, 3.0], 41.0, 6.5, YELLOW);
                self.house([-6.0, 36.0, -24.0], [9.0, 9.0, 8.0], 0.0, WHITE);
                self.beam([0.0, 38.0, 38.0], [-1.0, 48.0, 69.0], 1.6, RED);
            }
            Kind::SmallRig => {
                self.rig([13.0, -15.0], [17.0, 21.0], [17.0, 27.0], [38.0, -10.0]);
                self.house([22.0, 27.0, -28.0], [5.0, 12.0, 6.0], 0.0, WHITE);
                self.mast([4.0, 27.0, -10.0], 24.0, 5.0, YELLOW);
                self.beam([9.0, 29.0, 6.0], [9.0, 39.0, 36.0], 1.4, RED);
            }
            Kind::PowerPlant => {
                self.cooling_tower([39.0, 0.0, -2.0]);
                self.cooling_tower([39.0, 0.0, -74.0]);
                self.house([-31.0, -1.0, 9.0], [11.0, 19.0, 10.0], 0.0, CONCRETE);
            }
            Kind::LaunchSite => self.launch_site(),
            Kind::Airfield => {
                for x in [-30.0, 9.0, 49.0] {
                    self.hangar([x, 0.0, 40.0]);
                }
                self.house([-6.0, -1.0, -84.0], [21.0, 10.0, 15.0], 0.0, CONCRETE);
                self.tower([-44.0, 0.0, -86.0], 21.0);
            }
            Kind::Excavator => self.excavator(),
            Kind::FirstHarbor => {
                self.house([-70.0, 3.0, -66.0], [19.0, 9.0, 16.0], 4.0, RUST);
                self.jib([-43.0, 4.0, 36.0], [-40.0, 98.0], 26.0);
            }
            Kind::SecondHarbor => {
                self.house([16.0, 3.0, -2.0], [18.0, 8.0, 14.0], 4.0, RUST);
                self.house([-74.0, 3.0, 66.0], [14.0, 9.0, 19.0], 4.0, RUST);
                self.jib([0.0, 4.0, 109.0], [0.0, 142.0], 24.0);
            }
        }
    }

    fn dome(&mut self) {
        let radius = 31.0_f32;
        let middle = 41.0;
        let ball: Vec<(f32, f32)> = (0..=9)
            .map(|i| {
                let angle = -1.2 + i as f32 / 9.0 * (1.2 + std::f32::consts::FRAC_PI_2);
                let wide = (radius * angle.cos()).max(0.0);
                (middle + radius * angle.sin(), wide)
            })
            .collect();
        self.turned([0.0; 3], UP, 18, &ball, TAN);
        // Çevresindeki yürüyüş yolu ve ayakları.
        let belt = [(0.0, 31.0), (0.0, 32.6), (1.6, 32.6), (1.6, 31.0)];
        self.turned([0.0, middle - 1.0, 0.0], UP, 18, &belt, RUST);
        for i in 0..10 {
            let (sin, cos) = (i as f32 / 10.0 * std::f32::consts::TAU).sin_cos();
            let foot = [cos * 29.5, -1.0, sin * 29.5];
            self.beam(foot, [cos * 29.5, middle, sin * 29.5], 1.8, STEEL);
        }
    }

    /// `look` çanağın baktığı yön.
    fn dish(&mut self, foot: Point, look: Point, radius: f32) {
        let [x, y, z] = foot;
        self.block([x, y - 1.0, z], [6.0, 8.0, 6.0], [0.75; 2], CONCRETE);
        self.turned(foot, UP, 8, &[(6.0, 2.6), (19.0, 1.8)], STEEL);
        let hub = [x, y + 19.0, z];
        let bowl = [(0.0, 1.5), (1.6, 6.0), (4.2, 10.8), (7.6, radius)];
        self.turned(hub, look, 14, &bowl, WHITE);
        // Üç kol ve alıcı.
        let look = unit(look);
        let tip = [0, 1, 2].map(|i| hub[i] + look[i] * 15.0);
        let side = unit(cross(look, [0.0, 0.0, 1.0]));
        let other = cross(look, side);
        for i in 0..3 {
            let (sin, cos) = (i as f32 / 3.0 * std::f32::consts::TAU).sin_cos();
            let rim = [0, 1, 2]
                .map(|k| hub[k] + look[k] * 5.8 + (side[k] * cos + other[k] * sin) * radius * 0.85);
            self.beam(rim, tip, 0.5, STEEL);
        }
        self.turned(
            tip,
            look,
            6,
            &[(-1.0, 0.0), (-1.0, 1.3), (1.4, 0.9), (1.4, 0.0)],
            DARK,
        );
    }

    fn lighthouse(&mut self) {
        // Kırmızı beyaz kuşaklar.
        let wide = |y: f32| 4.6 - (y - 6.0) * 0.032;
        for i in 0..5 {
            let (low, high) = (6.0 + i as f32 * 9.8, 6.0 + (i + 1) as f32 * 9.8);
            let colour = if i % 2 == 0 { WHITE } else { RED };
            self.turned(
                [0.0; 3],
                UP,
                12,
                &[(low, wide(low)), (high, wide(high))],
                colour,
            );
        }
        let gallery = [(55.0, 3.0), (55.0, 4.6), (56.2, 4.6), (56.2, 2.6)];
        self.turned([0.0; 3], UP, 12, &gallery, DARK);
        self.turned(
            [0.0; 3],
            UP,
            8,
            &[(56.2, 2.6), (60.5, 2.6)],
            [236.0, 222.0, 170.0],
        );
        self.turned([0.0; 3], UP, 8, &[(60.5, 3.2), (64.5, 0.0)], RED);
        self.house([13.0, 6.0, 0.0], [8.0, 13.0, 6.0], 6.0, WHITE);
    }

    /// Ayakları denizde platform. `deck`: katların alt ve üst yüksekliği.
    fn rig(&mut self, [x, z]: [f32; 2], [wide, deep]: [f32; 2], deck: [f32; 2], pad: [f32; 2]) {
        let [low, high] = deck;
        for i in [-1.0, 1.0] {
            for j in [-1.0, 0.0, 1.0] {
                let foot = [x + i * wide * 0.72, -12.0, z + j * deep * 0.8];
                self.turned(foot, UP, 8, &[(0.0, 2.6), (low + 12.0, 2.6)], YELLOW);
            }
            let brace = |j: f32, y: f32| [x + i * wide * 0.72, y, z + j * deep * 0.8];
            self.beam(brace(-1.0, 2.0), brace(0.0, low), 1.3, YELLOW);
            self.beam(brace(1.0, 2.0), brace(0.0, low), 1.3, YELLOW);
        }
        let tall = high - low;
        self.block([x, low, z], [wide, tall * 0.18, deep], [1.0; 2], RUST);
        self.block(
            [x, low, z],
            [wide * 0.8, tall, deep * 0.84],
            [1.0; 2],
            STEEL,
        );
        self.block([x, high - 1.5, z], [wide, 1.5, deep], [1.0; 2], RUST);
        // Helikopter pisti.
        let level = high + if tall > 11.0 { 8.0 } else { 4.0 };
        let disc = [(-1.2, 0.0), (-1.2, 12.0), (0.0, 13.0), (0.0, 0.0)];
        self.turned([pad[0], level, pad[1]], UP, 12, &disc, [96.0, 116.0, 98.0]);
        self.beam(
            [x + wide * 0.8, high - 2.0, pad[1]],
            [pad[0], level - 1.0, pad[1]],
            2.4,
            STEEL,
        );
    }

    fn cooling_tower(&mut self, foot: Point) {
        let shell = [
            (-2.0, 23.0),
            (8.0, 20.0),
            (18.0, 15.8),
            (28.0, 12.6),
            (39.0, 11.0),
            (50.0, 11.8),
        ];
        self.turned(foot, UP, 16, &shell, CONCRETE);
        self.turned(foot, UP, 16, &[(50.0, 11.8), (50.0, 10.8)], WHITE);
        // İçi karanlık.
        self.turned(foot, UP, 16, &[(50.0, 10.8), (41.0, 0.0)], DARK);
    }

    fn launch_site(&mut self) {
        // Yıldırımlık direkleri.
        for [x, z] in [[26.0, 66.0], [2.0, -92.0], [-180.0, -48.0], [-174.0, 68.0]] {
            self.mast([x, 1.0, z], 71.0, 3.4, RED);
        }
        // Montaj binası.
        self.block([224.0, 0.0, 0.0], [40.0, 61.0, 24.0], [1.0; 2], WHITE);
        self.block([224.0, 61.0, 0.0], [34.0, 3.0, 19.0], [1.0; 2], ROOF);
        for z in [-24.2, 24.2] {
            self.block([224.0, 1.0, z], [13.0, 50.0, 0.4], [1.0; 2], STEEL);
        }
        for [x, z] in [[126.0, -78.0], [208.0, -64.0]] {
            self.house([x, 1.0, z], [15.0, 19.0, 15.0], 0.0, CONCRETE);
        }
        // Rampanın üstündeki köprülü vinç.
        for x in [-61.0, -41.0] {
            self.beam([x, 0.0, -30.0], [x, 40.0, -30.0], 3.0, YELLOW);
        }
        self.block([-51.0, 39.0, -30.0], [15.0, 4.0, 3.0], [1.0; 2], YELLOW);
    }

    /// Yarım silindir.
    fn hangar(&mut self, middle: Point) {
        let [x, _, z] = middle;
        let (wide, tall, deep) = (18.0, 13.5, 20.0);
        let arc = |i: usize, z: f32| {
            let (sin, cos) = (i as f32 / 8.0 * std::f32::consts::PI).sin_cos();
            [x + cos * wide, sin * tall - 0.3, z]
        };
        let inner = [x, 2.0, z];
        for i in 0..8 {
            let ends = [z - deep, z + deep];
            let quad = [
                arc(i, ends[0]),
                arc(i + 1, ends[0]),
                arc(i + 1, ends[1]),
                arc(i, ends[1]),
            ];
            self.face(quad, inner, ROOF);
        }
        for end in [z - deep, z + deep] {
            for i in 0..4 {
                let quad = [
                    arc(i, end),
                    arc(i + 1, end),
                    arc(7 - i, end),
                    arc(8 - i, end),
                ];
                self.face(quad, inner, CONCRETE);
            }
            let door = if end < z { end - 0.3 } else { end + 0.3 };
            self.block([x, 0.0, door], [11.0, 8.5, 0.3], [1.0; 2], DARK);
        }
    }

    /// Uçuş kulesi.
    fn tower(&mut self, [x, y, z]: Point, tall: f32) {
        self.block([x, y - 1.0, z], [4.0, tall + 1.0, 4.0], [1.0; 2], WHITE);
        let glass = [(0.0, 5.0), (4.5, 7.4)];
        self.turned([x, y + tall, z], UP, 8, &glass, [92.0, 120.0, 134.0]);
        let roof = [(4.5, 8.0), (5.6, 8.0), (5.6, 0.0)];
        self.turned([x, y + tall, z], UP, 8, &roof, WHITE);
    }

    fn excavator(&mut self) {
        let base = [50.0, -7.0, -38.0];
        // Paletli taban, döner gövde ve kabin.
        self.block(base, [15.0, 7.0, 13.0], [0.94; 2], DARK);
        self.turned(
            base,
            UP,
            14,
            &[(7.0, 12.5), (11.0, 12.5), (11.0, 0.0)],
            STEEL,
        );
        self.block([50.0, 4.0, -38.0], [8.0, 13.0, 8.0], [0.9; 2], YELLOW);
        self.block([56.0, 4.0, -48.0], [6.0, 9.0, 8.0], [1.0; 2], RUST);
        // İki direk, öndeki kepçeyi, arkadaki dengeyi taşır.
        let (front, back) = ([46.0, 64.0, -30.0], [51.0, 58.0, -55.0]);
        self.beam([46.0, 15.0, -33.0], front, 2.6, YELLOW);
        self.beam([51.0, 11.0, -50.0], back, 2.6, YELLOW);
        self.beam(front, back, 1.0, STEEL);
        // Kol.
        let (root, tip) = ([45.0, 14.0, -31.0], [7.0, 14.0, 12.0]);
        self.beam(root, tip, 4.4, YELLOW);
        self.beam([45.0, 21.0, -31.0], [17.0, 18.0, 1.0], 1.6, YELLOW);
        self.beam([28.0, 14.0, -11.0], [28.0, 37.0, -8.0], 1.8, YELLOW);
        self.beam(front, [28.0, 37.0, -8.0], 0.7, STEEL);
        self.beam([28.0, 37.0, -8.0], [10.0, 17.0, 9.0], 0.7, STEEL);
        // Denge ağırlığı.
        self.beam([52.0, 13.0, -46.0], [66.0, 13.0, -80.0], 3.6, YELLOW);
        self.block([66.0, 9.0, -81.0], [5.0, 9.0, 5.0], [1.0; 2], RUST);
        self.beam(back, [66.0, 17.0, -80.0], 0.7, STEEL);
        // Kepçeli çark: ekseni kola dik.
        let along = unit([tip[0] - root[0], 0.0, tip[2] - root[2]]);
        let axle = [along[2], 0.0, -along[0]];
        let hub = [3.0, 13.0, 16.5];
        let wheel = [(-1.8, 0.0), (-1.8, 9.6), (1.8, 9.6), (1.8, 0.0)];
        self.turned(hub, axle, 14, &wheel, RUST);
        for i in 0..9 {
            let (sin, cos) = (i as f32 / 9.0 * std::f32::consts::TAU).sin_cos();
            let spoke = |r: f32| {
                [
                    hub[0] + along[0] * cos * r,
                    hub[1] + sin * r,
                    hub[2] + along[2] * cos * r,
                ]
            };
            self.beam(spoke(8.8), spoke(12.0), 3.0, DARK);
        }
    }

    /// Rıhtım vinci: ayağı karada, kolu `to`'ya (sağ, ileri) uzanır.
    fn jib(&mut self, foot: Point, to: [f32; 2], tall: f32) {
        let [x, y, z] = foot;
        for i in [-1.0, 1.0] {
            for j in [-1.0, 1.0] {
                // Rıhtımın kendisi arazide yoktur: ayak dibe insin.
                let low = [x + i * 4.5, y - 14.0, z + j * 4.5];
                self.beam(low, [x + i * 2.6, y + 11.0, z + j * 2.6], 1.0, YELLOW);
            }
        }
        self.block([x, y + 10.5, z], [3.8, 5.5, 3.8], [1.0; 2], YELLOW);
        let head = [x, y + tall, z];
        self.beam([x, y + 15.0, z], head, 1.8, YELLOW);
        let tip = [to[0], y + tall * 0.86, to[1]];
        self.beam([x, y + 16.0, z], tip, 1.5, YELLOW);
        self.beam(head, tip, 0.5, DARK);
        // Arkadaki ağırlık.
        let back = [x - (to[0] - x) * 0.14, y + 14.0, z - (to[1] - z) * 0.14];
        self.beam([x, y + 15.5, z], back, 2.0, DARK);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(kind: Kind, turn: f32, side: usize) -> Vec<(i32, i32, Vec<Vertex>)> {
        let landmark = [Landmark {
            kind,
            at: [37.0, 10.0, -21.0],
            turn,
        }];
        let count = 384 / side as i32;
        let mut out = Vec::new();
        for z in -count..count {
            for x in -count..count {
                let mut piece = Vec::new();
                let origin = [x, z].map(|v| f64::from(v) * side as f64);
                draw(&mut piece, &landmark, origin, side);
                out.push((x, z, piece));
            }
        }
        out
    }

    #[test]
    fn near_and_far_have_the_same_faces() {
        for (_, kind) in KINDS {
            // Her yüz bir kez çizilir: ne iki parçada birden ne hiçbirinde.
            let mut pen = Pen {
                out: Vec::new(),
                at: [0.0; 3],
                turn: 0.7_f32.sin_cos(),
            };
            pen.landmark(kind);
            let sum = |side| -> usize { all(kind, 0.7, side).iter().map(|p| p.2.len()).sum() };
            assert_eq!(sum(32), pen.out.len(), "{kind:?}");
            assert_eq!(sum(128), pen.out.len(), "{kind:?}");
            // Boş ya da şişkin olmasın.
            assert!(
                (100..4000).contains(&pen.out.len()),
                "{kind:?} {}",
                pen.out.len()
            );
        }
    }

    #[test]
    fn faces_look_outward() {
        let mut pen = Pen {
            out: Vec::new(),
            at: [0.0; 3],
            turn: 0.4_f32.sin_cos(),
        };
        pen.block([0.0; 3], [4.0, 6.0, 5.0], [1.0; 2], WHITE);
        for quad in pen.out.as_chunks::<4>().0 {
            let at = |i: usize| quad[i].at.map(f32::from);
            let (a, b, c) = (at(0), at(1), at(2));
            let edge = |p: Point| [0, 1, 2].map(|i| p[i] - a[i]);
            let normal = cross(edge(b), edge(c));
            let middle = [0, 1, 2].map(|i| (a[i] + c[i]) / 2.0 - [0.0, 48.0, 0.0][i]);
            let out: f32 = (0..3).map(|i| normal[i] * middle[i]).sum();
            assert!(out > 0.0);
        }
    }
}
