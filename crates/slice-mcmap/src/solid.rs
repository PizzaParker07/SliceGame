//! 3B parça örme: 4×4 chunk okunur, ortadaki 2×2'nin (32×32 blok) görünen yüzleri çıkarılır.
//!
//! 1. Bloklar tek bir ızgaraya açılır.
//! 2. Gökten inen açık hava bulunur; oradan mağaralara en çok `REACH` adım girilir. Daha derindeki
//!    boşluklar dışarıdan görülemez, yüzleri örülmez.
//! 3. Tam küplerin aynı yüzleri birleştirilir, öbür biçimler tek tek eklenir.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use slice_proto::World;
use slice_proto::solid::{Piece, UNIT, Vertex};

use crate::atlas::{Atlas, REPEAT};
use crate::model::{self, CROSS, DOWN, Fluid, Model, Paint, Spot, State, UP, opposite};
use crate::overlay::Pending;
use crate::surface::{Block, Chunk, Key};
use crate::world::spread;

/// Açılmış chunk NBT'si bundan büyükse örülmez.
pub const MAX_CHUNK: usize = 16 << 20;

/// Izgaranın kenarı ve ortadaki parçanın başladığı yer.
const WIDE: usize = 64;
const FIRST: usize = 16;
const SIDE: usize = 32;
const LAYER: usize = WIDE * WIDE;
/// Işığın gökten içeri sızdığı adım.
const REACH: u8 = 12;
/// Bu kadar ve daha az ışıkta ayrıntı azalır.
const DIM: u8 = 8;
/// `Vertex::spare`: çizenin ayrı işlediği yüzler.
pub type Mark = u8;
pub const PLAIN: Mark = 0;
pub const WATER: Mark = 1;
pub const GLOWING: Mark = 2;
/// Nether'da ancak bu kadar yüksek boşluk salon sayılır; salonu olmayan sütun `CUT`'ta kesilir.
const ROOM: usize = 8;
const CUT: i32 = 96;
const NETHER_TOP: i32 = 127;
/// Sözleşmedeki köşe sınırının altında kal.
const MOST: usize = 3_900_000;

// Blok durumunun hızlı bakılan özellikleri.
const OPAQUE: u8 = 1;
/// Dörtgenleri ya da sıvısı var.
const OTHER: u8 = 4;
const LEAFY: u8 = 8;

/// Işığın iki türü: `Grid::light` içindeki yeri ve bayttaki kayması.
const SKY: usize = 0;
const LAMP: usize = 1;
const SHIFT: [u8; 2] = [4, 0];

struct Light<'a> {
    block: &'a [u8],
    sky: Sky<'a>,
}

#[derive(Clone, Copy)]
enum Sky<'a> {
    Open,
    Data(&'a [u8]),
    /// Bölümde yok: üstündeki verinin en alt katı sürer.
    Below(&'a [u8]),
    /// Chunk'ta hiç gök ışığı yok; sızma adımından hesaplanır.
    Unknown,
}

fn nibble(data: &[u8], cell: usize) -> u8 {
    data[cell / 2] >> (cell % 2 * 4) & 15
}

struct Grid<'a> {
    /// En alttaki hücrenin dünya yüksekliği.
    bottom: i32,
    height: usize,
    cells: Vec<u16>,
    models: Vec<Arc<Model>>,
    flags: Vec<u8>,
    /// Sütunda gökten bakınca ilk engelin üstü.
    sky: Vec<u16>,
    /// Kapalı yerde: `REACH` − gökten uzaklık; 0 ulaşılmaz.
    near: Vec<u8>,
    light: Vec<Vec<Light<'a>>>,
    /// Bekleyen bloklar yüzünden aydınlanan yerler, `light` ile aynı biçimde; hiç yoksa boş.
    lifted: Vec<u8>,
    /// Eski dünyalarda bağlantısı yazılmamış çit, duvar ve levhalar.
    loose: HashMap<u16, &'a str>,
}

/// Adım başına ızgara farkı, yön sırasıyla.
const STEP: [isize; 6] = [
    -1,
    1,
    -(LAYER as isize),
    LAYER as isize,
    -(WIDE as isize),
    WIDE as isize,
];

/// Yüzün dokusunda sağa ve aşağı giden yönler.
const ALONG: [(usize, usize); 6] = [(5, 2), (4, 2), (1, 4), (1, 5), (0, 2), (1, 2)];

#[derive(Clone, Copy, PartialEq)]
struct Face {
    spot: Spot,
    tint: [u8; 3],
    ao: [u8; 4],
    light: [u8; 4],
    /// Üst yüz bu kadar alçaktadır (su).
    drop: i16,
    /// Yan yüz de `drop` kadar kısa: alçak blok. Dikeyde birleşmez.
    low: bool,
    turn: u8,
    clear: bool,
    mark: Mark,
}

impl Face {
    /// Köşeleri aynıysa komşusuyla birleşebilir.
    fn even(&self) -> bool {
        self.ao == [self.ao[0]; 4] && self.light == [self.light[0]; 4]
    }
}

