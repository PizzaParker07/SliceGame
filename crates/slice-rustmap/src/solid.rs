//! 3B parça: arazi, su, yol, orman ve kaya.
//!
//! İki boyu vardır: uzak (128 metre, 4 metrelik hücre) ve yakın (32 metre, 2 metrelik hücre).
//! Biçimde yüzün yönü altı eksenden biridir, yani çizen taraf yamacı düz yer gibi aydınlatır. Bu
//! yüzden yamacın ışığı köşe rengine pişirilir; köşeler arası yumuşak geçer. Aynı boydaki komşu
//! parçalar ortak köşeyi aynı yerden okur: arada yarık yoktur.
//!
//! Arazi ve su dörtgenleri 32 metrelik kareleri aşmaz. Yol, ağaç ve kaya, ortasının düştüğü
//! parçadadır; oradan birkaç metre taşabilir.

use slice_proto::solid::Piece;

use crate::draw::{self, Rgb, dim, mix, smooth};
use crate::file::{Line, LineKind, MapFile, splat};
use crate::landmarks::{self, Landmark};
use crate::lines::curve;
use crate::models::{self, Detail, WHITE, vertex};
use crate::rocks::{Rock, Stone};
use crate::scatter;
use crate::terrain::{CHANNELS, FOREST, FRESH, Terrain, resample, spots};

/// Köşelerin çevresindeki kenarlık: eğim ve taşan yollar için, hücre.
const RIM: usize = 3;
/// Denizin dibi bundan derine örülmez: altı görünmez, düz taban birleşir.
const BED: f32 = 9.0;
/// Bu derinlikten sonra deniz tek renktir.
const ABYSS: f32 = 34.0;

const UP: u8 = 3;
/// `Vertex::spare`: su yüzeyi.
const WATER: u8 = 1;
/// `Vertex::spare`: bu yüze zoom 0 karosu giydirilir. Çizen karodaki yeri köşenin x ve z'sinden bulur.
const DRESSED: u8 = 3;
/// [`atlas`]'ın ikinci karesi.
const WAVES: [u16; 2] = [24, 8];

/// 3B parçaların dokusu: 32×16 PNG, solu beyaz, sağı yarı saydam su. Haritaya bağlı değildir.
pub fn atlas() -> Vec<u8> {
    let mut pixels = Vec::with_capacity(32 * 16 * 4);
    for i in 0..32 * 16 {
        pixels.extend(if i % 32 < 16 {
            [255; 4]
        } else {
            [255, 255, 255, 178]
        });
    }
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, 32, 16);
    encoder.set_color(png::ColorType::Rgba);
    let written = encoder
        .write_header()
        .and_then(|mut w| w.write_image_data(&pixels));
    written.expect("belleğe yazılan sabit boy PNG");
    out
}

/// Arazinin üstünde duran, yeri dosyadan gelen şeyler.
pub struct Props {
    pub rocks: Vec<Rock>,
    pub landmarks: Vec<Landmark>,
}

/// Köşe: yeri, suyu ve renkleri.
#[derive(Clone, Copy)]
struct Corner {
    ground: f32,
    water: f32,
    tint: Rgb,
    water_tint: Rgb,
}

impl Corner {
    fn is_sea(&self) -> bool {
        self.water.abs() < 0.04
    }

    fn is_abyss(&self) -> bool {
        self.is_sea() && self.ground < -ABYSS
    }

    fn floor(&self) -> f32 {
        if self.is_sea() {
            self.ground.max(-BED)
        } else {
            self.ground
        }
    }
}

/// Parçanın köşeleri.
struct Field {
    /// Kuzeybatı köşesi: doğu ve güney, metre.
    origin: [f64; 2],
    /// Hücrenin kenarı, metre.
    cell: usize,
    /// Kenardaki ve 32 metrelik karedeki hücre.
    cells: usize,
    zone: usize,
    corners: Vec<Corner>,
}

pub fn far(terrain: &Terrain, props: &Props, x: i32, z: i32) -> Piece {
    build(terrain, props, [x, z], 128, 4, Detail::Far)
}

pub fn near(terrain: &Terrain, props: &Props, x: i32, z: i32) -> Piece {
    build(terrain, props, [x, z], 32, 2, Detail::Near)
}

