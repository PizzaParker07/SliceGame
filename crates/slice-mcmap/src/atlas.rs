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
use crate::model::{self, Fluid, Model, Paint, Quad, Shape, Side, Spot, State};
use crate::png_file;

/// Dokunun kenarı, piksel.
pub const PIXELS: usize = 16;
/// Birleşen yüz her yönde en çok bu kadar bloktur.
pub const REPEAT: usize = 4;
const SLOT: usize = PIXELS * REPEAT;
/// Bellekteki blok durumu sayısı.
const MAX_MODELS: usize = 20_000;

/// Renksiz desenler; asıl renk köşenin `tint`'inden gelir.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
    White,
}
use Pattern::*;
const PATTERNS: [Pattern; 20] = [
    Rough, Smooth, Grass, Leaves, Planks, Bricks, LogTop, Bark, Crop, Lava, Ice, Flower, Tuft,
    Glow, Rail, Pad, Glass, Stained, Water, White,
];
/// Dokuların konduğu büyük resim. Yuvalar soldan sağa, yukarıdan aşağı dolar.
pub struct Sheet {
    per_row: usize,
    count: usize,
    rgba: Vec<u8>,
    /// Yuvadaki dokunun adı; hangi bloğun yer kapladığını ölçmek için.
    names: Vec<String>,
}

impl Sheet {
    fn new(per_row: usize) -> Self {
        Self {
            per_row,
            count: 0,
            rgba: Vec::new(),
            names: Vec::new(),
        }
    }

    fn width(&self) -> usize {
        self.per_row * SLOT
    }