/// `chunks`: 4×4, `z * 4 + x`. Ortadaki dördünün hiçbiri yoksa `None`.
/// `live`: diske yazılmamış, chunk'ların üstüne konacak bloklar.
pub fn piece(
    chunks: &[Option<Chunk>; 16],
    live: &Pending,
    world: World,
    atlas: &Atlas,
) -> Option<Piece> {
    if [5, 6, 9, 10].iter().all(|i| chunks[*i].is_none()) {
        return None;
    }
    let mut grid = Grid::fill(chunks, live, atlas)?;
    if world == World::Nether {
        grid.open_nether();
    }
    grid.fill_pits();
    grid.find_sky();
    grid.creep_in();
    grid.relight(live);
    // Altı yön ve küp olmayanlar birbirinden bağımsızdır.
    let parts: [Mutex<Piece>; 7] = Default::default();
    spread(parts.len(), |job| {
        let mut tints = Tints {
            atlas,
            chunks,
            bottom: grid.bottom,
            known: HashMap::new(),
        };
        let mut part = Piece::default();
        if job < 6 {
            grid.cubes(job, atlas, &mut tints, &mut part);
        } else {
            grid.others(atlas, &mut tints, &mut part);
        }
        *parts[job].lock().unwrap_or_else(PoisonError::into_inner) = part;
    });
    let mut piece = Piece::default();
    for part in parts {
        let part = part.into_inner().unwrap_or_else(PoisonError::into_inner);
        piece.solid.extend(part.solid);
        piece.clear.extend(part.clear);
    }
    // Buraya ancak uydurma bir dünya gelebilir; yarım parça bozuk dosyadan iyidir.
    piece.solid.truncate(MOST / 2);
    piece.clear.truncate(MOST / 2);
    Some(piece)
}

impl<'a> Grid<'a> {
    fn fill(chunks: &'a [Option<Chunk>; 16], live: &'a Pending, atlas: &Atlas) -> Option<Self> {
        // Konumlar 16 bite sığmalı: ±2048 blok.
        let usable = |y: i32| (-127..=126).contains(&y);
        let sections = || chunks.iter().flatten().flat_map(|c| c.sections());
        let filled = sections().filter(|s| usable(s.y) && !s.palette().is_empty());
        let placed = live.cells.iter().filter(|(.., state)| state.is_some());
        let placed = placed.map(|(_, y, ..)| y >> 4).filter(|y| usable(*y));
        let heights = filled.map(|s| s.y).chain(placed);
        let (low, high) = heights.fold((i32::MAX, i32::MIN), |(low, high), y| {
            (low.min(y), high.max(y))
        });
        if low > high {
            return None;
        }
        let bottom = low * 16;
        // Üstte iki kat hava: en üst bloğun komşuları da ızgarada olsun.
        let height = ((high - low + 1) * 16 + 2) as usize;
        let mut grid = Self {
            bottom,
            height,
            cells: vec![0; height * LAYER],
            models: vec![Arc::new(Model::empty())],
            flags: vec![0],
            sky: vec![0; LAYER],
            near: vec![0; height * LAYER],
            light: Vec::with_capacity(16),
            lifted: Vec::new(),
            loose: HashMap::new(),
        };
        let mut known: HashMap<Key, u16> = HashMap::new();
        for (i, chunk) in chunks.iter().enumerate() {
            let sections = chunk.as_ref().map_or(&[][..], |c| c.sections());
            let corner = i / 4 * 16 * WIDE + i % 4 * 16;
            // Yalnızca ışık taşıyan boş bölümler aralığın dışında kalabilir.
            for section in sections.iter().filter(|s| (low..=high).contains(&s.y)) {
                let ids: Vec<u16> = section
                    .palette()
                    .iter()
                    .map(|block| grid.intern(&mut known, block, atlas))
                    .collect();
                let base = (section.y - low) as usize * 16 * LAYER + corner;
                let place = |cell: usize| {
                    base + (cell >> 8) * LAYER + (cell >> 4 & 15) * WIDE + (cell & 15)
                };
                let cells = &mut grid.cells;
                match ids[..] {
                    [] | [0] => {}
                    [id] => (0..4096).for_each(|cell| cells[place(cell)] = id),
                    // Bozuk bölüm hava kalır.
                    _ => drop(section.each(|cell, index| cells[place(cell)] = ids[index])),
                }
            }
            grid.light.push(light(sections, low, high));
        }
        let ids: Vec<u16> = (live.states.iter())
            .map(|state| grid.intern(&mut known, &Block::from_state(state), atlas))
            .collect();
        for &(chunk, y, column, state) in &live.cells {
            if let Some(at) = grid.place(chunk, y, column) {
                grid.cells[at] = state.map_or(0, |state| ids[state]);
            }
        }
        grid.join_fences(atlas);
        Some(grid)
    }

    /// Bekleyen bloğun ızgaradaki yeri.
    fn place(&self, chunk: usize, y: i32, column: usize) -> Option<usize> {
        let y = usize::try_from(y - self.bottom).ok()?;
        let (x, z) = (chunk % 4 * 16 + column % 16, chunk / 4 * 16 + column / 16);
        (y + 1 < self.height).then_some(y * LAYER + z * WIDE + x)
    }

    /// Kayıtlı ışık eski bloklara göredir: kırılan taşın yerinde hep karanlık yazar. Açılan yerlere
    /// komşusundan ve gökten, konan ışıklardan çevresine ışık yayar. Kararan yerler kayda kadar
    /// eski ışığında kalır.
    fn relight(&mut self, live: &Pending) {
        if live.cells.is_empty() {
            return;
        }
        let spots = live.cells.iter();
        let spots = spots.filter_map(|&(chunk, y, column, _)| self.place(chunk, y, column));
        let spots: Vec<usize> = spots.collect();
        self.lifted = vec![0; self.cells.len()];
        for kind in [SKY, LAMP] {
            // Işık düzeyine göre sıra: her yere en parlak hâliyle bir kez varılır.
            let mut waiting: [Vec<usize>; 16] = Default::default();
            for &at in &spots {
                // Gök ışığı kayıtlı olmayan dünyada o zaten yeni bloklara göre hesaplandı.
                let chunk = at / WIDE % WIDE / 16 * 4 + at % WIDE / 16;
                let light = self.light[chunk].first();
                if kind == SKY && light.is_some_and(|l| matches!(l.sky, Sky::Unknown)) {
                    continue;
                }
                let model = &self.models[self.cells[at] as usize];
                if kind == LAMP && model.glows {
                    waiting[14].push(at);
                } else if kind == SKY && self.open(at) {
                    // Çatı açıldı: gün ışığı ilk engele kadar iner.
                    let mut at = at;
                    while self.open(at) && !self.opaque(at) {
                        waiting[15].push(at);
                        if at < LAYER {
                            break;
                        }
                        at -= LAYER;
                    }
                }
                if !self.opaque(at) {
                    let near = self.beside(at).filter(|next| !self.opaque(*next));
                    let best = near.map(|next| self.light(next)[kind]).max();
                    waiting[best.unwrap_or(0).saturating_sub(1) as usize].push(at);
                }
            }
            for level in (1..16u8).rev() {
                while let Some(at) = waiting[level as usize].pop() {
                    let source = self.opaque(at);
                    if !source {
                        if self.light(at)[kind] >= level && self.lifted[at] >> SHIFT[kind] & 15 != 0
                        {
                            continue;
                        }
                        self.lift(at, kind, level);
                    }
                    for next in self.beside(at) {
                        if !self.opaque(next) && self.light(next)[kind] < level - 1 {
                            waiting[level as usize - 1].push(next);
                        }
                    }
                }
            }
        }
    }