fn build(
    terrain: &Terrain,
    props: &Props,
    place: [i32; 2],
    side: usize,
    cell: usize,
    detail: Detail,
) -> Piece {
    let origin = place.map(|v| f64::from(v) * side as f64);
    let field = Field::new(terrain, origin, side, cell);
    let mut piece = Piece::default();
    let zones = side / 32;
    for zone in 0..zones * zones {
        let corner = [zone % zones * field.zone, zone / zones * field.zone];
        field.land(corner, &mut piece);
        field.water(corner, &mut piece);
    }
    field.roads(terrain, &mut piece);
    for tree in scatter::trees(terrain, origin, side as f64, 0.0) {
        let (x, z) = field.local(tree.x, tree.z);
        let foot = [x, field.surface(x, z)[0], z];
        models::tree(&mut piece.solid, &tree, foot, detail);
    }
    field.stones(terrain, &props.rocks, detail, &mut piece);
    landmarks::draw(&mut piece.solid, &props.landmarks, origin, side);
    piece
}

impl Field {
    fn new(terrain: &Terrain, origin: [f64; 2], side: usize, cell: usize) -> Self {
        let cells = side / cell;
        let wide = cells + 1 + 2 * RIM;
        let level = terrain.level(cell as f32);
        let size = f64::from(terrain.size);
        let metre = |i: usize, axis: usize| origin[axis] + (i as f64 - RIM as f64) * cell as f64;
        let xs = |scale: f64, shift: f64, side: usize| {
            let place = move |i| (metre(i, 0) / size + 0.5) * scale + shift;
            spots((0..wide).map(place), side)
        };
        let zs = |scale: f64, shift: f64, side: usize| {
            let place = move |i| (0.5 - metre(i, 1) / size) * scale + shift;
            spots((0..wide).map(place), side)
        };
        let side = level.height.side;
        let long = (side - 1) as f64;
        let heights: Vec<[f32; 2]> =
            resample(&level.height, &xs(long, 0.0, side), &zs(long, 0.0, side));
        let side = level.ground.side;
        let long = side as f64;
        let cover: Vec<[f32; CHANNELS]> =
            resample(&level.ground, &xs(long, -0.5, side), &zs(long, -0.5, side));
        let ground = |at: usize| MapFile::metres(heights[at][0]);
        let mut corners = Vec::with_capacity(wide * wide);
        for row in 0..wide {
            for i in 0..wide {
                let at = row * wide + i;
                let (before, after) = (i.saturating_sub(1), (i + 1).min(wide - 1));
                let (above, below) = (row.saturating_sub(1), (row + 1).min(wide - 1));
                let slope = |a: usize, b: usize, steps: usize| {
                    (ground(b) - ground(a)) / (steps * cell) as f32
                };
                let east = slope(row * wide + before, row * wide + after, after - before);
                let south = slope(above * wide + i, below * wide + i, below - above);
                let mut colour = draw::soil(&cover[at], [0.0; 5]);
                // Ormanın dibi gölgelidir.
                colour = dim(colour, 1.0 - 0.22 * cover[at][FOREST] / 255.0);
                // Çizenin güneşi de vardır: tamamı pişse yamaç iki kez kararır.
                // Karda yamaç kendini zor belli eder: orada tamamı, biraz da büyütülerek.
                let snow = cover[at][splat::SNOW] / 255.0;
                let relief = 1.0 + 0.6 * snow;
                let sun = draw::sunlight(east * relief, south * relief);
                let light = 1.0 + (sun - 1.0) * (0.75 + 0.25 * snow);
                colour = draw::frosted(dim(colour, light), snow, sun);
                let water = MapFile::metres(heights[at][1]);
                let depth = water - ground(at);
                let fresh = cover[at][FRESH] / 255.0 * smooth(0.02, 0.3, water.abs());
                let sea = mix(draw::body(depth.max(0.0)), draw::RIVER, fresh);
                if depth > 0.0 {
                    colour = mix(sea, colour, (-depth * 0.35).exp());
                }
                corners.push(Corner {
                    ground: ground(at),
                    water,
                    tint: colour,
                    water_tint: sea,
                });
            }
        }
        Self {
            origin,
            cell,
            cells,
            zone: 32 / cell,
            corners,
        }
    }

    /// Karo şimdilik yalnızca uzak parçaya giydirilir.
    fn dress(&self) -> u8 {
        if self.cells * self.cell == 128 {
            DRESSED
        } else {
            0
        }
    }

    fn wide(&self) -> usize {
        self.cells + 1 + 2 * RIM
    }

    /// Dünyadaki yerin (doğu, güney) parçadaki yeri.
    fn local(&self, x: f64, z: f64) -> (f32, f32) {
        ((x - self.origin[0]) as f32, (z - self.origin[1]) as f32)
    }

