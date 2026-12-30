//! Gökte süzülen ada: kurulum ekranının sahnesi. Bütün bloklar burada, kodla çizilir.
//!
//! Her sunucu türünün kendi adası, göğü ve ışığı vardır. Kurulum ilerledikçe ada blok blok örülür.

use std::{cell::OnceCell, collections::HashMap, rc::Rc, time::Instant};

use gpui::{
    Bounds, Corners, Hsla, IntoElement, Pixels, bounds, canvas, fill, linear_color_stop,
    linear_gradient, point, prelude::*, px, rgb, size,
};
use image::{Rgba, RgbaImage};
use slice_proto::Software;

use crate::{
    art::{Picture, picture},
    ui::{c, white},
};

/// Blok resminin yarı eni, üst yüzün yarı boyu ve yan yüzün boyu, piksel.
const HALF: i32 = 32;
const RISE: i32 = 16;
const TALL: i32 = 37;
/// Adanın yarıçapı, blok.
const REACH: i32 = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Block {
    Grass,
    Dirt,
    Stone,
    Cobble,
    Log,
    Leaves,
    Planks,
    Roof,
    Glass,
    Water,
    Sand,
    Amber,
    Brick,
    Iron,
    Lava,
    Clay,
    Copper,
    Lamp,
    Flower,
}

/// Üst renk, yan renk, renk oynaması.
fn paint(block: Block) -> (u32, u32, i32) {
    match block {
        Block::Grass => (0x79C24A, 0x8A6242, 16),
        Block::Dirt => (0x8A6242, 0x8A6242, 14),
        Block::Stone => (0x8D9296, 0x8D9296, 9),
        Block::Cobble => (0x7C8185, 0x7C8185, 22),
        Block::Log => (0xB08D57, 0x6B4E2E, 12),
        Block::Leaves => (0x4E9A34, 0x468C2F, 26),
        Block::Planks => (0xC79A5D, 0xC08F52, 8),
        Block::Roof => (0xC24A3A, 0xB04032, 10),
        Block::Glass => (0xBFE6F5, 0xA8DBF0, 5),
        Block::Water => (0x4B8DF0, 0x3E7DE0, 8),
        Block::Sand => (0xE9D9A0, 0xE0CE92, 8),
        Block::Amber => (0xE8912F, 0xDA7F26, 26),
        Block::Brick => (0x4A4650, 0x423E48, 10),
        Block::Iron => (0xE4E6E8, 0xD5D8DB, 5),
        Block::Lava => (0xFF8A1F, 0xF8701A, 24),
        Block::Clay => (0xC4643A, 0xB65A34, 9),
        Block::Copper => (0xD9825B, 0xC8734E, 12),
        Block::Lamp => (0xFFE08A, 0xFFD36B, 8),
        Block::Flower => (0xF25C8A, 0xE04E7C, 22),
    }
}

/// Aynı yer için hep aynı sayı, 0..=255.
fn grain(x: i32, y: i32, seed: i32) -> i32 {
    let mut n = (x.wrapping_mul(374_761_393) ^ y.wrapping_mul(668_265_263))
        .wrapping_add(seed.wrapping_mul(1_274_126_177));
    n = (n ^ (n >> 13)).wrapping_mul(1_103_515_245);
    ((n ^ (n >> 16)) & 255).abs()
}