    fn lift(&mut self, at: usize, kind: usize, level: u8) {
        let old = self.lifted[at] >> SHIFT[kind] & 15;
        if level > old {
            self.lifted[at] += (level - old) << SHIFT[kind];
        }
    }

    /// Izgaranın içindeki komşular.
    fn beside(&self, at: usize) -> impl Iterator<Item = usize> + use<> {
        let (x, z, end) = (at % WIDE, at / WIDE % WIDE, self.cells.len());
        let inside = [
            x > 0,
            x < WIDE - 1,
            at >= LAYER,
            at + LAYER < end,
            z > 0,
            z < WIDE - 1,
        ];
        let near = (0..6).filter(move |dir| inside[*dir]);
        near.map(move |dir| at.wrapping_add_signed(STEP[dir]))
    }

    fn intern(
        &mut self,
        known: &mut HashMap<Key<'a>, u16>,
        block: &Block<'a>,
        atlas: &Atlas,
    ) -> u16 {
        if let Some(id) = known.get(&block.key()) {
            return *id;
        }
        let model = atlas.model(&State {
            name: block.name,
            props: block.properties(),
        });
        let nothing = model.cube.is_none() && model.quads.is_empty() && model.fluid == Fluid::None;
        let id = if nothing || self.models.len() > u16::MAX as usize {
            0
        } else {
            let mut flags = 0;
            if model.blocks_view() {
                flags |= OPAQUE;
            }
            if model.airy {
                flags |= LEAFY;
            }
            if !model.quads.is_empty() || model.fluid != Fluid::None {
                flags |= OTHER;
            }
            let id = self.add(model, flags);
            if block.is_numeric() && joins(block.name) {
                self.loose.insert(id, block.name);
            }
            id
        };
        known.insert(block.key(), id);
        id
    }

    fn add(&mut self, model: Arc<Model>, flags: u8) -> u16 {
        self.models.push(model);
        self.flags.push(flags);
        (self.models.len() - 1) as u16
    }

    /// Bağlantısı yazılmamış çitleri komşularına bağlar.
    fn join_fences(&mut self, atlas: &Atlas) {
        if self.loose.is_empty() {
            return;
        }
        let mut made: HashMap<(u16, u8), u16> = HashMap::new();
        let mut changes: Vec<(usize, u16)> = Vec::new();
        for at in 0..self.cells.len() {
            let id = self.cells[at];
            let Some(&name) = self.loose.get(&id) else {
                continue;
            };
            let (x, z) = (at % WIDE, at / WIDE % WIDE);
            let inside = [x > 0, x < WIDE - 1, false, false, z > 0, z < WIDE - 1];
            let mut mask = 0u8;
            for dir in (0..6).filter(|dir| inside[*dir]) {
                let next = at.wrapping_add_signed(STEP[dir]);
                let same = self.loose.get(&self.cells[next]);
                if self.opaque(next) || same.is_some_and(|other| join(name, other)) {
                    mask |= 1 << dir;
                }
            }
            let joined = *made.entry((id, mask)).or_insert_with(|| {
                let on = |dir: usize| match (mask & 1 << dir != 0, name.ends_with("_wall")) {
                    (true, true) => "low",
                    (false, true) => "none",
                    (true, false) => "true",
                    (false, false) => "false",
                };
                let mut props = vec![
                    ("west", on(0)),
                    ("east", on(1)),
                    ("north", on(4)),
                    ("south", on(5)),
                ];
                if name.ends_with("_wall") {
                    // Düz uzanan duvarın direği görünmez.
                    let straight = matches!(mask, 0b11 | 0b11_0000);
                    props.push(("up", if straight { "false" } else { "true" }));
                }
                let model = atlas.model(&State { name, props });
                if self.models.len() > u16::MAX as usize {
                    return id;
                }
                self.models.push(model);
                self.flags.push(OTHER);
                (self.models.len() - 1) as u16
            });
            changes.push((at, joined));
        }
        for (at, id) in changes {
            self.cells[at] = id;
        }
    }

    fn flag(&self, at: usize) -> u8 {
        self.flags[self.cells[at] as usize]
    }

    fn opaque(&self, at: usize) -> bool {
        self.flag(at) & OPAQUE != 0
    }

