//! Oyunun kendi doku ve modelleri: çıkarılmış `assets/<ad alanı>/{blockstates,models,textures}`.
//!
//! Dosyalar kullanıcının bilgisayarına oyunun adresinden iner; burada yalnızca okunur. Eksik ya da
//! bozuk dosya hata değildir: o blok kendi desenlerimizle çizilir.

use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError, RwLock};

use serde_json::{Map as Fields, Value};

use crate::atlas::{PIXELS, Sheet};
use crate::biomes;
use crate::model::{
    self, CROSS, DOWN, EAST, FULL, Model, NORTH, Paint, Quad, SOUTH, Side, State, UP, WEST,
};
use crate::skins;

const MAX_JSON: u64 = 1 << 20;
const MAX_PNG: u64 = 4 << 20;
const MAX_SIDE: u32 = 1024;
const MAX_TEXTURES: usize = 4000;
const MAX_PARENTS: usize = 32;
const MAX_ELEMENTS: usize = 256;
const MAX_PARTS: usize = 64;

/// Atlasa konmuş doku.
#[derive(Clone, Copy)]
pub struct Picture {
    pub slot: usize,
    /// Hiç saydam pikseli yok.
    opaque: bool,
    /// Yarı saydam pikselleri var: su gibi karıştırılır.
    clear: bool,
}

/// Ebeveynleriyle birleştirilmiş model dosyası.
#[derive(Default)]
struct Raw {
    textures: Fields<String, Value>,
    elements: Vec<Value>,
}

struct Root {
    dir: PathBuf,
    /// 1.5: ad alanı yoktur, `textures` doğrudan bu klasördedir.
    bare: bool,
}

pub struct Assets {
    /// `assets` klasörleri; önce gelen kazanır.
    roots: Vec<Root>,
    textures: HashMap<String, Picture>,
    models: RwLock<HashMap<String, Arc<Raw>>>,
    /// Çimen bloğunun yanı: her biyom için boyanmış dokuların ilki.
    grass_side: Option<usize>,
}

/// "minecraft:block/stone", "block/stone" → ("minecraft", "block/stone"). Klasörün dışına çıkan
/// ad kabul edilmez.
fn split(id: &str) -> Option<(&str, &str)> {
    let (space, path) = id.split_once(':').unwrap_or(("minecraft", id));
    let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || "_-./".contains(c);
    let good = |part: &str| !part.is_empty() && part != "." && part != "..";
    let fine = path.chars().all(plain) && path.split('/').all(good);
    let space_fine = good(space) && space.chars().all(|c| plain(c) && c != '/');
    (fine && space_fine).then_some((space, path))
}

fn read(path: &Path, limit: u64) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    let file = std::fs::File::open(path).ok()?;
    file.take(limit + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= limit).then_some(bytes)
}

impl Assets {
    /// Her klasörün içinde `assets` klasörü ya da onun kendisi. Hiç blok dokusu yoksa `None`.
    pub fn open(dirs: &[&Path], sheet: &mut Sheet) -> Option<Self> {
        let roots = dirs.iter().map(|dir| {
            let inner = dir.join("assets");
            let bare = !inner.is_dir() && dir.join("textures/blocks").is_dir();
            let dir = if inner.is_dir() {
                inner
            } else {
                dir.to_path_buf()
            };
            Root { dir, bare }
        });
        let roots: Vec<Root> = roots.collect();
        let mut found: Vec<(String, PathBuf)> = Vec::new();
        for root in &roots {
            let mut more = Vec::new();
            let spaces = if root.bare {
                vec!["minecraft".to_owned()]
            } else {
                folders(&root.dir)
            };
            for space in spaces {
                let home = if root.bare {
                    root.dir.clone()
                } else {
                    root.dir.join(&space)
                };
                // 1.12.2 ve öncesinde klasör `blocks`.
                for kind in ["block", "blocks"] {
                    let dir = home.join("textures").join(kind);
                    list(&dir, &format!("{space}:{kind}/"), 0, &mut more);
                }
            }
            // Dizin sırası makineye göre değişir; atlas hep aynı çıksın.
            more.sort();
            found.extend(more);
        }
        let mut names = HashSet::new();
        found.retain(|(name, _)| names.insert(name.clone()));
        found.truncate(MAX_TEXTURES);
        let mut textures = HashMap::new();
        for (name, path) in found {
            if let Some(tile) = read(&path, MAX_PNG).and_then(|png| first_frame(&png)) {
                let tile = if name.ends_with("_leaves")
                    || name.contains("/leaves")
                    || name.contains("/mangrove_roots_")
                {
                    filled(tile)
                } else {
                    tile
                };
                let alpha = || tile.iter().map(|p| p[3]);
                let picture = Picture {
                    slot: sheet.add(&name, &tile),
                    opaque: alpha().all(|a| a == 255),
                    clear: alpha().any(|a| (26..230).contains(&a)),
                };
                textures.insert(name, picture);
            }
        }
        if textures.is_empty() {
            return None;
        }
        Some(Self {
            roots,
            textures,
            models: RwLock::default(),
            grass_side: None,
        })
    }

