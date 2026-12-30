//! Yüzeyden piksele: blok başına 4×4 piksel RGBA. Karo 128×128 blok → 512×512.
//!
//! Her şey dünya konumuna bağlıdır; komşu karolar aynı kuralla çizildiği için dikiş olmaz.
//! Bunun için karonun çevresinden `BORDER` blokluk komşu da okunur.

use std::collections::HashMap;
use std::sync::Arc;

use crate::atlas::{Atlas, Top};
use crate::blocks::{LAVA, Layer, Style, Texture, Tint};
use crate::model::Fluid;
use crate::surface::{Column, Surface};

pub const TILE: usize = 512;
/// Karo kenarındaki blok.
pub const BLOCKS: i32 = 128;
pub const SCALE: usize = (TILE as i32 / BLOCKS) as usize;
/// Çevreden okunan chunk.
pub const MARGIN: i32 = 1;
pub const BORDER: i32 = MARGIN * 16;

/// Işık kuzeybatıdan gelir; gölge her pikselde bu kadar blok alçalır.
const FALL: f32 = 0.58;
/// En uzun gölge, blok. `BORDER`'ı aşamaz.
const SHADOW: i32 = 9;
const GLOW: i32 = 6;

type Rgb = [f32; 3];

pub fn hash(x: i32, y: i32, salt: u32) -> f32 {
    let mut n = (x as u32).wrapping_mul(0x9e37_79b1)
        ^ (y as u32).wrapping_mul(0x85eb_ca77).rotate_left(13)
        ^ salt.wrapping_mul(0xc2b2_ae3d);
    n = (n ^ n >> 15).wrapping_mul(0x2c1b_3c6d);
    n = (n ^ n >> 12).wrapping_mul(0x297a_2d39);
    (n ^ n >> 15) as f32 / u32::MAX as f32
}

/// Yumuşak gürültü, 0..=1.
pub fn noise(x: f32, y: f32, salt: u32) -> f32 {
    let (i, j) = (x.floor(), y.floor());
    let smooth = |t: f32| t * t * (3.0 - 2.0 * t);
    let (u, v) = (smooth(x - i), smooth(y - j));
    let (i, j) = (i as i32, j as i32);
    let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
    mix(
        mix(hash(i, j, salt), hash(i + 1, j, salt), u),
        mix(hash(i, j + 1, salt), hash(i + 1, j + 1, salt), u),
        v,
    )
}

/// Çimdeki geniş renk lekeleri, 0..=1.
pub fn patches(x: i32, z: i32) -> f32 {
    let (x, z) = (x as f32, z as f32);
    noise(x * 0.021, z * 0.021, 13) * 0.6
        + noise(x * 0.055, z * 0.055, 14) * 0.27
        + noise(x * 0.13, z * 0.13, 15) * 0.13
}

fn scale(c: Rgb, by: f32) -> Rgb {
    c.map(|v| v * by)
}

fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

fn float(rgb: [u8; 3]) -> Rgb {
    rgb.map(f32::from)
}

struct Grid<'a> {
    /// Biyom başına çim, yaprak ve su rengi.
    palette: Vec<[Rgb; 3]>,
    original: Option<Original<'a>>,
    /// Blok başına piksel: 4 ya da özgün dokuyla 16.
    pixels: usize,
    cells: Vec<Option<&'a Column>>,
    /// Çizilen alanın sol üst bloğunun dünya konumu.
    origin: (i32, i32),
    /// Çizilen alan, blok. Izgara her yanda `BORDER` kadar taşar.
    size: (i32, i32),
}

/// Özgün dokuyla çizerken blokların yukarıdan görünüşleri.
struct Original<'a> {
    atlas: &'a Atlas,
    tops: Vec<Option<Arc<Top>>>,
    /// Çizilen her blok için zeminin ve üstündekinin `tops` içindeki yeri; 0 yok.
    places: Vec<[u16; 2]>,
    width: i32,
    water: Option<Arc<Top>>,
    lava: Option<Arc<Top>>,
}

