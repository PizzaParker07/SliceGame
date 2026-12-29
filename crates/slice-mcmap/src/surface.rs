//! Chunk NBT'sinden kuşbakışı görünen yüzey: her sütunda ne var, kaç blok yüksekte.
//!
//! Biçim chunk'ın kendisinden anlaşılır; güncellenmiş dünyada eski ve yeni chunk yan yana olabilir:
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
}

/// Paletteki blok durumu.
#[derive(Clone, Copy, Default)]
pub struct Block<'a> {
    pub name: &'a str,
    props: Props,
    /// Özelliklerin NBT'si; 3B biçim hepsine bakar.
    raw: &'a [u8],
}

impl<'a> Block<'a> {
    /// Aynı durumu tanımak için.
    pub fn key(&self) -> (&'a str, &'a [u8]) {
        (self.name, self.raw)
    }

    pub fn properties(&self) -> Vec<(&'a str, &'a str)> {
        let mut found = Vec::new();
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
pub type Edits = HashMap<(i32, usize), Style>;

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
        if layout.spanning {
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
    world: World,
}

#[derive(Default)]
struct Raw<'a> {
    x: Option<i64>,
    z: Option<i64>,
    full: bool,
    sections: Vec<Section<'a>>,
    biomes: &'a [[u8; 4]],
}

impl<'a> Raw<'a> {
    fn field(&mut self, r: &mut Reader<'a>, tag: u8, name: &str) -> Result<()> {
        match (name, tag) {
            ("xPos", INT) => self.x = Some(r.integer(tag)?),
            ("zPos", INT) => self.z = Some(r.integer(tag)?),
            ("Status" | "status", STRING) => {
                let status = r.string()?;
                let status = status.strip_prefix("minecraft:").unwrap_or(status);
                // Son ikisi 1.13'ün adları.
                self.full = matches!(status, "full" | "fullchunk" | "postprocessed");
            }
            ("sections" | "Sections", LIST) => r.list(|r, tag| {
                if tag != COMPOUND || self.sections.len() >= MAX_SECTIONS {
                    return Err(Broken);
                }
                self.sections.push(section(r)?);
                Ok(())
            })?,
            ("Biomes", INTS) => self.biomes = r.ints()?,
            _ => r.skip(tag)?,
        }
        Ok(())
    }
}

/// `None`: chunk henüz tam üretilmemiş.
pub fn read(bytes: &[u8], at: (i32, i32), world: World) -> Result<Option<Chunk<'_>>> {
    let mut raw = Raw::default();
    Reader::root(bytes)?.compound(|r, tag, name| match (name, tag) {
        ("Level", COMPOUND) => r.compound(|r, tag, name| raw.field(r, tag, name)),
        _ => raw.field(r, tag, name),
    })?;
    let Raw {
        x,
        z,
        full,
        mut sections,
        biomes,
    } = raw;
    // Yanlış yere yazılmış chunk haritada yalan söyler.
    if (x, z) != (Some(at.0 as i64), Some(at.1 as i64)) {
        return Err(Broken);
    }
    if !full {
        return Ok(None);
    }
    sections.sort_by_key(|s| std::cmp::Reverse(s.y));
    Ok(Some(Chunk {
        sections,
        biomes,
        world,
    }))
}

impl Chunk<'_> {
    /// Yukarıdan aşağı.
    pub fn sections(&self) -> &[Section<'_>] {
        &self.sections
    }

    /// Bloğun biyomu; `x` ve `z` chunk içinde. Bilinmiyorsa `u8::MAX`.
    pub fn biome(&self, x: usize, y: i32, z: usize) -> u8 {
        if !self.biomes.is_empty() {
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
        if self.biomes.is_empty() {
            add_biomes(&mut columns, &self.sections)?;
        } else {
            self.add_old_biomes(&mut columns);
        }
        Ok(Surface { columns })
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

fn section<'a>(r: &mut Reader<'a>) -> Result<Section<'a>> {
    let mut y = None;
    let mut blocks = Paletted::default();
    let mut biomes = Paletted::default();
    let (mut block_light, mut sky_light): (&[u8], &[u8]) = (&[], &[]);
    r.compound(|r, tag, name| {
        match (name, tag) {
            ("Y", _) => y = Some(r.integer(tag)?),
            ("Palette", LIST) => {
                blocks.palette = palette(r, state)?;
                blocks.old = true;
            }
            ("BlockStates", LONGS) => blocks.data = r.longs()?,
            ("block_states", COMPOUND) => blocks = paletted(r, state)?,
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

fn paletted<'a, T>(
    r: &mut Reader<'a>,
    entry: impl Fn(&mut Reader<'a>, u8) -> Result<T>,
) -> Result<Paletted<'a, T>> {
    let mut found = Paletted {
        palette: Vec::new(),
        data: &[],
        old: false,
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
    Ok(Block { name, props, raw })
}

/// Bölümün bloklarını yukarıdan aşağı, sütun sütun gezer. `visit` `true` dönerse sütun biter.
fn descend(
    layers: &Layers,
    top: i32,
    mut visit: impl FnMut(usize, i32, Style) -> bool,
) -> Result<()> {
    let mut open: Vec<usize> = (0..256).collect();
    for (section_y, section) in &layers.layers {
        if open.is_empty() {
            break;
        }
        // Görünüşler yalnızca gerçekten bakılan bölümler için hesaplanır.
        let palette = section.map_or(&[][..], |s| &s.blocks.palette);
        let styles: Vec<Style> = palette
            .iter()
            .map(|block| blocks::style(block.name, block.props))
            .collect();
        let base = section_y * 16;
        let uniform = styles.first().copied().unwrap_or(AIR);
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
                    (Some(style), _) => *style,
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
    fn meet(&mut self, y: i32, style: Style) -> bool {
        match style.layer {
            Layer::Air => false,
            Layer::Over => {
                if self.water.is_none() && self.column.over.layer == Layer::Air {
                    self.column.over = style;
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

fn from_the_sky(layers: &Layers) -> Result<Box<[Column; 256]>> {
    let mut falling = [Falling::START; 256];
    descend(layers, i32::MAX, |i, y, style| falling[i].meet(y, style))?;
    boxed(falling.iter().map(|f| f.column).collect())
}

/// Tavanın altındaki ilk büyük boşluğun zemini; yoksa en büyük boşluğunki.
fn under_the_roof(layers: &Layers) -> Result<Box<[Column; 256]>> {
    #[derive(Clone, Copy)]
    struct Search {
        falling: Falling,
        room: i32,
        best: i32,
        found: Column,
        rock: Style,
    }
    let start = Search {
        falling: Falling::START,
        room: 0,
        best: 0,
        found: EMPTY,
        rock: AIR,
    };
    let mut search = [start; 256];
    descend(layers, NETHER_TOP, |i, y, style| {
        let s = &mut search[i];
        if !s.falling.meet(y, style) {
            s.room += 1;
            return false;
        }
        if s.room > s.best {
            s.best = s.room;
            s.found = s.falling.column;
        }
        // Tavanın kendisi değil, altındaki kaya.
        if y < NETHER_TOP - 5 && s.rock.layer == Layer::Air {
            s.rock = style;
        }
        (s.falling, s.room) = (Falling::START, 0);
        s.best >= ROOM
    })?;
    let columns = search.iter().map(|s| {
        if s.best > 0 {
            return s.found;
        }
        Column {
            ground: s.rock,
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