    fn inside(&self, x: f32, z: f32) -> bool {
        let side = (self.cells * self.cell) as f32;
        (0.0..side).contains(&x) && (0.0..side).contains(&z)
    }

    fn at(&self, [x, z]: [usize; 2]) -> &Corner {
        &self.corners[(z + RIM) * self.wide() + x + RIM]
    }

    /// Köşenin parçadaki yeri, metre.
    fn metres(&self, [x, z]: [usize; 2], height: f32) -> [f32; 3] {
        [(x * self.cell) as f32, height, (z * self.cell) as f32]
    }

    /// Örülen arazinin ve suyun yüksekliği; parçanın kendi metresiyle.
    fn surface(&self, x: f32, z: f32) -> [f32; 2] {
        let wide = self.wide();
        let last = (wide - 1) as f32 - 0.001;
        let place = |v: f32| (v / self.cell as f32 + RIM as f32).clamp(0.0, last);
        let (x, z) = (place(x), place(z));
        let (i, j) = (x as usize, z as usize);
        let (a, b) = (x - i as f32, z - j as f32);
        let read = |of: fn(&Corner) -> f32| {
            let at = |i: usize, j: usize| of(&self.corners[j * wide + i]);
            let row = |j: usize| at(i, j) * (1.0 - a) + at(i + 1, j) * a;
            row(j) * (1.0 - b) + row(j + 1) * b
        };
        [read(Corner::floor), read(|c| c.water)]
    }

    fn is_abyss(&self, cell: [usize; 2]) -> bool {
        around(cell, [1, 1]).iter().all(|c| self.at(*c).is_abyss())
    }

    fn land(&self, corner: [usize; 2], piece: &mut Piece) {
        self.each(corner, |cell, size| {
            let mut places = around(cell, size);
            let height = |i: usize| self.at(places[i]).floor();
            // Dörtgen 0-2 köşegeninden bükülür: yüksekliği yakın olan köşegen sırtı ve dereyi izler.
            if (height(0) - height(2)).abs() > (height(1) - height(3)).abs() {
                places.rotate_left(1);
            }
            piece.solid.extend(places.map(|place| {
                let c = self.at(place);
                vertex(
                    self.metres(place, c.floor()),
                    c.tint,
                    UP,
                    WHITE,
                    self.dress(),
                )
            }));
        });
    }

    fn water(&self, corner: [usize; 2], piece: &mut Piece) {
        self.each(corner, |cell, size| {
            let places = around(cell, size);
            let wet = |c: &[usize; 2]| self.at(*c).ground < self.at(*c).water;
            if !places.iter().any(wet) {
                return;
            }
            piece.clear.extend(places.map(|place| {
                let c = self.at(place);
                let level = if c.is_sea() { 0.0 } else { c.water };
                let mut v = vertex(self.metres(place, level), c.water_tint, UP, WAVES, WATER);
                // Kıyıda zeminle aynı yükseklikte kalıp titreşmesin.
                v.at[1] -= 2;
                v
            }));
        });
    }

    /// Karedeki hücreleri dikdörtgenlere böler: tek renkli açık deniz birleşir, ötekiler tek kalır.
    fn each(&self, corner: [usize; 2], mut each: impl FnMut([usize; 2], [usize; 2])) {
        let zone = self.zone;
        let mut done = vec![false; zone * zone];
        for i in 0..zone * zone {
            let (a, b) = (i % zone, i / zone);
            if done[i] {
                continue;
            }
            let place = |a: usize, b: usize| [corner[0] + a, corner[1] + b];
            let (mut wide, mut tall) = (1, 1);
            if self.is_abyss(place(a, b)) {
                let free = |a: usize, b: usize| !done[b * zone + a] && self.is_abyss(place(a, b));
                while a + wide < zone && free(a + wide, b) {
                    wide += 1;
                }
                while b + tall < zone && (a..a + wide).all(|a| free(a, b + tall)) {
                    tall += 1;
                }
            }
            for b in b..b + tall {
                done[b * zone + a..][..wide].fill(true);
            }
            each(place(a, b), [wide, tall]);
        }
    }

    /// Yol ve ray: arazinin hemen üstünde şerit. Köşelere boyansa tırtıklı olurdu.
    fn roads(&self, terrain: &Terrain, piece: &mut Piece) {
        for line in &terrain.lines {
            let (half, lift, colour) = match (line.kind, line.rank) {
                (LineKind::Road, 0 | 1) => (line.width / 2.0, 0.24, draw::ASPHALT),
                (LineKind::Road, _) => (line.width / 2.0, 0.18, draw::TRACK),
                (LineKind::Rail, _) => (2.2, 0.28, draw::BALLAST),
                _ => continue,
            };
            self.ribbon(line, half, lift, colour, piece);
        }
    }

