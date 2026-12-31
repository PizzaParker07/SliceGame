//! Chunk NBT'sinden kuşbakışı görünen yüzey: her sütunda ne var, kaç blok yüksekte.
//!
//! Biçim chunk'ın kendisinden anlaşılır; güncellenmiş dünyada eski ve yeni chunk yan yana olabilir:
//! - 1.2 – 1.12: palet yok; `Blocks`, `Add` ve `Data` dizilerinde sayısal kimlik (bkz. `numbers`).
//! - 1.13 – 1.15: her şey `Level` içinde; palet dizinleri bir kelimeden ötekine taşar.
//! - 1.16 – 1.17: yine `Level`, dizinler taşmaz. Biyomlar chunk'ta tek bir sayı dizisidir.
//! - 1.18: `Level` kalktı; bölümler `sections`, biyomlar bölüm içinde palet.
//! - 26.3: palet alanları `Name`/`Properties` → `id`/`properties`; varsayılan durum düz metin
//!   ya da boş adlı tek alan olabilir.
//! - 26.4: `Status` → `status`; biyomlar 4×4×4 hücre yerine blok başına.

use std::collections::HashMap;

use slice_proto::World;

use crate::biomes;
use crate::blocks::{self, AIR, Layer, Props, Style};
use crate::nbt::{BYTES, Broken, COMPOUND, INT, INTS, LIST, LONGS, Reader, Result, STRING};
use crate::numbers::{self, Registry};
use crate::overlay::{self, Same};

/// Bir bölümde 4096 blok var; palet bundan uzun olamaz.
const MAX_PALETTE: usize = 4096;
const MAX_SECTIONS: usize = 512;
/// Nether tavanının altından başlanır (tavan 127'de).
const NETHER_TOP: i32 = 127;
/// Bu kadar yüksek bir boşluk, içinde gezilen mağara sayılır.
const ROOM: i32 = 8;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Column {
    /// `Layer::Air` ise zemin yok (End boşluğu ya da dipsiz su).
    pub ground: Style,
    /// Zeminin üstündeki ince şey; yoksa `Layer::Air`.
    pub over: Style,
    /// `Surface::looks` içindeki yerleri; özgün doku bunlardan bulunur.
    pub ground_look: u32,
    pub over_look: u32,
    /// Görünen yüzeyin yüksekliği (suyun üstü dahil).
    pub height: i16,
    /// Su derinliği; 0 ise su yok.
    pub depth: u8,
    pub biome: u8,
    /// Nether'da boşluğu olmayan, tamamen kaya sütun.
    pub buried: bool,
}

const EMPTY: Column = Column {
    ground: AIR,
    over: AIR,
    ground_look: NO_LOOK,
    over_look: NO_LOOK,
    height: 0,
    depth: 0,
    biome: u8::MAX,
    buried: false,
};

impl Column {
    pub fn is_void(&self) -> bool {
        self.ground.layer == Layer::Air && self.depth == 0 && self.over.layer == Layer::Air
    }
}

#[derive(Debug, PartialEq)]
pub struct Surface {
    /// `z * 16 + x`
    pub columns: Box<[Column; 256]>,
    /// Görünen blok durumları: "minecraft:oak_stairs[facing=east,half=bottom]".
    pub looks: Vec<String>,
}

/// Paletteki blok durumu.
#[derive(Clone, Copy, Default)]
pub struct Block<'a> {
    pub name: &'a str,
    props: Props,
    /// Özelliklerin NBT'si; 3B biçim hepsine bakar.
    raw: &'a [u8],
    /// Sayısal kimlikten çevrilmişse özellikleri; `raw` boştur.
    listed: &'a [(String, String)],
    numeric: bool,
}

/// Aynı blok durumunu tanımak için.
pub type Key<'a> = (&'a str, &'a [u8], *const (String, String));

