//! Mod eşyalarının simgeleri: modun kendi jar'ındaki doku ve modelden çizilir, hiçbir şey inmez.
//! Vanilla'nınkiler `items.rs`'tedir.
//!
//! Düz eşya katmanlarının üst üste binmiş hâlidir. Blok, oyunun envanterde gösterdiği açıyla
//! çizilir; model kalıpları (`block/cube_all` gibi) sürümün saklanan dosyalarından gelir. Kendi
//! yükleyicisi olan modeller (OBJ gibi) tek dokularıyla gösterilir.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
};

use image::{RgbaImage, imageops};
use serde_json::Value;

use crate::{
    itemlist::{self, Zip},
    modtex::Jar,
    service::Service,
};

const SIZE: u32 = 64;
/// Kenarlar yumuşasın diye bu kat büyük çizilir.
const FINE: u32 = 2;
const WIDEST: u32 = 1024;
const LARGEST: u64 = 4 << 20;
/// Bellekte tutulan simge.
const MOST: usize = 4000;
const LONGEST_CHAIN: usize = 24;

/// Bir ad alanının dosyaları: jar ve içindeki jar'lar.
pub type Place = (PathBuf, Vec<String>);
/// Jar'daki ad alanları ve hangi iç jar'da oldukları.
type Spaces = Vec<(String, Vec<String>)>;
/// `None`: çizilemedi.
type Drawn = HashMap<(Jar, String), Option<Vec<u8>>>;

pub struct Pictures {
    /// Bütün simgeler birden istenince bilgisayar yavaşlamasın.
    turns: tokio::sync::Semaphore,
    /// Jar başına ad alanları.
    known: Mutex<HashMap<Jar, Arc<Spaces>>>,
    drawn: Mutex<Drawn>,
}

fn spaces(zip: &mut Zip, way: &[String], found: &mut Spaces) {
    let mut own: Vec<String> = (zip.file_names())
        .filter_map(|name| Some(name.strip_prefix("assets/")?.split_once('/')?.0))
        .filter(|space| *space != "minecraft")
        .map(Into::into)
        .collect();
    own.sort();
    own.dedup();
    found.extend(own.into_iter().map(|space| (space, way.to_vec())));
    if way.len() < 3 {
        for name in itemlist::inner_names(zip) {
            if let Some(mut jar) = itemlist::inner(zip, &name) {
                let way: Vec<String> = way.iter().cloned().chain([name]).collect();
                spaces(&mut jar, &way, found);
            }
        }
    }
}

impl Default for Pictures {
    fn default() -> Self {
        Self {
            turns: tokio::sync::Semaphore::new(3),
            known: Mutex::default(),
            drawn: Mutex::default(),
        }
    }
}

impl Pictures {
    fn spaces(&self, jar: &Jar) -> Arc<Spaces> {
        let known = || self.known.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(found) = known().get(jar) {
            return found.clone();
        }
        let read = || {
            let mut found = Vec::new();
            if let Ok(mut zip) = itemlist::open(&jar.path) {
                spaces(&mut zip, &[], &mut found);
            }
            found
        };
        let found = Arc::new(std::panic::catch_unwind(read).unwrap_or_default());
        let mut known = known();
        known.retain(|old, _| old.path != jar.path);
        known.insert(jar.clone(), found.clone());
        found
    }

    /// Her ad alanının dosyaları nerede?
    pub fn places(&self, jars: &[Jar], vanilla: Option<&Path>) -> HashMap<String, Vec<Place>> {
        let mut places: HashMap<String, Vec<Place>> = HashMap::new();
        for jar in jars {
            for (name, way) in self.spaces(jar).iter() {
                let place = (jar.path.clone(), way.clone());
                places.entry(name.clone()).or_default().push(place);
            }
        }
        if let Some(vanilla) = vanilla {
            places.insert("minecraft".into(), vec![(vanilla.into(), Vec::new())]);
        }
        places
    }