/// 16×16 dokulu izometrik küp.
fn sprite(block: Block) -> RgbaImage {
    let (top, side, noise) = paint(block);
    RgbaImage::from_fn(2 * HALF as u32, (2 * RISE + TALL) as u32, |x, y| {
        let (dx, dy) = (x as f32 + 0.5 - HALF as f32, y as f32 + 0.5);
        let (a, b) = (dx / HALF as f32, (dy - RISE as f32) / RISE as f32);
        let (u, v) = ((b + a) / 2.0 + 0.5, (b - a) / 2.0 + 0.5);
        let inside = |v: f32| (0.0..1.0).contains(&v);
        let (face, u, v) = if inside(u) && inside(v) {
            (0, u, v)
        } else {
            // Yan yüzlerin üst kenarı ortaya doğru iner.
            let edge = RISE as f32 * (2.0 - a.abs());
            let v = (dy - edge) / TALL as f32;
            if !inside(v) {
                return Rgba([0; 4]);
            }
            if dx < 0.0 { (1, 1.0 + a, v) } else { (2, a, v) }
        };
        let (tx, ty) = ((u * 16.0) as i32, (v * 16.0) as i32);
        let mut color = if face == 0 { top } else { side };
        if block == Block::Grass && face > 0 && ty < 3 + (grain(tx, 0, face) & 1) {
            color = 0x6BB03F;
        }
        let mut shift = (grain(tx, ty, face * 7 + block as i32) - 128) * noise / 128;
        match block {
            // Tahta araları, tuğla derzleri, kütük halkaları.
            Block::Planks | Block::Roof if ty % 4 == 3 => shift -= 24,
            Block::Brick | Block::Cobble if ty % 5 == 4 || (tx + ty / 5 * 4) % 8 == 7 => {
                shift -= 18
            }
            Block::Log if face == 0 && (tx - 8).abs().max((ty - 8).abs()) % 3 == 0 => shift -= 22,
            Block::Log if face > 0 && tx % 4 == 0 => shift -= 16,
            Block::Glass if tx == 0 || ty == 0 || tx == 15 || ty == 15 => shift += 30,
            _ => {}
        }
        let light = [1.0, 0.8, 0.62][face as usize];
        let glows = matches!(block, Block::Lava | Block::Lamp);
        let light = if glows { 0.9 + light * 0.1 } else { light };
        let part = |s: u32| {
            let v = ((color >> s) & 255) as i32 + shift;
            (v as f32 * light).clamp(0.0, 255.0) as u8
        };
        let alpha = match block {
            Block::Water => 225,
            Block::Glass => 190,
            _ => 255,
        };
        Rgba([part(16), part(8), part(0), alpha])
    })
}

#[derive(Clone, Copy)]
struct Placed {
    at: [i32; 3],
    block: Block,
    /// Örülme sırası, 0..1.
    turn: f32,
}

struct Theme {
    /// Göğün üstü ve ufku.
    sky: [u32; 2],
    ground: Block,
    tree: Block,
    pool: Block,
    under: Block,
    night: bool,
}

fn theme(software: Software) -> Theme {
    let base = Theme {
        sky: [0x3F8FE8, 0xBFE4FF],
        ground: Block::Grass,
        tree: Block::Leaves,
        pool: Block::Water,
        under: Block::Stone,
        night: false,
    };
    match software {
        Software::Paper => base,
        Software::Vanilla => Theme {
            sky: [0xF08A5D, 0xFFE0B0],
            ..base
        },
        Software::Fabric => Theme {
            sky: [0x6C7FD8, 0xF6CFA8],
            tree: Block::Amber,
            ..base
        },
        Software::Forge => Theme {
            sky: [0x161A2E, 0x5B3A4E],
            ground: Block::Cobble,
            tree: Block::Leaves,
            pool: Block::Lava,
            under: Block::Brick,
            night: true,
        },
        // Rust'ın kurak kıyısı.
        Software::Facepunch => Theme {
            sky: [0x071C28, 0x10394F],
            ground: Block::Sand,
            tree: Block::Leaves,
            pool: Block::Water,
            under: Block::Cobble,
            night: false,
        },
        Software::NeoForge => Theme {
            sky: [0x2A1748, 0xE86A4A],
            ground: Block::Sand,
            tree: Block::Amber,
            pool: Block::Water,
            under: Block::Clay,
            night: true,
        },
    }
}

