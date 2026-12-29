//! 3B parçaların dokusu: bütün dokular tek resimde.
//!
//! Her doku atlasta `REPEAT`×`REPEAT` kez yinelenir. Böylece yan yana aynı yüzler tek dörtgende
//! birleşince doku gerilmeden sürer; çizenin bunu bilmesi gerekmez.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, PoisonError, RwLock};

use crate::assets::{Assets, Tile};
use crate::biomes;
use crate::blocks::{self, Layer, Props, Style, Texture, Tint};
use crate::model::{self, Fluid, Model, Paint, Shape, Side, Spot, State};
use crate::png_file;

/// Dokunun kenarı, piksel.
pub const PIXELS: usize = 16;
/// Birleşen yüz her yönde en çok bu kadar bloktur.
pub const REPEAT: usize = 4;
const SLOT: usize = PIXELS * REPEAT;
/// Bellekteki blok durumu sayısı.
const MAX_MODELS: usize = 20_000;

/// Renksiz desenler; asıl renk köşenin `tint`'inden gelir.
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
enum Pattern {
    Rough,
    Smooth,
    Grass,
    Leaves,
    Planks,
    Bricks,
    LogTop,
    Bark,
    Crop,
    Lava,
    Ice,
    Flower,
    Tuft,
    Glow,
    Rail,
    Pad,
    Glass,
    Stained,
    Water,
}
use Pattern::*;
const PATTERNS: [Pattern; 19] = [
    Rough, Smooth, Grass, Leaves, Planks, Bricks, LogTop, Bark, Crop, Lava, Ice, Flower, Tuft,
    Glow, Rail, Pad, Glass, Stained, Water,
];
/// Dokuların konduğu büyük resim. Yuvalar soldan sağa, yukarıdan aşağı dolar.
pub struct Sheet {
    per_row: usize,
    count: usize,
    rgba: Vec<u8>,
}

impl Sheet {
    fn new(per_row: usize) -> Self {
        Self {
            per_row,
            count: 0,
            rgba: Vec::new(),
        }
    }

    fn width(&self) -> usize {
        self.per_row * SLOT
    }

    /// Dokuyu ekler, yuvasını döndürür.
    pub fn add(&mut self, tile: &Tile) -> usize {
        let slot = self.count;
        self.count += 1;
        let width = self.width();
        let rows = self.count.div_ceil(self.per_row) * SLOT;
        self.rgba.resize(rows * width * 4, 0);
        let [left, top] = self.spot(slot).map(usize::from);
        for v in 0..SLOT {
            let row: Vec<u8> = (0..SLOT)
                .flat_map(|u| tile[v % PIXELS * PIXELS + u % PIXELS])
                .collect();
            let at = ((top + v) * width + left) * 4;
            self.rgba[at..at + row.len()].copy_from_slice(&row);
        }
        slot
    }

    pub fn spot(&self, slot: usize) -> Spot {
        [slot % self.per_row * SLOT, slot / self.per_row * SLOT].map(|v| v as u16)
    }
}

pub struct Atlas {
    sheet: Sheet,
    /// Kendi desenlerimizin ilk yuvası.
    patterns: usize,
    /// Biyom başına çim, yaprak ve su rengi.
    palette: Vec<[[u8; 3]; 3]>,
    assets: Option<Assets>,
    models: RwLock<HashMap<String, Arc<Model>>>,
}

impl Atlas {
    /// Oyunun dosyaları olmadan: kendi desenlerimiz ve 2B haritadaki renklerimiz.
    pub fn plain() -> Self {
        let mut sheet = Sheet::new(8);
        let patterns = add_patterns(&mut sheet);
        Self {
            sheet,
            patterns,
            palette: biomes::own(),
            assets: None,
            models: RwLock::default(),
        }
    }