    /// `jars`: aynı sunucunun modları. `vanilla`: oyunun kendi dosyaları.
    fn draw(&self, id: &str, jars: &[Jar], vanilla: Option<&Path>) -> Option<Vec<u8>> {
        let space = id.split_once(':')?.0;
        let mut own = None;
        for jar in jars {
            for (name, _) in self.spaces(jar).iter() {
                if name == space && own.is_none() {
                    own = Some(jar.clone());
                }
            }
        }
        let key = (own?, id.to_owned());
        let drawn = || self.drawn.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(png) = drawn().get(&key) {
            return png.clone();
        }
        let places = self.places(jars, vanilla);
        let draw = || {
            let mut files = Files::new(places);
            picture(&mut files, id)
        };
        let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(draw));
        let png = made.ok().flatten().and_then(|(image, _)| {
            let image = large(image);
            let mut png = std::io::Cursor::new(Vec::new());
            image.write_to(&mut png, image::ImageFormat::Png).ok()?;
            Some(png.into_inner())
        });
        let mut drawn = drawn();
        if drawn.len() >= MOST {
            drawn.clear();
        }
        drawn.insert(key, png.clone());
        png
    }
}

pub struct Files {
    places: HashMap<String, Vec<Place>>,
    open: HashMap<Place, Option<Zip>>,
    /// Aynı doku ve kalıp birçok eşyada geçer.
    seen: HashMap<String, Option<Seen>>,
}

#[derive(Clone)]
enum Seen {
    Json(Arc<Value>),
    Picture(Arc<RgbaImage>),
}

impl Files {
    pub fn new(places: HashMap<String, Vec<Place>>) -> Self {
        Self {
            seen: HashMap::new(),
            places,
            open: HashMap::new(),
        }
    }

    /// `folder`: `models`, `textures` ya da `items`.
    fn read(&mut self, folder: &str, id: &str, end: &str) -> Option<Vec<u8>> {
        let (space, path) = id.split_once(':').unwrap_or(("minecraft", id));
        let name = format!("assets/{space}/{folder}/{path}{end}");
        for place in self.places.get(space)?.clone() {
            let zip = self.open.entry(place).or_insert_with_key(|(jar, way)| {
                let mut zip = itemlist::open(jar).ok()?;
                for name in way {
                    zip = itemlist::inner(&mut zip, name)?;
                }
                Some(zip)
            });
            let found = zip
                .as_mut()
                .and_then(|zip| itemlist::bytes(zip, &name, LARGEST));
            if found.is_some() {
                return found;
            }
        }
        None
    }

    fn once(&mut self, name: String, read: impl FnOnce(&mut Self) -> Option<Seen>) -> Option<Seen> {
        if let Some(seen) = self.seen.get(&name) {
            return seen.clone();
        }
        let found = read(self);
        // Dev mod paketlerinde bellek dolmasın.
        if self.seen.len() > 4000 {
            self.seen.clear();
        }
        self.seen.insert(name, found.clone());
        found
    }

    fn json(&mut self, folder: &str, id: &str) -> Option<Arc<Value>> {
        let seen = self.once(format!("{folder} {id}"), |files| {
            let text = files.read(folder, id, ".json")?;
            Some(Seen::Json(Arc::new(serde_json::from_slice(&text).ok()?)))
        });
        match seen? {
            Seen::Json(json) => Some(json),
            Seen::Picture(_) => None,
        }
    }

    fn texture(&mut self, id: &str) -> Option<Arc<RgbaImage>> {
        let seen = self.once(format!("doku {id}"), |files| {
            Some(Seen::Picture(Arc::new(files.read_texture(id)?)))
        });
        match seen? {
            Seen::Picture(image) => Some(image),
            Seen::Json(_) => None,
        }
    }

    /// Hareketli dokunun ilk karesi.
    fn read_texture(&mut self, id: &str) -> Option<RgbaImage> {
        let bytes = self.read("textures", id, ".png")?;
        let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes));
        reader.set_format(image::ImageFormat::Png);
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(WIDEST);
        limits.max_image_height = Some(WIDEST * 32);
        limits.max_alloc = Some(64 << 20);
        reader.limits(limits);
        let image = reader.decode().ok()?.into_rgba8();
        let (width, height) = image.dimensions();
        let first = height > width && height.is_multiple_of(width);
        Some(if first {
            imageops::crop_imm(&image, 0, 0, width, width).to_image()
        } else {
            image
        })
    }
}