impl Grid<'_> {
    /// `x`, `z`: alan içi blok, −BORDER..size+BORDER.
    fn at(&self, x: i32, z: i32) -> Option<&Column> {
        self.cells[((z + BORDER) * (self.size.0 + 2 * BORDER) + x + BORDER) as usize]
    }

    fn height(&self, x: i32, z: i32) -> Option<i32> {
        self.at(x, z).map(|c| c.height as i32)
    }

    /// Biyom renklerinin 5×5 ortalaması: sınırlar yumuşar.
    fn biome(&self, x: i32, z: i32) -> [Rgb; 3] {
        let middle = self.at(x, z).map_or(u8::MAX, |c| c.biome);
        let colours = |index: u8| self.palette[(index as usize).min(self.palette.len() - 1)];
        let around = || (-2..=2).flat_map(|j| (-2..=2).map(move |i| (i, j)));
        let near = |(i, j)| self.at(x + i, z + j).map_or(middle, |c| c.biome);
        if around().all(|at| near(at) == middle) {
            return colours(middle);
        }
        let mut sum = [[0.0; 3]; 3];
        for at in around() {
            let biome = colours(near(at));
            for (sum, biome) in sum.iter_mut().flatten().zip(biome.iter().flatten()) {
                *sum += biome / 25.0;
            }
        }
        sum
    }
}

/// `origin`'den başlayan `size` blokluk alan. `surfaces(chunk_x, chunk_z)`: alanın ve `BORDER`
/// blokluk çevresinin yüzeyleri. `pixels`: blok başına piksel, 4 ya da 16; atlas özgün değilse 4.
pub fn area<'a>(
    origin: (i32, i32),
    size: (i32, i32),
    atlas: &'a Atlas,
    pixels: usize,
    surfaces: impl Fn(i32, i32) -> Option<&'a Surface>,
) -> Vec<u8> {
    let row = size.0 + 2 * BORDER;
    let original = atlas.is_original().then(|| Original {
        atlas,
        tops: vec![None],
        places: vec![[0; 2]; (size.0 * size.1) as usize],
        width: size.0,
        water: atlas.fluid_top(Fluid::Water),
        lava: atlas.fluid_top(Fluid::Lava),
    });
    let mut known: HashMap<&str, u16> = HashMap::new();
    let mut grid = Grid {
        palette: atlas.palette().iter().map(|all| all.map(float)).collect(),
        original,
        pixels,
        cells: vec![None; (row * (size.1 + 2 * BORDER)) as usize],
        origin,
        size,
    };
    let (left, top) = (origin.0 - BORDER, origin.1 - BORDER);
    for cz in top >> 4..=(origin.1 + size.1 + BORDER - 1) >> 4 {
        for cx in left >> 4..=(origin.0 + size.0 + BORDER - 1) >> 4 {
            let Some(surface) = surfaces(cx, cz) else {
                continue;
            };
            let looks: Vec<u16> = match &mut grid.original {
                Some(original) => {
                    let looks = surface.looks.iter();
                    looks.map(|look| original.find(&mut known, look)).collect()
                }
                None => Vec::new(),
            };
            for (i, column) in surface.columns.iter().enumerate() {
                let x = cx * 16 + i as i32 % 16 - left;
                let z = cz * 16 + i as i32 / 16 - top;
                if (0..row).contains(&x) && (0..size.1 + 2 * BORDER).contains(&z) {
                    grid.cells[(z * row + x) as usize] = (!column.is_void()).then_some(column);
                }
                let (x, z) = (x - BORDER, z - BORDER);
                if let Some(original) = &mut grid.original
                    && (0..size.0).contains(&x)
                    && (0..size.1).contains(&z)
                {
                    let look = |at: u32| looks.get(at as usize).copied().unwrap_or(0);
                    original.places[(z * size.0 + x) as usize] =
                        [look(column.ground_look), look(column.over_look)];
                }
            }
        }
    }

    let mut image = vec![0; size.0 as usize * size.1 as usize * pixels * pixels * 4];
    for z in 0..size.1 {
        for x in 0..size.0 {
            if let Some(column) = grid.at(x, z) {
                block(&grid, x, z, column, &mut image);
            }
        }
    }
    glow(&grid, &mut image);
    image
}