    /// Dokuyu ekler, yuvasını döndürür.
    pub fn add(&mut self, name: &str, tile: &Tile) -> usize {
        self.names.push(name.to_owned());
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

/// Dokunun bir pikseli: boyanmayan ve biyom rengiyle çarpılacak payı, 0..=255.
#[derive(Clone, Copy, Default)]
pub struct Texel {
    pub plain: [f32; 3],
    pub tinted: [f32; 3],
    /// 0..=1
    pub alpha: f32,
}

/// Bloğun yukarıdan görünüşü; 2B haritada kullanılır.
pub struct Top {
    fine: Vec<Texel>,
    /// 4×4'e küçültülmüşü.
    coarse: Vec<Texel>,
    /// Bütün bloğun ortalaması.
    pub mean: Texel,
    /// Hangi biyom rengi: 0 çim, 1 yaprak, 2 su.
    pub tint: usize,
}

impl Top {
    /// `pixels`: blok başına piksel, 4 ya da 16.
    pub fn at(&self, u: usize, v: usize, pixels: usize) -> &Texel {
        if pixels == PIXELS {
            &self.fine[v * PIXELS + u]
        } else {
            &self.coarse[v * 4 + u]
        }
    }

    fn new(fine: Vec<Texel>, tint: usize) -> Self {
        let average = |texels: &mut dyn Iterator<Item = Texel>| {
            let mut sum = Texel::default();
            let mut count = 0.0;
            for texel in texels {
                count += 1.0;
                for c in 0..3 {
                    sum.plain[c] += texel.plain[c] * texel.alpha;
                    sum.tinted[c] += texel.tinted[c] * texel.alpha;
                }
                sum.alpha += texel.alpha;
            }
            let all = sum.alpha.max(1e-6);
            Texel {
                plain: sum.plain.map(|v| v / all),
                tinted: sum.tinted.map(|v| v / all),
                alpha: sum.alpha / count,
            }
        };
        let coarse: Vec<Texel> = (0..16)
            .map(|i| {
                let place = |k: usize| (i / 4 * 4 + k / 4) * PIXELS + i % 4 * 4 + k % 4;
                average(&mut (0..16).map(|k| fine[place(k)]))
            })
            .collect();
        Self {
            mean: average(&mut coarse.iter().copied()),
            coarse,
            fine,
            tint,
        }
    }
}

pub struct Atlas {
    /// Karo önbelleği hangi dokularla çizildiğini bununla anlar; 0 kendi desenlerimiz.
    pub(crate) id: u64,
    tops: RwLock<HashMap<String, Option<Arc<Top>>>>,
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
            id: 0,
            tops: RwLock::default(),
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
        Self::from_folders(&[dir.as_ref()])
    }

    /// Birden çok klasör: önce oyununki, sonra modlarınki. Her birinde `assets/<ad alanı>/...`
    /// vardır; aynı dosya birden çok yerdeyse önce gelen klasördeki kullanılır. Atlas dolarsa
    /// sondakilerin dokuları alınmaz, o bloklar düz renge düşer.
    pub fn from_folders(dirs: &[impl AsRef<Path>]) -> Self {
        let mut sheet = Sheet::new(32);
        let dirs: Vec<&Path> = dirs.iter().map(AsRef::as_ref).collect();
        let Some(mut assets) = Assets::open(&dirs, &mut sheet) else {
            return Self::plain();
        };
        let patterns = add_patterns(&mut sheet);
        let palette = assets.palette().unwrap_or_else(biomes::own);
        assets.bake_grass(&mut sheet, &palette);
        // Aynı dosyalar aynı kimliği verir.
        let words = sheet.rgba.as_chunks::<8>().0.iter();
        let id = words.fold(1u64, |hash, word| {
            let hash = (hash ^ u64::from_le_bytes(*word)).wrapping_mul(0x9e37_79b9_7f4a_7c15);
            hash ^ hash >> 31
        });
        Self {
            id: id.max(1),
            tops: RwLock::default(),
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

    /// Atlasın o pikselindeki dokunun adı; bir parçayı neyin büyüttüğünü ölçmek için.
    pub fn texture_at(&self, u: u16, v: u16) -> &str {
        let slot = v as usize / SLOT * self.sheet.per_row + u as usize / SLOT;
        self.sheet.names.get(slot).map_or("", String::as_str)
    }

    /// Genişlik ve yükseklik, piksel.
    pub fn size(&self) -> (u32, u32) {
        let width = self.sheet.width();
        (width as u32, (self.sheet.rgba.len() / 4 / width) as u32)
    }

    pub(crate) fn palette(&self) -> &[[[u8; 3]; 3]] {
        &self.palette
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

    /// Bütünüyle beyaz doku: renk yalnızca `tint`'ten gelir.
    pub(crate) fn white(&self) -> Spot {
        self.spot(White)
    }

    /// Kendi yarı saydam su desenimiz.
    pub(crate) fn plain_water(&self) -> Spot {
        self.spot(Water)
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
        let mut props = Props::default();
        for (name, value) in &state.props {
            props.set(name, value);
        }
        let fronts = ["furnace", "smoker", "jack_o_lantern"];
        let fronted = fronts.iter().any(|end| state.name.ends_with(end));
        let mut model = self.shape(state);
        model.tidy();
        Model {
            glows: blocks::glows(state.name, props),
            mouth: model::facing(state.get("facing"))
                .filter(|_| fronted)
                .map(|dir| dir as u8),
            ..model
        }
    }

    fn shape(&self, state: &State) -> Model {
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
            // Blok modeli olmayan sürümler (1.5 – 1.7): kaba biçim, oyunun dokusu.
            return match assets.skin(state, &self.sheet) {
                Some(skin) => self.skinned(state, name, skin),
                None => own,
            };
        };
        (model.fluid, model.level) = (own.fluid, own.level);
        model.group = if !model.blocks_view() && (own.group == 2 || model.cube.is_some()) {
            own.group.max(own_group(name))
        } else {
            0
        };
        if own.group == 2 {
            // Dokusunun boşlukları dolduruldu: `covers` modelden geldiği gibi kalır.
            model.group = 2;
        }
        if own.airy {
            (model.group, model.airy) = (own.group, true);
        }
        model
    }

    /// `look`: "minecraft:oak_stairs[facing=east]". Özgün modeli yoksa `None`.
    pub(crate) fn top(&self, look: &str) -> Option<Arc<Top>> {
        let assets = self.assets.as_ref()?;
        let tops = self.tops.read().unwrap_or_else(PoisonError::into_inner);
        if let Some(top) = tops.get(look) {
            return top.clone();
        }
        drop(tops);
        let (name, props) = look.split_once('[').unwrap_or((look, ""));
        let props = props.trim_end_matches(']').split(',');
        let state = State {
            name,
            props: props.filter_map(|p| p.split_once('=')).collect(),
        };
        let mut model = assets.model(&state, &self.sheet);
        if model.is_none() && assets.skin(&state, &self.sheet).is_some() {
            model = Some(self.shape(&state));
        }
        let crop = blocks::parse(look).texture == Texture::Crop;
        let top = model.map(|model| Arc::new(self.above(&model, crop)));
        let mut tops = self.tops.write().unwrap_or_else(PoisonError::into_inner);
        if tops.len() >= MAX_MODELS {
            tops.clear();
        }
        tops.entry(look.to_owned()).or_insert(top).clone()
    }

    /// Suyun ya da lavın yüzeyi; dokusu yoksa `None`.
    pub(crate) fn fluid_top(&self, fluid: Fluid) -> Option<Arc<Top>> {
        self.assets.as_ref()?;
        let side = self.fluid(fluid);
        let mut model = Model::empty();
        model.cube = Some([side; 6]);
        Some(Arc::new(self.above(&model, false)))
    }

    fn above(&self, model: &Model, crop: bool) -> Top {
        let mut fine = vec![Texel::default(); PIXELS * PIXELS];
        let mut tint = 0;
        let mut quads: Vec<Quad> = Vec::new();
        if let Some(sides) = &model.cube {
            let Side {
                spot: [u, v],
                paint,
                turn,
            } = sides[model::UP];
            let straight = [[u, v], [u, v + 16], [u + 16, v + 16], [u + 16, v]];
            quads.push(Quad {
                at: model::corners(model::FULL, model::UP),
                uv: std::array::from_fn(|i| straight[(i + turn as usize) % 4]),
                dir: model::UP as u8,
                cull: None,
                paint,
            });
        }
        quads.extend(model.quads.iter().filter(|q| q.dir as usize == model::UP));
        // Alçaktan yükseğe: üstteki alttakini örter.
        quads.sort_by_key(|q| q.at.iter().map(|p| p[1] as i32).sum::<i32>());
        let highest = quads.last().map_or(0, |q| q.at[0][1]);
        // Bitki yukarıdan ince bir çarpı, ekin birkaç çizgi olurdu; onun yerine resmi yere yatırılır.
        let standing = |q: &&Quad| {
            q.dir == model::CROSS || (crop && q.dir as usize != model::UP && q.cull.is_none())
        };
        if let Some(plant) = model.quads.iter().find(standing) {
            let edge = if crop { 0 } else { 2 };
            let bounds = [edge, highest, edge, 16 - edge, highest, 16 - edge];
            let mut lying = Quad {
                at: model::corners(bounds, model::UP),
                ..*plant
            };
            if !crop {
                lying.uv = self.trimmed(plant.uv);
            }
            quads.push(lying);
        }
        for quad in quads {
            let paint = match quad.paint {
                Paint::Fixed(rgb) => Err(rgb),
                Paint::Grass => Ok(0),
                Paint::Foliage => Ok(1),
                Paint::Water => Ok(2),
                Paint::Baked(_) => Err([255; 3]),
            };
            tint = paint.unwrap_or(tint);
            // Basamağın alçak yanı biraz koyu.
            let light = 1.0 - (highest - quad.at[0][1]).max(0) as f32 * 0.018;
            for (i, texel) in fine.iter_mut().enumerate() {
                let Some([u, v]) = pixel_under(&quad, i % PIXELS, i / PIXELS) else {
                    continue;
                };
                let at = (v * self.sheet.width() + u) * 4;
                let Some([r, g, b, a]) = self
                    .sheet
                    .rgba
                    .get(at..at + 4)
                    .and_then(|p| p.first_chunk())
                else {
                    continue;
                };
                let alpha = *a as f32 / 255.0;
                let rgb = [*r, *g, *b].map(|v| v as f32 * light);
                let (plain, tinted) = match paint {
                    Ok(_) => ([0.0; 3], rgb),
                    Err(own) => (
                        std::array::from_fn(|c| rgb[c] * own[c] as f32 / 255.0),
                        [0.0; 3],
                    ),
                };
                for c in 0..3 {
                    texel.plain[c] += (plain[c] - texel.plain[c]) * alpha;
                    texel.tinted[c] += (tinted[c] - texel.tinted[c]) * alpha;
                }
                if texel.alpha == 0.0 && alpha > 0.0 {
                    // Altı boş: renk saydamlıkla sönmesin.
                    (texel.plain, texel.tinted) = (plain, tinted);
                }
                texel.alpha += (1.0 - texel.alpha) * alpha;
            }
        }
        Top::new(fine, tint)
    }

    /// Küçük bir çiçek de yerini doldursun: dokunun dolu kısmını içine alan kare.
    fn trimmed(&self, uv: [[u16; 2]; 4]) -> [[u16; 2]; 4] {
        let ends = |i: usize| {
            let all = uv.iter().map(|c| c[i] as usize);
            (all.clone().min().unwrap_or(0), all.max().unwrap_or(0))
        };
        let ((left, right), (top, bottom)) = (ends(0), ends(1));
        let width = self.sheet.width();
        let cells = (top..bottom).flat_map(|v| (left..right).map(move |u| (u, v)));
        let full = cells.filter(|(u, v)| {
            let alpha = self.sheet.rgba.get((v * width + u) * 4 + 3);
            alpha.is_some_and(|a| *a > 127)
        });
        let box_ = full.fold(None, |found: Option<[usize; 4]>, (u, v)| {
            let [a, b, c, d] = found.unwrap_or([u, v, u + 1, v + 1]);
            Some([a.min(u), b.min(v), c.max(u + 1), d.max(v + 1)])
        });
        let Some([a, b, c, d]) = box_ else {
            return uv;
        };
        let size = (c - a).max(d - b);
        // Kareye tamamla, dokunun dışına taşma.
        let fit = |from: usize, to: usize, low: usize, high: usize| {
            let start = (from + to).saturating_sub(size) / 2;
            start.min(high.saturating_sub(size)).max(low)
        };
        let (u, v) = (fit(a, c, left, right), fit(b, d, top, bottom));
        let [u0, v0, u1, v1] = [u, v, u + size, v + size].map(|v| v as u16);
        [[u0, v0], [u0, v1], [u1, v1], [u1, v0]]
    }

    /// Sıvının yüzü; `Fluid::None` için anlamsızdır.
    pub(crate) fn fluid(&self, fluid: Fluid) -> Side {
        let own = |name: &str| self.assets.as_ref()?.fluid(name);
        let (name, pattern, paint, rgb) = match fluid {
            Fluid::Lava => {
                let rgb = Paint::Fixed([0xd9, 0x60, 0x1a]);
                ("lava_still", Lava, Paint::Fixed([255; 3]), rgb)
            }
            _ => ("water_still", Water, Paint::Water, Paint::Water),
        };
        match own(name) {
            Some(picture) => Side {
                spot: self.sheet.spot(picture.slot),
                paint,
                turn: 0,
            },
            None => Side {
                spot: self.spot(pattern),
                paint: rgb,
                turn: 0,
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

    fn skinned(&self, state: &State, name: &str, [top, side, low]: [Side; 3]) -> Model {
        let mut props = Props::default();
        for (name, value) in &state.props {
            props.set(name, value);
        }
        let style = blocks::style(state.name, props);
        let mut model = self.shaped(state, name, &style);
        // Kendi desenlerimizle kurulan biçimin dokularını değiştir.
        let end = match state.get("axis") {
            "x" => 0,
            "z" => 2,
            _ => 1,
        };
        let dressed = |dir: usize| match (dir / 2 == end, dir % 2) {
            (true, 1) => top,
            (true, _) => low,
            _ => side,
        };
        if model.cube.is_some() {
            model.cube = Some(std::array::from_fn(dressed));
        }
        for quad in &mut model.quads {
            let new = if quad.dir == model::CROSS {
                side
            } else {
                dressed(quad.dir as usize)
            };
            let old = quad.uv.map(|uv| uv.map(|v| v as usize / SLOT * SLOT));
            for (uv, old) in quad.uv.iter_mut().zip(old) {
                *uv = [0, 1].map(|i| uv[i] - old[i] as u16 + new.spot[i]);
            }
            quad.paint = new.paint;
        }
        if style.texture == Texture::Glass || style.texture == Texture::Ice {
            model.clear = name.contains("stained") || name == "ice" || name == "nether_portal";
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
            turn: 0,
        };
        let mut sides = [side; 6];
        match style.texture {
            Texture::Grass => {
                let dirt = Paint::Fixed([0x86, 0x60, 0x43]);
                for dir in [0, 1, 2, 4, 5] {
                    sides[dir] = Side {
                        spot: self.spot(Rough),
                        paint: dirt,
                        turn: 0,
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
                    turn: 0,
                };
                let ring = Side {
                    spot: self.spot(LogTop),
                    paint: Paint::Fixed(inside.rgb),
                    turn: 0,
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
                    if dir == model::DOWN {
                        // Yere serilenin altı görünmez.
                        model.quads.retain(|q| q.dir != model::DOWN as u8);
                    }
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
        // Sarmaşık da yaprak rengindedir ama yaprağın yüzünü kapatmaz.
        if model.cube.is_some() && (style.tint == Tint::Foliage || pattern == Leaves) {
            model.group = 2;
            model.airy = name.ends_with("leaves");
        }
        if name == "mangrove_roots" {
            model.group = own_group(name);
            model.airy = true;
        }
        model
    }
}

/// Yatay dörtgenin, bloğun `(u, v)` pikselinin altına düşen atlas pikseli.
fn pixel_under(quad: &Quad, u: usize, v: usize) -> Option<[usize; 2]> {
    let flat = |i: usize| [quad.at[i][0] as f32, quad.at[i][2] as f32];
    let ([x, z], down, right) = (flat(0), flat(1), flat(3));
    let (down, right) = ([down[0] - x, down[1] - z], [right[0] - x, right[1] - z]);
    let area = right[0] * down[1] - right[1] * down[0];
    if area.abs() < 0.5 {
        return None;
    }
    let p = [u as f32 + 0.5 - x, v as f32 + 0.5 - z];
    let s = (p[0] * down[1] - p[1] * down[0]) / area;
    let t = (right[0] * p[1] - right[1] * p[0]) / area;
    if !(0.0..1.0).contains(&s) || !(0.0..1.0).contains(&t) {
        return None;
    }
    let uv = quad.uv;
    Some(std::array::from_fn(|i| {
        let at = |k: usize| uv[k][i] as f32;
        let place = at(0) + s * (at(3) - at(0)) + t * (at(1) - at(0));
        // Ters çevrilmiş dokuda sağ kenar dışarıda kalmasın.
        let low = uv.iter().map(|c| c[i]).min().unwrap_or(0) as f32;
        let high = uv.iter().map(|c| c[i]).max().unwrap_or(0) as f32;
        place.clamp(low, (high - 0.01).max(low)) as usize
    }))
}

fn add_patterns(sheet: &mut Sheet) -> usize {
    let first = sheet.count;
    for pattern in PATTERNS {
        let name = format!("{pattern:?}");
        sheet.add(
            &name,
            &std::array::from_fn(|i| {
                let (gray, alpha) = texel(pattern, i % PIXELS, i / PIXELS);
                [gray, gray, gray, alpha]
            }),
        );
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
        White => (255, 255),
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
        assert_eq!(model("minecraft:poppy").quads.len(), 2);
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