/// `items/*.json` içindeki ilk çizilebilir model ve renkleri.
fn chosen(node: &Value, deep: usize) -> Option<(String, Vec<Value>)> {
    if deep > LONGEST_CHAIN {
        return None;
    }
    let kind = node.get("type").and_then(Value::as_str).unwrap_or_default();
    let next = |node: Option<&Value>| chosen(node?, deep + 1);
    let first = |key: &str| node.get(key).and_then(|list| list.get(0));
    match kind.strip_prefix("minecraft:").unwrap_or(kind) {
        "model" => {
            let tints = node.get("tints").and_then(Value::as_array);
            let model = node.get("model")?.as_str()?.to_owned();
            Some((model, tints.cloned().unwrap_or_default()))
        }
        "condition" => next(node.get("on_false")).or_else(|| next(node.get("on_true"))),
        "select" => next(node.get("fallback"))
            .or_else(|| next(first("cases").and_then(|case| case.get("model")))),
        "range_dispatch" => next(node.get("fallback"))
            .or_else(|| next(first("entries").and_then(|entry| entry.get("model")))),
        "composite" => next(first("models")),
        "special" => Some((node.get("base")?.as_str()?.to_owned(), Vec::new())),
        _ => {
            let model = node.get("model")?;
            match model.as_str() {
                Some(model) => Some((model.to_owned(), Vec::new())),
                None => chosen(model, deep + 1),
            }
        }
    }
}

/// Üst modelleriyle birleştirilmiş model.
#[derive(Default)]
struct Model {
    textures: HashMap<String, String>,
    elements: Option<Vec<Value>>,
    /// Envanterdeki duruşu.
    gui: Option<Value>,
}

impl Model {
    fn read(files: &mut Files, name: &str) -> Option<Self> {
        let mut model = Self::default();
        let mut next = Some(name.to_owned());
        for step in 0..LONGEST_CHAIN {
            let Some(name) = next.take() else { break };
            let Some(json) = files.json("models", &name) else {
                // Oyunun içindeki `builtin/generated` ya da eksik dosya.
                if step == 0 {
                    return None;
                }
                break;
            };
            let textures = json.get("textures").and_then(Value::as_object);
            for (key, value) in textures.into_iter().flatten() {
                let sprite = value.as_str().or_else(|| value.get("sprite")?.as_str());
                if let Some(sprite) = sprite {
                    let slot = model.textures.entry(key.clone());
                    slot.or_insert_with(|| sprite.to_owned());
                }
            }
            if model.elements.is_none() {
                model.elements = json.get("elements").and_then(Value::as_array).cloned();
            }
            if model.gui.is_none() {
                model.gui = json.get("display").and_then(|d| d.get("gui")).cloned();
            }
            next = json.get("parent").and_then(Value::as_str).map(Into::into);
        }
        Some(model)
    }

    /// `#side` → `mod:block/taş`
    fn texture<'a>(&'a self, name: &'a str) -> Option<&'a str> {
        let mut name = name;
        for _ in 0..LONGEST_CHAIN {
            let Some(key) = name.strip_prefix('#') else {
                return Some(name);
            };
            name = self.textures.get(key)?;
        }
        None
    }
}

/// 1.21.4'ten önce renkler dosyada yazmaz; oyunun kodundaki varsayılanlar.
fn old_tints(name: &str) -> Vec<Value> {
    let color = match name {
        "grass_block" | "grass" | "short_grass" | "tall_grass" | "fern" | "large_fern" => 0x7C_BD6B,
        "lily_pad" => 0x71_C35C,
        "birch_leaves" => 0x80_A755,
        "spruce_leaves" => 0x61_9961,
        // Renkli dokular boyanmaz; modellerinde renk yeri de yoktur.
        _ if name == "vine" || name.ends_with("_leaves") => 0x48_B518,
        _ if name.starts_with("leather_") => 0xA0_6540,
        _ if name.ends_with("potion") => 0x38_5DC6,
        _ => return Vec::new(),
    };
    vec![serde_json::json!({"type": "constant", "value": color})]
}