fn block(grid: &Grid, x: i32, z: i32, column: &Column, image: &mut [u8]) {
    let (wx, wz) = (grid.origin.0 + x, grid.origin.1 + z);
    let height = column.height as i32;
    let north = grid.height(x, z - 1).unwrap_or(height);
    let west = grid.height(x - 1, z).unwrap_or(height);
    let biome = grid.biome(x, z);
    let water = column.depth > 0;

    let mut ground = float(column.ground.rgb);
    match column.ground.tint {
        Tint::None => {}
        Tint::Grass => {
            // Geniş, yumuşak renk lekeleri: düz çim halı gibi durmasın.
            let patch = patches(wx, wz) - 0.5;
            ground = scale(biome[0], 1.0 - patch.abs() * 0.1);
            ground[0] *= 1.0 + patch * 0.75;
            ground[2] *= 1.0 - patch * 0.3;
            // Biraz soldur; doygun yeşil ekranda neon gibi durur.
            let gray = ground.iter().sum::<f32>() / 3.0;
            ground = mix(ground, [gray; 3], 0.1);
        }
        Tint::Foliage => ground = biome[1],
    }
    let mut over = float(column.over.rgb);
    match column.over.tint {
        Tint::None => {}
        Tint::Grass => over = scale(biome[0], 0.84),
        Tint::Foliage => over = scale(biome[1], 0.95),
    }

    let slope = ((height - north) + (height - west)) as f32;
    let leaves = column.ground.texture == Texture::Leaves;
    let light = if column.buried {
        0.5
    } else if water {
        1.0
    } else {
        let (down, up) = if leaves { (-0.26, 0.2) } else { (-0.2, 0.16) };
        (1.0 + (slope * 0.055).clamp(down, up))
            * (1.0 + (height - 66) as f32 * 0.0022).clamp(0.9, 1.1)
    };
    let lava = column.ground.texture == Texture::Lava && !water;
    let highlight = height > north && !water && !lava && !column.buried;
    let cliffs = if column.buried {
        Cliffs::default()
    } else {
        cliffs(grid, x, z, height)
    };

    let pixels = grid.pixels;
    let stride = grid.size.0 as usize * pixels;
    let start = (z as usize * stride + x as usize) * pixels * 4;
    let tops = grid.original.as_ref().map(|o| o.of(x, z, column, pixels));
    let coarse = (pixels / SCALE) as i32;
    for pv in 0..pixels as i32 {
        for pu in 0..pixels as i32 {
            // Kendi desenlerimiz blok başına 4 pikseldir.
            let (u, v) = (pu / coarse, pv / coarse);
            let texel = |top: Option<&Top>, colours: &[Rgb; 3]| {
                let top = top?;
                let texel = top.at(pu as usize, pv as usize, pixels);
                let tint = colours[top.tint];
                let rgb: Rgb =
                    std::array::from_fn(|c| texel.plain[c] + texel.tinted[c] * tint[c] / 255.0);
                Some((rgb, texel.alpha))
            };
            let pixel = Pixel {
                u,
                v,
                wx,
                wz,
                n: hash(wx.wrapping_mul(4) + u, wz.wrapping_mul(4) + v, 3),
            };
            let own = || textured(&column.ground, ground, &pixel);
            let mut c = match texel(tops.and_then(|t| t[0]), &biome) {
                // Bütünüyle boş görünüş (yalnızca yan yüzleri olan model) zemin olamaz.
                Some((rgb, alpha)) if alpha > 0.0 => mix(scale(own(), 0.55), rgb, alpha),
                _ => own(),
            };
            c = scale(c, light);
            if water {
                c = match texel(tops.and_then(|t| t[2]), &biome) {
                    Some((rgb, _)) => below_original(column, c, rgb),
                    None => under_water(column, c, biome[2], &pixel),
                };
            }
            if column.over.layer == Layer::Over {
                match texel(tops.and_then(|t| t[1]), &biome) {
                    Some((rgb, alpha)) => c = mix(c, scale(rgb, light), alpha),
                    None => {
                        if let Some(top) = covered(&column.over, over, c, light, &pixel) {
                            c = top;
                        }
                    }
                }
            }
            if highlight && pv < (coarse + 1) / 2 {
                c = mix(c, [255.0; 3], 0.10);
            }
            let shade = cliffs.shade(pu, pv, pixels as i32);
            if shade > 0.0 {
                let shade = if lava || water { shade * 0.55 } else { shade };
                // Gölge hafif mavidir.
                c = [
                    c[0] * (1.0 - shade),
                    c[1] * (1.0 - shade * 0.96),
                    c[2] * (1.0 - shade * 0.84),
                ];
            }
            let at = start + (pv as usize * stride + pu as usize) * 4;
            for i in 0..3 {
                image[at + i] = c[i] as u8;
            }
            image[at + 3] = 255;
        }
    }
}