    fn file(&self, id: &str, kind: &str, end: &str) -> Option<PathBuf> {
        let (space, path) = split(id)?;
        let place = |root: &Root| {
            let home = if root.bare {
                root.dir.clone()
            } else {
                root.dir.join(space)
            };
            let dir = home.join(kind);
            dir.join(format!("{path}.{end}"))
        };
        // Tek klasörde bakmaya gerek yok; olmayan dosya okunurken anlaşılır.
        match &self.roots[..] {
            [root] => Some(place(root)),
            roots => roots.iter().map(place).find(|path| path.is_file()),
        }
    }

    fn json(&self, id: &str, kind: &str) -> Option<Fields<String, Value>> {
        match serde_json::from_slice(&read(&self.file(id, kind, "json")?, MAX_JSON)?).ok()? {
            Value::Object(fields) => Some(fields),
            _ => None,
        }
    }

    /// 1.12.2 ve öncesinin dokusu; `name` 1.6 – 1.7 adıdır.
    fn old_texture(&self, name: &str) -> Option<Picture> {
        let find = |name: &str| {
            self.textures
                .get(&format!("minecraft:blocks/{name}"))
                .copied()
        };
        find(name).or_else(|| find(&skins::older(name)?))
    }

    /// Sıvının yüzey dokusu, sürüme göre adıyla.
    pub fn fluid(&self, name: &str) -> Option<Picture> {
        let new = self.texture(&format!("block/{name}"));
        new.or_else(|| self.old_texture(name))
    }

    /// Modeli olmayan sürümlerde üst, yan ve alt yüz; biçimi çağıran bulur.
    pub fn skin(&self, state: &State, sheet: &Sheet) -> Option<[Side; 3]> {
        let (space, name) = split(state.name)?;
        if space != "minecraft" {
            return None;
        }
        let faces = skins::faces(name, |key| state.get(key).to_owned())?;
        let mut sides = Vec::with_capacity(3);
        for face in &faces {
            sides.push(Side {
                spot: sheet.spot(self.old_texture(face)?.slot),
                paint: Paint::Fixed([255; 3]),
                turn: 0,
            });
        }
        let sides: [Side; 3] = sides.try_into().ok()?;
        let green = [
            "short_grass",
            "tall_grass",
            "fern",
            "large_fern",
            "vine",
            "lily_pad",
        ];
        let stem = ["pumpkin_stem", "melon_stem", "redstone_wire"];
        if name == "grass_block" {
            let around = self
                .grass_side
                .map_or(sides[1].paint, |first| Paint::Baked(first as u16));
            let (top, side) = (Paint::Grass, around);
            return Some([
                Side {
                    paint: top,
                    ..sides[0]
                },
                Side {
                    paint: side,
                    ..sides[1]
                },
                sides[2],
            ]);
        }
        if name.ends_with("_leaves") || green.contains(&name) || stem.contains(&name) {
            let paint = tint(state, 0);
            return Some(sides.map(|side| Side { paint, ..side }));
        }
        Some(sides)
    }

    pub fn texture(&self, id: &str) -> Option<Picture> {
        let (space, path) = split(id)?;
        self.textures.get(&format!("{space}:{path}")).copied()
    }

    /// Biyom başına çim, yaprak ve su rengi: oyunun renk haritasından.
    pub fn palette(&self) -> Option<Vec<[[u8; 3]; 3]>> {
        let map = |name: &str| {
            let new = self.file(&format!("colormap/{name}"), "textures", "png");
            // 1.5: `misc/grasscolor.png`.
            let bare = self.roots.iter().find(|root| root.bare);
            let old = bare.map(|root| root.dir.join(format!("misc/{name}color.png")));
            let path = old.filter(|path| path.is_file()).or(new)?;
            let (width, height, pixels) = picture(&read(&path, MAX_PNG)?)?;
            ((width, height) == (256, 256)).then_some(pixels)
        };
        let mut all = biomes::original(&map("grass")?, &map("foliage")?);
        if self.texture("block/water_still").is_none() {
            // 1.12.2 ve öncesinde su dokusu zaten parlak mavidir; yalnızca bataklıkta boyanır.
            let swamp = biomes::index("swamp") as usize;
            for (i, [.., water]) in all.iter_mut().enumerate() {
                *water = if i == swamp {
                    [0xe0, 0xff, 0xae]
                } else {
                    [255; 3]
                };
            }
        }
        Some(all)
    }