fn tint(tints: &[Value], index: usize) -> [f32; 3] {
    let Some(tint) = tints.get(index) else {
        return [1.0; 3];
    };
    let kind = tint.get("type").and_then(Value::as_str).unwrap_or_default();
    let number = |key: &str| tint.get(key).and_then(Value::as_i64);
    // Çim ve yaprak oyunun kendi varsayılan rengiyle.
    let rgb = match kind.strip_prefix("minecraft:").unwrap_or(kind) {
        "constant" => number("value"),
        "grass" => Some(0x7C_BD6B),
        _ => number("default"),
    };
    let rgb = rgb.unwrap_or(0xFF_FFFF);
    [16, 8, 0].map(|shift| (rgb >> shift & 255) as f32 / 255.0)
}

fn colored(pixel: [u8; 4], by: [f32; 3]) -> [u8; 4] {
    let [r, g, b, a] = pixel;
    let part = |value: u8, by: f32| (f32::from(value) * by).round() as u8;
    [part(r, by[0]), part(g, by[1]), part(b, by[2]), a]
}

/// Küçük doku büyürken piksel piksel kalır.
fn large(image: RgbaImage) -> RgbaImage {
    let (width, height) = image.dimensions();
    if width == height && width < SIZE {
        return imageops::resize(&image, SIZE, SIZE, imageops::FilterType::Nearest);
    }
    image
}

/// Kendi boyunda. `false`: oyundaki gibi değil, eldeki dokusudur.
pub fn picture(files: &mut Files, id: &str) -> Option<(RgbaImage, bool)> {
    let (space, path) = id.split_once(':')?;
    let defined = files.json("items", id);
    // 1.21.4'ten önce çağırma yumurtalarının iki rengi oyunun kodundadır.
    let special = defined
        .as_deref()
        .map_or(path.ends_with("_spawn_egg"), is_special);
    let defined = defined.and_then(|json| chosen(json.get("model")?, 0));
    let (name, tints) =
        defined.unwrap_or_else(|| (format!("{space}:item/{path}"), old_tints(path)));
    let Some(model) = Model::read(files, &name) else {
        // Modele bağlı olmayan eşya: aynı adlı dokusu varsa o.
        return ["item", "block"].iter().find_map(|kind| {
            let image = files.texture(&format!("{space}:{kind}/{path}"))?;
            Some((RgbaImage::clone(&image), false))
        });
    };
    if let Some(elements) = &model.elements {
        let drawn = solid(files, &model, elements, &tints);
        if let Some(drawn) = drawn {
            return Some((drawn, !special));
        }
    }
    let mut out: Option<RgbaImage> = None;
    for layer in 0..8 {
        let name = format!("#layer{layer}");
        let Some(texture) = model.texture(&name) else {
            break;
        };
        let Some(image) = files.texture(texture) else {
            continue;
        };
        let mut image = RgbaImage::clone(&image);
        let by = tint(&tints, layer);
        for pixel in image.pixels_mut() {
            pixel.0 = colored(pixel.0, by);
        }
        match &mut out {
            Some(out) if out.dimensions() == image.dimensions() => {
                imageops::overlay(out, &image, 0, 0);
            }
            Some(_) => {}
            None => out = Some(image),
        }
    }
    if let Some(out) = out {
        return Some((out, !special));
    }
    // Kendi yükleyicisi olan model: elde bir dokusu varsa o.
    let named = ["#particle", "#all", "#0", "#texture"];
    let texture = named.iter().find_map(|name| model.texture(name))?;
    Some((RgbaImage::clone(&*files.texture(texture)?), false))
}

/// Biçimi dosyada değil oyunun kodunda: sandık, yatak, kafa.
fn is_special(node: &Value) -> bool {
    match node {
        Value::Object(map) => {
            let kind = map.get("type").and_then(Value::as_str);
            kind.is_some_and(|kind| kind.ends_with("special")) || map.values().any(is_special)
        }
        Value::Array(list) => list.iter().any(is_special),
        _ => false,
    }
}

type Point = [f32; 3];

fn numbers3(value: Option<&Value>) -> Option<Point> {
    let list = value?.as_array()?;
    let at = |i: usize| list.get(i)?.as_f64().map(|n| n as f32);
    Some([at(0)?, at(1)?, at(2)?])
}