/// Kuzeybatıda bu bloktan yüksek kalan bloklar: `(batıya, kuzeye, yükseklik farkı)`.
#[derive(Default)]
struct Cliffs {
    steps: [[i32; SHADOW as usize + 1]; 3],
    highest: i32,
}

fn cliffs(grid: &Grid, x: i32, z: i32, height: i32) -> Cliffs {
    let mut cliffs = Cliffs::default();
    // Çapraz ışın yalnızca köşegenden ve iki yanındaki bloklardan geçer.
    for side in 0..3 {
        for far in 0..=SHADOW {
            let (i, j) = match side {
                0 => (far, far),
                1 => (far + 1, far),
                _ => (far, far + 1),
            };
            let rise = grid.height(x - i, z - j).unwrap_or(height) - height;
            cliffs.steps[side as usize][far as usize] = rise;
            cliffs.highest = cliffs.highest.max(rise);
        }
    }
    cliffs
}

impl Cliffs {
    /// `u`, `v`: blok içi piksel, 0..`pixels`.
    fn shade(&self, u: i32, v: i32, pixels: i32) -> f32 {
        let fall = FALL * SCALE as f32 / pixels as f32;
        let last = ((self.highest as f32 / fall) as i32).min((SHADOW - 1) * pixels);
        for step in 1..=last {
            // Pikselin (u, v) `step` kadar kuzeybatısı kaç blok ötede?
            let i = (step - u + pixels - 1).div_euclid(pixels);
            let j = (step - v + pixels - 1).div_euclid(pixels);
            let rise = match i - j {
                0 => self.steps[0][i as usize],
                1 => self.steps[1][j as usize],
                _ => self.steps[2][i as usize],
            };
            if rise as f32 > step as f32 * fall {
                return if rise == 1 { 0.2 } else { 0.36 };
            }
        }
        0.0
    }
}

struct Pixel {
    /// Blok içi piksel, 0..4.
    u: i32,
    v: i32,
    /// Dünya blok konumu.
    wx: i32,
    wz: i32,
    n: f32,
}

impl Pixel {
    fn grain(&self, amount: f32) -> f32 {
        // Az sayıda ton: hem piksel sanatı gibi durur hem PNG küçülür.
        1.0 - amount / 2.0 + amount * (self.n * 6.0).floor() / 5.0
    }

    fn block(&self, salt: u32) -> f32 {
        hash(self.wx, self.wz, salt)
    }
}