    /// Nether'ın tavanını kaldırır: her sütunda ilk büyük salonun üstü açılır.
    fn open_nether(&mut self) {
        let level = |y: i32| (y - self.bottom).clamp(0, self.height as i32 - 1) as usize;
        let (top, cut) = (level(NETHER_TOP), level(CUT));
        for column in 0..LAYER {
            let mut room = 0;
            let mut from = cut + 1;
            for y in (0..=top).rev() {
                if self.opaque(y * LAYER + column) {
                    room = 0;
                } else {
                    room += 1;
                    if room == ROOM {
                        from = y;
                        break;
                    }
                }
            }
            for y in from..self.height {
                // Salonun içindeki ışık taşı gibi şeyler kalsın, tavan gitsin.
                let at = y * LAYER + column;
                if y >= from + ROOM || self.opaque(at) {
                    self.cells[at] = 0;
                }
            }
        }
    }

    /// Beş yanı yaprakla (ya da blokla) çevrili tek boşluk yaprak sayılır: taçtaki iğne delikleri
    /// yüz sayısını katlar, uzaktan yalnızca beneklenme yapar.
    fn fill_pits(&mut self) {
        let inside = |at: usize| {
            let (x, z) = (at % WIDE, at / WIDE % WIDE);
            (1..WIDE - 1).contains(&x)
                && (1..WIDE - 1).contains(&z)
                && at >= LAYER
                && at + LAYER < self.cells.len()
        };
        let mut pits: Vec<(usize, u16)> = Vec::new();
        for at in 0..self.cells.len() {
            // Çukuru dibindeki yapraktan bul: üstündeki boşluğa bakmak yeter.
            let up = at + LAYER;
            if self.flag(at) & LEAFY == 0 || !inside(up) || self.cells[up] != 0 {
                continue;
            }
            let full = STEP
                .iter()
                .filter(|step| self.flag(up.wrapping_add_signed(**step)) & (OPAQUE | LEAFY) != 0);
            if full.count() >= 5 {
                pits.push((up, self.cells[at]));
            }
        }
        for (at, leaf) in pits {
            self.cells[at] = leaf;
        }
    }

    fn find_sky(&mut self) {
        for column in 0..LAYER {
            let top = (0..self.height)
                .rev()
                .find(|y| self.opaque(y * LAYER + column));
            self.sky[column] = top.map_or(0, |y| y + 1) as u16;
        }
    }