    /// Çimen bloğunun yanı iki katmandır: toprak ve biyom renginde bir örtü. Üst üste iki yüz
    /// titreşeceği için her biyoma ayrı, boyanmış doku hazırlanır.
    pub fn bake_grass(&mut self, sheet: &mut Sheet, palette: &[[[u8; 3]; 3]]) {
        let load = |names: [&str; 2]| {
            names.iter().find_map(|name| {
                let path = self.file(name, "textures", "png")?;
                first_frame(&read(&path, MAX_PNG)?)
            })
        };
        let side = load(["block/grass_block_side", "blocks/grass_side"]);
        let cover = load([
            "block/grass_block_side_overlay",
            "blocks/grass_side_overlay",
        ]);
        let (Some(side), Some(cover)) = (side, cover) else {
            return;
        };
        for (i, [grass, ..]) in palette.iter().enumerate() {
            let tile = std::array::from_fn(|p| {
                let (low, top) = (side[p], cover[p]);
                let alpha = top[3] as u32;
                let mut pixel = low;
                for c in 0..3 {
                    let tinted = top[c] as u32 * grass[c] as u32 / 255;
                    pixel[c] = ((low[c] as u32 * (255 - alpha) + tinted * alpha) / 255) as u8;
                }
                pixel
            });
            let slot = sheet.add("grass_block_side + örtü", &tile);
            if i == 0 {
                self.grass_side = Some(slot);
            }
        }
    }

    // ---- Model ----

    /// Bloğun modeli; dosyası yoksa ya da çizilecek parçası olmayan bir modelse `None`.
    pub fn model(&self, state: &State, sheet: &Sheet) -> Option<Model> {
        let (space, name) = split(state.name)?;
        let read = |name: &str| self.json(&format!("{space}:{name}"), "blockstates");
        let states = read(name).or_else(|| read(&skins::old_state(name)?))?;
        let parts = choose(&states, state);
        let mut shape = Builder::new(self, sheet, state);
        for part in parts.iter().take(MAX_PARTS) {
            let raw = self.raw(part.get("model")?.as_str()?);
            let turn = |key: &str| part.get(key).and_then(Value::as_i64).unwrap_or(0);
            let turns = [turn("x"), turn("y"), turn("z")].map(|v| v.rem_euclid(360) as i32);
            let locked = part.get("uvlock").and_then(Value::as_bool).unwrap_or(false);
            for element in raw.elements.iter().take(MAX_ELEMENTS) {
                shape.element(&raw, element, turns, locked);
            }
            if raw.elements.is_empty() {
                shape.particle = shape.particle.or(self.resolve(&raw, "#particle"));
            }
        }
        shape.finish()
    }

    fn raw(&self, id: &str) -> Arc<Raw> {
        let models = self.models.read().unwrap_or_else(PoisonError::into_inner);
        if let Some(raw) = models.get(id) {
            return raw.clone();
        }
        drop(models);
        let mut raw = Raw::default();
        let mut next = Some(id.to_owned());
        for _ in 0..MAX_PARENTS {
            // 1.12.2 ve öncesinde blok durumu, modelin adını `block/` olmadan yazar.
            let short = |id: &str| {
                let (space, path) = split(id)?;
                self.json(&format!("{space}:block/{path}"), "models")
            };
            let read = |id: String| self.json(&id, "models").or_else(|| short(&id));
            let Some(mut fields) = next.take().and_then(read) else {
                break;
            };
            if let Some(Value::Object(textures)) = fields.remove("textures") {
                for (name, value) in textures {
                    // Çocuğun yazdığı ebeveyninkini ezer.
                    raw.textures.entry(name).or_insert(value);
                }
            }
            if let Some(Value::Array(elements)) = fields.remove("elements")
                && raw.elements.is_empty()
            {
                raw.elements = elements;
            }
            next = fields
                .get("parent")
                .and_then(Value::as_str)
                .map(str::to_owned);
        }
        let raw = Arc::new(raw);
        let mut models = self.models.write().unwrap_or_else(PoisonError::into_inner);
        models.entry(id.to_owned()).or_insert(raw).clone()
    }

    /// `#değişken` zincirini dokuya kadar izler.
    fn resolve(&self, raw: &Raw, name: &str) -> Option<Picture> {
        let mut name = name;
        let mut forced = false;
        for _ in 0..MAX_PARENTS {
            // Eski modellerde `#` unutulmuş olabilir.
            let key = name.strip_prefix('#').unwrap_or(name);
            let Some(value) = raw.textures.get(key) else {
                break;
            };
            name = match value {
                Value::String(name) => name,
                // 26.x: { "sprite": "...", "force_translucent": true }
                Value::Object(fields) => {
                    forced |= fields.get("force_translucent") == Some(&Value::Bool(true));
                    fields.get("sprite")?.as_str()?
                }
                _ => return None,
            };
        }
        let mut picture = self.texture(name)?;
        picture.clear |= forced;
        Some(picture)
    }
}

fn folders(dir: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    let named = entries.filter_map(|e| e.file_name().into_string().ok());
    named
        .filter(|name| split(&format!("{name}:x")).is_some())
        .collect()
}