fn build(software: Software) -> Vec<Placed> {
    let theme = theme(software);
    let seed = software as i32 + 3;
    let mut all: HashMap<[i32; 3], Block> = HashMap::new();
    let far = |x: i32, z: i32| ((x * x + z * z) as f32).sqrt();
    for x in -REACH..=REACH {
        for z in -REACH..=REACH {
            let ragged = far(x, z) + grain(x, z, seed) as f32 / 255.0 * 0.9;
            if ragged > REACH as f32 + 0.2 {
                continue;
            }
            let deep = ((REACH as f32 + 0.6 - ragged) * 0.95) as i32 + (grain(z, x, seed) & 1);
            for y in -deep..=0 {
                let block = match y {
                    0 => theme.ground,
                    -1 if theme.ground == Block::Grass => Block::Dirt,
                    _ => theme.under,
                };
                all.insert([x, y, z], block);
            }
        }
    }
    let mut put = |x: i32, y: i32, z: i32, block: Block| {
        all.insert([x, y, z], block);
    };
    // Gölet; kenarından aşağı akar.
    for (x, z) in [(3, 1), (4, 1), (3, 2), (4, 2), (5, 1), (4, 3), (3, 3)] {
        put(x, 0, z, theme.pool);
    }
    (-4..=0).for_each(|y| put(5, y, 2, theme.pool));
    // Ağaçlar.
    let trees: &[(i32, i32, i32)] = match software {
        Software::Vanilla => &[(-3, 2, 3), (2, -4, 4), (-1, 4, 3)],
        Software::Fabric => &[(-4, 1, 4), (2, -4, 3), (0, 4, 3)],
        Software::Forge => &[],
        _ => &[(-4, 2, 4), (1, 4, 3)],
    };
    for &(x, z, tall) in trees {
        for y in 1..=tall + 2 {
            let wide: i32 = if y < tall {
                -1
            } else if y < tall + 1 {
                2
            } else {
                1
            };
            for dx in -wide..=wide {
                for dz in -wide..=wide {
                    let corner = dx.abs() == wide && dz.abs() == wide;
                    if !(corner && (wide == 1 || grain(x + dx, z + dz + y, seed) < 140)) {
                        put(x + dx, y, z + dz, theme.tree);
                    }
                }
            }
        }
        (1..=tall).for_each(|y| put(x, y, z, Block::Log));
    }
    // Yapı: arkada, ortaya yakın.
    let (wall, roof, post, light) = match software {
        Software::Forge => (Block::Brick, Block::Iron, Block::Cobble, Block::Lava),
        Software::NeoForge => (Block::Clay, Block::Copper, Block::Planks, Block::Lamp),
        Software::Fabric => (Block::Planks, Block::Planks, Block::Log, Block::Glass),
        _ => (Block::Planks, Block::Roof, Block::Log, Block::Glass),
    };
    if software != Software::Vanilla {
        for x in -3..=0 {
            for z in -4..=-1 {
                let edge = x == -3 || x == 0 || z == -4 || z == -1;
                let corner = (x == -3 || x == 0) && (z == -4 || z == -1);
                for y in 1..=3 {
                    if corner {
                        put(x, y, z, post);
                    } else if edge {
                        let window = y == 2;
                        put(x, y, z, if window { light } else { wall });
                    }
                }
            }
        }
        // Basamaklı çatı.
        for (y, inset) in [(4, -1), (5, 0), (6, 1)] {
            for x in -3 + inset..=-inset {
                for z in -4..=-1 {
                    put(x, y, z, roof);
                }
            }
        }
        if software == Software::Forge {
            (4..=6).for_each(|y| put(-3, y, -1, Block::Brick));
            put(-3, 7, -1, Block::Lava);
            for (x, z) in [(2, -3), (3, -3), (2, 4), (-4, 3)] {
                put(x, 1, z, Block::Iron);
            }
            put(2, 2, -3, Block::Iron);
        }
    } else {
        // Küçük bir tepe.
        for (y, reach) in [(1, 3), (2, 2), (3, 1i32)] {
            for x in -reach..=reach {
                for z in -reach..=reach {
                    if i32::abs(x) + z.abs() <= reach + 1 {
                        let block = if y == 3 || x.abs() + z.abs() > reach - 1 {
                            Block::Grass
                        } else {
                            Block::Dirt
                        };
                        put(x - 2, y, z - 2, block);
                    }
                }
            }
        }
    }
    let decor = if theme.night {
        Block::Lamp
    } else {
        Block::Flower
    };
    for (x, z) in [(1, 1), (-2, 4), (4, -2)] {
        if theme.night {
            put(x, 1, z, decor);
        }
    }
    // Görünmeyenler: üstü, sağı ve solu kapalı olanlar.
    let clear = |at: [i32; 3]| {
        all.get(&at)
            .is_none_or(|b| matches!(b, Block::Water | Block::Glass))
    };
    let mut seen: Vec<Placed> = all
        .iter()
        .filter(|&(&[x, y, z], _)| {
            clear([x + 1, y, z]) || clear([x, y + 1, z]) || clear([x, y, z + 1])
        })
        .map(|(&at, &block)| Placed {
            at,
            block,
            turn: 0.0,
        })
        .collect();
    // Aşağıdan yukarı, ortadan dışa örülür.
    seen.sort_by_key(|p| (p.at[1], (far(p.at[0], p.at[2]) * 10.0) as i32, p.at));
    let count = seen.len() as f32;
    for (i, placed) in seen.iter_mut().enumerate() {
        placed.turn = i as f32 / count;
    }
    // Çizim: arkadan öne.
    seen.sort_by_key(|p| (p.at[0] + p.at[2], p.at[1], p.at[0]));
    seen
}

