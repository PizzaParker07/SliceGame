//! Ağaç, kaya ve buz: hepsi burada, sayılardan üretilir. Oyunun modeli okunmaz.
//!
//! Yüzler eğiktir, biçimin altı yönünden hiçbirine tam bakmaz. Bu yüzden `face` 6'dır (iki yandan
//! görünen, yönsüz yüz) ve biçimi belli eden gölge köşe rengine pişirilir. Güneş 2B haritadaki gibi
//! kuzeybatıdadır.

use slice_proto::solid::{UNIT, Vertex};

use crate::draw::{self, Rgb, dim, mix, smooth};
use crate::noise;
use crate::rocks::{Rock, Stone};
use crate::scatter::{Species, Tree};

/// `Vertex::face`: iki yandan görünen, yönsüz yüz.
const LOOSE: u8 = 6;
/// Atlastaki düz beyaz kare.
pub const WHITE: [u16; 2] = [8, 8];
/// Aynı beyaz karenin başka noktaları: çizen taraf yüzün malzemesini buradan anlar ve üstüne kendi
/// dokusunu katar. Renk her durumda `tint`'tedir.
pub const STONE: [u16; 2] = [2, 8];
pub const LEAF: [u16; 2] = [4, 8];
const TURN: f32 = std::f32::consts::TAU;

type Point = [f32; 3];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Detail {
    Far,
    Near,
}

pub fn vertex(at: Point, tint: Rgb, face: u8, uv: [u16; 2], spare: u8) -> Vertex {
    Vertex {
        // Sığmayan yer en uçta kalır.
        at: at.map(|v| (v * f32::from(UNIT)).round() as i16),
        uv,
        tint: draw::bytes(tint),
        // Köşe gölgesi yok, gök açık.
        face: face | 3 << 3,
        light: 0xf0,
        spare,
    }
}

pub fn unit(v: Point) -> Point {
    let long = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-6);
    v.map(|v| v / long)
}

/// Yüzün ışığı; düz yere bakan ~1.
fn light(normal: Point) -> f32 {
    let sun = -0.5 * normal[0] + 0.707 * normal[1] - 0.5 * normal[2];
    0.56 + 0.44 * sun.max(0.0) + 0.17 * normal[1]
}

fn quad(out: &mut Vec<Vertex>, four: [(Point, Rgb); 4], skin: [u16; 2]) {
    out.extend(four.map(|(at, tint)| vertex(at, tint, LOOSE, skin, 0)));
}

/// Düz yüz. `inner` verilirse yüz o noktadan dışarı bakar, yoksa köşelerin sırası geçerlidir.
pub fn facet(
    out: &mut Vec<Vertex>,
    mut four: [(Point, Rgb); 4],
    inner: Option<Point>,
    skin: [u16; 2],
) {
    let [a, b, c, d] = four.map(|(at, _)| at);
    let mut normal = unit(cross(sub(c, a), sub(d, b)));
    if let Some(inner) = inner {
        let away = sub([0, 1, 2].map(|i| (a[i] + b[i] + c[i] + d[i]) / 4.0), inner);
        if (0..3).map(|i| away[i] * normal[i]).sum::<f32>() < 0.0 {
            normal = normal.map(|v| -v);
            four.reverse();
        }
    }
    if normal[1].abs() < 0.45 {
        // Dik yüz yönünü söyler: çizenin gölgesi orada çizgi çizgi olmasın. Işığını da o verir,
        // burada yalnızca eğimi pişer.
        let (x, z) = (normal[0], normal[2]);
        let face = match (x.abs() > z.abs(), x > 0.0, z > 0.0) {
            (true, true, _) => 1,
            (true, false, _) => 0,
            (_, _, true) => 5,
            _ => 4,
        };
        let shade = 0.93 + 0.18 * light(normal);
        out.extend(four.map(|(at, colour)| vertex(at, dim(colour, shade), face, skin, 0)));
        return;
    }
    // Yüzler arası fark yumuşasın: biraz da ortak ışık.
    let shade = 0.25 + 0.75 * light(normal);
    quad(out, four.map(|(at, colour)| (at, dim(colour, shade))), skin);
}

/// Dönel biçimin bir halkası.
#[derive(Clone, Copy)]
struct Ring {
    /// Ayağından yüksekliği.
    y: f32,
    /// Yarıçap; 0 ise uç.
    wide: f32,
    colour: Rgb,
    /// Köşelerin yarıçaptan sapması, oran.
    rough: f32,
}