fn list(dir: &Path, prefix: &str, depth: usize, found: &mut Vec<(String, PathBuf)>) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let (Ok(kind), Ok(name)) = (entry.file_type(), entry.file_name().into_string()) else {
            continue;
        };
        if kind.is_dir() && depth < 4 {
            list(&entry.path(), &format!("{prefix}{name}/"), depth + 1, found);
        } else if let Some(name) = name.strip_suffix(".png")
            && kind.is_file()
            && found.len() < MAX_TEXTURES * 2
        {
            found.push((format!("{prefix}{name}"), entry.path()));
        }
    }
}

// ---- Resim ----

fn picture(png: &[u8]) -> Option<(usize, usize, Vec<[u8; 4]>)> {
    let limits = png::Limits { bytes: 32 << 20 };
    let mut decoder = png::Decoder::new_with_limits(Cursor::new(png), limits);
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().ok()?;
    let info = reader.info();
    // Animasyonlar uzun şeritlerdir.
    if info.width > MAX_SIDE || info.height > MAX_SIDE * 16 {
        return None;
    }
    let mut bytes = vec![0; reader.output_buffer_size()?];
    let frame = reader.next_frame(&mut bytes).ok()?;
    bytes.truncate(frame.buffer_size());
    let pixels = match frame.color_type {
        png::ColorType::Rgba => bytes.as_chunks::<4>().0.to_vec(),
        png::ColorType::Rgb => {
            let pixels = bytes.as_chunks::<3>().0.iter();
            pixels.map(|p| [p[0], p[1], p[2], 255]).collect()
        }
        png::ColorType::Grayscale => bytes.iter().map(|g| [*g, *g, *g, 255]).collect(),
        png::ColorType::GrayscaleAlpha => {
            let pixels = bytes.as_chunks::<2>().0.iter();
            pixels.map(|p| [p[0], p[0], p[0], p[1]]).collect()
        }
        png::ColorType::Indexed => return None,
    };
    let (width, height) = (frame.width as usize, frame.height as usize);
    (pixels.len() == width * height && width > 0).then_some((width, height, pixels))
}

pub type Tile = [[u8; 4]; PIXELS * PIXELS];

/// Dokunun ilk karesi, 16×16'ya getirilmiş.
fn first_frame(png: &[u8]) -> Option<Tile> {
    let (width, height, pixels) = picture(png)?;
    let high = height.min(width);
    Some(std::array::from_fn(|i| {
        let (u, v) = (i % PIXELS, i / PIXELS);
        let span = |at: usize, size: usize| {
            let from = at * size / PIXELS;
            from..((at + 1) * size / PIXELS).max(from + 1)
        };
        let mut sum = [0u32; 4];
        let mut count = 0;
        for y in span(v, high) {
            for x in span(u, width) {
                let p = pixels[y * width + x];
                let alpha = p[3] as u32;
                (0..3).for_each(|c| sum[c] += p[c] as u32 * alpha);
                sum[3] += alpha;
                count += 1;
            }
        }
        let colour = |c: usize| sum[c].checked_div(sum[3]).unwrap_or(0) as u8;
        [colour(0), colour(1), colour(2), (sum[3] / count) as u8]
    }))
}

/// Yaprağın boşluklarını koyu renkle doldurur: iç yüzler örülmediği için arkası boş görünürdü.
fn filled(mut tile: Tile) -> Tile {
    let solid: Vec<[u8; 4]> = tile.iter().copied().filter(|p| p[3] > 127).collect();
    if !solid.is_empty() {
        let mean = |c: usize| {
            let sum = solid.iter().map(|p| p[c] as usize).sum::<usize>();
            (sum / solid.len() * 11 / 20) as u8
        };
        let dark = [mean(0), mean(1), mean(2), 255];
        for pixel in &mut tile {
            *pixel = if pixel[3] > 127 {
                [pixel[0], pixel[1], pixel[2], 255]
            } else {
                dark
            };
        }
    }
    tile
}

// ---- Blok durumu → model parçaları ----

/// 26.3'ten beri dünya dosyası varsayılan özellikleri yazmaz. Oyunun varsayılanlarının sık
/// görülenleri; burada olmayan özellik `false` ya da `0` sayılır.
fn usual(name: &str, key: &str) -> &'static str {
    let ends = |end: &str| name.ends_with(end);
    match key {
        "axis" => "y",
        "half" if ends("_door") || ends("grass") || ends("fern") => "lower",
        "half" => "bottom",
        "facing" if ends("shulker_box") || ends("end_rod") || ends("lightning_rod") => "up",
        "facing" if ends("hopper") => "down",
        "facing" if ends("observer") => "south",
        "facing" => "north",
        "shape" if ends("rail") => "north_south",
        "shape" => "straight",
        "type" if ends("_slab") => "bottom",
        "type" => "single",
        "hinge" => "left",
        "face" => "wall",
        "part" => "foot",
        "up" if ends("_wall") => "true",
        "bottom" => "true",
        "lit" if ends("campfire") || ends("redstone_torch") || ends("wall_torch") => "true",
        "segment_amount" | "flower_amount" | "layers" | "candles" | "eggs" | "pickles"
        | "delay" => "1",
        "north" | "south" | "east" | "west" if ends("_wall") || ends("redstone_wire") => "none",
        "mode" => "compare",
        "vertical_direction" => "up",
        "thickness" => "tip",
        "tilt" | "leaves" => "none",
        "attachment" => "floor",
        "orientation" => "north_up",
        _ => "",
    }
}