    /// Açık havadan kapalı yerlere adım adım yayılır.
    fn creep_in(&mut self) {
        let mut edge: Vec<usize> = Vec::new();
        for z in 0..WIDE {
            for x in 0..WIDE {
                let column = z * WIDE + x;
                let from = self.sky[column] as usize;
                for (dx, dz) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                    let (x, z) = (x as isize + dx, z as isize + dz);
                    if !(0..WIDE as isize).contains(&x) || !(0..WIDE as isize).contains(&z) {
                        continue;
                    }
                    let beside = z as usize * WIDE + x as usize;
                    for y in from..self.sky[beside] as usize {
                        let at = y * LAYER + beside;
                        if self.near[at] == 0 && !self.opaque(at) {
                            self.near[at] = REACH;
                            edge.push(at);
                        }
                    }
                }
            }
        }
        for left in (1..REACH).rev() {
            let mut next = Vec::new();
            for at in edge {
                let (x, z) = (at % WIDE, at / WIDE % WIDE);
                let inside = [
                    x > 0,
                    x < WIDE - 1,
                    at >= LAYER,
                    at + LAYER < self.cells.len(),
                    z > 0,
                    z < WIDE - 1,
                ];
                for dir in (0..6).filter(|dir| inside[*dir]) {
                    let to = at.wrapping_add_signed(STEP[dir]);
                    if self.near[to] == 0 && !self.open(to) && !self.opaque(to) {
                        self.near[to] = left;
                        next.push(to);
                    }
                }
            }
            edge = next;
        }
    }

    /// Gökyüzünü dikine görüyor mu?
    fn open(&self, at: usize) -> bool {
        at / LAYER >= self.sky[at % LAYER] as usize
    }

    fn visible(&self, at: usize) -> bool {
        self.near[at] > 0 || self.open(at)
    }

    /// Gök ışığı üst, blok ışığı alt dört bit.
    fn light(&self, at: usize) -> [u8; 2] {
        let (x, y, z) = (at % WIDE, at / LAYER, at / WIDE % WIDE);
        let guess = || {
            if self.open(at) { 15 } else { self.near[at] }
        };
        let Some(light) = self.light[z / 16 * 4 + x / 16].get(y / 16) else {
            return [15, 0];
        };
        let cell = (y % 16) * 256 + (z % 16) * 16 + x % 16;
        let sky = match light.sky {
            Sky::Open => 15,
            Sky::Data(data) => nibble(data, cell),
            Sky::Below(data) => nibble(data, cell % 256),
            Sky::Unknown => guess(),
        };
        let block = if light.block.is_empty() {
            0
        } else {
            nibble(light.block, cell)
        };
        let lifted = self.lifted.get(at).copied().unwrap_or(0);
        [
            sky.max(lifted >> SHIFT[SKY]),
            block.max(lifted >> SHIFT[LAMP] & 15),
        ]
    }

    /// Tam küplerin (ve düz su yüzeyinin) `dir` yönündeki yüzleri; aynı olanlar birleşir.
    fn cubes(&self, dir: usize, atlas: &Atlas, tints: &mut Tints, piece: &mut Piece) {
        let axis = dir / 2;
        // Her katmanda (a, b) ızgarası: b yukarı ya da güneye gider.
        let (layers, down) = if axis == 1 {
            (self.height, SIDE)
        } else {
            (SIDE, self.height)
        };
        let mut mask: Vec<Option<Face>> = vec![None; SIDE * down];
        for layer in 0..layers {
            let mut any = false;
            for b in 0..down {
                for a in 0..SIDE {
                    let (x, y, z) = match axis {
                        0 => (layer, b, a),
                        1 => (a, layer, b),
                        _ => (a, b, layer),
                    };
                    let at = y * LAYER + (z + FIRST) * WIDE + x + FIRST;
                    let face = if self.dark(at) {
                        self.lid(at, dir, atlas)
                    } else if self.cells[at] != 0 {
                        self.cube_face(at, dir, atlas, tints)
                    } else {
                        None
                    };
                    if let Some(face) = face {
                        mask[b * SIDE + a] = Some(face);
                        any = true;
                    }
                }
            }
            if any {
                self.merge(dir, layer, down, &mut mask, piece);
            }
        }
    }

    fn cube_face(&self, at: usize, dir: usize, atlas: &Atlas, tints: &mut Tints) -> Option<Face> {
        let flags = self.flag(at);
        let model = &self.models[self.cells[at] as usize];
        let (side, drop, clear, mark) = match &model.cube {
            Some(sides) => (sides[dir], model.drop, model.clear, mark(model, dir as u8)),
            None if flags & OTHER != 0 && dir == UP && self.flat_fluid(at, model.fluid) => {
                let water = model.fluid == Fluid::Water;
                (
                    atlas.fluid(model.fluid),
                    2,
                    water,
                    if water { WATER } else { GLOWING },
                )
            }
            None => return None,
        };
        let low = model.cube.is_some() && drop > 0;
        let to = if low && dir == UP {
            // Alçak bloğun üstü kendi hücresinin içindedir.
            if !self.visible(at) {
                return None;
            }
            let above = at + LAYER;
            // Patika gibi neredeyse tam boy bloğa yanındaki çimen duvar olmasın.
            if drop <= 2 && !self.opaque(above) {
                above
            } else {
                at
            }
        } else {
            let to = self.beyond(at, dir)?;
            if self.hidden(model, to, dir) || !self.visible(to) {
                return None;
            }
            to
        };
        let (mut ao, mut light) = self.shade(to, dir);
        if model.airy {
            // Yaprak yüzü çok ve küçüktür: blok başına tek ton, komşusuyla birleşebilsin.
            (ao, light) = ([self.crowd(to, dir); 4], [coarse(self.light(to)); 4]);
        } else if light.iter().all(|v| v >> 4 <= DIM && v & 15 <= DIM) {
            // Mağara duvarı: karanlıkta köşe ayrıntısı seçilmez, yüz sayısını katlar.
            let sum = |shift: u8| {
                light
                    .iter()
                    .map(|v| v >> shift & 15)
                    .sum::<u8>()
                    .div_ceil(4)
            };
            ao = [ao.iter().sum::<u8>().div_ceil(4); 4];
            light = [coarse([sum(4), sum(0)]); 4];
        } else {
            light = calm(light);
        }
        let (spot, tint) = match side.paint {
            Paint::Baked(first) => (atlas.baked(first, tints.biome(at)), [255; 3]),
            paint => (side.spot, tints.colour(paint, at)),
        };
        Some(Face {
            spot,
            tint,
            ao,
            light: lit(model, light),
            drop,
            low,
            turn: side.turn,
            clear,
            mark,
        })
    }

    /// Boş ama gökten `REACH` adımda ulaşılamayan hücre: mağaranın derini.
    fn dark(&self, at: usize) -> bool {
        self.near[at] == 0 && !self.opaque(at) && !self.open(at)
    }

    /// Mağaranın derini karanlık bir kütle sayılır: görünen boşluğun açık ucu kapanır, zeminin
    /// içinden gök görünmez.
    fn lid(&self, at: usize, dir: usize, atlas: &Atlas) -> Option<Face> {
        let to = self.beyond(at, dir)?;
        let open = self.visible(to) && !self.opaque(to);
        let next = &self.models[self.cells[to] as usize];
        (open && !next.covers[opposite(dir)]).then_some(Face {
            spot: atlas.white(),
            tint: [6, 6, 8],
            ao: [3; 4],
            light: [0; 4],
            drop: 0,
            low: false,
            turn: 0,
            clear: false,
            mark: PLAIN,
        })
    }

    /// Yüzün baktığı hücre. Dünyanın altı görünmez.
    fn beyond(&self, at: usize, dir: usize) -> Option<usize> {
        (dir != DOWN || at >= LAYER).then(|| at.wrapping_add_signed(STEP[dir]))
    }

    fn hidden(&self, model: &Model, to: usize, dir: usize) -> bool {
        let next = &self.models[self.cells[to] as usize];
        let beside = !matches!(dir, UP | DOWN);
        next.covers[opposite(dir)]
            || (model.group != 0 && model.group == next.group)
            // Yan yana iki halı ya da kar: aradaki yüz görünmez.
            || (beside
                && model.cube.is_some()
                && model.drop > 0
                && next.cube.is_some()
                && next.covers[DOWN]
                && next.drop <= model.drop)
    }

    fn merge(
        &self,
        dir: usize,
        layer: usize,
        down: usize,
        mask: &mut [Option<Face>],
        piece: &mut Piece,
    ) {
        for b in 0..down {
            for a in 0..SIDE {
                let Some(face) = mask[b * SIDE + a] else {
                    continue;
                };
                let (mut w, mut h) = (1, 1);
                if face.even() {
                    let same = |a: usize, b: usize| mask[b * SIDE + a] == Some(face);
                    while w < REPEAT && a + w < SIDE && same(a + w, b) {
                        w += 1;
                    }
                    let tallest = if face.low && dir / 2 != 1 { 1 } else { REPEAT };
                    while h < tallest && b + h < down && (a..a + w).all(|a| same(a, b + h)) {
                        h += 1;
                    }
                }
                for b in b..b + h {
                    mask[b * SIDE + a..][..w].fill(None);
                }
                let (l, a, b) = (layer as i32, a as i32, b as i32);
                let (w, h) = (w as i32, h as i32);
                let blocks = match dir / 2 {
                    0 => [l, b, a, l + 1, b + h, a + w],
                    1 => [a, l, b, a + w, l + 1, b + h],
                    _ => [a, b, l, a + w, b + h, l + 1],
                };
                let lift = [0, self.bottom, 0, 0, self.bottom, 0];
                let mut bounds: model::Bounds =
                    std::array::from_fn(|i| ((blocks[i] + lift[i]) * UNIT as i32) as i16);
                if dir != DOWN && (dir == UP || face.low) {
                    bounds[4] -= face.drop;
                }
                let at = model::corners(bounds, dir);
                let [u, v] = face.spot;
                let high = if face.low && dir / 2 != 1 {
                    v + face.drop as u16
                } else {
                    v
                };
                // Dönmüş dokuda en ile boy yer değiştirir.
                let (wide, tall) = if face.turn % 2 == 0 { (w, h) } else { (h, w) };
                let (right, low) = (u + wide as u16 * 16, v + tall as u16 * 16);
                let straight = [[u, high], [u, low], [right, low], [right, high]];
                let uv = std::array::from_fn(|i| straight[(i + face.turn as usize) % 4]);
                push(
                    piece, face.clear, face.mark, at, uv, dir as u8, face.tint, face.ao, face.light,
                );
            }
        }
    }

    /// Yaprak yüzünün önü ne kadar kalabalık: çevredeki yaprak ve bloklara göre tek gölge tonu.
    fn crowd(&self, to: usize, dir: usize) -> u8 {
        if dir == DOWN {
            // Tacın altı: içeriden bakınca hep loş.
            return 2;
        }
        let (right, down) = ALONG[dir];
        let around = [right, opposite(right), down, opposite(down)];
        let full = around.iter().filter(|side| {
            let at = to.checked_add_signed(STEP[**side]);
            at.is_none_or(|at| at < self.cells.len() && self.flag(at) & (OPAQUE | LEAFY) != 0)
        });
        // Açık, duvar dibi, çukur.
        [3, 2, 2, 1, 1][full.count()]
    }

    /// Her köşede iki yan ve çapraz komşuya bakar: köşe gölgesi ve yumuşak ışık.
    fn shade(&self, to: usize, dir: usize) -> ([u8; 4], [u8; 4]) {
        let (right, down) = ALONG[dir];
        let mut ao = [3; 4];
        let mut light = [0; 4];
        let middle = self.light(to);
        let height = self.cells.len();
        for (i, (s, t)) in [(0, 0), (0, 1), (1, 1), (1, 0)].into_iter().enumerate() {
            let s = STEP[if s == 0 { opposite(right) } else { right }];
            let t = STEP[if t == 0 { opposite(down) } else { down }];
            let near = [s, t, s + t].map(|step| {
                let at = to.checked_add_signed(step).filter(|at| *at < height);
                at.map(|at| (at, self.opaque(at)))
            });
            // Izgaranın altı doludur.
            let full = near.map(|n| n.is_none_or(|(_, opaque)| opaque));
            ao[i] = if full[0] && full[1] {
                0
            } else {
                3 - full.iter().filter(|f| **f).count() as u8
            };
            let mut sum = middle.map(u32::from);
            let mut count = 1;
            for (k, near) in near.into_iter().enumerate() {
                // İki yan da doluysa çaprazdan ışık sızmaz.
                if let Some((at, false)) = near
                    && !(k == 2 && full[0] && full[1])
                {
                    let more = self.light(at);
                    sum = [sum[0] + more[0] as u32, sum[1] + more[1] as u32];
                    count += 1;
                }
            }
            let [sky, block] = sum.map(|v| ((v + count / 2) / count) as u8);
            light[i] = sky << 4 | block;
        }
        (ao, light)
    }

    // ---- Küp olmayanlar ----

    fn others(&self, atlas: &Atlas, tints: &mut Tints, piece: &mut Piece) {
        for y in 0..self.height {
            for z in 0..SIDE {
                let row = y * LAYER + (z + FIRST) * WIDE + FIRST;
                for x in 0..SIDE {
                    let at = row + x;
                    let flags = self.flag(at);
                    // Dolu blok kendi içinden görünmez; yüzlerine tek tek bakılır.
                    if flags & OTHER == 0 || (flags & OPAQUE == 0 && !self.visible(at)) {
                        continue;
                    }
                    let corner = [
                        x as i16 * UNIT,
                        ((y as i32 + self.bottom) * UNIT as i32) as i16,
                        z as i16 * UNIT,
                    ];
                    let model = &self.models[self.cells[at] as usize];
                    self.quads(at, model, corner, tints, piece);
                    if model.fluid != Fluid::None && model.covers != [true; 6] {
                        self.fluid(at, model.fluid, corner, atlas, tints, piece);
                    }
                }
            }
        }
    }

    fn quads(
        &self,
        at: usize,
        model: &Model,
        corner: [i16; 3],
        tints: &mut Tints,
        piece: &mut Piece,
    ) {
        let mut inside = self.light(at);
        let mut tall = 1;
        if model.stack {
            // Üst üste aynı sarmaşık: dört blokluk katlarda en alttaki hepsini çizer.
            let same = |at: usize| {
                at < self.cells.len() && self.visible(at) && {
                    std::ptr::eq(model, &*self.models[self.cells[at] as usize])
                }
            };
            let floor = (at / LAYER) as i32 + self.bottom;
            let place = floor.rem_euclid(REPEAT as i32) as usize;
            if place > 0 && at >= LAYER && same(at - LAYER) {
                return;
            }
            while place + tall < REPEAT && same(at + tall * LAYER) {
                tall += 1;
            }
            let top = self.light(at + (tall - 1) * LAYER);
            inside = [0, 1].map(|i| (inside[i] + top[i]).div_ceil(2));
        }
        for quad in &model.quads {
            let mut light = inside;
            if let Some(dir) = quad.cull {
                let Some(to) = self.beyond(at, dir as usize) else {
                    continue;
                };
                if self.hidden(model, to, dir as usize) || !self.visible(to) {
                    continue;
                }
                let beyond = self.light(to);
                light = [light[0].max(beyond[0]), light[1].max(beyond[1])];
            }
            let place = quad
                .at
                .map(|p| std::array::from_fn(|k| p[k].saturating_add(corner[k])));
            let (place, uv) = if tall > 1 {
                let more = (tall - 1) * UNIT as usize;
                let up = |p: [i16; 3]| p[1] == corner[1] + UNIT;
                (
                    place.map(|p: [i16; 3]| {
                        if up(p) {
                            [p[0], p[1] + more as i16, p[2]]
                        } else {
                            p
                        }
                    }),
                    std::array::from_fn(|i| {
                        let [u, v] = quad.uv[i];
                        if up(place[i]) {
                            [u, v]
                        } else {
                            [u, v + more as u16]
                        }
                    }),
                )
            } else {
                (place, quad.uv)
            };
            let tint = tints.colour(quad.paint, at);
            let (ao, light) = match quad.cull {
                // Bloğun bütün bir yanı: tam küptekiyle aynı gölge.
                Some(dir) if quad.at == model::corners(model::FULL, dir as usize) => {
                    match self.beyond(at, dir as usize) {
                        Some(to) => self.shade(to, dir as usize),
                        None => continue,
                    }
                }
                _ => ([3; 4], [light[0] << 4 | light[1]; 4]),
            };
            let light = lit(model, light);
            push(
                piece,
                model.clear,
                mark(model, quad.dir),
                place,
                uv,
                quad.dir,
                tint,
                ao,
                light,
            );
        }
    }

    fn fluid_at(&self, at: usize) -> Fluid {
        self.models[self.cells[at] as usize].fluid
    }

    /// Dört yanı da aynı sıvı, dolu blok ya da kıyıysa yüzey düzdür ve küp gibi birleşir.
    fn flat_fluid(&self, at: usize, fluid: Fluid) -> bool {
        fluid != Fluid::None && self.levels(at, fluid) == [14; 4]
    }

    /// Yüzeyin köşe yükseklikleri: kuzeybatı, güneybatı, güneydoğu, kuzeydoğu.
    fn levels(&self, at: usize, fluid: Fluid) -> [i16; 4] {
        let level = |at: usize| -> Option<i16> {
            if self.fluid_at(at) != fluid {
                return None;
            }
            if self.fluid_at(at + LAYER) == fluid {
                return Some(16);
            }
            Some(self.models[self.cells[at] as usize].level)
        };
        [(-1, -1), (-1, 1), (1, 1), (1, -1)].map(|(x, z): (isize, isize)| {
            let wide = WIDE as isize;
            let around = [0, x, z * wide, x + z * wide].map(|s| level(at.wrapping_add_signed(s)));
            let found = around.iter().flatten();
            if found.clone().any(|v| *v == 16) {
                return 16;
            }
            // Kaynak su yüzeyi yukarıda tutar; akan suda ortalama alınır.
            if found.clone().any(|v| *v == 14) {
                return 14;
            }
            let count = found.clone().count().max(1) as i16;
            found.sum::<i16>() / count
        })
    }

    fn fluid(
        &self,
        at: usize,
        fluid: Fluid,
        corner: [i16; 3],
        atlas: &Atlas,
        tints: &mut Tints,
        piece: &mut Piece,
    ) {
        let levels = self.levels(at, fluid);
        let side = atlas.fluid(fluid);
        let tint = tints.colour(side.paint, at);
        for dir in 0..6 {
            let Some(to) = self.beyond(at, dir) else {
                continue;
            };
            let covered = self.models[self.cells[to] as usize].covers[opposite(dir)];
            if self.fluid_at(to) == fluid
                || !self.visible(to)
                || (covered && (dir != UP || levels == [16; 4]))
            {
                continue;
            }
            let whole = self.models[self.cells[at] as usize].cube.is_none();
            if dir == UP && whole && levels == [14; 4] {
                // `cubes` birleştirerek ördü.
                continue;
            }
            let mut place = model::corners(model::FULL, dir);
            for p in &mut place {
                if p[1] == UNIT {
                    p[1] = levels[match (p[0], p[2]) {
                        (0, 0) => 0,
                        (0, _) => 1,
                        (_, 0) => 3,
                        _ => 2,
                    }];
                }
            }
            let uv = place.map(|p| {
                let [u, v] = model::natural_uv(p, dir);
                [side.spot[0] + u as u16, side.spot[1] + v as u16]
            });
            let place = place.map(|p| std::array::from_fn(|k| p[k] + corner[k]));
            let [sky, block] = self.light(to);
            let mut light = [sky << 4 | block; 4];
            let water = fluid == Fluid::Water;
            if !water {
                light = light.map(|v| v | 15);
            }
            push(
                piece,
                water,
                if water { WATER } else { GLOWING },
                place,
                uv,
                dir as u8,
                tint,
                [3; 4],
                light,
            );
        }
    }
}