fn textured(style: &Style, c: Rgb, p: &Pixel) -> Rgb {
    let mut by = match style.texture {
        Texture::Grass => p.grain(0.17) * (0.97 + 0.06 * p.block(4)),
        Texture::Leaves => {
            if p.n > 0.85 {
                0.56
            } else {
                0.84 + (p.n * 6.0).floor() * 0.055
            }
        }
        Texture::Smooth => p.grain(0.07),
        Texture::Ice => {
            let streak = (p.u + p.v + (p.block(5) * 9.0) as i32) % 9 == 0;
            p.grain(0.05) + if streak { 0.1 } else { 0.0 }
        }
        Texture::Planks => {
            let seam = p.v == 3 || (p.block(6) > 0.7 && p.u == 3);
            p.grain(0.12) * if seam { 0.8 } else { 1.02 }
        }
        Texture::Bricks => {
            let joint = if p.wz & 1 == 0 { 3 } else { 1 };
            p.grain(0.14) * if p.v == 3 || p.u == joint { 0.86 } else { 1.03 }
        }
        Texture::LogTop => {
            let rim = p.u == 0 || p.v == 0 || p.u == 3 || p.v == 3;
            p.grain(0.1) * if rim { 0.72 } else { 1.05 }
        }
        Texture::Crop => p.grain(0.14) * if p.u & 1 == 0 { 0.82 } else { 1.04 },
        Texture::Lava => {
            let spark = p.block(5) > 0.72
                && (p.u - (p.block(7) * 3.0) as i32) as u32 <= 1
                && (p.v - (p.block(8) * 3.0) as i32) as u32 <= 1;
            if spark {
                return [255.0, 205.0, 70.0];
            }
            p.grain(0.2) * (0.94 + 0.12 * noise(p.wx as f32 * 0.2, p.wz as f32 * 0.2, 9))
        }
        _ => p.grain(0.19),
    };
    // Merdivenin yüksek yarısı aydınlık, alçak yarısı gölgede.
    let high = match style.high {
        1 => p.v < 2,
        2 => p.v >= 2,
        3 => p.u < 2,
        4 => p.u >= 2,
        _ => return scale(c, by).map(|v| v.min(255.0)),
    };
    by *= if high { 1.06 } else { 0.9 };
    // Yüksek yanı güneyde ya da doğuda olan basamak ışığa bakar: çatının iki yamacı ayrılır.
    by *= if matches!(style.high, 2 | 4) {
        1.1
    } else {
        0.84
    };
    scale(c, by).map(|v| v.min(255.0))
}

fn under_water(column: &Column, floor: Rgb, water: Rgb, p: &Pixel) -> Rgb {
    let depth = column.depth as f32;
    let dark = 1.06 - 0.34 * (1.0 - (-(depth - 1.0) / 9.0).exp());
    let surface = scale(water, dark * p.grain(0.06));
    // Sığ suda dip belli belirsiz seçilir.
    let clear = 0.22 * (-(depth - 1.0) / 2.2).exp();
    let c = mix(surface, floor, clear);
    if p.block(5) > 0.93 && p.v == 1 && p.u < 3 {
        return mix(c, [255.0; 3], 0.16);
    }
    c
}

/// Özgün su dokusuyla: derinleştikçe koyulaşır, sığda dip seçilir.
fn below_original(column: &Column, floor: Rgb, water: Rgb) -> Rgb {
    let depth = column.depth as f32;
    let dark = 1.3 - 0.5 * (1.0 - (-(depth - 1.0) / 9.0).exp());
    let clear = 0.34 * (-(depth - 1.0) / 2.2).exp();
    mix(scale(water, dark), floor, clear).map(|v| v.min(255.0))
}