fn matches(state: &State, key: &str, wanted: &str) -> bool {
    let value = match state.get(key) {
        "" => usual(state.name, key),
        value => value,
    };
    let wanted = wanted.trim();
    let (wanted, right) = match wanted.strip_prefix('!') {
        Some(rest) => (rest, false),
        None => (wanted, true),
    };
    let same = |w: &str| w == value || (value.is_empty() && matches!(w, "false" | "0"));
    wanted.split('|').any(same) == right
}

fn choose<'a>(states: &'a Fields<String, Value>, state: &State) -> Vec<&'a Value> {
    // Aynı duruma birden çok görünüş verilmişse ilki: rastgele dönme birleşmeyi bozar.
    let first = |apply: &'a Value| match apply {
        Value::Array(all) => all.first(),
        one => Some(one),
    };
    if let Some(Value::Object(variants)) = states.get("variants") {
        let wrong = |conditions: &str| {
            let each = conditions.split(',').filter_map(|c| c.split_once('='));
            each.filter(|(key, value)| !matches(state, key, value))
                .count()
        };
        let best = variants
            .iter()
            .min_by_key(|(conditions, _)| wrong(conditions));
        return best
            .and_then(|(_, apply)| first(apply))
            .into_iter()
            .collect();
    }
    let Some(Value::Array(parts)) = states.get("multipart") else {
        return Vec::new();
    };
    let parts = parts.iter().take(1024);
    let used = parts.filter(|part| part.get("when").is_none_or(|when| holds(state, when, 0)));
    used.filter_map(|part| first(part.get("apply")?)).collect()
}

fn holds(state: &State, when: &Value, depth: usize) -> bool {
    let Value::Object(fields) = when else {
        return false;
    };
    let nested = |value: &Value| -> Vec<bool> {
        let list = value.as_array().filter(|_| depth < 8);
        let list = list.map_or(&[][..], |v| v.as_slice());
        list.iter()
            .map(|when| holds(state, when, depth + 1))
            .collect()
    };
    fields.iter().all(|(key, value)| match &**key {
        "OR" => nested(value).contains(&true),
        "AND" => !nested(value).contains(&false),
        _ => match value {
            Value::String(wanted) => matches(state, key, wanted),
            Value::Bool(wanted) => matches(state, key, if *wanted { "true" } else { "false" }),
            Value::Number(wanted) => matches(state, key, &wanted.to_string()),
            _ => false,
        },
    })
}

// ---- Parça → dörtgen ----

type Point = [f32; 3];

fn numbers<const N: usize>(value: Option<&Value>) -> Option<[f32; N]> {
    let list = value?.as_array().filter(|list| list.len() == N)?;
    let mut out = [0.0; N];
    for (out, value) in out.iter_mut().zip(list) {
        // Oyunun izin verdiği aralık −16..32.
        *out = (value.as_f64()? as f32).clamp(-32.0, 48.0);
    }
    Some(out)
}

/// `axis` çevresinde sağ el kuralıyla döndürür.
fn spin(p: Point, axis: usize, degrees: f32) -> Point {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let (a, b) = ((axis + 1) % 3, (axis + 2) % 3);
    let mut out = p;
    out[a] = p[a] * cos - p[b] * sin;
    out[b] = p[a] * sin + p[b] * cos;
    out
}

struct Tilt {
    origin: Point,
    /// Eksen, derece ve sığdırma ölçeği.
    turns: Vec<(usize, f32, f32)>,
}

impl Tilt {
    fn read(element: &Value) -> Option<Self> {
        let rotation = element.get("rotation")?;
        let origin = numbers(rotation.get("origin")).unwrap_or([8.0; 3]);
        let rescale = rotation.get("rescale") == Some(&Value::Bool(true));
        let angle = |value: Option<&Value>| value.and_then(Value::as_f64).unwrap_or(0.0) as f32;
        let turn = |axis: usize, degrees: f32| {
            let cos = degrees.to_radians().cos().abs();
            let grow = if rescale && cos > 0.3 { 1.0 / cos } else { 1.0 };
            (axis, degrees % 360.0, grow)
        };
        let turns = match rotation.get("axis").and_then(Value::as_str) {
            Some("x") => vec![turn(0, angle(rotation.get("angle")))],
            Some("y") => vec![turn(1, angle(rotation.get("angle")))],
            Some("z") => vec![turn(2, angle(rotation.get("angle")))],
            // 1.21.6 ve sonrası: üç eksen birden.
            _ => ["x", "y", "z"]
                .iter()
                .enumerate()
                .map(|(axis, name)| turn(axis, angle(rotation.get(*name))))
                .collect(),
        };
        Some(Self { origin, turns })
    }