impl<'a> Block<'a> {
    pub fn key(&self) -> Key<'a> {
        (self.name, self.raw, self.listed.as_ptr())
    }

    pub fn from_state(state: &'a numbers::State) -> Self {
        let mut block = Self {
            name: &state.name,
            listed: &state.props,
            ..Self::default()
        };
        for (key, value) in &state.props {
            block.props.set(key, value);
        }
        block
    }

    /// Eski dünyalarda çit ve cam levhanın bağlantısı kayıtlı değildir; komşudan bulunur.
    pub fn is_numeric(&self) -> bool {
        self.numeric
    }

    fn from_number(id: u16, data: u8, other: u8, registry: &'a Registry) -> Self {
        let mut block = Self {
            numeric: true,
            ..Self::default()
        };
        match numbers::vanilla(id, data, other) {
            Some(state) => {
                (block.name, block.listed) = (&state.name, &state.props);
                for (key, value) in &state.props {
                    block.props.set(key, value);
                }
            }
            None => block.name = registry.name(id),
        }
        block
    }

    /// Görünüşü etkilemeyen özellikler olmadan tek satır.
    fn look(&self) -> String {
        const UNSEEN: [&str; 12] = [
            "distance",
            "persistent",
            "stage",
            "waterlogged",
            "powered",
            "occupied",
            "instrument",
            "note",
            "triggered",
            "enabled",
            "power",
            "honey_level",
        ];
        let mut text = self.name.to_owned();
        let mut start = '[';
        for (key, value) in self.properties() {
            if !UNSEEN.contains(&key) {
                text.push(start);
                text.extend([key, "=", value]);
                start = ',';
            }
        }
        if start == ',' {
            text.push(']');
        }
        text
    }

    pub fn properties(&self) -> Vec<(&'a str, &'a str)> {
        let listed = self.listed.iter().map(|(k, v)| (k.as_str(), v.as_str()));
        let mut found: Vec<_> = listed.collect();
        if !self.raw.is_empty() {
            // Bir kez okunmuştu, bozuk olamaz.
            let _ = Reader::at(self.raw).compound(|r, tag, key| {
                if tag == STRING {
                    found.push((key, r.string()?));
                    Ok(())
                } else {
                    r.skip(tag)
                }
            });
        }
        found
    }
}

#[derive(Default)]
struct Paletted<'a, T> {
    palette: Vec<T>,
    data: &'a [[u8; 8]],
    /// 1.18 öncesi: 1.13 – 1.15'in taşan dizinleri de olabilir.
    old: bool,
    /// Sayısal kimlikten açılmış dizinler; doluysa `data` boştur.
    flat: Vec<u16>,
}

#[derive(Clone, Copy)]
struct Layout {
    bits: usize,
    cells: usize,
    /// Dizinler kelime sınırını aşar.
    spanning: bool,
}

impl<T> Paletted<'_, T> {
    /// Dizinlerin bit genişliği ve kaç hücre olduğu; hücre sayısı `sizes` içinden, uzunluğa bakılarak.
    fn layout(&self, least: usize, sizes: &[usize]) -> Result<Layout> {
        if !self.flat.is_empty() {
            return Ok(Layout {
                bits: 16,
                cells: self.flat.len(),
                spanning: false,
            });
        }
        let count = self.palette.len();
        let bits = (count.max(1) - 1).checked_ilog2().map_or(0, |b| b + 1) as usize;
        for bits in bits.max(least)..=16 {
            for &cells in sizes {
                // Taşan ve taşmayan düzenin uzunluğu yalnızca aynı düzene denk geldiklerinde eşittir.
                let spanning = self.old && self.data.len() == cells * bits / 64;
                if spanning || self.data.len() == cells.div_ceil(64 / bits) {
                    return Ok(Layout {
                        bits,
                        cells,
                        spanning,
                    });
                }
            }
        }
        Err(Broken)
    }

    fn index(&self, layout: Layout, cell: usize) -> Result<usize> {
        if !self.flat.is_empty() {
            return self.flat.get(cell).map(|i| *i as usize).ok_or(Broken);
        }
        let bits = layout.bits;
        let word = |at: usize| {
            self.data
                .get(at)
                .map(|w| u64::from_be_bytes(*w))
                .ok_or(Broken)
        };
        let (at, shift) = if layout.spanning {
            (cell * bits / 64, cell * bits % 64)
        } else {
            let per = 64 / bits;
            (cell / per, cell % per * bits)
        };
        let mut value = word(at)? >> shift;
        if shift + bits > 64 {
            value |= word(at + 1)? << (64 - shift);
        }
        let index = value as usize & ((1 << bits) - 1);
        (index < self.palette.len()).then_some(index).ok_or(Broken)
    }
}