/// Ada resminin deniz rengi.
const SEA: u32 = 0x10394F;

const KINDS: [Software; 5] = [
    Software::Paper,
    Software::Vanilla,
    Software::Fabric,
    Software::Forge,
    Software::NeoForge,
];

pub struct Islands {
    blocks: HashMap<Block, Picture>,
    lands: [Vec<Placed>; 5],
    /// Rust'ın sahnesi: slice-rustmap'in çizdiği bir ada. İlk gösterilince açılır.
    coast: OnceCell<Option<Picture>>,
    born: Instant,
}

/// Sahnenin o anki hâli.
#[derive(Clone, Copy)]
pub struct Scene {
    pub software: Software,
    /// Örülmüş kısım, 0..=1.
    pub built: f32,
    /// Göğün rengi bundan geçer; `turn` 1 olunca tamamen yeni renktir.
    pub before: Software,
    pub turn: f32,
    /// Adanın ortası, pencerenin oranı.
    pub middle: (f32, f32),
}

impl Islands {
    pub fn new() -> Rc<Self> {
        let lands = KINDS.map(build);
        let mut blocks = HashMap::new();
        for placed in lands.iter().flatten() {
            blocks
                .entry(placed.block)
                .or_insert_with(|| picture(sprite(placed.block)));
        }
        Rc::new(Self {
            blocks,
            lands,
            coast: OnceCell::new(),
            born: Instant::now(),
        })
    }

    /// Bütün pencereyi kaplayan canlı sahne.
    pub fn show(self: &Rc<Self>, scene: Scene) -> impl IntoElement {
        let islands = self.clone();
        canvas(
            |_, window, cx| {
                if !cx.reduce_motion() {
                    window.request_animation_frame();
                }
            },
            move |area, _, window, cx| {
                let time = if cx.reduce_motion() {
                    0.0
                } else {
                    islands.born.elapsed().as_secs_f32()
                };
                if scene.software == Software::Facepunch {
                    islands.shore(area, scene, time, window);
                    dusk(area, scene, window);
                    return;
                }
                sky(area, scene, time, window);
                islands.land(area, scene, time, window);
                dusk(area, scene, window);
            },
        )
        .absolute()
        .size_full()
    }