    fn apply(&self, p: Point) -> Point {
        let mut p: Point = std::array::from_fn(|k| p[k] - self.origin[k]);
        for (axis, degrees, grow) in &self.turns {
            for (k, value) in p.iter_mut().enumerate() {
                if k != *axis {
                    *value *= grow;
                }
            }
            p = spin(p, *axis, *degrees);
        }
        std::array::from_fn(|k| p[k] + self.origin[k])
    }
}

/// Blok durumundaki 90 derecelik dönmeler: önce z, sonra x, sonra y; hepsi saat yönünde.
fn turn_block(p: Point, [x, y, z]: [i32; 3]) -> Point {
    let p = spin(p, 2, -z as f32);
    let p = spin(p, 0, -x as f32);
    spin(p, 1, -y as f32)
}

/// Yöne en yakın eksen ve ona ne kadar yakın olduğu.
fn direction(n: Point) -> (usize, f32) {
    let length = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-6);
    let axis = (0..3)
        .max_by(|a, b| n[*a].abs().total_cmp(&n[*b].abs()))
        .unwrap_or(1);
    (axis * 2 + (n[axis] > 0.0) as usize, n[axis].abs() / length)
}

fn face_name(name: &str) -> Option<usize> {
    Some(match name {
        "west" => WEST,
        "east" => EAST,
        // "bottom" çok eski modellerden.
        "down" | "bottom" => DOWN,
        "up" => UP,
        "north" => NORTH,
        "south" => SOUTH,
        _ => return None,
    })
}

struct Builder<'a> {
    assets: &'a Assets,
    sheet: &'a Sheet,
    state: &'a State<'a>,
    model: Model,
    particle: Option<Picture>,
    /// Her yanda, blok sınırını bütünüyle kaplayan yüzler: (doku, model.quads içindeki yeri).
    whole: [Vec<(Picture, usize)>; 6],
}

impl<'a> Builder<'a> {
    fn new(assets: &'a Assets, sheet: &'a Sheet, state: &'a State<'a>) -> Self {
        Self {
            assets,
            sheet,
            state,
            model: Model::empty(),
            particle: None,
            whole: Default::default(),
        }
    }

