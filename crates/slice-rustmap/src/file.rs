//! `proceduralmap.<boy>.<tohum>.<protokol>.map` okuyucusu.
//!
//! 4 bayt sürüm, 8 bayt zaman (milisaniye), LZ4 akışı ([`crate::lz4`]), içinde protobuf. Katmanlar
//! karedir; satırlar güneyden kuzeye, sütunlar batıdan doğuya gider. Çok kanallı katmanda kanallar
//! art ardadır, burada hücre hücre dizilir.
//!
//! Ölçekler ve eksenler gerçek sunucunun `world.monuments` ve `entity.find_entity` yanıtlarıyla
//! karşılaştırıldı; bkz. `README.md`.

use std::collections::BTreeMap;
use std::fmt;
use std::io::Read;
use std::path::Path;

use crate::lz4;
use crate::wire::{Fields, Value};

/// Denenen tek sürüm.
const VERSION: u32 = 10;
/// Oyun en çok 6000 metre üretir: ~20 MB dosya, ~200 MB açılmış.
const MOST_PACKED: u64 = 256 << 20;
const MOST: usize = 512 << 20;
/// Oyunun izin verdiğinden geniş; bozuk sayı hesapları taşırmasın.
const SIZES: std::ops::RangeInclusive<u64> = 100..=20_000;
const MOST_PREFABS: usize = 1_000_000;
const MOST_NODES: usize = 1_000_000;

/// Yüksekliğin 1000 metresi 32766 adımdır, 0 adım denizin 500 metre altıdır.
const STEPS: f32 = 32_766.0;
const TALL: f32 = 1000.0;
const DEEP: f32 = -500.0;