    /// Oyunun çıkarılmış dosyalarından: `dir/assets/minecraft/{blockstates,models,textures}`.
    /// Hiç doku yoksa [`Atlas::plain`] ile aynıdır; eksik ya da bozuk bloklar düz renge düşer.
    /// Modeller gerektikçe okunur, klasör atlas kullanıldığı sürece kalmalıdır.
    pub fn from_folder(dir: impl AsRef<Path>) -> Self {
        let mut sheet = Sheet::new(32);
        let Some(mut assets) = Assets::open(dir.as_ref(), &mut sheet) else {
            return Self::plain();
        };
        let patterns = add_patterns(&mut sheet);
        let palette = assets.palette().unwrap_or_else(biomes::own);
        assets.bake_grass(&mut sheet, &palette);
        Self {
            sheet,
            patterns,
            palette,
            assets: Some(assets),
            models: RwLock::default(),
        }
    }

    /// Özgün dokular mı, kendi desenlerimiz mi?
    pub fn is_original(&self) -> bool {
        self.assets.is_some()
    }

    /// Bütün atlas, RGBA PNG.
    pub fn png(&self) -> Vec<u8> {
        png_file::encode(&self.sheet.rgba, self.sheet.width()).unwrap_or_default()
    }

    /// Genişlik ve yükseklik, piksel.
    pub fn size(&self) -> (u32, u32) {
        let width = self.sheet.width();
        (width as u32, (self.sheet.rgba.len() / 4 / width) as u32)
    }

    pub(crate) fn biome(&self, index: u8) -> &[[u8; 3]; 3] {
        let last = self.palette.len() - 1;
        &self.palette[(index as usize).min(last)]
    }

    /// `Paint::Baked` için o biyomun dokusu.
    pub(crate) fn baked(&self, first: u16, biome: u8) -> Spot {
        let last = self.palette.len() - 1;
        self.sheet.spot(first as usize + (biome as usize).min(last))
    }

    fn spot(&self, pattern: Pattern) -> Spot {
        self.sheet.spot(self.patterns + pattern as usize)
    }

    pub(crate) fn model(&self, state: &State) -> Arc<Model> {
        let mut key = state.name.to_owned();
        for (name, value) in &state.props {
            key.extend([",", name, "=", value]);
        }
        let models = self.models.read().unwrap_or_else(PoisonError::into_inner);
        if let Some(model) = models.get(&key) {
            return model.clone();
        }
        drop(models);
        let model = Arc::new(self.build(state));
        let mut models = self.models.write().unwrap_or_else(PoisonError::into_inner);
        if models.len() >= MAX_MODELS {
            models.clear();
        }
        models.entry(key).or_insert(model).clone()
    }

    fn build(&self, state: &State) -> Model {
        let own = self.plain_model(state);
        let Some(assets) = &self.assets else {
            return own;
        };
        // Hava ve sıvının kendisi modelden gelmez.
        let name = state
            .name
            .rsplit_once(':')
            .map_or(state.name, |(_, name)| name);
        if matches!(name, "water" | "lava" | "bubble_column") {
            return own;
        }
        let Some(mut model) = assets.model(state, &self.sheet) else {
            return own;
        };
        (model.fluid, model.level) = (own.fluid, own.level);
        model.group = if !model.blocks_view() && (own.group == 2 || model.cube.is_some()) {
            own.group.max(own_group(name))
        } else {
            0
        };
        if own.group == 2 {
            model.group = 2;
            model.covers = [false; 6];
        }
        model
    }

    /// Sıvının yüzü; `Fluid::None` için anlamsızdır.
    pub(crate) fn fluid(&self, fluid: Fluid) -> Side {
        let own = |name: &str| self.assets.as_ref()?.texture(name);
        let (name, pattern, paint, rgb) = match fluid {
            Fluid::Lava => {
                let rgb = Paint::Fixed([0xd9, 0x60, 0x1a]);
                ("block/lava_still", Lava, Paint::Fixed([255; 3]), rgb)
            }
            _ => ("block/water_still", Water, Paint::Water, Paint::Water),
        };
        match own(name) {
            Some(picture) => Side {
                spot: self.sheet.spot(picture.slot),
                paint,
            },
            None => Side {
                spot: self.spot(pattern),
                paint: rgb,
            },
        }
    }