/// Diskteki chunk'ın üstüne konacak bloklar: `(y, z * 16 + x)` → görünüş.
pub type Edits = HashMap<(i32, usize), Edit>;

#[derive(Clone, Debug, PartialEq)]
pub struct Edit {
    pub style: Style,
    /// "minecraft:oak_stairs[facing=east]"
    pub look: String,
}

/// Görünmeyen ya da hiç gösterilmeyen blok.
pub const NO_LOOK: u32 = u32::MAX;
/// Gezilirken: bu bit varsa değişiklik listesinden (`yükseklik << 8 | sütun`), yoksa dosyadan
/// (`bölüm << 12 | palet`). Ad yalnızca sonunda, görünen bloklar için okunur.
const EDITED: u32 = 1 << 31;

/// Gezilirken görülen blok: rengi ve blok durumunun `looks` içindeki yeri.
#[derive(Clone, Copy)]
struct Seen {
    style: Style,
    look: u32,
}

pub struct Section<'a> {
    pub y: i32,
    blocks: Paletted<'a, Block<'a>>,
    biomes: Paletted<'a, u8>,
    /// Blok başına dört bit; yoksa boş.
    pub block_light: &'a [u8],
    pub sky_light: &'a [u8],
}

impl<'a> Section<'a> {
    pub fn palette(&self) -> &[Block<'a>] {
        &self.blocks.palette
    }

    /// Her hücre (`y * 256 + z * 16 + x`) için palet dizini. Palet iki öğeden kısaysa çağırma.
    pub fn each(&self, mut visit: impl FnMut(usize, usize)) -> Result<()> {
        let layout = self.blocks.layout(4, &[4096])?;
        let count = self.blocks.palette.len();
        if layout.spanning || !self.blocks.flat.is_empty() {
            for cell in 0..4096 {
                visit(cell, self.blocks.index(layout, cell)?);
            }
            return Ok(());
        }
        let (per, mask) = (64 / layout.bits, (1u64 << layout.bits) - 1);
        for (cells, word) in (0..4096).step_by(per).zip(self.blocks.data) {
            let mut word = u64::from_be_bytes(*word);
            for cell in cells..(cells + per).min(4096) {
                let index = (word & mask) as usize;
                if index >= count {
                    return Err(Broken);
                }
                visit(cell, index);
                word >>= layout.bits;
            }
        }
        Ok(())
    }

    fn biome(&self, x: usize, y: usize, z: usize) -> Result<Option<u8>> {
        if self.biomes.palette.len() < 2 {
            return Ok(self.biomes.palette.first().copied());
        }
        let layout = self.biomes.layout(1, &[64, 4096])?;
        let cell = if layout.cells == 64 {
            (y / 4) * 16 + (z / 4) * 4 + x / 4
        } else {
            y * 256 + z * 16 + x
        };
        Ok(Some(self.biomes.palette[self.biomes.index(layout, cell)?]))
    }
}

/// Ayrıştırılmış chunk. Farklı değişikliklerle birden çok yüzeyi hesaplanabilir.
pub struct Chunk<'a> {
    /// Yukarıdan aşağı.
    sections: Vec<Section<'a>>,
    /// 1.18 öncesi biyom numaraları; yenide boş.
    biomes: &'a [[u8; 4]],
    /// 1.12 ve öncesi: sütun başına bir bayt.
    byte_biomes: &'a [u8],
    world: World,
}

#[derive(Default)]
struct Raw<'a> {
    x: Option<i64>,
    z: Option<i64>,
    full: bool,
    sections: Vec<Section<'a>>,
    biomes: &'a [[u8; 4]],
    byte_biomes: &'a [u8],
    /// `Status` yoksa: sayısal kimlikli chunk'ın arazisi süslenmiş mi?
    populated: Option<bool>,
    staged: bool,
}

