//! 3B arazi parçası: 128×128 metre, 4 metrelik eğik dörtgenler.
//!
//! Biçimde yüzün yönü altı eksenden biridir, yani çizen taraf yamacı düz yer gibi aydınlatır. Bu
//! yüzden yamacın ışığı köşe rengine pişirilir; köşeler arası yumuşak geçer. Komşu parçalar ortak
//! köşeyi aynı yerden okur: arada yarık yoktur.
//!
//! Arazi, su ve ağaç dörtgenleri 32 metrelik kareleri aşmaz. Yol ve kaya, ortasının düştüğü
//! parçadadır; oradan birkaç metre taşabilir.

use slice_proto::solid::{Piece, UNIT, Vertex};

use crate::draw::{self, Rgb, dim, mix, smooth};
use crate::file::{Line, LineKind, MapFile, biome, splat};
use crate::lines::curve;
use crate::noise;
use crate::rocks::{Rock, Stone};
use crate::terrain::{BIOMES, CHANNELS, FOREST, FRESH, Terrain, resample, spots};

/// Hücre kenarı, metre.
const CELL: usize = 4;
/// Parçadaki ve 32 metrelik karedeki hücre.
const CELLS: usize = 128 / CELL;
const ZONE: usize = 32 / CELL;
/// Parçanın köşelerinin çevresindeki kenarlık: eğim ve taşan yollar için.
const RIM: usize = 2;
const WIDE: usize = CELLS + 1 + 2 * RIM;
/// Denizin dibi bundan derine örülmez: altı görünmez, düz taban birleşir.
const BED: f32 = 9.0;
/// Bu derinlikten sonra deniz tek renktir.
const ABYSS: f32 = 34.0;
/// Bundan kısa kaya uzaktan görünmez; yarı boy, metre.
const LEAST_ROCK: f32 = 4.0;

const WEST: u8 = 0;
const EAST: u8 = 1;
const UP: u8 = 3;
const NORTH: u8 = 4;
const SOUTH: u8 = 5;
/// `Vertex::spare`: su yüzeyi.
const WATER: u8 = 1;

/// Dokunun parçadaki yeri: [`atlas`]'ın ikinci karesi su, birincisi düz beyaz.
const WHITE: [u16; 2] = [8, 8];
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