    fn plain_model(&self, state: &State) -> Model {
        let mut props = Props::default();
        for (name, value) in &state.props {
            props.set(name, value);
        }
        let wet = props.waterlogged;
        // Biçim ayrıca hesaplanıyor; rengin su altında kaybolmasına gerek yok.
        props.waterlogged = false;
        let style = blocks::style(state.name, props);
        let name = state
            .name
            .rsplit_once(':')
            .map_or(state.name, |(_, name)| name);
        let mut model = match style.layer {
            Layer::Air => Model::empty(),
            Layer::Water => Model {
                fluid: Fluid::Water,
                ..Model::empty()
            },
            _ if name == "lava" => Model {
                fluid: Fluid::Lava,
                ..Model::empty()
            },
            _ => self.shaped(state, name, &style),
        };
        if wet {
            model.fluid = Fluid::Water;
        }
        // 0 kaynak, 1..=7 gittikçe alçalan akıntı, 8 ve üstü düşen su.
        let level: i16 = state.get("level").parse().unwrap_or(0);
        if (1..8).contains(&level) && !wet {
            model.level = (14 - level * 2).max(1);
        }
        model
    }

    fn shaped(&self, state: &State, name: &str, style: &Style) -> Model {
        let stained =
            name.contains("stained_glass") || matches!(name, "tinted_glass" | "nether_portal");
        let pattern = match style.texture {
            Texture::Rough => Rough,
            Texture::Smooth => Smooth,
            Texture::Grass => Grass,
            Texture::Leaves => Leaves,
            Texture::Planks => Planks,
            Texture::Bricks => Bricks,
            Texture::LogTop => LogTop,
            Texture::Crop if style.layer == Layer::Over => Tuft,
            Texture::Crop => Crop,
            Texture::Lava => Lava,
            Texture::Ice => Ice,
            Texture::Flower => Flower,
            Texture::Tuft => Tuft,
            Texture::Torch => Glow,
            Texture::Post => Smooth,
            Texture::Rail => Rail,
            Texture::Pad => Pad,
            Texture::Cover => Smooth,
            Texture::Glass if stained => Stained,
            Texture::Glass => Glass,
        };
        let paint = Paint::of(style.tint, style.rgb);
        let side = Side {
            spot: self.spot(pattern),
            paint,
        };
        let mut sides = [side; 6];
        match style.texture {
            Texture::Grass => {
                let dirt = Paint::Fixed([0x86, 0x60, 0x43]);
                for dir in [0, 1, 2, 4, 5] {
                    sides[dir] = Side {
                        spot: self.spot(Rough),
                        paint: dirt,
                    };
                }
            }
            // Kütüğün kabuğu yanlarda, halkası uçlardadır.
            Texture::LogTop if name.ends_with("_log") || name.ends_with("_stem") => {
                let upright = Props::default();
                let bark = blocks::style(
                    state.name,
                    Props {
                        lying: true,
                        ..upright
                    },
                );
                let inside = blocks::style(state.name, upright);
                let around = Side {
                    spot: self.spot(Bark),
                    paint: Paint::Fixed(bark.rgb),
                };
                let ring = Side {
                    spot: self.spot(LogTop),
                    paint: Paint::Fixed(inside.rgb),
                };
                let ends = match state.get("axis") {
                    "x" => [0, 1],
                    "z" => [4, 5],
                    _ => [2, 3],
                };
                sides = [around; 6];
                for dir in ends {
                    sides[dir] = ring;
                }
            }
            _ => {}
        }

        // Biçimi adından belli olmayan ince şeyler görünüşünden anlaşılır.
        let mut shape = model::shape(state);
        if matches!(shape, Shape::Cube) && style.layer == Layer::Over {
            shape = match style.texture {
                Texture::Flower | Texture::Tuft | Texture::Crop => Shape::Cross,
                Texture::Torch => Shape::Boxes(vec![[6, 0, 6, 10, 12, 10]]),
                Texture::Post => Shape::Boxes(vec![[5, 0, 5, 11, 14, 11]]),
                Texture::Rail | Texture::Pad => Shape::Flat(vec![model::DOWN]),
                Texture::Cover => Shape::Boxes(vec![[0, 0, 0, 16, 1, 16]]),
                _ => Shape::Cube,
            };
        }
        let mut model = match shape {
            Shape::Cube => Model::cube(sides),
            Shape::Boxes(boxes) => {
                let mut model = Model::empty();
                for bounds in boxes {
                    model::add_box(&mut model, bounds, sides);
                }
                model
            }
            Shape::Cross => {
                let mut model = Model::empty();
                model::add_cross(&mut model, side);
                model
            }
            Shape::Flat(walls) => {
                let mut model = Model::empty();
                for dir in walls {
                    // Yüzeyden bir pay içeride, titreşmesin.
                    let sheet = model::corners([1, 1, 1, 15, 15, 15], dir);
                    let full = model::corners(model::FULL, dir);
                    let axis = dir / 2;
                    let at = std::array::from_fn(|i| {
                        std::array::from_fn(|k| if k == axis { sheet[i][k] } else { full[i][k] })
                    });
                    model::add_sheet(&mut model, at, side, dir as u8);
                }
                model
            }
        };
        if matches!(pattern, Glass | Stained | Ice) {
            model.covers = [false; 6];
            model.clear = matches!(pattern, Stained) || name == "ice" || name.contains("frosted");
            if matches!(pattern, Ice) && !model.clear {
                model.covers = [model.cube.is_some(); 6];
            }
            model.group = own_group(name);
        }
        if style.tint == Tint::Foliage || pattern == Leaves {
            model.group = 2;
        }
        model
    }
}