impl<'a> Raw<'a> {
    fn field(
        &mut self,
        r: &mut Reader<'a>,
        tag: u8,
        name: &str,
        registry: &'a Registry,
    ) -> Result<()> {
        match (name, tag) {
            ("xPos", INT) => self.x = Some(r.integer(tag)?),
            ("zPos", INT) => self.z = Some(r.integer(tag)?),
            ("Status" | "status", STRING) => {
                self.staged = true;
                let status = r.string()?;
                let status = status.strip_prefix("minecraft:").unwrap_or(status);
                // Son ikisi 1.13'ün adları.
                self.full = matches!(status, "full" | "fullchunk" | "postprocessed");
            }
            ("sections" | "Sections", LIST) => r.list(|r, tag| {
                if tag != COMPOUND || self.sections.len() >= MAX_SECTIONS {
                    return Err(Broken);
                }
                self.sections.push(section(r, registry)?);
                Ok(())
            })?,
            ("Biomes", INTS) => self.biomes = r.ints()?,
            ("Biomes", BYTES) => self.byte_biomes = r.bytes()?,
            ("TerrainPopulated", _) => self.populated = Some(r.integer(tag)? != 0),
            _ => r.skip(tag)?,
        }
        Ok(())
    }
}

/// `None`: chunk henüz tam üretilmemiş.
pub fn read<'a>(
    bytes: &'a [u8],
    at: (i32, i32),
    world: World,
    registry: &'a Registry,
) -> Result<Option<Chunk<'a>>> {
    let mut raw = Raw::default();
    Reader::root(bytes)?.compound(|r, tag, name| match (name, tag) {
        ("Level", COMPOUND) => r.compound(|r, tag, name| raw.field(r, tag, name, registry)),
        _ => raw.field(r, tag, name, registry),
    })?;
    let Raw {
        x,
        z,
        full,
        mut sections,
        biomes,
        byte_biomes,
        populated,
        staged,
    } = raw;
    // Yanlış yere yazılmış chunk haritada yalan söyler.
    if (x, z) != (Some(at.0 as i64), Some(at.1 as i64)) {
        return Err(Broken);
    }
    let numeric = !staged && sections.iter().any(|s| !s.blocks.flat.is_empty());
    if !full && !(numeric && populated != Some(false)) {
        return Ok(None);
    }
    sections.sort_by_key(|s| std::cmp::Reverse(s.y));
    Ok(Some(Chunk {
        sections,
        biomes,
        byte_biomes,
        world,
    }))
}

/// Dosyadan okunmayan, hesaplanmış bölüm; hücre sırası `y * 256 + z * 16 + x`.
pub struct Made {
    pub y: i32,
    /// Paletteki yerleri, 4096 tane.
    pub blocks: Vec<u16>,
}

impl<'a> Chunk<'a> {
    /// `biomes`: sütun başına (`z * 16 + x`) biyom; bütün yüksekliklerde geçerlidir.
    pub fn made(
        sections: Vec<Made>,
        palette: &[Block<'a>],
        biomes: &[u8; 256],
        world: World,
    ) -> Self {
        let mut sections: Vec<Section> = sections
            .into_iter()
            .map(|made| Section {
                y: made.y,
                blocks: Paletted {
                    palette: palette.to_vec(),
                    flat: made.blocks,
                    ..Paletted::default()
                },
                biomes: Paletted {
                    palette: (0..=u8::MAX).collect(),
                    flat: biomes.repeat(16).into_iter().map(u16::from).collect(),
                    ..Paletted::default()
                },
                block_light: &[],
                sky_light: &[],
            })
            .collect();
        sections.sort_by_key(|s| std::cmp::Reverse(s.y));
        Self {
            sections,
            biomes: &[],
            byte_biomes: &[],
            world,
        }
    }
}

impl Chunk<'_> {
    /// Diskteki blok `wanted` ile aynı mı? Bozuk bölüm hiçbir şeye benzemez.
    pub fn shows(&self, y: i32, column: usize, wanted: &numbers::State) -> Same {
        let section = self.sections.iter().find(|s| s.y == y >> 4);
        let blocks = section.map(|s| &s.blocks);
        let block = match blocks {
            Some(blocks) if blocks.palette.len() > 1 => {
                let cell = (y & 15) as usize * 256 + column;
                let layout = blocks.layout(4, &[4096]);
                match layout.and_then(|layout| blocks.index(layout, cell)) {
                    Ok(index) => Some(&blocks.palette[index]),
                    Err(Broken) => return Same::No,
                }
            }
            Some(blocks) => blocks.palette.first(),
            None => None,
        };
        let air = |name: &str| {
            matches!(
                name.strip_prefix("minecraft:").unwrap_or(name),
                "air" | "cave_air" | "void_air"
            )
        };
        let name = block.map_or("minecraft:air", |b| b.name);
        if air(name) || air(&wanted.name) {
            return if air(name) && air(&wanted.name) {
                Same::Yes
            } else {
                Same::No
            };
        }
        let full = |name: &str| match name.contains(':') {
            true => name.to_owned(),
            false => format!("minecraft:{name}"),
        };
        if full(name) != wanted.name {
            return Same::No;
        }
        let props = block.map(Block::properties).unwrap_or_default();
        let agrees = |(key, value): &(&str, &str)| {
            let mut own = wanted.props.iter().filter(|(k, _)| k == key);
            own.all(|(_, v)| v == value)
        };
        match props.iter().all(agrees) {
            true if props.len() == wanted.props.len() => Same::Yes,
            true => Same::Perhaps,
            false => Same::No,
        }
    }