/// `axis` çevresinde sağ el kuralıyla döndürür.
fn turn(p: Point, axis: usize, degrees: f32) -> Point {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let (a, b) = ((axis + 1) % 3, (axis + 2) % 3);
    let mut out = p;
    out[a] = p[a] * cos - p[b] * sin;
    out[b] = p[a] * sin + p[b] * cos;
    out
}

/// Yüzün köşeleri, dokunun sol üstünden saat yönünün tersine: sol üst, sol alt, sağ alt, sağ üst.
fn face(
    name: &str,
    [x0, y0, z0]: Point,
    [x1, y1, z1]: Point,
) -> Option<([Point; 4], [f32; 4], f32)> {
    Some(match name {
        "north" => (
            [[x1, y1, z0], [x1, y0, z0], [x0, y0, z0], [x0, y1, z0]],
            [16.0 - x1, 16.0 - y1, 16.0 - x0, 16.0 - y0],
            0.8,
        ),
        "south" => (
            [[x0, y1, z1], [x0, y0, z1], [x1, y0, z1], [x1, y1, z1]],
            [x0, 16.0 - y1, x1, 16.0 - y0],
            0.8,
        ),
        "west" => (
            [[x0, y1, z0], [x0, y0, z0], [x0, y0, z1], [x0, y1, z1]],
            [z0, 16.0 - y1, z1, 16.0 - y0],
            0.6,
        ),
        "east" => (
            [[x1, y1, z1], [x1, y0, z1], [x1, y0, z0], [x1, y1, z0]],
            [16.0 - z1, 16.0 - y1, 16.0 - z0, 16.0 - y0],
            0.6,
        ),
        "up" => (
            [[x0, y1, z0], [x0, y1, z1], [x1, y1, z1], [x1, y1, z0]],
            [x0, z0, x1, z1],
            1.0,
        ),
        "down" => (
            [[x0, y0, z1], [x0, y0, z0], [x1, y0, z0], [x1, y0, z1]],
            [x0, 16.0 - z1, x1, 16.0 - z0],
            0.5,
        ),
        _ => return None,
    })
}

struct Canvas {
    image: RgbaImage,
    depth: Vec<f32>,
}

impl Canvas {
    /// Köşe: x sağa, y aşağı (piksel), z bakana doğru; doku yeri 0..=1.
    fn triangle(&mut self, at: [(Point, [f32; 2]); 3], texture: &RgbaImage, by: [f32; 3]) {
        let [(a, ta), (b, tb), (c, tc)] = at;
        let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
        if area.abs() < 1e-3 {
            return;
        }
        let side = self.image.width();
        let range = |i: usize| {
            let low = a[i].min(b[i]).min(c[i]).floor().max(0.0) as u32;
            let high = a[i].max(b[i]).max(c[i]).ceil().clamp(0.0, side as f32) as u32;
            low..high
        };
        let (width, height) = texture.dimensions();
        for y in range(1) {
            for x in range(0) {
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                let part = |p: Point, q: Point| {
                    ((q[0] - p[0]) * (py - p[1]) - (q[1] - p[1]) * (px - p[0])) / area
                };
                let (wa, wb, wc) = (part(b, c), part(c, a), part(a, b));
                if wa < 0.0 || wb < 0.0 || wc < 0.0 {
                    continue;
                }
                let depth = wa * a[2] + wb * b[2] + wc * c[2];
                let slot = (y * side + x) as usize;
                if depth <= self.depth[slot] {
                    continue;
                }
                let spot = |i: usize, size: u32| {
                    let at = wa * ta[i] + wb * tb[i] + wc * tc[i];
                    ((at * size as f32).max(0.0) as u32).min(size - 1)
                };
                let pixel = texture.get_pixel(spot(0, width), spot(1, height)).0;
                if pixel[3] < 26 {
                    continue;
                }
                self.depth[slot] = depth;
                self.image.put_pixel(x, y, image::Rgba(colored(pixel, by)));
            }
        }
    }
}