    /// Denizin ortasında yukarıdan görünen ada; hafifçe süzülür, kurulurken karanlıktan çıkar.
    fn shore(&self, area: Bounds<Pixels>, scene: Scene, time: f32, window: &mut gpui::Window) {
        window.paint_quad(fill(area, rgb(SEA)));
        let coast = self.coast.get_or_init(|| {
            let bytes = include_bytes!("../assets/maps/kiyi.jpg");
            let read = image::load_from_memory_with_format(bytes, image::ImageFormat::Jpeg);
            Some(picture(read.ok()?.into_rgba8()))
        });
        let Some(coast) = coast.clone() else { return };
        let (wide, high) = (f32::from(area.size.width), f32::from(area.size.height));
        let side = high.max(wide * 0.6) * (1.32 + (time * 0.11).sin() * 0.03);
        let middle = (
            wide * scene.middle.0 + (time * 0.07).cos() * 14.0,
            high * 0.5 + (time * 0.09).sin() * 12.0,
        );
        let at = bounds(
            area.origin + point(px(middle.0 - side / 2.0), px(middle.1 - side / 2.0)),
            size(px(side), px(side)),
        );
        let _ = window.paint_image(area, at, Corners::default(), coast, 0, false);
        let hidden = 1.0 - scene.turn.min(0.25 + scene.built * 0.75);
        window.paint_quad(fill(area, gpui::Hsla::from(rgb(SEA)).opacity(hidden)));
    }

    fn land(&self, area: Bounds<Pixels>, scene: Scene, time: f32, window: &mut gpui::Window) {
        let land = &self.lands[KINDS.iter().position(|k| *k == scene.software).unwrap_or(0)];
        let (wide, high) = (f32::from(area.size.width), f32::from(area.size.height));
        // Piksel dokusu bozulmasın diye ölçek küçük adımlarla değişir.
        let scale = ((high / 900.0).min(wide / 1440.0) * 16.0).round() / 16.0 * 0.94;
        let middle = (
            wide * scene.middle.0,
            high * scene.middle.1 + (time * 0.9).sin() * 9.0,
        );
        let side = size(
            px(2.0 * HALF as f32 * scale),
            px((2 * RISE + TALL) as f32 * scale),
        );
        for placed in land {
            // Her blok kendi sırası gelince yukarıdan düşer.
            let fall = ((scene.built * 1.12 - placed.turn) / 0.12).clamp(0.0, 1.0);
            if fall <= 0.0 {
                continue;
            }
            let [x, y, z] = placed.at.map(|v| v as f32);
            let high = (1.0 - fall).powi(2) * 190.0;
            let at = point(
                px(middle.0 + (x - z) * HALF as f32 * scale) - side.width / 2.0,
                px(middle.1 + ((x + z) * RISE as f32 - y * TALL as f32 - high) * scale),
            );
            if let Some(picture) = self.blocks.get(&placed.block) {
                let spot = bounds(area.origin + at, side);
                let _ =
                    window.paint_image(spot, spot, Corners::default(), picture.clone(), 0, false);
            }
        }
    }
}

fn mix(a: u32, b: u32, t: f32) -> Hsla {
    let part = |s: u32| {
        let (a, b) = (((a >> s) & 255) as f32, ((b >> s) & 255) as f32);
        ((a + (b - a) * t) as u32) << s
    };
    c(part(16) | part(8) | part(0))
}