    /// Yukarıdan aşağı.
    pub fn sections(&self) -> &[Section<'_>] {
        &self.sections
    }

    /// Bloğun biyomu; `x` ve `z` chunk içinde. Bilinmiyorsa `u8::MAX`.
    pub fn biome(&self, x: usize, y: i32, z: usize) -> u8 {
        if self.has_old_biomes() {
            return self.old_biome(x, y, z).unwrap_or(u8::MAX);
        }
        let Some(section) = self.sections.iter().find(|s| s.y <= y >> 4) else {
            return u8::MAX;
        };
        let y = if section.y < y >> 4 { 15 } else { y & 15 };
        section
            .biome(x, y as usize, z)
            .ok()
            .flatten()
            .unwrap_or(u8::MAX)
    }

    pub fn surface(&self, edits: &Edits) -> Result<Surface> {
        // Tamamen hava olan bölüm dosyada bulunmayabilir; oraya konan blok da görünsün.
        let mut layers: Vec<(i32, Option<&Section>)> =
            self.sections.iter().map(|s| (s.y, Some(s))).collect();
        for y in edits.keys().map(|(y, _)| y >> 4) {
            if i8::try_from(y).is_ok() && !layers.iter().any(|(old, _)| *old == y) {
                layers.push((y, None));
            }
        }
        layers.sort_by_key(|(y, _)| std::cmp::Reverse(*y));
        let layers = Layers { layers, edits };
        let mut columns = match self.world {
            World::Nether => under_the_roof(&layers)?,
            _ => from_the_sky(&layers)?,
        };
        let looks = name_looks(&mut columns, &layers);
        if !self.has_old_biomes() {
            add_biomes(&mut columns, &self.sections)?;
        } else {
            self.add_old_biomes(&mut columns);
        }
        Ok(Surface { columns, looks })
    }

    fn has_old_biomes(&self) -> bool {
        !self.biomes.is_empty() || !self.byte_biomes.is_empty()
    }

    fn add_old_biomes(&self, columns: &mut [Column; 256]) {
        for (i, column) in columns.iter_mut().enumerate() {
            if !column.is_void()
                && let Some(biome) = self.old_biome(i % 16, column.height as i32, i / 16)
            {
                column.biome = biome;
            }
        }
    }

    /// 1.13 – 1.14: sütun başına 256 sayı. 1.15 – 1.17: 4×4×4 hücre, 256 blok için 1024 sayı.
    fn old_biome(&self, x: usize, y: i32, z: usize) -> Option<u8> {
        if let Some(number) = self.byte_biomes.get(z * 16 + x) {
            return Some(biomes::from_number(*number as i32));
        }
        // 24 bölümlük dizi, 1.17'nin −64'ten başlayan deneme dünyalarındandır.
        let bottom = if self.biomes.len() == 1536 { -64 } else { 0 };
        let cell = if self.biomes.len() == 256 {
            z * 16 + x
        } else {
            (y - bottom).max(0) as usize / 4 * 16 + z / 4 * 4 + x / 4
        };
        let number = self.biomes.get(cell)?;
        Some(biomes::from_number(i32::from_be_bytes(*number)))
    }
}

struct Layers<'a> {
    layers: Vec<(i32, Option<&'a Section<'a>>)>,
    edits: &'a Edits,
}