impl Original<'_> {
    fn find<'b>(&mut self, known: &mut HashMap<&'b str, u16>, look: &'b str) -> u16 {
        *known
            .entry(look)
            .or_insert_with(|| match self.atlas.top(look) {
                Some(top) if self.tops.len() < u16::MAX as usize => {
                    self.tops.push(Some(top));
                    (self.tops.len() - 1) as u16
                }
                _ => 0,
            })
    }

    /// Zemin, üstündeki ve su; özgün görünüşü olmayan `None`.
    fn of(&self, x: i32, z: i32, column: &Column, pixels: usize) -> [Option<&Top>; 3] {
        let width = self.width;
        let [ground, over] = self.places[(z * width + x) as usize];
        let top = |at: u16| self.tops[at as usize].as_deref();
        let lava = column.ground.texture == Texture::Lava && column.ground.rgb == LAVA;
        let ground = if lava {
            self.lava.as_deref()
        } else {
            top(ground)
        };
        // Çiçek uzaktan kaybolmasın: 4 pikselde bizim noktamız daha okunaklı.
        let dot = pixels == SCALE && column.over.texture == Texture::Flower;
        let over = if dot { None } else { top(over) };
        [ground, over, self.water.as_deref()]
    }
}

/// Gölgesiz, dokusuz ortalama renkler: uzak 3B parça için.
pub struct Colours<'a> {
    atlas: &'a Atlas,
    tops: HashMap<String, Option<Arc<Top>>>,
    water: Option<Arc<Top>>,
}

impl<'a> Colours<'a> {
    pub fn new(atlas: &'a Atlas) -> Self {
        Self {
            atlas,
            tops: HashMap::new(),
            water: atlas.fluid_top(Fluid::Water),
        }
    }

    pub fn is_original(&self) -> bool {
        self.atlas.is_original()
    }

    pub fn water(&self, column: &Column) -> Rgb {
        let biome = self.atlas.biome(column.biome).map(float);
        match &self.water {
            Some(top) => mean(top, &biome).0,
            None => biome[2],
        }
    }

    /// Derinliğine göre koyulaşmış su.
    pub fn deep(&self, column: &Column) -> Rgb {
        let water = self.water(column);
        let floor = float(column.ground.rgb);
        if self.water.is_some() {
            below_original(column, floor, water)
        } else {
            let flat = Pixel {
                u: 3,
                v: 3,
                wx: 0,
                wz: 0,
                n: 0.5,
            };
            under_water(column, floor, water, &flat)
        }
    }

    pub fn ground(&mut self, surface: &Surface, column: &Column) -> Rgb {
        self.named(&surface.looks, column)
    }

    /// `looks`: sütunun `ground_look` ve `over_look` yerlerinin listesi.
    pub fn named(&mut self, looks: &[String], column: &Column) -> Rgb {
        let biome = self.atlas.biome(column.biome).map(float);
        let mut look = |at: u32| -> Option<Arc<Top>> {
            let look = looks.get(at as usize)?;
            if !self.tops.contains_key(look) {
                self.tops.insert(look.clone(), self.atlas.top(look));
            }
            self.tops[look].clone()
        };
        let style = &column.ground;
        let own = match style.tint {
            Tint::None if style.texture == Texture::Leaves => scale(float(style.rgb), 0.87),
            Tint::None => float(style.rgb),
            Tint::Grass => {
                // `block`'taki soldurma; lekelerin ortalaması sıfırdır.
                let gray = biome[0].iter().sum::<f32>() / 3.0;
                scale(mix(biome[0], [gray; 3], 0.1), 0.97)
            }
            Tint::Foliage => scale(biome[1], 0.8),
        };
        let mut c = match look(column.ground_look) {
            Some(top) if top.mean.alpha > 0.0 => mean(&top, &biome).0,
            _ => own,
        };
        if column.over.layer == Layer::Over {
            if let Some(top) = look(column.over_look) {
                let (rgb, alpha) = mean(&top, &biome);
                c = mix(c, rgb, alpha);
            } else if column.over.texture == Texture::Cover {
                c = float(column.over.rgb);
            }
        }
        if column.buried { scale(c, 0.6) } else { c }
    }
}