    fn ribbon(&self, line: &Line, half: f32, lift: f32, colour: Rgb, piece: &mut Piece) {
        let node = |i: usize| {
            let [x, y, z] = line.nodes[i];
            let (x, z) = self.local(x.into(), -f64::from(z));
            [x, y, z]
        };
        let last = line.nodes.len().saturating_sub(1);
        // Şeridin iki kenarı ve ortası; yön komşu noktalardan.
        let across = |at: [f32; 3], way: [f32; 2]| {
            let long = way[0].hypot(way[1]).max(1e-3);
            let side = [-way[1] / long * half, way[0] / long * half];
            [-1.0, 0.0, 1.0].map(|s| {
                let (x, z) = (at[0] + side[0] * s, at[2] + side[1] * s);
                let [ground, water] = self.surface(x, z);
                // Köprü ayağında yol suyun altında kalmasın.
                let ground = if water > ground { water + 0.1 } else { ground };
                // Düğüm zeminden belirgin yüksekse orası köprüdür.
                let bridge = at[1] > ground + 0.8;
                [x, if bridge { at[1] } else { ground } + lift, z]
            })
        };
        let side = (self.cells * self.cell) as f32;
        for i in 1..=last {
            let four = [
                node(i.saturating_sub(2)),
                node(i - 1),
                node(i),
                node((i + 1).min(last)),
            ];
            let far = |v: f32| !(-40.0..side + 40.0).contains(&v);
            if far(four[1][0]) || far(four[1][2]) {
                continue;
            }
            let long = (four[1][0] - four[2][0]).hypot(four[1][2] - four[2][2]);
            let parts = (long / 4.0).ceil().clamp(1.0, 16.0);
            let point = |part: f32| curve(four, part / parts);
            let edge = |part: f32| {
                let (a, b) = (
                    curve(four, part / parts - 0.02),
                    curve(four, part / parts + 0.02),
                );
                across(point(part), [b[0] - a[0], b[2] - a[2]])
            };
            for part in 0..parts as usize {
                let part = part as f32;
                // Parçayı ortası belirler: komşu parçayla ne çakışır ne eksik kalır.
                let middle = point(part + 0.5);
                if !self.inside(middle[0], middle[2]) {
                    continue;
                }
                let (from, to) = (edge(part), edge(part + 1.0));
                for s in 0..2 {
                    let quad = [from[s], from[s + 1], to[s + 1], to[s]];
                    // Yolun çizgileri de karodadır. Parçadan taşan şerit kendi renginde kalır.
                    let whole = quad.iter().all(|p| self.inside(p[0], p[2]));
                    let dress = if whole { self.dress() } else { 0 };
                    piece
                        .solid
                        .extend(quad.map(|p| vertex(p, colour, UP, WHITE, dress)));
                }
            }
        }
    }

    fn stones(&self, terrain: &Terrain, rocks: &[Rock], detail: Detail, piece: &mut Piece) {
        // Yarı boyu bundan kısa kaya uzaktan görünmez, metre.
        let least = match detail {
            Detail::Far => 3.5,
            Detail::Near => 0.0,
        };
        // Büyükten küçüğe sıralı.
        for rock in rocks.iter().take_while(|r| r.long >= least) {
            let (wx, wz) = (f64::from(rock.at[0]), -f64::from(rock.at[1]));
            let (x, z) = self.local(wx, wz);
            if !self.inside(x, z) {
                continue;
            }
            let ice = rock.stone == Stone::Ice;
            // Nehir yatağındaki kayalar suyun altındadır.
            if !ice && rock.base < terrain.water(wx, wz) - 1.0 {
                continue;
            }
            let ground = self.surface(x, z)[0];
            let foot = [x, if ice { ground.max(0.0) } else { ground }, z];
            let cell = terrain.cell(wx, wz);
            let moss = draw::crown(&cell);
            let colour = draw::stone_colour(rock, &cell);
            models::rock(&mut piece.solid, rock, foot, colour, moss, detail);
        }
    }
}

/// Hücrenin köşeleri, yukarıdan bakınca saat yönünün tersine: kuzeybatı, güneybatı, güneydoğu,
/// kuzeydoğu. Dikdörtgense `wide` ve `tall` hücre.
fn around([x, z]: [usize; 2], [wide, tall]: [usize; 2]) -> [[usize; 2]; 4] {
    [[x, z], [x, z + tall], [x + wide, z + tall], [x + wide, z]]
}