fn section<'a>(r: &mut Reader<'a>, registry: &'a Registry) -> Result<Section<'a>> {
    let mut y = None;
    let mut blocks = Paletted::default();
    let mut biomes = Paletted::default();
    let (mut block_light, mut sky_light): (&[u8], &[u8]) = (&[], &[]);
    let (mut ids, mut add, mut data): (&[u8], &[u8], &[u8]) = (&[], &[], &[]);
    r.compound(|r, tag, name| {
        match (name, tag) {
            ("Y", _) => y = Some(r.integer(tag)?),
            ("Palette", LIST) => {
                blocks.palette = palette(r, state)?;
                blocks.old = true;
            }
            ("BlockStates", LONGS) => blocks.data = r.longs()?,
            ("block_states", COMPOUND) => blocks = paletted(r, state)?,
            ("Blocks", BYTES) => ids = r.bytes()?,
            ("Add", BYTES) => add = r.bytes()?,
            ("Data", BYTES) => data = r.bytes()?,
            ("BlockLight", BYTES) => block_light = r.bytes()?,
            ("SkyLight", BYTES) => sky_light = r.bytes()?,
            ("biomes", COMPOUND) => {
                biomes = paletted(r, |r, tag| match tag {
                    STRING => Ok(biomes::index(r.string()?)),
                    _ => Err(Broken),
                })?
            }
            _ => r.skip(tag)?,
        }
        Ok(())
    })?;
    if !ids.is_empty() {
        blocks = numbered(ids, add, data, registry)?;
    }
    // Y tek bayttır; daha büyüğü yüksekliği i16'dan taşırır.
    let y = i8::try_from(y.ok_or(Broken)?).map_err(|_| Broken)?;
    Ok(Section {
        y: y as i32,
        blocks,
        biomes,
        // Yanlış uzunluktaki ışık yok sayılır.
        block_light: if block_light.len() == 2048 {
            block_light
        } else {
            &[]
        },
        sky_light: if sky_light.len() == 2048 {
            sky_light
        } else {
            &[]
        },
    })
}

/// Sayısal kimlikleri palete çevirir.
fn numbered<'a>(
    ids: &[u8],
    add: &[u8],
    data: &[u8],
    registry: &'a Registry,
) -> Result<Paletted<'a, Block<'a>>> {
    let fits = |half: &[u8]| half.is_empty() || half.len() == 2048;
    if ids.len() != 4096 || !fits(add) || !fits(data) {
        return Err(Broken);
    }
    let half = |all: &[u8], cell: usize| {
        let byte = all.get(cell / 2).copied().unwrap_or(0);
        byte >> (cell % 2 * 4) & 15
    };
    let mut found = Paletted {
        flat: Vec::with_capacity(4096),
        ..Paletted::default()
    };
    let mut known: HashMap<(u16, u8, u8), u16> = HashMap::new();
    let mut last = None;
    for cell in 0..4096 {
        let id = (half(add, cell) as u16) << 8 | ids[cell] as u16;
        let value = half(data, cell);
        let other = if numbers::has_halves(id) {
            // Üst yarı altındakine, alt yarı üstündekine bakar. Bölüm sınırında öbür yarı bilinmez.
            let beside = if value & 8 != 0 {
                cell.checked_sub(256)
            } else {
                Some(cell + 256)
            };
            let same = |at: &usize| *at < 4096 && ids[*at] == ids[cell];
            beside.filter(same).map_or(0, |at| half(data, at))
        } else {
            0
        };
        let key = (id, value, other);
        let place = match last {
            Some((old, place)) if old == key => place,
            _ => *known.entry(key).or_insert_with(|| {
                found
                    .palette
                    .push(Block::from_number(id, value, other, registry));
                (found.palette.len() - 1) as u16
            }),
        };
        last = Some((key, place));
        found.flat.push(place);
    }
    Ok(found)
}

fn paletted<'a, T>(
    r: &mut Reader<'a>,
    entry: impl Fn(&mut Reader<'a>, u8) -> Result<T>,
) -> Result<Paletted<'a, T>> {
    let mut found = Paletted {
        palette: Vec::new(),
        data: &[],
        old: false,
        flat: Vec::new(),
    };
    r.compound(|r, tag, name| {
        match (name, tag) {
            ("palette", LIST) => found.palette = palette(r, &entry)?,
            ("data", LONGS) => found.data = r.longs()?,
            _ => r.skip(tag)?,
        }
        Ok(())
    })?;
    Ok(found)
}