fn mean(top: &Top, biome: &[Rgb; 3]) -> (Rgb, f32) {
    let (texel, tint) = (&top.mean, biome[top.tint]);
    let rgb = std::array::from_fn(|c| texel.plain[c] + texel.tinted[c] * tint[c] / 255.0);
    (rgb, texel.alpha)
}

/// Zeminin üstündeki ince şeyin bu pikseli; boşsa `None`.
fn covered(style: &Style, c: Rgb, below: Rgb, light: f32, p: &Pixel) -> Option<Rgb> {
    let square = |size: i32, salt: u32| {
        let room = (SCALE as i32 - size + 1) as f32;
        let left = (p.block(salt) * room) as i32;
        let top = (p.block(salt + 1) * room) as i32;
        (left..left + size).contains(&p.u) && (top..top + size).contains(&p.v)
    };
    let middle = |v: i32| v == 1 || v == 2;
    let lit = scale(c, light * p.grain(0.14)).map(|v| v.min(255.0));
    match style.texture {
        Texture::Flower => square(2, 20).then_some(lit),
        Texture::Tuft => (p.n > 0.62).then_some(lit),
        Texture::Torch => square(2, 22).then_some(c),
        Texture::Post => (middle(p.u) && middle(p.v)).then_some(lit).or_else(|| {
            // Direğin kendi küçük gölgesi.
            (p.u >= 2 && p.v >= 2).then(|| scale(below, 0.8))
        }),
        Texture::Rail => match (p.u, p.v) {
            (0 | 3, _) => Some(lit),
            (_, 1) => Some([110.0, 84.0, 52.0]),
            _ => None,
        },
        Texture::Pad => ((p.u, p.v) != (0, 0) && p.u + p.v < 6).then_some(lit),
        Texture::Glass => {
            let rim = p.u == 0 || p.v == 0;
            Some(mix(below, c, if rim { 0.55 } else { 0.32 }))
        }
        Texture::Crop => Some(scale(lit, if p.u & 1 == 0 { 0.82 } else { 1.0 })),
        _ => Some(lit),
    }
}

/// Fener ve meşalelerin çevresine sıcak ışık.
fn glow(grid: &Grid, image: &mut [u8]) {
    let scale = grid.pixels as i32;
    let reach = (GLOW * scale) as f32;
    let (width, height) = (grid.size.0 * scale, grid.size.1 * scale);
    let mut light: Vec<f32> = Vec::new();
    for z in -GLOW..grid.size.1 + GLOW {
        for x in -GLOW..grid.size.0 + GLOW {
            let Some(column) = grid.at(x, z) else {
                continue;
            };
            if !(column.over.glow || column.ground.glow && column.depth == 0) {
                continue;
            }
            light.resize((width * height) as usize, 0.0);
            let (cx, cz) = (x * scale + scale / 2, z * scale + scale / 2);
            let span = |c: i32, edge: i32| {
                (c - reach as i32).clamp(0, edge)..(c + reach as i32).clamp(0, edge)
            };
            for v in span(cz, height) {
                for u in span(cx, width) {
                    let far = ((u - cx).pow(2) + (v - cz).pow(2)) as f32;
                    let near = 1.0 - far.sqrt() / reach;
                    if near > 0.0 {
                        let at = &mut light[(v * width + u) as usize];
                        // En güçlüsü kazanır: ışık tarlası beyaza boğulmaz.
                        *at = at.max(near.powf(1.5) * 0.5);
                    }
                }
            }
        }
    }
    for (pixel, light) in image.as_chunks_mut::<4>().0.iter_mut().zip(light) {
        if light > 0.0 && pixel[3] == 255 {
            let c = mix(
                float([pixel[0], pixel[1], pixel[2]]),
                [255.0, 205.0, 125.0],
                light,
            );
            for i in 0..3 {
                pixel[i] = c[i] as u8;
            }
        }
    }
}