fn add_patterns(sheet: &mut Sheet) -> usize {
    let first = sheet.count;
    for pattern in PATTERNS {
        sheet.add(&std::array::from_fn(|i| {
            let (gray, alpha) = texel(pattern, i % PIXELS, i / PIXELS);
            [gray, gray, gray, alpha]
        }));
    }
    first
}

/// Aynı türden saydam bloklar arasında yüz görünmesin diye addan bir küme.
fn own_group(name: &str) -> u32 {
    let hash = name
        .bytes()
        .fold(17u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32));
    hash | 1
}

/// Bizim çizdiğimiz desen: gri ton ve saydamlık.
fn texel(pattern: Pattern, u: usize, v: usize) -> (u8, u8) {
    let hash = |u: usize, v: usize| {
        let n = (u as u32).wrapping_mul(0x9e37_79b1) ^ (v as u32 + 57).wrapping_mul(0x85eb_ca77);
        let n = (n ^ n >> 15).wrapping_mul(0x2c1b_3c6d) ^ (pattern as u32) << 9;
        let n = n.wrapping_mul(0x297a_2d39);
        ((n ^ n >> 16) % 1000) as f32 / 1000.0
    };
    let n = hash(u, v);
    let gray = |v: f32| (v.clamp(0.0, 1.0) * 255.0) as u8;
    let grain = |amount: f32| 1.0 - amount * (n * 5.0).floor() / 4.0;
    let far = |x: usize| (x as f32 - 7.5).abs();
    match pattern {
        Rough => (gray(grain(0.16)), 255),
        Smooth => (gray(grain(0.05)), 255),
        Grass => (gray(grain(0.18)), 255),
        Leaves => (gray(if n > 0.8 { 0.6 } else { grain(0.22) }), 255),
        Planks => {
            let joint = v % 4 == 3 || (u + v / 4 * 7).is_multiple_of(16);
            (gray(grain(0.08) * if joint { 0.78 } else { 1.0 }), 255)
        }
        Bricks => {
            let joint = v % 4 == 3 || (u + v / 4 % 2 * 4) % 8 == 7;
            (gray(grain(0.09) * if joint { 0.8 } else { 1.0 }), 255)
        }
        LogTop => {
            let ring = far(u).max(far(v)) as usize;
            let dark = if ring == 7 {
                0.62
            } else {
                1.0 - (ring % 2) as f32 * 0.1
            };
            (gray(dark * grain(0.06)), 255)
        }
        Bark => (gray(grain(0.1) * if u % 4 == 1 { 0.82 } else { 1.0 }), 255),
        Crop => (gray(grain(0.12) * if u % 4 < 2 { 0.84 } else { 1.0 }), 255),
        Lava => (gray(0.86 + (hash(u / 2, v / 2) - 0.5) * 0.28), 255),
        Ice => (
            gray(if (u + v).is_multiple_of(11) {
                1.0
            } else {
                0.93
            }),
            215,
        ),
        Flower => {
            let head = (u as i32 - 7).pow(2) + (v as i32 - 5).pow(2) < 11;
            let stem = u == 7 && v > 7;
            let centre = (6..=8).contains(&u) && (4..=6).contains(&v);
            let light = if stem {
                0.45
            } else if centre {
                0.75
            } else {
                1.0
            };
            (gray(light), if head || stem { 255 } else { 0 })
        }
        Tuft => {
            let blade = 3 + (hash(u, 99) * 10.0) as usize;
            let up = v >= blade && !(u * 7 + 3).is_multiple_of(5);
            (
                gray(0.62 + 0.38 * (16 - v) as f32 / 16.0),
                if up { 255 } else { 0 },
            )
        }
        Glow => (gray(if v < 8 { 1.0 } else { 0.55 }), 255),
        Rail => {
            let bar = matches!(u, 2 | 3 | 12 | 13);
            let tie = v % 4 < 2 && (1..15).contains(&u);
            (
                gray(if bar { 1.0 } else { 0.6 }),
                if bar || tie { 255 } else { 0 },
            )
        }
        Pad => {
            let inside = far(u).hypot(far(v)) < 7.4 && !(u > 8 && u.abs_diff(v + 8) < 2);
            (gray(grain(0.12)), if inside { 255 } else { 0 })
        }
        Glass => {
            let rim = u == 0 || v == 0 || u == 15 || v == 15;
            let shine = (u + v == 9 || u + v == 10) && (3..7).contains(&u);
            (255, if rim || shine { 255 } else { 0 })
        }
        Stained => {
            let rim = u == 0 || v == 0 || u == 15 || v == 15;
            (
                gray(if rim { 1.0 } else { 0.92 }),
                if rim { 210 } else { 130 },
            )
        }
        Water => (gray(0.94 + (hash(u / 4, v) - 0.5) * 0.12), 190),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(name: &'static str) -> Arc<Model> {
        let props = Vec::new();
        Atlas::plain().model(&State { name, props })
    }

    #[test]
    fn plain_shapes() {
        assert!(model("minecraft:stone").blocks_view());
        assert!(model("minecraft:oak_leaves").cube.is_some());
        assert!(model("minecraft:air").quads.is_empty());
        assert_eq!(model("minecraft:water").fluid, Fluid::Water);
        assert_eq!(model("minecraft:poppy").quads.len(), 4);
        assert!(!model("minecraft:glass").blocks_view());
        assert!(model("minecraft:red_stained_glass").clear);
        assert!(model("minecraft:packed_ice").blocks_view());
        assert!(model("mod:zorp").blocks_view());
    }

    #[test]
    fn the_atlas_repeats_each_pattern() {
        let atlas = Atlas::plain();
        let pixel =
            |u: usize, v: usize| &atlas.sheet.rgba[(v * atlas.sheet.width() + u) * 4..][..4];
        for (u, v) in [(0, 0), (5, 9), (300, 77)] {
            assert_eq!(pixel(u, v), pixel(u / 64 * 64 + (u + 16) % 64, v));
        }
        assert!(atlas.png().starts_with(b"\x89PNG"));
    }
}