fn ring(y: f32, wide: f32, colour: Rgb, rough: f32) -> Ring {
    Ring {
        y,
        wide,
        colour,
        rough,
    }
}

struct Lathe<'a> {
    foot: Point,
    sides: usize,
    turn: f32,
    /// Uzun ve kısa eksenin oranı ve uzun eksenin yönü (doğu, güney).
    long: f32,
    way: [f32; 2],
    /// Tepeye doğru kayma: eğik ağaç.
    lean: [f32; 2],
    /// Ortaları yumuşak (yaprak) ya da her yüzü düz (kaya).
    flat: bool,
    skin: [u16; 2],
    chance: &'a dyn Fn(u32) -> f32,
}

impl Lathe<'_> {
    fn draw(&self, out: &mut Vec<Vertex>, rings: &[Ring]) {
        let (Some(first), Some(last)) = (rings.first(), rings.last()) else {
            return;
        };
        let tall = (last.y - first.y).max(0.1);
        let widest = rings.iter().map(|r| r.wide).fold(0.1, f32::max);
        let middle = first.y + tall * 0.4;
        let corner = |level: usize, side: usize| -> (Point, Rgb) {
            let side = side % self.sides;
            let ring = &rings[level];
            let salt = (100 + level * 16 + side) as u32;
            // Kayanın kenarları eşit aralıklı değildir.
            let slip = if self.flat {
                0.55 * ((self.chance)(700 + side as u32) - 0.5)
            } else {
                0.0
            };
            let angle = self.turn + (side as f32 + slip) / self.sides as f32 * TURN;
            let wide = ring.wide * (1.0 + ring.rough * ((self.chance)(salt) * 2.0 - 1.0));
            let (v, u) = angle.sin_cos();
            let (u, v) = (u * wide * self.long, v * wide);
            let up = (ring.y - first.y) / tall;
            let y = ring.y + ring.rough * widest * 0.5 * ((self.chance)(salt + 400) - 0.5);
            let out = [
                u * self.way[0] - v * self.way[1],
                y,
                u * self.way[1] + v * self.way[0],
            ];
            let at = [
                self.foot[0] + out[0] + self.lean[0] * up,
                self.foot[1] + y,
                self.foot[2] + out[2] + self.lean[1] * up,
            ];
            let normal = unit([out[0] / widest, (y - middle) / tall * 1.7, out[2] / widest]);
            let colour = if self.flat {
                ring.colour
            } else {
                dim(ring.colour, light(normal))
            };
            (at, colour)
        };
        for level in 1..rings.len() {
            for side in 0..self.sides {
                let four = [
                    corner(level - 1, side + 1),
                    corner(level - 1, side),
                    corner(level, side),
                    corner(level, side + 1),
                ];
                if self.flat {
                    facet(out, four, None, self.skin);
                    continue;
                }
                quad(out, four, self.skin);
            }
        }
        // Ucu kapanmamış biçimin üstü.
        if last.wide > 0.0 {
            let top = rings.len() - 1;
            for i in 0..(self.sides - 1) / 2 {
                let a = i * 2;
                let four = [0, a + 3, a + 2, a + 1].map(|side| {
                    let (at, _) = corner(top, side.min(self.sides));
                    (at, dim(last.colour, light([0.0, 1.0, 0.0])))
                });
                quad(out, four, self.skin);
            }
        }
    }
}

fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: Point, b: Point) -> Point {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

const BARK: Rgb = [92.0, 74.0, 56.0];
const PALE_BARK: Rgb = [206.0, 202.0, 190.0];
const FROST: Rgb = [228.0, 234.0, 242.0];

pub fn tree(out: &mut Vec<Vertex>, tree: &Tree, foot: Point, detail: Detail) {
    let near = detail == Detail::Near;
    let chance = |salt| tree.chance(salt);
    let crown = draw::crown(&tree.cell);
    // 2B karodaki tonun aynısı.
    let tone = 1.02 + 0.40 * chance(35);
    let yellow = chance(36) * 14.0;
    let leaf = [
        crown[0] * tone + yellow,
        crown[1] * tone + yellow * 0.6,
        crown[2] * tone,
    ];
    let size = tree.size;
    let lean = |by: f32| [(chance(51) - 0.5) * by, (chance(52) - 0.5) * by];
    let lathe = |foot: Point, sides: usize, lean: [f32; 2]| Lathe {
        foot,
        sides,
        turn: chance(50) * TURN,
        long: 1.0,
        way: [1.0, 0.0],
        lean,
        flat: false,
        skin: LEAF,
        chance: &chance,
    };
    let trunk = |out: &mut Vec<Vertex>, tall: f32, wide: f32, colour: Rgb, lean: [f32; 2]| {
        let sides = if near { 5 } else { 3 };
        let rings = [
            ring(-0.6, wide, dim(colour, 0.8), 0.0),
            ring(tall, wide * 0.6, colour, 0.0),
        ];
        let mut lathe = lathe(foot, sides, lean);
        lathe.skin = WHITE;
        lathe.draw(out, &rings);
    };
    let dark = dim(leaf, 0.62);
    match tree.species {
        Species::Pine => {
            let tall = size * (3.0 + 1.3 * chance(45));
            let tip = |c: Rgb, share: f32| mix(c, FROST, tree.snow * share);
            let tiers = match (near, tree.inner) {
                (true, _) => 4,
                (_, true) => 1,
                _ => 2,
            };
            if near || !tree.inner {
                trunk(out, tall * 0.3, size * 0.1, BARK, [0.0; 2]);
            }
            let sides = if near { 7 } else { 4 };
            let start = tall * if tree.inner && !near { 0.05 } else { 0.16 };
            for i in 0..tiers {
                let part = i as f32 / tiers as f32;
                let low = start + (tall - start) * part * 0.88;
                let high = if i + 1 == tiers {
                    tall
                } else {
                    start + (tall - start) * (part + 1.45 / tiers as f32).min(0.96)
                };
                let wide = size * 0.95 * (1.0 - part * 0.82);
                let mut lathe = lathe(foot, sides, [0.0; 2]);
                lathe.turn += i as f32 * 0.7;
                let rings = [
                    ring(low, wide, tip(dark, 0.45), if near { 0.22 } else { 0.1 }),
                    ring(high, 0.0, tip(dim(leaf, 1.12), 0.95), 0.0),
                ];
                lathe.draw(out, &rings);
            }
        }
        Species::Leafy | Species::Tall | Species::Birch => {
            let birch = tree.species == Species::Birch;
            let wide = tree.species == Species::Tall;
            let tall = size
                * if birch {
                    3.0
                } else if wide {
                    3.1
                } else {
                    2.5
                };
            let tall = tall * (0.85 + 0.3 * chance(45));
            let size = size * if birch { 0.78 } else { 1.0 };
            let lean = lean(size * 0.5);
            let base = tall * if wide { 0.5 } else { 0.3 };
            let frosted = mix(dim(leaf, 1.12), FROST, tree.snow * 0.8);
            if near || !tree.inner {
                let bark = if birch { PALE_BARK } else { BARK };
                trunk(out, base + size * 0.5, size * 0.11, bark, [0.0; 2]);
            }
            // Üst üste binen yaprak kümeleri; uzakta tek küme.
            let mut clump = |at: Point, wide: f32, low: f32, high: f32, sides: usize| {
                let deep = high - low;
                let rough = if near { 0.20 } else { 0.12 };
                let foot = [foot[0] + at[0], foot[1] + at[1], foot[2] + at[2]];
                let rings = [
                    ring(low, wide * 0.42, dark, rough),
                    ring(low + deep * 0.36, wide, dim(leaf, 0.86), rough),
                    ring(low + deep * 0.76, wide * 0.72, leaf, rough),
                    ring(high, 0.0, frosted, 0.0),
                ];
                let few = [rings[1], rings[2]];
                let inner = tree.inner && !near;
                let lathe = lathe(foot, sides, if inner { [0.0; 2] } else { lean });
                if inner {
                    let mut few = few;
                    few[0].y = low;
                    few[0].colour = dark;
                    few[1].y = high - deep * 0.06;
                    few[1].wide = wide * 0.5;
                    few[1].colour = dim(frosted, 0.95);
                    lathe.draw(out, &few);
                } else if near {
                    lathe.draw(out, &rings);
                } else {
                    let mut few = [rings[0], rings[1], rings[3]];
                    few[1].y = low + deep * 0.45;
                    lathe.draw(out, &few);
                }
            };
            if near {
                clump([0.0; 3], size * 0.92, base, tall, 7);
                for i in 0..if birch { 1 } else { 3 } {
                    let angle = (chance(60 + i) + i as f32) * TURN / 3.0;
                    let away = size * 0.52;
                    let at = [angle.cos() * away, 0.0, angle.sin() * away];
                    let low = base + (tall - base) * 0.32 * chance(64 + i);
                    clump(at, size * 0.58, low, low + (tall - base) * 0.55, 6);
                }
            } else {
                clump([0.0; 3], size, base, tall, if tree.inner { 4 } else { 5 });
            }
        }
        Species::Bush => {
            let tall = size * 0.95;
            let sides = if near { 7 } else { 4 };
            let rings = [
                ring(-0.4, size * 0.62, dim(dark, 0.9), 0.2),
                ring(tall * 0.45, size * 0.8, dim(leaf, 0.92), 0.25),
                ring(tall, 0.0, mix(dim(leaf, 1.1), FROST, tree.snow * 0.8), 0.0),
            ];
            let lathe = lathe(foot, sides, lean(0.6));
            // Ormanın içindeki çalı uzaktan bir tepeciktir.
            let hidden = tree.inner && !near;
            lathe.draw(out, if hidden { &rings[1..] } else { &rings });
        }
        Species::Palm => {
            let tall = size * (2.0 + 0.9 * chance(45));
            let lean = lean(size * 1.3);
            if near || !tree.inner {
                trunk(out, tall, size * 0.09, [146.0, 122.0, 92.0], lean);
            }
            let top = [foot[0] + lean[0], foot[1] + tall, foot[2] + lean[1]];
            let fronds = if near { 9 } else { 5 };
            for i in 0..fronds {
                let angle = (i as f32 + 0.6 * chance(70 + i)) / fronds as f32 * TURN;
                frond(out, top, angle, size * 1.05, leaf, near);
            }
        }
        Species::Cactus => {
            let green = mix(leaf, [92.0, 116.0, 66.0], 0.7);
            let sides = if near { 7 } else { 4 };
            let tall = size * (1.3 + 0.7 * chance(45));
            let wide = size * 0.17;
            let mut column = |at: Point, wide: f32, low: f32, high: f32| {
                let foot = [foot[0] + at[0], foot[1] + at[1], foot[2] + at[2]];
                let rings = [
                    ring(low, wide * 0.9, dim(green, 0.72), 0.0),
                    ring(high - wide, wide, green, 0.0),
                    ring(high, 0.0, dim(green, 1.12), 0.0),
                ];
                let mut lathe = lathe(foot, sides, [0.0; 2]);
                lathe.skin = WHITE;
                lathe.draw(out, &rings);
            };
            column([0.0; 3], wide, -0.4, tall);
            for i in 0..if near { 2 } else { 1 } {
                let angle = (chance(80) + i as f32 * 0.5) * TURN;
                let away = wide * 2.6;
                let at = [angle.cos() * away, 0.0, angle.sin() * away];
                let low = tall * (0.34 + 0.12 * i as f32);
                column(at, wide * 0.75, low, low + tall * 0.38);
            }
        }
    }
}

/// Palmiye yaprağı: önce yukarı, sonra aşağı kıvrılır.
fn frond(out: &mut Vec<Vertex>, top: Point, angle: f32, long: f32, leaf: Rgb, near: bool) {
    let (sin, cos) = angle.sin_cos();
    let at = |away: f32, side: f32, y: f32| {
        [
            top[0] + cos * away - sin * side,
            top[1] + y,
            top[2] + sin * away + cos * side,
        ]
    };
    let wide = long * 0.17;
    let sun = light(unit([cos * 0.5, 0.85, sin * 0.5]));
    let shade = |by: f32| dim(leaf, by * sun);
    let bent = [(0.0, 0.0, 0.3), (0.5, 0.12, 1.0), (1.0, -0.34, 0.1)];
    let steps: &[usize] = if near { &[0, 1, 2] } else { &[0, 2] };
    for pair in steps.windows(2) {
        let edge = |i: usize, side: f32| {
            let (away, y, share) = bent[i];
            let share = if near { share } else { 0.55 };
            let tone = 0.80 + 0.35 * away;
            (at(away * long, side * wide * share, y * long), shade(tone))
        };
        let [a, b] = [pair[0], pair[1]];
        quad(
            out,
            [edge(a, 1.0), edge(a, -1.0), edge(b, -1.0), edge(b, 1.0)],
            LEAF,
        );
    }
}

/// `foot`: ortasının parçadaki yeri, zeminde. `moss` o yerin yeşili.
pub fn rock(
    out: &mut Vec<Vertex>,
    rock: &Rock,
    foot: Point,
    (colour, snow): (Rgb, f32),
    moss: Rgb,
    detail: Detail,
) {
    let seed = [rock.at[0].round() as i32, rock.at[1].round() as i32];
    let chance = |salt| noise::hash(seed[0], seed[1], salt);
    let near = detail == Detail::Near;
    let ice = rock.stone == Stone::Ice;
    let wide = rock.wide;
    let colour = dim(colour, 0.98 + 0.16 * chance(1));
    // Üstü kar tutar; karsız yerde biraz yosun ya da ot.
    let green = mix(colour, moss, 0.45 * chance(2));
    let top = mix(green, FROST, smooth(0.15, 0.7, snow));
    let sides = (if near { 8 } else { 6 }) + usize::from(chance(3) > 0.5);
    let mut lathe = Lathe {
        foot,
        sides,
        turn: chance(4) * TURN,
        long: rock.long / wide.max(0.1),
        way: rock.way,
        lean: [
            (chance(5) - 0.5) * wide * 0.3,
            (chance(6) - 0.5) * wide * 0.3,
        ],
        flat: true,
        skin: if ice { WHITE } else { STONE },
        chance: &chance,
    };
    let berg = ice && wide > 12.0;
    let rings = if berg {
        // Buzdağı: suyun üstünde dik duvar, tepesi kırık.
        let tall = wide * (0.75 + 0.5 * chance(7));
        let blue = [168.0, 206.0, 222.0];
        lathe.lean = [
            (chance(5) - 0.5) * wide * 0.7,
            (chance(6) - 0.5) * wide * 0.7,
        ];
        vec![
            ring(-2.0, wide * 0.98, blue, 0.12),
            ring(tall * 0.32, wide * 0.86, mix(blue, FROST, 0.5), 0.2),
            ring(tall * 0.74, wide * 0.52, FROST, 0.26),
            ring(tall, wide * 0.2, FROST, 0.3),
        ]
    } else if ice {
        let tall = 0.5 + wide * 0.05;
        vec![
            ring(-0.6, wide, [150.0, 192.0, 208.0], 0.18),
            ring(tall, wide * 0.93, [214.0, 230.0, 238.0], 0.18),
        ]
    } else if rock.cliff {
        // Uçurum: önü dik, yüksek; üstü yamaca karışır. Ortası yokuş yukarı kayar.
        let tall = wide * (0.95 + 0.35 * chance(7));
        let back = [rock.way[1] * wide * 0.5, -rock.way[0] * wide * 0.5];
        lathe.lean = [-back[0], -back[1]].map(|v| -v * 0.6);
        vec![
            ring(-wide * 0.9, wide * 1.02, dim(colour, 0.78), 0.2),
            ring(tall * 0.12, wide * 0.98, dim(colour, 0.94), 0.26),
            ring(tall * 0.62, wide * 0.80, colour, 0.30),
            ring(tall, wide * 0.50, top, 0.28),
        ]
    } else {
        let tall = wide * (0.7 + 0.6 * chance(7));
        vec![
            ring(-wide * 0.45, wide * 0.94, dim(colour, 0.76), 0.2),
            ring(tall * 0.30, wide, dim(colour, 0.94), 0.3),
            ring(tall * 0.78, wide * 0.66, mix(colour, top, 0.5), 0.34),
            ring(tall, wide * 0.28, top, 0.34),
        ]
    };
    if near || rings.len() < 4 {
        lathe.draw(out, &rings);
        return;
    }
    // Uzakta bir sıra yüz eksik, küçüğünde iki.
    let last = if rock.cliff { rings[3] } else { rings[2] };
    let last = Ring {
        colour: top,
        ..last
    };
    if berg || rock.long > 6.0 {
        lathe.draw(out, &[rings[0], rings[1], last]);
    } else {
        lathe.sides = 5;
        lathe.draw(out, &[rings[0], last]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rocks_are_stone_and_ice_is_plain() {
        for (stone, skin) in [
            (Stone::Grey, STONE),
            (Stone::Sand, STONE),
            (Stone::Ice, WHITE),
        ] {
            for detail in [Detail::Near, Detail::Far] {
                let mut out = Vec::new();
                let one = Rock {
                    at: [10.0, 20.0],
                    long: 9.0,
                    wide: 6.0,
                    way: [1.0, 0.0],
                    stone,
                    base: 5.0,
                    cliff: false,
                };
                rock(
                    &mut out,
                    &one,
                    [0.0; 3],
                    ([120.0; 3], 0.0),
                    [60.0; 3],
                    detail,
                );
                assert!(!out.is_empty() && out.iter().all(|v| v.uv == skin && v.spare == 0));
            }
        }
    }
}