/// `None`: hiçbir yüzünün dokusu yok.
fn solid(
    files: &mut Files,
    model: &Model,
    elements: &[Value],
    tints: &[Value],
) -> Option<RgbaImage> {
    let gui = model.gui.as_ref();
    let field = |key: &str| gui.and_then(|gui| numbers3(gui.get(key)));
    // Duruşu yazmayan blok da köşeden görünsün.
    let angles = field("rotation").unwrap_or(if gui.is_some() {
        [0.0; 3]
    } else {
        [30.0, 225.0, 0.0]
    });
    let scale = field("scale").unwrap_or(if gui.is_some() { [1.0; 3] } else { [0.625; 3] });
    let shift = field("translation").unwrap_or_default();
    let side = SIZE * FINE;
    let place = |p: Point| -> Point {
        let mut p: Point = std::array::from_fn(|i| (p[i] - 8.0) / 16.0 * scale[i]);
        for axis in [2, 1, 0] {
            p = turn(p, axis, angles[axis]);
        }
        let at = |i: usize| p[i] + shift[i] / 16.0;
        [
            (at(0) + 0.5) * side as f32,
            (0.5 - at(1)) * side as f32,
            at(2),
        ]
    };
    let mut canvas = Canvas {
        image: RgbaImage::new(side, side),
        depth: vec![f32::MIN; (side * side) as usize],
    };
    let mut textures: HashMap<String, Option<Arc<RgbaImage>>> = HashMap::new();
    let mut drawn = false;
    for element in elements.iter().take(2000) {
        let (Some(from), Some(to)) = (numbers3(element.get("from")), numbers3(element.get("to")))
        else {
            continue;
        };
        let rotation = element.get("rotation");
        let bend = rotation.and_then(|r| {
            let axis = ["x", "y", "z"]
                .iter()
                .position(|a| r.get("axis").is_some_and(|x| x == a))?;
            let origin = numbers3(r.get("origin")).unwrap_or([8.0; 3]);
            Some((axis, r.get("angle")?.as_f64()? as f32, origin))
        });
        let faces = element.get("faces").and_then(Value::as_object);
        for (name, about) in faces.into_iter().flatten() {
            let Some((corners, natural, shade)) = face(name, from, to) else {
                continue;
            };
            let texture = about.get("texture").and_then(Value::as_str);
            // Eski biçim `#`siz de yazar.
            let Some(texture) = texture.and_then(|t| {
                let plain = model.textures.contains_key(t).then(|| format!("#{t}"));
                model
                    .texture(plain.as_deref().unwrap_or(t))
                    .map(str::to_owned)
            }) else {
                continue;
            };
            let image = textures
                .entry(texture)
                .or_insert_with_key(|name| files.texture(name));
            let Some(image) = image else { continue };
            let uv = about.get("uv").and_then(Value::as_array).and_then(|list| {
                let at = |i: usize| list.get(i)?.as_f64().map(|n| n as f32);
                Some([at(0)?, at(1)?, at(2)?, at(3)?])
            });
            let [u0, v0, u1, v1] = uv.unwrap_or(natural).map(|n| n / 16.0);
            let spots = [[u0, v0], [u0, v1], [u1, v1], [u1, v0]];
            let turned = about.get("rotation").and_then(Value::as_u64).unwrap_or(0) / 90;
            let index = about.get("tintindex").and_then(Value::as_u64);
            let color = index.map_or([1.0; 3], |i| tint(tints, i as usize));
            let by = color.map(|part| part * shade);
            let at = |i: usize| {
                let mut p = corners[i];
                if let Some((axis, angle, origin)) = bend {
                    let moved = std::array::from_fn(|i| p[i] - origin[i]);
                    let moved = turn(moved, axis, angle);
                    p = std::array::from_fn(|i| moved[i] + origin[i]);
                }
                (place(p), spots[(i + turned as usize) % 4])
            };
            canvas.triangle([at(0), at(1), at(2)], image, by);
            canvas.triangle([at(0), at(2), at(3)], image, by);
            drawn = true;
        }
    }
    let small = || imageops::resize(&canvas.image, SIZE, SIZE, imageops::FilterType::Triangle);
    drawn.then(small)
}