#[derive(Debug)]
pub enum Error {
    Io(std::io::Error),
    /// Başka sürümün dosyası.
    Version(u32),
    /// Yarım, bozuk ya da harita olmayan dosya; hangi kısmı olduğu.
    Broken(&'static str),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "Rust haritası açılamadı: {error}"),
            Self::Version(version) => write!(
                f,
                "Rust haritasının sürümü tanınmıyor: {version} (beklenen {VERSION})"
            ),
            Self::Broken(part) => write!(f, "Rust haritası bozuk ya da yarım: {part}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

/// Kare katman; `[z * side + x]`, z kuzeye artar.
#[derive(Clone, Debug, PartialEq)]
pub struct Grid<T> {
    pub side: usize,
    pub cells: Vec<T>,
}

impl<T: Copy> Grid<T> {
    /// Dışarıdaki yer en yakın kenar hücresidir.
    pub fn at(&self, x: i64, z: i64) -> T {
        let clamp = |v: i64| v.clamp(0, self.side as i64 - 1) as usize;
        self.cells[clamp(z) * self.side + clamp(x)]
    }
}

/// Zemin türleri, [`MapFile::splat`] sırasıyla.
pub mod splat {
    pub const DIRT: usize = 0;
    pub const SNOW: usize = 1;
    pub const SAND: usize = 2;
    pub const ROCK: usize = 3;
    pub const GRASS: usize = 4;
    pub const FOREST: usize = 5;
    pub const STONES: usize = 6;
    pub const GRAVEL: usize = 7;
}

/// Biyomlar, [`MapFile::biome`] sırasıyla.
pub mod biome {
    pub const ARID: usize = 0;
    pub const TEMPERATE: usize = 1;
    pub const TUNDRA: usize = 2;
    pub const ARCTIC: usize = 3;
    pub const JUNGLE: usize = 4;
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Prefab {
    /// [`MapFile::categories`] içindeki yeri.
    pub category: u16,
    /// Prefab yolunun özetidir, bkz. [`prefab_id`].
    pub id: u32,
    /// Doğu, yukarı, kuzey; metre.
    pub at: [f32; 3],
    /// Derece.
    pub turn: [f32; 3],
    pub scale: [f32; 3],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    Road,
    River,
    Rail,
    Powerline,
    Other,
}

/// Yol, nehir, ray ya da elektrik hattı.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    /// Dosyadaki adı: "Road 0".
    pub name: String,
    pub kind: LineKind,
    /// Metre; yazmıyorsa 0 (elektrik hattında öyle).
    pub width: f32,
    /// Yolun önemi: 0 çevre yolu, 1 asfalt, 2 toprak yol. Büyüdükçe küçülür.
    pub rank: u32,
    pub nodes: Vec<[f32; 3]>,
}

/// Belleğe açılmış harita. Kaynağı bırakılmıştır.
pub struct MapFile {
    /// Kaydedildiği an, 1970'ten beri milisaniye.
    pub saved: u64,
    /// Kenarı, metre. Orta (0, 0)'dır.
    pub size: u32,
    /// Zemin yüksekliği, oyunun adımıyla.
    pub ground: Grid<i16>,
    /// Su yüzeyi, aynı ölçek. Deniz 0 metredir.
    pub water: Grid<i16>,
    /// Ağırlıklar toplamı 255 dolayı; sıra [`splat`].
    pub splat: Grid<[u8; 8]>,
    /// Sıra [`biome`]. Eski dört biyomlu haritada sonuncusu 0.
    pub biome: Grid<[u8; 5]>,
    /// Bitler [`crate::topology`].
    pub topology: Grid<u32>,
    pub categories: Vec<String>,
    pub prefabs: Vec<Prefab>,
    pub lines: Vec<Line>,
}

impl MapFile {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, Error> {
        let mut bytes = Vec::new();
        let file = std::fs::File::open(path)?;
        file.take(MOST_PACKED + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MOST_PACKED {
            return Err(Error::Broken("dosya fazla büyük"));
        }
        Self::read(&bytes)
    }

    pub fn read(mut bytes: &[u8]) -> Result<Self, Error> {
        let version = bytes.split_off(..4).ok_or(Error::Broken("başlık"))?;
        let version = u32::from_le_bytes(version.try_into().expect("dört bayt"));
        if version != VERSION {
            return Err(Error::Version(version));
        }
        let saved = bytes.split_off(..8).ok_or(Error::Broken("başlık"))?;
        let saved = u64::from_le_bytes(saved.try_into().expect("sekiz bayt"));
        let data = lz4::unpack(bytes, MOST).ok_or(Error::Broken("sıkıştırma"))?;
        parse(&data, saved)
    }

    /// Adımın metresi.
    pub fn metres(step: f32) -> f32 {
        step / STEPS * TALL + DEEP
    }

    /// Metrenin adımı.
    pub fn steps(metres: f32) -> f32 {
        (metres - DEEP) / TALL * STEPS
    }

    /// Zeminin yüksekliği, metre. `x` doğu, `z` kuzey.
    pub fn height(&self, x: f32, z: f32) -> f32 {
        self.sample(&self.ground, x, z)
    }

    /// Su yüzeyinin yüksekliği; zeminin altındaysa orada su yoktur.
    pub fn water_level(&self, x: f32, z: f32) -> f32 {
        self.sample(&self.water, x, z)
    }

    fn sample(&self, grid: &Grid<i16>, x: f32, z: f32) -> f32 {
        let size = self.size as f32;
        let place = |v: f32| ((v / size + 0.5) * (grid.side - 1) as f32).clamp(-1.0, 1e6);
        let (x, z) = (place(x), place(z));
        let (left, low) = (x.floor(), z.floor());
        let (a, b) = (x - left, z - low);
        let at = |dx, dz| f32::from(grid.at(left as i64 + dx, low as i64 + dz));
        let row = |dz| at(0, dz) * (1.0 - a) + at(1, dz) * a;
        Self::metres(row(0) * (1.0 - b) + row(1) * b)
    }

    /// O noktanın topoloji bitleri; dünyanın dışında kenarınkiler.
    pub fn topology_at(&self, x: f32, z: f32) -> u32 {
        let side = self.topology.side as f32;
        let place = |v: f32| ((v / self.size as f32 + 0.5) * side).floor() as i64;
        self.topology.at(place(x), place(z))
    }

    pub fn category(&self, prefab: &Prefab) -> &str {
        &self.categories[usize::from(prefab.category)]
    }
}

/// Oyunun prefab yolundan ("assets/bundled/...prefab") ürettiği kimlik: küçük harfli yolun MD5'inin
/// ilk dört baytı.
pub fn prefab_id(path: &str) -> u32 {
    let hash = crate::md5::hash(path.to_lowercase().as_bytes());
    u32::from_le_bytes([hash[0], hash[1], hash[2], hash[3]])
}

fn parse(data: &[u8], saved: u64) -> Result<MapFile, Error> {
    const LAYER: Error = Error::Broken("katman");
    let mut size = None;
    let mut layers: BTreeMap<&[u8], &[u8]> = BTreeMap::new();
    let mut categories: Vec<String> = Vec::new();
    let mut places: BTreeMap<&[u8], u16> = BTreeMap::new();
    let (mut prefabs, mut lines) = (Vec::new(), Vec::new());
    let mut nodes = 0;
    for field in Fields(data) {
        match field.ok_or(Error::Broken("veri"))? {
            (1, Value::Number(value)) => size = Some(value),
            (2, Value::Bytes(bytes)) => {
                let (name, data) = layer(bytes).ok_or(LAYER)?;
                layers.insert(name, data);
            }
            (3, Value::Bytes(bytes)) => {
                let (name, mut prefab) = prefab(bytes).ok_or(Error::Broken("prefab"))?;
                prefab.category = match places.get(name) {
                    Some(place) => *place,
                    None => {
                        let place = u16::try_from(categories.len());
                        let place = place.map_err(|_| Error::Broken("prefab türleri"))?;
                        categories.push(String::from_utf8_lossy(name).into_owned());
                        places.insert(name, place);
                        place
                    }
                };
                prefabs.push(prefab);
                if prefabs.len() > MOST_PREFABS {
                    return Err(Error::Broken("prefab sayısı"));
                }
            }
            (4, Value::Bytes(bytes)) => {
                let line = line(bytes).ok_or(Error::Broken("yol"))?;
                nodes += line.nodes.len() + 1;
                if nodes > MOST_NODES {
                    return Err(Error::Broken("yol sayısı"));
                }
                lines.push(line);
            }
            // Bilinmeyen alan sonraki sürümden olabilir.
            _ => {}
        }
    }
    let size = size
        .filter(|size| SIZES.contains(size))
        .ok_or(Error::Broken("harita boyu"))? as u32;
    let find = |name: &[u8]| layers.get(name).copied().ok_or(LAYER);
    let shorts = |name: &[u8]| {
        let numbers = find(name)?.as_chunks::<2>().0.iter();
        square(numbers.map(|b| i16::from_le_bytes(*b)).collect()).ok_or(LAYER)
    };
    let splat = channels::<8>(find(b"splat")?, 8).ok_or(LAYER)?;
    // Beşinci biyom (orman, "jungle") sonradan geldi. Ağırlık katmanlarının boyu hep aynıdır.
    let climate = find(b"biome")?;
    let biome = channels(climate, climate.len() / splat.cells.len()).ok_or(LAYER)?;
    let bits = find(b"topology")?.as_chunks::<4>().0.iter();
    Ok(MapFile {
        saved,
        size,
        ground: shorts(b"height")?,
        water: shorts(b"water")?,
        splat,
        biome,
        topology: square(bits.map(|b| u32::from_le_bytes(*b)).collect()).ok_or(LAYER)?,
        categories,
        prefabs,
        lines,
    })
}

fn square<T>(cells: Vec<T>) -> Option<Grid<T>> {
    let side = cells.len().isqrt();
    (side >= 2 && side * side == cells.len()).then_some(Grid { side, cells })
}

/// Art arda kanalları hücre hücre dizer.
fn channels<const N: usize>(data: &[u8], count: usize) -> Option<Grid<[u8; N]>> {
    if count == 0 || count > N || !data.len().is_multiple_of(count) || data.is_empty() {
        return None;
    }
    let area = data.len() / count;
    let mut cells = vec![[0; N]; area];
    for (channel, values) in data.chunks_exact(area).enumerate() {
        for (cell, value) in cells.iter_mut().zip(values) {
            cell[channel] = *value;
        }
    }
    square(cells)
}

fn layer(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    let (mut name, mut data): (&[u8], &[u8]) = (&[], &[]);
    for field in Fields(bytes) {
        match field? {
            (1, Value::Bytes(bytes)) => name = bytes,
            (2, Value::Bytes(bytes)) => data = bytes,
            _ => {}
        }
    }
    Some((name, data))
}

/// Yazılmayan bileşen 0'dır. Sonsuz ya da sayı olmayan değer bozuktur.
fn vector(bytes: &[u8]) -> Option<[f32; 3]> {
    let mut out = [0.0; 3];
    for field in Fields(bytes) {
        if let (axis @ 1..=3, Value::Float(value)) = field? {
            out[axis as usize - 1] = value;
        }
    }
    out.iter().all(|v| v.is_finite()).then_some(out)
}

fn prefab(bytes: &[u8]) -> Option<(&[u8], Prefab)> {
    let mut name: &[u8] = &[];
    let mut out = Prefab {
        category: 0,
        id: 0,
        at: [0.0; 3],
        turn: [0.0; 3],
        scale: [0.0; 3],
    };
    for field in Fields(bytes) {
        match field? {
            (1, Value::Bytes(bytes)) => name = bytes,
            (2, Value::Number(id)) => out.id = u32::try_from(id).ok()?,
            (3, Value::Bytes(bytes)) => out.at = vector(bytes)?,
            (4, Value::Bytes(bytes)) => out.turn = vector(bytes)?,
            (5, Value::Bytes(bytes)) => out.scale = vector(bytes)?,
            _ => {}
        }
    }
    Some((name, out))
}

fn line(bytes: &[u8]) -> Option<Line> {
    let mut out = Line {
        name: String::new(),
        kind: LineKind::Other,
        width: 0.0,
        rank: 0,
        nodes: Vec::new(),
    };
    for field in Fields(bytes) {
        match field? {
            (1, Value::Bytes(bytes)) => out.name = String::from_utf8_lossy(bytes).into_owned(),
            (5, Value::Float(width)) => out.width = width,
            (15, Value::Bytes(bytes)) => out.nodes.push(vector(bytes)?),
            (16, Value::Number(rank)) => out.rank = u32::try_from(rank).ok()?,
            _ => {}
        }
    }
    // Ad "Road 12" biçimindedir.
    out.kind = match out.name.split(' ').next() {
        Some("Road") => LineKind::Road,
        Some("River") => LineKind::River,
        Some("Rail") => LineKind::Rail,
        Some("Powerline") => LineKind::Powerline,
        _ => LineKind::Other,
    };
    out.width.is_finite().then_some(out)
}