fn palette<'a, T>(
    r: &mut Reader<'a>,
    entry: impl Fn(&mut Reader<'a>, u8) -> Result<T>,
) -> Result<Vec<T>> {
    let mut palette = Vec::new();
    r.list(|r, tag| {
        if palette.len() >= MAX_PALETTE {
            return Err(Broken);
        }
        palette.push(entry(r, tag)?);
        Ok(())
    })?;
    Ok(palette)
}

fn state<'a>(r: &mut Reader<'a>, tag: u8) -> Result<Block<'a>> {
    let mut raw: &[u8] = &[];
    let mut name = "";
    let mut props = Props::default();
    match tag {
        STRING => name = r.string()?,
        COMPOUND => r.compound(|r, tag, field| {
            match (field, tag) {
                ("Name" | "id" | "", STRING) => name = r.string()?,
                ("Properties" | "properties", COMPOUND) => {
                    let start = r.rest();
                    r.compound(|r, tag, key| {
                        if tag == STRING {
                            props.set(key, r.string()?);
                            Ok(())
                        } else {
                            r.skip(tag)
                        }
                    })?;
                    raw = &start[..start.len() - r.rest().len()];
                }
                _ => r.skip(tag)?,
            }
            Ok(())
        })?,
        _ => return Err(Broken),
    }
    Ok(Block {
        name,
        props,
        raw,
        ..Block::default()
    })
}

/// Bölümün bloklarını yukarıdan aşağı, sütun sütun gezer. `visit` `true` dönerse sütun biter.
fn descend(
    layers: &Layers,
    top: i32,
    mut visit: impl FnMut(usize, i32, Seen) -> bool,
) -> Result<()> {
    let mut open: Vec<usize> = (0..256).collect();
    for (order, (section_y, section)) in layers.layers.iter().enumerate() {
        if open.is_empty() {
            break;
        }
        // Görünüşler yalnızca gerçekten bakılan bölümler için hesaplanır.
        let palette = section.map_or(&[][..], |s| &s.blocks.palette);
        let styles: Vec<Seen> = palette
            .iter()
            .enumerate()
            .map(|(i, block)| Seen {
                style: blocks::style(block.name, block.props),
                look: (order << 12 | i) as u32,
            })
            .collect();
        let base = section_y * 16;
        let uniform = styles.first().copied().unwrap_or(Seen {
            style: AIR,
            look: NO_LOOK,
        });
        let packed = match section {
            Some(section) if styles.len() > 1 => {
                Some((&section.blocks, section.blocks.layout(4, &[4096])?))
            }
            _ => None,
        };
        let edited = layers.edits.keys().any(|(y, _)| y >> 4 == *section_y);
        for y in (0..16).rev() {
            if base + y > top {
                continue;
            }
            let mut error = false;
            open.retain(|&column| {
                let edit = if edited {
                    layers.edits.get(&(base + y, column))
                } else {
                    None
                };
                let style = match (edit, packed) {
                    (Some(edit), _) => Seen {
                        style: edit.style,
                        look: EDITED | ((base + y + 2048) as u32) << 8 | column as u32,
                    },
                    (None, None) => uniform,
                    (None, Some((blocks, layout))) => {
                        match blocks.index(layout, y as usize * 256 + column) {
                            Ok(index) => styles[index],
                            Err(Broken) => {
                                error = true;
                                return false;
                            }
                        }
                    }
                };
                !visit(column, base + y, style)
            });
            if error {
                return Err(Broken);
            }
        }
    }
    Ok(())
}

/// Sütunlarda kalan blok durumlarının adları, tekrarsız ve sıralı; sütunlar bu listeye bağlanır.
fn name_looks(columns: &mut [Column; 256], layers: &Layers) -> Vec<String> {
    let name = |look: u32| -> Option<String> {
        if look & EDITED != 0 && look != NO_LOOK {
            let at = ((look >> 8 & 0xffff) as i32 - 2048, (look & 255) as usize);
            let state = overlay::state(&layers.edits.get(&at)?.look);
            return Some(Block::from_state(&state).look());
        }
        let (_, section) = layers.layers.get((look >> 12) as usize)?;
        Some(
            (*section)?
                .blocks
                .palette
                .get((look & 0xfff) as usize)?
                .look(),
        )
    };
    let mut names: HashMap<u32, Option<String>> = HashMap::new();
    for look in columns.iter().flat_map(|c| [c.ground_look, c.over_look]) {
        names.entry(look).or_insert_with(|| name(look));
    }
    let mut kept: Vec<String> = names.values().flatten().cloned().collect();
    kept.sort_unstable();
    kept.dedup();
    let place = |name: &String| kept.binary_search(name).ok().map(|i| i as u32);
    for look in columns
        .iter_mut()
        .flat_map(|c| [&mut c.ground_look, &mut c.over_look])
    {
        *look = names[look].as_ref().and_then(place).unwrap_or(NO_LOOK);
    }
    kept
}