impl Service {
    /// `create:cogwheel` gibi bir mod eşyasının simgesi.
    pub(crate) async fn mod_icon(&self, id: &str) -> Option<Vec<u8>> {
        if !itemlist::valid_id(id) {
            return None;
        }
        let servers: Vec<_> = (self.all().into_iter())
            .filter_map(|i| Some((i.folder().to_owned(), i.version()?)))
            .map(|(folder, version)| (folder, self.item_shelf().models(&version)))
            .collect();
        let (id, pictures) = (id.to_owned(), self.item_pictures());
        let _turn = pictures.turns.acquire().await.ok()?;
        let own = pictures.clone();
        let look = move || {
            servers.iter().find_map(|(folder, vanilla)| {
                let jars = crate::modtex::jars(folder);
                own.draw(&id, &jars, vanilla.as_deref())
            })
        };
        tokio::task::spawn_blocking(look).await.ok().flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_drawable_model_is_chosen() {
        let node = serde_json::json!({"type": "minecraft:condition",
            "on_false": {"type": "select", "cases": [{"model": {"type": "minecraft:model",
                "model": "a:item/b", "tints": [{"type": "minecraft:constant", "value": 0xFF0000}]}}]},
            "on_true": {"type": "model", "model": "a:item/c"}});
        let (name, tints) = chosen(&node, 0).unwrap();
        assert_eq!(name, "a:item/b");
        assert_eq!(tint(&tints, 0), [1.0, 0.0, 0.0]);
        assert_eq!(tint(&tints, 1), [1.0; 3]);
        // Kendini içeren bozuk dosya sonsuza dek okunmaz.
        let mut deep = serde_json::json!({});
        for _ in 0..100 {
            deep = serde_json::json!({"type": "composite", "models": [deep]});
        }
        assert_eq!(chosen(&deep, 0), None);
    }

    #[test]
    fn a_turned_cube_shows_three_sides() {
        // Üst, güney ve doğu ayrı renkte: envanter duruşunda üçü de görünür.
        let place = std::env::temp_dir().join(format!("slice-simge-{}", std::process::id()));
        std::fs::create_dir_all(&place).unwrap();
        let place = crate::files::Temporary(place);
        let jar = place.0.join("a.jar");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&jar).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        let side = |name: &str| {
            (
                name.to_owned(),
                serde_json::json!({"texture": format!("#{name}")}),
            )
        };
        let names = ["up", "down", "north", "south", "west", "east"];
        let faces: serde_json::Map<String, Value> = names.iter().map(|name| side(name)).collect();
        let textures: serde_json::Map<String, Value> = (names.iter())
            .map(|name| ((*name).to_owned(), format!("a:block/{name}").into()))
            .collect();
        let model = serde_json::json!({"textures": textures,
            "elements": [{"from": [0, 0, 0], "to": [16, 16, 16], "faces": faces}]});
        use std::io::Write;
        zip.start_file("assets/a/models/item/kup.json", options)
            .unwrap();
        zip.write_all(model.to_string().as_bytes()).unwrap();
        for (i, name) in names.iter().enumerate() {
            let mut png = std::io::Cursor::new(Vec::new());
            let color = image::Rgba([(i as u8 + 1) * 40, 0, 0, 255]);
            RgbaImage::from_pixel(16, 16, color)
                .write_to(&mut png, image::ImageFormat::Png)
                .unwrap();
            zip.start_file(format!("assets/a/textures/block/{name}.png"), options)
                .unwrap();
            zip.write_all(png.get_ref()).unwrap();
        }
        zip.finish().unwrap();
        let mut files = Files::new(HashMap::from([("a".into(), vec![(jar, Vec::new())])]));
        let (icon, exact) = picture(&mut files, "a:kup").unwrap();
        assert!(exact);
        assert_eq!(icon.dimensions(), (SIZE, SIZE));
        let red = |x, y| icon.get_pixel(x, y).0[0];
        assert_eq!(red(32, 16), 40, "üst");
        assert_eq!(icon.get_pixel(1, 1).0[3], 0, "köşe boş");
        // Kuzey 3 × 40 × 0,8; doğu 6 × 40 × 0,6.
        let mut sides = [red(18, 40), red(46, 40)];
        sides.sort();
        assert_eq!(sides, [96, 144]);
    }
}