/// Bölümlerin ışığı, alttan üste.
fn light<'a>(sections: &'a [crate::surface::Section<'a>], low: i32, high: i32) -> Vec<Light<'a>> {
    let mut light: Vec<Light> = Vec::new();
    let known = sections.iter().any(|s| !s.sky_light.is_empty());
    let mut above = Sky::Open;
    for y in (low..=high).rev() {
        let section = sections.iter().find(|s| s.y == y);
        let sky = section.map_or(&[][..], |s| s.sky_light);
        let sky = match sky {
            _ if sections.is_empty() => Sky::Open,
            _ if !known => Sky::Unknown,
            [] => above,
            data => {
                above = Sky::Below(data);
                Sky::Data(data)
            }
        };
        light.push(Light {
            block: section.map_or(&[], |s| s.block_light),
            sky,
        });
    }
    light.reverse();
    light
}

/// Köşeleri arasında fark edilmeyecek kadar az ışık farkı olan yüz düzleşir, birleşebilir.
fn calm(light: [u8; 4]) -> [u8; 4] {
    let span = |shift: u8| {
        let all = light.map(|v| v >> shift & 15);
        let low = all.into_iter().min().unwrap_or(0);
        (low, all.into_iter().max().unwrap_or(0))
    };
    let ((low, sky), (dim, block)) = (span(4), span(0));
    if sky - low <= 1 && block - dim <= 1 {
        [sky << 4 | block; 4]
    } else {
        light
    }
}

/// Yaprak ve loş duvar için ışığı üçer üçer yuvarlar.
fn coarse([sky, block]: [u8; 2]) -> u8 {
    let round = |v: u8| ((v + 1) / 3 * 3).min(15);
    round(sky) << 4 | round(block)
}

/// Işık yayan bloğun kendi yüzlerinde blok ışığı en yüksektir.
fn lit(model: &Model, light: [u8; 4]) -> [u8; 4] {
    if model.glows {
        light.map(|v| v | 15)
    } else {
        light
    }
}

fn joins(name: &str) -> bool {
    ["_fence", "_wall", "_pane", "_bars"]
        .iter()
        .any(|end| name.ends_with(end))
}

/// Tahta çitler birbirine, nether çiti yalnızca kendine; cam ve demir parmaklık birbirine bağlanır.
fn join(a: &str, b: &str) -> bool {
    let thin = |name: &str| name.ends_with("_pane") || name.ends_with("_bars");
    let wooden = |name: &str| name.ends_with("_fence") && !name.contains("nether");
    let wall = |name: &str| name.ends_with("_wall");
    a == b || (thin(a) && thin(b)) || (wooden(a) && wooden(b)) || (wall(a) && wall(b))
}

fn mark(model: &Model, dir: u8) -> Mark {
    let shines = model.glows && model.mouth.is_none_or(|mouth| mouth == dir);
    if shines { GLOWING } else { PLAIN }
}

#[allow(clippy::too_many_arguments)]
pub fn push(
    piece: &mut Piece,
    clear: bool,
    mark: Mark,
    at: [[i16; 3]; 4],
    uv: [[u16; 2]; 4],
    dir: u8,
    tint: [u8; 3],
    ao: [u8; 4],
    light: [u8; 4],
) {
    // Bütünüyle ışıksız yüzü çizen taraf uzaktan atlar; oysa buraya gelen her yüz görünür.
    let light = if light == [0; 4] { [0x10; 4] } else { light };
    let vertices = std::array::from_fn::<_, 4, _>(|i| {
        let ao = if dir == CROSS { 3 } else { ao[i] };
        Vertex {
            at: at[i],
            uv: uv[i],
            tint,
            face: dir | ao << 3,
            light: light[i],
            spare: mark,
        }
    });
    let list = if clear {
        &mut piece.clear
    } else {
        &mut piece.solid
    };
    // Dörtgen 0-2 köşegeninden bölünür; gölgeli köşe tekse öbür köşegen daha düzgün geçiş verir.
    let turn = (ao[0] + ao[2] < ao[1] + ao[3]) as usize;
    list.extend((0..4).map(|i| vertices[(i + turn) % 4]));
}

/// Biyom renkleri; 5×5 ortalamayla yumuşar, 2B haritadaki gibi.
struct Tints<'a, 'b> {
    atlas: &'a Atlas,
    chunks: &'a [Option<Chunk<'b>>; 16],
    bottom: i32,
    known: HashMap<(usize, usize), [[u8; 3]; 3]>,
}