/// Köşe: yeri, suyu ve renkleri.
#[derive(Clone, Copy)]
struct Corner {
    ground: f32,
    water: f32,
    tint: [u8; 3],
    water_tint: [u8; 3],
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

pub fn far(terrain: &Terrain, rocks: &[Rock], x: i32, z: i32) -> Piece {
    let origin = [f64::from(x) * 128.0, f64::from(z) * 128.0];
    let corners = corners(terrain, origin);
    let mut piece = Piece::default();
    for zone in 0..(CELLS / ZONE).pow(2) {
        let count = CELLS / ZONE;
        let corner = [zone % count * ZONE, zone / count * ZONE];
        land(&corners, corner, &mut piece);
        water(&corners, corner, &mut piece);
    }
    roads(terrain, &corners, origin, &mut piece);
    trees(terrain, origin, &mut piece);
    stones(terrain, rocks, origin, &mut piece);
    piece
}

fn corners(terrain: &Terrain, origin: [f64; 2]) -> Vec<Corner> {
    let cell = CELL as f64;
    let level = terrain.level(CELL as f32);
    let size = f64::from(terrain.size);
    let metre = |i: usize, axis: usize| origin[axis] + (i as f64 - RIM as f64) * cell;
    let xs = |scale: f64, shift: f64, side: usize| {
        let place = move |i| (metre(i, 0) / size + 0.5) * scale + shift;
        spots((0..WIDE).map(place), side)
    };
    let zs = |scale: f64, shift: f64, side: usize| {
        let place = move |i| (0.5 - metre(i, 1) / size) * scale + shift;
        spots((0..WIDE).map(place), side)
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
    let mut out = Vec::with_capacity(WIDE * WIDE);
    for row in 0..WIDE {
        for i in 0..WIDE {
            let at = row * WIDE + i;
            let (before, after) = (i.saturating_sub(1), (i + 1).min(WIDE - 1));
            let (above, below) = (row.saturating_sub(1), (row + 1).min(WIDE - 1));
            let slope =
                |a: usize, b: usize, steps: usize| (ground(b) - ground(a)) / (steps * CELL) as f32;
            let east = slope(row * WIDE + before, row * WIDE + after, after - before);
            let south = slope(above * WIDE + i, below * WIDE + i, below - above);
            let mut colour = draw::soil(&cover[at], [0.0; 5]);
            // Ormanın dibi gölgelidir.
            colour = dim(colour, 1.0 - 0.22 * cover[at][FOREST] / 255.0);
            // Çizenin güneşi de vardır: payı yarıdır, yoksa yamaç iki kez kararır.
            let light = 1.0 + (draw::sunlight(east, south) - 1.0) * 0.75;
            colour = dim(colour, light);
            let water = MapFile::metres(heights[at][1]);
            let depth = water - ground(at);
            let fresh = cover[at][FRESH] / 255.0 * smooth(0.02, 0.3, water.abs());
            let sea = mix(draw::body(depth.max(0.0)), draw::RIVER, fresh);
            if depth > 0.0 {
                colour = mix(sea, colour, (-depth * 0.35).exp());
            }
            out.push(Corner {
                ground: ground(at),
                water,
                tint: bytes(colour),
                water_tint: bytes(sea),
            });
        }
    }
    out
}

fn bytes(colour: Rgb) -> [u8; 3] {
    colour.map(|v| (v + 0.5).clamp(0.0, 255.0) as u8)
}

/// Hücrenin köşeleri, yukarıdan bakınca saat yönünün tersine: kuzeybatı, güneybatı, güneydoğu,
/// kuzeydoğu. Dikdörtgense `wide` ve `tall` hücre.
fn around([x, z]: [usize; 2], [wide, tall]: [usize; 2]) -> [[usize; 2]; 4] {
    [[x, z], [x, z + tall], [x + wide, z + tall], [x + wide, z]]
}

fn at(corners: &[Corner], [x, z]: [usize; 2]) -> Corner {
    corners[(z + RIM) * WIDE + x + RIM]
}

/// Karedeki hücreleri dikdörtgenlere böler: `same` olanlar birleşir, ötekiler tek kalır.
fn cells(
    corner: [usize; 2],
    same: impl Fn([usize; 2]) -> bool,
    mut each: impl FnMut([usize; 2], [usize; 2]),
) {
    let mut done = [false; ZONE * ZONE];
    for i in 0..ZONE * ZONE {
        let (a, b) = (i % ZONE, i / ZONE);
        if done[i] {
            continue;
        }
        let place = |a: usize, b: usize| [corner[0] + a, corner[1] + b];
        let (mut wide, mut tall) = (1, 1);
        if same(place(a, b)) {
            let free = |a: usize, b: usize| !done[b * ZONE + a] && same(place(a, b));
            while a + wide < ZONE && free(a + wide, b) {
                wide += 1;
            }
            while b + tall < ZONE && (a..a + wide).all(|a| free(a, b + tall)) {
                tall += 1;
            }
        }
        for b in b..b + tall {
            done[b * ZONE + a..][..wide].fill(true);
        }
        each(place(a, b), [wide, tall]);
    }
}

fn land(corners: &[Corner], corner: [usize; 2], piece: &mut Piece) {
    let abyss = |cell| {
        around(cell, [1, 1])
            .iter()
            .all(|c| at(corners, *c).is_abyss())
    };
    cells(corner, abyss, |cell, size| {
        let mut places = around(cell, size);
        let height = |i: usize| at(corners, places[i]).floor();
        // Dörtgen 0-2 köşegeninden bükülür: yüksekliği yakın olan köşegen sırtı ve dereyi izler.
        if (height(0) - height(2)).abs() > (height(1) - height(3)).abs() {
            places.rotate_left(1);
        }
        piece.solid.extend(places.map(|place| {
            let c = at(corners, place);
            vertex(metres(place, c.floor()), c.tint, UP, WHITE, 0)
        }));
    });
}

fn water(corners: &[Corner], corner: [usize; 2], piece: &mut Piece) {
    // Açık denizde renk de tektir; kıyıda her köşenin kendi derinliği vardır.
    let open = |cell| {
        around(cell, [1, 1])
            .iter()
            .all(|c| at(corners, *c).is_abyss())
    };
    cells(corner, open, |cell, size| {
        let places = around(cell, size);
        let wet = |c: &[usize; 2]| at(corners, *c).ground < at(corners, *c).water;
        if !places.iter().any(wet) {
            return;
        }
        piece.clear.extend(places.map(|place| {
            let c = at(corners, place);
            let level = if c.is_sea() { 0.0 } else { c.water };
            let mut v = vertex(metres(place, level), c.water_tint, UP, WAVES, WATER);
            // Kıyıda zeminle aynı yükseklikte kalıp titreşmesin.
            v.at[1] -= 2;
            v
        }));
    });
}

/// Köşenin parçadaki yeri, metre.
fn metres([x, z]: [usize; 2], height: f32) -> [f32; 3] {
    [(x * CELL) as f32, height, (z * CELL) as f32]
}

fn vertex(at: [f32; 3], tint: [u8; 3], face: u8, uv: [u16; 2], spare: u8) -> Vertex {
    Vertex {
        // Sığmayan yer en uçta kalır.
        at: at.map(|v| (v * f32::from(UNIT)).round() as i16),
        uv,
        tint,
        // Köşe gölgesi yok, gök açık.
        face: face | 3 << 3,
        light: 0xf0,
        spare,
    }
}

/// Yol ve ray: arazinin hemen üstünde şerit. Dört metrelik köşelere boyansa tırtıklı olurdu.
fn roads(terrain: &Terrain, corners: &[Corner], origin: [f64; 2], piece: &mut Piece) {
    for line in &terrain.lines {
        let (half, lift, colour) = match (line.kind, line.rank) {
            (LineKind::Road, 0 | 1) => (line.width / 2.0, 0.24, draw::ASPHALT),
            (LineKind::Road, _) => (line.width / 2.0, 0.18, draw::TRACK),
            (LineKind::Rail, _) => (2.2, 0.28, draw::BALLAST),
            _ => continue,
        };
        ribbon(line, half, lift, colour, corners, origin, piece);
    }
}

fn ribbon(
    line: &Line,
    half: f32,
    lift: f32,
    colour: Rgb,
    corners: &[Corner],
    origin: [f64; 2],
    piece: &mut Piece,
) {
    // Doğu, yükseklik, güney; parçanın kendi metresi.
    let place = |n: &[f32; 3]| {
        [
            (f64::from(n[0]) - origin[0]) as f32,
            n[1],
            (-f64::from(n[2]) - origin[1]) as f32,
        ]
    };
    let node = |i: usize| place(&line.nodes[i]);
    let last = line.nodes.len().saturating_sub(1);
    // Şeridin iki kenarı ve ortası; yön komşu noktalardan.
    let across = |at: [f32; 3], way: [f32; 2]| {
        let long = way[0].hypot(way[1]).max(1e-3);
        let side = [-way[1] / long * half, way[0] / long * half];
        [-1.0, 0.0, 1.0].map(|s| {
            let (x, z) = (at[0] + side[0] * s, at[2] + side[1] * s);
            let [ground, water] = surface(corners, x, z);
            // Köprü ayağında yol suyun altında kalmasın.
            let ground = if water > ground { water + 0.1 } else { ground };
            // Düğüm zeminden belirgin yüksekse orası köprüdür.
            let bridge = at[1] > ground + 0.8;
            [x, if bridge { at[1] } else { ground } + lift, z]
        })
    };
    for i in 1..=last {
        let four = [
            node(i.saturating_sub(2)),
            node(i - 1),
            node(i),
            node((i + 1).min(last)),
        ];
        let far = |v: f32| !(-40.0..168.0).contains(&v);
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
            let ours = |v: f32| (0.0..128.0).contains(&v);
            if !ours(middle[0]) || !ours(middle[2]) {
                continue;
            }
            let (from, to) = (edge(part), edge(part + 1.0));
            for s in 0..2 {
                let quad = [from[s], from[s + 1], to[s + 1], to[s]];
                piece
                    .solid
                    .extend(quad.map(|p| vertex(p, bytes(colour), UP, WHITE, 0)));
            }
        }
    }
}

/// Örülen arazinin ve suyun yüksekliği, parçanın kendi metresiyle.
fn surface(corners: &[Corner], x: f32, z: f32) -> [f32; 2] {
    let place = |v: f32| (v / CELL as f32 + RIM as f32).clamp(0.0, (WIDE - 1) as f32 - 0.001);
    let (x, z) = (place(x), place(z));
    let (i, j) = (x as usize, z as usize);
    let (a, b) = (x - i as f32, z - j as f32);
    let read = |of: fn(&Corner) -> f32| {
        let at = |i: usize, j: usize| of(&corners[j * WIDE + i]);
        let row = |j: usize| at(i, j) * (1.0 - a) + at(i + 1, j) * a;
        row(j) * (1.0 - b) + row(j + 1) * b
    };
    [read(Corner::floor), read(|c| c.water)]
}

type Ring = [[f32; 3]; 4];

/// Üst üste halkalar ve tepesi. Köşeler [`around`] sırasında; her halkanın kendi rengi vardır.
fn stack(piece: &mut Piece, rings: &[(Ring, Rgb)], top: Rgb) {
    let Some((high, _)) = rings.last() else {
        return;
    };
    let up = high.map(|p| vertex(p, bytes(top), UP, WHITE, 0));
    piece.solid.extend(up);
    for pair in rings.windows(2) {
        let [(low, dark), (high, light)] = pair else {
            continue;
        };
        for i in 0..4 {
            let j = (i + 1) % 4;
            // Dışarısı kenarın sağındadır.
            let out = [low[i][2] - low[j][2], low[j][0] - low[i][0]];
            let face = match (out[0].abs() > out[1].abs(), out[0] > 0.0, out[1] > 0.0) {
                (true, true, _) => EAST,
                (true, false, _) => WEST,
                (_, _, true) => SOUTH,
                _ => NORTH,
            };
            piece.solid.extend([
                vertex(low[i], bytes(*dark), face, WHITE, 0),
                vertex(low[j], bytes(*dark), face, WHITE, 0),
                vertex(high[j], bytes(*light), face, WHITE, 0),
                vertex(high[i], bytes(*light), face, WHITE, 0),
            ]);
        }
    }
}

/// Orman: her 8 metrede bir kaba tepe. Yerleri 2B haritadaki gibi bizimdir. Soğukta çam, ötede
/// yuvarlak tepeli ağaç.
fn trees(terrain: &Terrain, origin: [f64; 2], piece: &mut Piece) {
    const APART: i32 = 8;
    let steps = 128 / APART;
    let first = origin.map(|v| v as i32 / APART);
    for i in 0..steps * steps {
        let (a, b) = (i % steps, i / steps);
        let chance = |salt| noise::hash(first[0] + a, first[1] + b, salt);
        let half = 2.6 + 1.3 * chance(41);
        // Tepesi kendi 8 metresinde kalır.
        let room = APART as f32 - 2.0 * half;
        let x = (a * APART) as f32 + half + room * chance(42);
        let z = (b * APART) as f32 + half + room * chance(43);
        let (wx, wz) = (origin[0] + f64::from(x), origin[1] + f64::from(z));
        let cell = terrain.cell(wx, wz);
        let wood = f32::from(cell[FOREST]) / 255.0;
        if wood < 0.2 || chance(44) > wood * 1.4 {
            continue;
        }
        let foot = terrain.height(wx, wz);
        // Biraz dönük: sıra sıra dizilmiş görünmesin. Köşeler yine kendi yerinde kalır.
        let turn = (chance(47) - 0.5) * 0.9;
        let (sin, cos) = turn.sin_cos();
        let fit = 1.0 / (cos + sin.abs());
        let square = |scale: f32, y: f32| -> Ring {
            let half = half * scale * fit;
            [[-1.0, -1.0], [-1.0, 1.0], [1.0, 1.0], [1.0, -1.0]].map(|[u, v]| {
                [
                    x + (u * cos - v * sin) * half,
                    foot + y,
                    z + (u * sin + v * cos) * half,
                ]
            })
        };
        let colour = dim(draw::crown(&cell), 0.98 + 0.34 * chance(46));
        let snow = f32::from(cell[splat::SNOW]) / 255.0;
        let cold = cell[BIOMES + biome::TUNDRA].saturating_add(cell[BIOMES + biome::ARCTIC]);
        let top = mix(dim(colour, 1.2), [226.0, 232.0, 240.0], snow * 0.8);
        let tall = 5.0 + 3.5 * chance(45);
        if cold > 127 {
            let tip = mix(dim(colour, 1.1), top, snow * 0.6);
            let rings = [
                (square(1.0, -0.5), dim(colour, 0.62)),
                (square(0.08, tall * 1.35), tip),
            ];
            stack(piece, &rings, top);
        } else {
            let rings = [
                (square(0.45, -1.0), dim(colour, 0.5)),
                (square(1.0, tall * 0.5), dim(colour, 0.82)),
                (square(0.45, tall), dim(colour, 1.08)),
            ];
            stack(piece, &rings, top);
        }
    }
}

fn stones(terrain: &Terrain, rocks: &[Rock], origin: [f64; 2], piece: &mut Piece) {
    // Büyükten küçüğe sıralı.
    for (i, rock) in rocks
        .iter()
        .take_while(|r| r.long >= LEAST_ROCK)
        .enumerate()
    {
        let (wx, wz) = (f64::from(rock.at[0]), -f64::from(rock.at[1]));
        let (x, z) = ((wx - origin[0]) as f32, (wz - origin[1]) as f32);
        // Kaya, ortasının düştüğü parçanındır.
        if !(0.0..128.0).contains(&x) || !(0.0..128.0).contains(&z) {
            continue;
        }
        let (colour, snow) = draw::stone_colour(rock, &terrain.cell(wx, wz));
        let ice = rock.stone == Stone::Ice;
        // Nehir yatağındaki kayalar suyun altındadır.
        if !ice && rock.base < terrain.water(wx, wz) - 1.0 {
            continue;
        }
        let foot = if ice { 0.0 } else { terrain.height(wx, wz) };
        // Buz tablası yassıdır.
        let tall = match (ice, rock.cliff) {
            (true, _) => rock.wide * 0.12,
            (_, true) => rock.wide * 0.6,
            _ => rock.wide * 0.85,
        };
        let ring = |scale: f32, y: f32, salt: u32| -> Ring {
            // Yukarıdan bakınca saat yönünün tersine; `way` uzun kenarın yönü.
            let mut corner = 0;
            [[-1.0, -1.0], [-1.0, 1.0], [1.0, 1.0], [1.0, -1.0]].map(|[u, v]| {
                corner += 1;
                let bend = |k| 0.72 + 0.4 * noise::hash(i as i32, corner, salt + k);
                let u: f32 = u * rock.long * scale * bend(0);
                let v: f32 = v * rock.wide * scale * bend(1);
                [
                    x + u * rock.way[0] - v * rock.way[1],
                    foot + y + tall * 0.3 * (bend(2) - 0.92),
                    z + u * rock.way[1] + v * rock.way[0],
                ]
            })
        };
        let top = mix(dim(colour, 1.08), [232.0, 237.0, 244.0], snow);
        let rings = [
            (ring(1.0, -rock.wide * 0.5, 61), dim(colour, 0.66)),
            (ring(0.92, tall * 0.55, 71), dim(colour, 0.92)),
            (ring(0.55, tall, 81), mix(dim(colour, 1.02), top, 0.4)),
        ];
        stack(piece, &rings, top);
    }
}