/// Bir sütunu yukarıdan aşağı biriktirir.
#[derive(Clone, Copy)]
struct Falling {
    column: Column,
    water: Option<i32>,
}

impl Falling {
    const START: Self = Self {
        column: EMPTY,
        water: None,
    };

    /// `true`: zemin bulundu.
    fn meet(&mut self, y: i32, Seen { style, look }: Seen) -> bool {
        match style.layer {
            Layer::Air => false,
            Layer::Over => {
                if self.water.is_none() && self.column.over.layer == Layer::Air {
                    self.column.over = style;
                    self.column.over_look = look;
                    self.column.height = y as i16;
                }
                false
            }
            Layer::Water => {
                let top = *self.water.get_or_insert(y);
                self.column.height = top as i16;
                self.column.depth = (top - y + 1).min(255) as u8;
                false
            }
            Layer::Solid => {
                self.column.ground = style;
                self.column.ground_look = look;
                if self.water.is_none() {
                    self.column.height = y as i16;
                }
                true
            }
        }
    }
}

fn boxed(columns: Vec<Column>) -> Result<Box<[Column; 256]>> {
    columns.into_boxed_slice().try_into().map_err(|_| Broken)
}

type Columns = Box<[Column; 256]>;

fn from_the_sky(layers: &Layers) -> Result<Columns> {
    let mut falling = [Falling::START; 256];
    descend(layers, i32::MAX, |i, y, seen| falling[i].meet(y, seen))?;
    boxed(falling.iter().map(|f| f.column).collect())
}

/// Tavanın altındaki ilk büyük boşluğun zemini; yoksa en büyük boşluğunki.
fn under_the_roof(layers: &Layers) -> Result<Columns> {
    #[derive(Clone, Copy)]
    struct Search {
        falling: Falling,
        room: i32,
        best: i32,
        found: Column,
        rock: Seen,
    }
    let start = Search {
        falling: Falling::START,
        room: 0,
        best: 0,
        found: EMPTY,
        rock: Seen {
            style: AIR,
            look: NO_LOOK,
        },
    };
    let mut search = [start; 256];
    descend(layers, NETHER_TOP, |i, y, seen| {
        let s = &mut search[i];
        if !s.falling.meet(y, seen) {
            s.room += 1;
            return false;
        }
        if s.room > s.best {
            s.best = s.room;
            s.found = s.falling.column;
        }
        // Tavanın kendisi değil, altındaki kaya.
        if y < NETHER_TOP - 5 && s.rock.style.layer == Layer::Air {
            s.rock = seen;
        }
        (s.falling, s.room) = (Falling::START, 0);
        s.best >= ROOM
    })?;
    let columns = search.iter().map(|s| {
        if s.best > 0 {
            return s.found;
        }
        Column {
            ground: s.rock.style,
            ground_look: s.rock.look,
            height: 64,
            buried: true,
            ..EMPTY
        }
    });
    boxed(columns.collect())
}

fn add_biomes(columns: &mut [Column; 256], sections: &[Section]) -> Result<()> {
    for (i, column) in columns.iter_mut().enumerate() {
        if column.is_void() {
            continue;
        }
        let mut y = column.height as i32;
        // Bölüm dosyada yoksa (yukarıya konan blok) altındaki ilk bölümün biyomu.
        let Some(section) = sections.iter().find(|s| s.y <= y >> 4) else {
            continue;
        };
        if section.y < y >> 4 {
            y = 15;
        }
        if let Some(biome) = section.biome(i % 16, (y & 15) as usize, i / 16)? {
            column.biome = biome;
        }
    }
    Ok(())
}