fn sky(area: Bounds<Pixels>, scene: Scene, time: f32, window: &mut gpui::Window) {
    let (old, new) = (theme(scene.before), theme(scene.software));
    let t = scene.turn.clamp(0.0, 1.0);
    let [top, low] = [0, 1].map(|i| mix(old.sky[i], new.sky[i], t));
    let paint = linear_gradient(180., linear_color_stop(top, 0.), linear_color_stop(low, 1.));
    window.paint_quad(fill(area, paint));
    let night = |n: bool| if n { 1.0 } else { 0.0 };
    let dark = night(old.night) + (night(new.night) - night(old.night)) * t;
    let (wide, high) = (f32::from(area.size.width), f32::from(area.size.height));
    let mut quad = |x: f32, y: f32, w: f32, h: f32, color: Hsla| {
        let spot = bounds(area.origin + point(px(x), px(y)), size(px(w), px(h)));
        window.paint_quad(fill(spot, color));
    };
    // Yıldızlar: kare, kendi hızında kırpışır.
    if dark > 0.02 {
        for i in 0..90 {
            let at = |n: i32| (grain(i, n, 5) * 256 + grain(i, n, 11)) as f32 / 65536.0;
            let blink = 0.55 + 0.45 * (time * (0.5 + at(3)) + at(4) * 40.0).sin();
            let side = if i % 7 == 0 { 4.0 } else { 2.5 };
            let far = 1.0 - at(2) * 0.75;
            quad(
                at(1) * wide,
                at(2) * high * 0.75,
                side,
                side,
                white(dark * blink * far),
            );
        }
    }
    // Köşeli güneş ya da ay, etrafında soluk halkalar.
    let (sun, x, y) = (76.0, wide * 0.13, high * 0.15);
    let light = mix(0xFFF3C4, 0xE8ECFF, dark);
    for (grow, strong) in [(120.0, 0.05), (64.0, 0.09), (26.0, 0.14)] {
        let side = sun + grow;
        quad(
            x - side / 2.0,
            y - side / 2.0,
            side,
            side,
            light.opacity(strong),
        );
    }
    quad(x - sun / 2.0, y - sun / 2.0, sun, sun, light);
    // Bulutlar: birkaç yassı kutu, yavaşça kayar.
    for i in 0..7 {
        let at = |n: i32| grain(i, n, 23) as f32 / 255.0;
        let (w, h) = (150.0 + at(1) * 190.0, 26.0);
        let room = wide + 500.0;
        let x = (at(2) * room + time * (5.0 + at(3) * 9.0)) % room - 420.0;
        let y = high * (0.06 + 0.8 * (i as f32 / 7.0) + 0.05 * at(4));
        let tone = white((0.30 - dark * 0.22) * (0.6 + 0.4 * at(5)));
        quad(x, y, w, h, tone);
        quad(x + w * 0.18, y - h, w * 0.5, h, tone);
        quad(x + w * 0.3, y + h, w * 0.55, h * 0.8, tone);
    }
}

/// Soldaki yazı açık gökte de okunsun: alt köşe hafifçe koyulaşır.
fn dusk(area: Bounds<Pixels>, scene: Scene, window: &mut gpui::Window) {
    let high = area.size.height * 0.42;
    let spot = bounds(
        point(area.origin.x, area.origin.y + area.size.height - high),
        size(area.size.width, high),
    );
    let ink = mix(theme(scene.software).sky[0], 0x000000, 0.45);
    let paint = linear_gradient(
        180.,
        linear_color_stop(ink.opacity(0.0), 0.),
        linear_color_stop(ink.opacity(0.62), 1.),
    );
    window.paint_quad(fill(spot, paint));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_island_is_rich_but_light() {
        for software in KINDS {
            let land = build(software);
            assert!(
                (200..900).contains(&land.len()),
                "{software:?} {}",
                land.len()
            );
            assert!(land.iter().all(|p| (0.0..1.0).contains(&p.turn)));
            // Arkadaki blok öndekinden önce çizilir.
            let depth: Vec<_> = land.iter().map(|p| p.at[0] + p.at[2]).collect();
            assert!(depth.is_sorted());
        }
    }

    #[test]
    fn cubes_fill_their_picture() {
        let cube = sprite(Block::Stone);
        let solid = cube.pixels().filter(|p| p.0[3] == 255).count();
        let whole = (4 * HALF * RISE / 2 + 2 * HALF * TALL) as f32;
        assert!((solid as f32 / whole - 1.0).abs() < 0.04, "{solid} {whole}");
        assert_eq!(cube.get_pixel(0, 0).0[3], 0);
    }
}