impl Tints<'_, '_> {
    fn biome(&self, at: usize) -> u8 {
        let (x, y, z) = (at % WIDE, at / LAYER, at / WIDE % WIDE);
        let chunk = self.chunks[z / 16 * 4 + x / 16].as_ref();
        chunk.map_or(u8::MAX, |c| c.biome(x % 16, y as i32 + self.bottom, z % 16))
    }

    fn colour(&mut self, paint: Paint, at: usize) -> [u8; 3] {
        let kind = match paint {
            Paint::Fixed(rgb) => return rgb,
            Paint::Baked(_) => return [255; 3],
            Paint::Grass => 0,
            Paint::Foliage => 1,
            Paint::Water => 2,
        };
        let (column, y) = (at % LAYER, at / LAYER);
        let (chunks, bottom, atlas) = (self.chunks, self.bottom, self.atlas);
        // Biyom yükseklikle seyrek değişir: dört blokta bir bakmak yeter.
        let known = self.known.entry((column, y / 4)).or_insert_with(|| {
            let (x, z) = (column % WIDE, column / WIDE);
            let y = (y / 4 * 4) as i32 + bottom;
            let biome = |x: usize, z: usize| {
                let chunk = chunks[z / 16 * 4 + x / 16].as_ref();
                chunk.map(|chunk| chunk.biome(x % 16, y, z % 16))
            };
            let mut sum = [[0u32; 3]; 3];
            let mut count = 0;
            for z in z - 2..=z + 2 {
                for x in x - 2..=x + 2 {
                    // Olmayan chunk ortalamayı bozmasın.
                    let Some(biome) = biome(x, z) else {
                        continue;
                    };
                    let all = atlas.biome(biome);
                    count += 1;
                    for (sum, value) in sum.iter_mut().flatten().zip(all.iter().flatten()) {
                        *sum += *value as u32;
                    }
                }
            }
            sum.map(|c| c.map(|v| v.checked_div(count).unwrap_or(0) as u8))
        });
        known[kind]
    }
}