    fn element(&mut self, raw: &Raw, element: &Value, turns: [i32; 3], locked: bool) {
        let (Some(from), Some(to)) = (
            numbers::<3>(element.get("from")),
            numbers::<3>(element.get("to")),
        ) else {
            return;
        };
        let tilt = Tilt::read(element);
        let Some(Value::Object(faces)) = element.get("faces") else {
            return;
        };
        for (name, face) in faces {
            let Some(dir) = face_name(name) else {
                continue;
            };
            let Some(picture) = face
                .get("texture")
                .and_then(Value::as_str)
                .and_then(|name| self.assets.resolve(raw, name))
            else {
                continue;
            };
            self.face(dir, face, picture, from, to, tilt.as_ref(), turns, locked);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn face(
        &mut self,
        dir: usize,
        face: &Value,
        picture: Picture,
        from: Point,
        to: Point,
        tilt: Option<&Tilt>,
        turns: [i32; 3],
        locked: bool,
    ) {
        // Köşe sırası `model::corners` ile aynı: 0 `from`, 16 `to` demek.
        let points = model::corners(FULL, dir).map(|corner| {
            let at: Point = std::array::from_fn(|k| if corner[k] == 0 { from[k] } else { to[k] });
            let at = tilt.map_or(at, |tilt| tilt.apply(at));
            let at = turn_block(at.map(|v| v - 8.0), turns);
            at.map(|v| (v + 8.0).round() as i16)
        });
        let edge =
            |i: usize| -> Point { std::array::from_fn(|k| (points[i][k] - points[0][k]) as f32) };
        let (a, b) = (edge(1), edge(2));
        let normal = [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ];
        if normal == [0.0; 3] {
            // Yuvarlanınca kaybolan incecik yüz.
            return;
        }
        let (turned, straight) = direction(normal);

        let given = numbers::<4>(face.get("uv"));
        let natural = |p: Point, dir: usize| {
            let [x, y, z] = p;
            match dir {
                WEST => [z, 16.0 - y],
                EAST => [16.0 - z, 16.0 - y],
                DOWN => [x, 16.0 - z],
                UP => [x, z],
                NORTH => [16.0 - x, 16.0 - y],
                _ => [x, 16.0 - y],
            }
        };
        let quarter = face.get("rotation").and_then(Value::as_i64).unwrap_or(0);
        let quarter = (quarter.rem_euclid(360) / 90) as usize;
        let mut uv: [[f32; 2]; 4] = match given {
            Some([u0, v0, u1, v1]) => {
                let corners = [[u0, v0], [u0, v1], [u1, v1], [u1, v0]];
                std::array::from_fn(|i| corners[(i + quarter) % 4])
            }
            None => {
                let corners = model::corners(FULL, dir).map(|corner| {
                    let at = std::array::from_fn(|k| if corner[k] == 0 { from[k] } else { to[k] });
                    natural(at, dir)
                });
                std::array::from_fn(|i| corners[(i + quarter) % 4])
            }
        };
        // Doku bloğa değil dünyaya bağlı: dönse de çizgiler hizada kalır. Yalnızca y çevresinde
        // dönen yan yüzlerin dokusu zaten değişmez.
        if locked && turns != [0; 3] && (turns[0] != 0 || turns[2] != 0 || matches!(dir, UP | DOWN))
        {
            uv = points.map(|p| natural(p.map(f32::from), turned));
        }

        let spot = self.sheet.spot(picture.slot);
        let mut quad = Quad {
            at: points,
            uv: uv.map(|[u, v]| {
                let pixel = |v: f32| v.round().clamp(0.0, 16.0) as u16;
                [spot[0] + pixel(u), spot[1] + pixel(v)]
            }),
            dir: if straight > 0.9 { turned as u8 } else { CROSS },
            cull: None,
            paint: match face.get("tintindex").and_then(Value::as_i64) {
                Some(index) if index >= 0 => tint(self.state, index),
                _ => Paint::Fixed([255; 3]),
            },
        };
        // Sınırdaki yüz: köşeleri alışılmış sıraya getir ki gölge ve birleştirme çalışsın.
        let full = model::corners(FULL, turned);
        if let Some(shift) = (0..4).find(|s| (0..4).all(|i| quad.at[(i + s) % 4] == full[i])) {
            quad.at = full;
            quad.uv = std::array::from_fn(|i| quad.uv[(i + shift) % 4]);
            quad.cull = Some(turned as u8);
            self.whole[turned].push((picture, self.model.quads.len()));
        } else if let Some(cull) = face
            .get("cullface")
            .and_then(Value::as_str)
            .and_then(face_name)
        {
            let mut normal = [0.0; 3];
            normal[cull / 2] = if cull % 2 == 0 { -1.0 } else { 1.0 };
            quad.cull = Some(direction(turn_block(normal, turns)).0 as u8);
        }
        self.model.clear |= picture.clear;
        self.model.quads.push(quad);
    }

    fn finish(mut self) -> Option<Model> {
        if self.model.quads.is_empty() {
            return self.rough_shape();
        }
        for (dir, faces) in self.whole.iter().enumerate() {
            self.model.covers[dir] = faces.iter().any(|(picture, _)| picture.opaque);
        }
        let sides: [Option<Side>; 6] = std::array::from_fn(|dir| self.side(dir));
        let bare = self.whole.iter().map(Vec::len).sum::<usize>() == self.model.quads.len();
        // Kökün içindeki çapraz levhalar ve arka yüzler: boşlukları doldurulduğu için görünmez.
        let roots = self.state.name.ends_with(":mangrove_roots");
        if (bare || roots) && sides.iter().all(Option::is_some) {
            self.model.cube = Some(sides.map(|side| side.expect("az önce bakıldı")));
            self.model.quads.clear();
        } else {
            // Küp değilse üst üste gelen ikinci katman titrer; ilki kalsın.
            let mut extra: Vec<usize> = Vec::new();
            for faces in &self.whole {
                extra.extend(faces.iter().skip(1).map(|(_, at)| *at));
            }
            let mut at = 0;
            self.model.quads.retain(|_| {
                at += 1;
                !extra.contains(&(at - 1))
            });
        }
        Some(self.model)
    }

    /// Yanın tek, düz duran dokusu; birleştirilebilsin diye.
    fn side(&self, dir: usize) -> Option<Side> {
        let faces = &self.whole[dir];
        let (picture, at) = faces.first()?;
        let quad = &self.model.quads[*at];
        let [u, v] = self.sheet.spot(picture.slot);
        let straight = [[u, v], [u, v + 16], [u + 16, v + 16], [u + 16, v]];
        let turn = (0..4).find(|t| (0..4).all(|i| quad.uv[i] == straight[(i + t) % 4]))?;
        let covered = faces.len() > 1 && self.model.quads[faces[1].1].paint == Paint::Grass;
        let paint = match self.assets.grass_side {
            Some(first) if covered => Paint::Baked(first as u16),
            _ => quad.paint,
        };
        Some(Side {
            spot: [u, v],
            paint,
            turn: turn as u8,
        })
    }

    /// Sandık, tabela gibi oyunun kodla çizdiği bloklar: kaba biçim, parçacığının dokusu.
    fn rough_shape(self) -> Option<Model> {
        let name = self.state.name;
        // Bunların parçacığı bloğa benzemez; kendi renklerimiz daha doğru.
        let odd = [
            "_bed",
            "_head",
            "_skull",
            "_banner",
            "conduit",
            "decorated_pot",
        ];
        if odd.iter().any(|end| name.ends_with(end)) {
            return None;
        }
        let picture = self.particle?;
        let side = Side {
            spot: self.sheet.spot(picture.slot),
            paint: Paint::Fixed([255; 3]),
            turn: 0,
        };
        match model::shape(self.state) {
            model::Shape::Boxes(boxes) => {
                let mut model = Model::empty();
                for bounds in boxes {
                    model::add_box(&mut model, bounds, [side; 6]);
                }
                Some(model)
            }
            model::Shape::Cube if name.ends_with("shulker_box") => Some(Model::cube([side; 6])),
            _ => None,
        }
    }
}

/// Oyunun koda gömülü renkleri: `tintindex` hangi renge denk gelir?
fn tint(state: &State, index: i64) -> Paint {
    let (space, name) = state
        .name
        .split_once(':')
        .unwrap_or(("minecraft", state.name));
    let ends = |end: &str| name.ends_with(end);
    match name {
        "spruce_leaves" => Paint::Fixed([0x61, 0x99, 0x61]),
        "birch_leaves" => Paint::Fixed([0x80, 0xa7, 0x55]),
        "lily_pad" => Paint::Fixed([0x20, 0x80, 0x30]),
        "leaf_litter" => Paint::Fixed([0xa0, 0x74, 0x48]),
        "attached_melon_stem" | "attached_pumpkin_stem" => Paint::Fixed([0xe0, 0xc7, 0x1c]),
        "melon_stem" | "pumpkin_stem" => {
            let age = state.get("age").parse::<u8>().unwrap_or(0).min(7);
            Paint::Fixed([age * 32, 255 - age * 8, age * 4])
        }
        "redstone_wire" => {
            let power = state.get("power").parse::<u8>().unwrap_or(0).min(15) as f32 / 15.0;
            Paint::Fixed([
                (255.0 * (power * 0.6 + 0.4)).min(255.0) as u8,
                (power * 40.0) as u8,
                0,
            ])
        }
        "water_cauldron" | "bubble_column" => Paint::Water,
        // 0 çiçeğin kendisidir, renksizdir.
        "pink_petals" | "wildflowers" if index == 0 => Paint::Fixed([255; 3]),
        "vine" => Paint::Foliage,
        _ if ends("_leaves") => Paint::Foliage,
        // Modların boyadığı makineler yeşile dönmesin.
        _ if space != "minecraft"
            && !["grass", "fern", "plant", "bush", "reed"]
                .iter()
                .any(|word| name.contains(word)) =>
        {
            Paint::Fixed([255; 3])
        }
        _ => Paint::Grass,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(name: &'static str, props: &[(&'static str, &'static str)]) -> State<'static> {
        State {
            name,
            props: props.to_vec(),
        }
    }

    #[test]
    fn names_stay_inside_the_folder() {
        assert_eq!(split("block/stone"), Some(("minecraft", "block/stone")));
        assert_eq!(split("mod:a/b"), Some(("mod", "a/b")));
        for bad in [
            "../x",
            "a/../../b",
            "/etc/x",
            "a//b",
            "..:x",
            "a\\b",
            "",
            "m/n:x",
            "C:/x",
        ] {
            assert_eq!(split(bad), None, "{bad}");
        }
    }

    #[test]
    fn turning_matches_the_game() {
        // y=90: kuzey doğuya, x=90: yukarı kuzeye bakar.
        assert_eq!(direction(turn_block([0.0, 0.0, -1.0], [0, 90, 0])).0, EAST);
        assert_eq!(direction(turn_block([0.0, 1.0, 0.0], [90, 0, 0])).0, NORTH);
        assert_eq!(direction(turn_block([0.0, 1.0, 0.0], [90, 90, 0])).0, EAST);
    }

    #[test]
    fn missing_properties_use_the_usual_ones() {
        let states = r#"{"variants": {"axis=x": {"model": "x"}, "axis=y": {"model": "y"}}}"#;
        let Value::Object(states) = serde_json::from_str(states).unwrap() else {
            unreachable!()
        };
        let picked = |props| choose(&states, &state("oak_log", props))[0]["model"].clone();
        assert_eq!(picked(&[]), "y");
        assert_eq!(picked(&[("axis", "x")]), "x");
    }

    #[test]
    fn multipart_conditions() {
        let holds = |props, when: &str| {
            holds(
                &state("wall", props),
                &serde_json::from_str(when).unwrap(),
                0,
            )
        };
        let props = &[("north", "tall"), ("up", "true")];
        assert!(holds(props, r#"{"north": "low|tall"}"#));
        assert!(!holds(props, r#"{"north": "!tall"}"#));
        assert!(holds(
            props,
            r#"{"OR": [{"north": "low"}, {"up": "true"}]}"#
        ));
        assert!(!holds(
            props,
            r#"{"AND": [{"north": "tall"}, {"up": "false"}]}"#
        ));
        assert!(holds(props, r#"{"lit": "false"}"#));
        assert!(!holds(props, "[]"));
    }
}
