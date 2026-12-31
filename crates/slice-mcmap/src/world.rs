//! Bir boyutun (dünya, Nether, End) durumu: bölge başlıkları, karo izleri, yüzey ve disk önbelleği.
//!
//! Her karonun bir *izi* vardır: onu etkileyen bütün chunk'ların başlık girdilerinin özeti.
//! Üst zoom'un izi dört çocuğununkinden türer. İz diskteki karoyla birlikte saklanır; tutmuyorsa
//! karo eskidir. Böylece servis kapalıyken değişen dünya da kendiliğinden yenilenir.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

use slice_proto::solid::Piece;
use slice_proto::{Place, World};

use crate::MAX_ZOOM;
use crate::atlas::{Atlas, PIXELS};
use crate::blocks::{self, AIR};
use crate::draw::{self, TILE};
use crate::far;
use crate::guess::{self, Guess};
use crate::guess_solid::Ground;
use crate::nbt::Broken;
use crate::numbers::Registry;
use crate::overlay::{Overlay, Pending, Snapshot};
use crate::places::Places;
use crate::png_file;
use crate::region::{self, Header, ReadError, Region, Stamp};
use crate::solid;
use crate::surface::{self, Edit, Edits, Surface};
use crate::{BlockChange, MAX_AREA, MAX_CHANGES, MAX_FRAMES, MAX_PIXELS, MAX_SCALE};

/// Çizim değişince artır: eski önbellek geçersiz olur.
const RENDER_VERSION: u64 = 6;
/// 3B örme değişince artır: servisin sakladığı parçalar geçersiz olur.
const SOLID_VERSION: u64 = 6;
/// Bellekteki yüzey sayısı; biri yaklaşık 6 KB.
const MAX_SURFACES: usize = 4096;
/// Yakın karonun kenarı, blok.
const CLOSE_BLOCKS: i32 = 32;
/// 3B parça konumları: dünya sınırı ±30 milyon blok.
const SOLID_AREA: std::ops::RangeInclusive<i32> = -1_000_000..=1_000_000;
const CHUNKS: i32 = draw::BLOCKS / 16;

type At = (i32, i32);

struct Known {
    stamp: Stamp,
    header: Box<Header>,
    /// Chunk'ın karoları etkileyen izi. Genelde başlık girdisidir; chunk yeniden kaydedilmiş ama
    /// görünüşü aynıysa eskisi kalır.
    prints: Box<Header>,
}

struct Kept {
    /// Yüzeyin okunduğu başlık girdisi.
    entry: u64,
    used: u64,
    surface: Arc<Surface>,
}

#[derive(Default)]
struct State {
    /// Diske yazılmamış bloklar.
    live: Overlay,
    dir: PathBuf,
    regions: HashMap<At, Known>,
    /// Zoom başına karo → iz.
    levels: [HashMap<At, u64>; MAX_ZOOM as usize + 1],
    surfaces: HashMap<At, Kept>,
    clock: u64,
    /// 1.12 ve öncesinde mod bloklarının numaraları; `level.dat` değişince yeniden okunur.
    registry: Arc<Registry>,
    level: Option<(Option<std::time::SystemTime>, u64)>,
}

pub struct Dimension {
    kind: World,
    world: PathBuf,
    cache: PathBuf,
    state: Mutex<State>,
    /// Aynı anda tek yenileme.
    refreshing: Mutex<()>,
    /// Üst zoom'lar tek tek kurulur; her biri kendi içinde koşut çalışır.
    building: Mutex<()>,
    places: Mutex<Places>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn blend(hash: u64, value: u64) -> u64 {
    let hash = (hash ^ value).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    hash ^ hash >> 29
}

/// Diskteki girdi ile bekleyen blokların birleşik izi.
fn with_live(header: u64, serial: Option<u64>) -> u64 {
    match serial {
        Some(serial) if header != 0 => blend(header, serial).max(1),
        _ => header,
    }
}

/// Chunk'ın göründüğü zoom 0 karoları; komşu karoların gölgesini de etkiler.
fn touched((x, z): At) -> impl Iterator<Item = At> {
    let near = |v: i32| [v - draw::MARGIN, v + draw::MARGIN].map(|v| v.div_euclid(CHUNKS));
    let ([x0, x1], [z0, z1]) = (near(x), near(z));
    (z0..=z1).flat_map(move |z| (x0..=x1).map(move |x| (x, z)))
}

fn region_of((x, z): At) -> At {
    (x >> 5, z >> 5)
}

/// Paper'ın 26.1 öncesinde Nether ve End için açtığı kardeş klasör: `world_nether`.
fn sibling(world: &Path, suffix: &str) -> PathBuf {
    let mut name = world.file_name().unwrap_or_default().to_owned();
    name.push(suffix);
    world.with_file_name(name)
}

/// İçine yazılmaması gereken klasörler.
pub fn roots(world: &Path) -> [PathBuf; 3] {
    [
        world.to_owned(),
        sibling(world, "_nether"),
        sibling(world, "_the_end"),
    ]
}

/// Bölge klasörü. Sunucu yükseltilince dünya taşındığı için her yenilemede yeniden aranır.
pub fn region_dir(world: &Path, kind: World) -> PathBuf {
    let (new, old, paper) = match kind {
        World::Overworld => ("overworld", "", ""),
        World::Nether => ("the_nether", "DIM-1", "_nether"),
        World::End => ("the_end", "DIM1", "_the_end"),
    };
    let places = [
        // 26.1 ve sonrası.
        world.join("dimensions/minecraft").join(new).join("region"),
        // Eski Paper, sonra eski Vanilla.
        sibling(world, paper).join(old).join("region"),
        world.join(old).join("region"),
    ];
    if paper.is_empty() {
        // Ana dünyanın eski yeri tektir.
        let used = if region::any(&places[0]) || !places[1].is_dir() {
            0
        } else {
            1
        };
        return places[used].clone();
    }
    let full = places.map(|dir| (region::any(&dir), dir));
    match &full {
        [(true, dir), ..] | [_, (true, dir), (false, _)] | [_, (false, _), (true, dir)] => {
            dir.clone()
        }
        // İkisi de doluysa sunucu türü değiştirilmiştir (Paper ↔ Vanilla, Fabric, Forge):
        // oyunun şimdi yazdığı, en son değişendir.
        [_, (true, paper), (true, vanilla)] => {
            if region::newest(vanilla) > region::newest(paper) {
                vanilla.clone()
            } else {
                paper.clone()
            }
        }
        _ => {
            let empty = full.iter().find(|(_, dir)| dir.is_dir());
            empty.unwrap_or(&full[0]).1.clone()
        }
    }
}

/// `job(0..count)` işlerini çekirdeklere böler ve bitmelerini bekler.
pub fn spread(count: usize, job: impl Fn(usize) + Sync) {
    let next = AtomicUsize::new(0);
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get().min(8));
    std::thread::scope(|scope| {
        for _ in 0..cores.min(count) {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= count {
                        break;
                    }
                    job(i);
                }
            });
        }
    });
}

/// Chunk'ları bölge bölge, taze başlıkla okur: `(chunk, başlık girdisi, okunan)`. Okunamayan listede
/// olmaz; ikinci değer, geçici bir dosya hatası olduysa `false`.
fn read_chunks<T>(
    dir: &Path,
    mut chunks: Vec<At>,
    read: impl Fn(&mut Region, At) -> Result<Option<T>, ReadError>,
) -> (Read<T>, bool) {
    chunks.sort_by_key(|chunk| region_of(*chunk));
    let (mut found, mut whole) = (Vec::new(), true);
    for group in chunks.chunk_by(|a, b| region_of(*a) == region_of(*b)) {
        let path = dir.join(region::file_name(region_of(group[0])));
        let mut region = match Region::open(&path) {
            Ok(region) => region,
            Err(_) => {
                whole = false;
                continue;
            }
        };
        for &chunk in group {
            let mut result = read(&mut region, chunk);
            if result.is_err()
                && let Ok(again) = Region::open(&path)
            {
                // Tam okurken sunucu chunk'ı taşımış olabilir: taze başlıkla bir kez daha.
                region = again;
                result = read(&mut region, chunk);
            }
            match result {
                Ok(Some(value)) => found.push((chunk, region.header[region::index(chunk)], value)),
                Ok(None) | Err(ReadError::Broken) => {}
                Err(ReadError::Io) => whole = false,
            }
        }
    }
    (found, whole)
}

/// `dimensions/<ad alanı>/<ad>/region`; adın içinde `/` olabilir.
pub fn mod_dimensions(world: &Path) -> Vec<(String, PathBuf)> {
    const MAX_DEPTH: usize = 5;
    const MAX_FOUND: usize = 256;
    let folders = |dir: &Path| {
        let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
        // Simge bağları izlenmez: döngüye ya da dünyanın dışına çıkabilir.
        let entries = entries.filter(|e| e.file_type().is_ok_and(|kind| kind.is_dir()));
        let named = entries.filter_map(|e| Some((e.file_name().to_str()?.to_owned(), e.path())));
        named.collect::<Vec<_>>()
    };
    let mut found = Vec::new();
    for (space, dir) in folders(&world.join("dimensions")) {
        let mut open: Vec<(String, PathBuf, usize)> = vec![(String::new(), dir, 0)];
        while let Some((name, dir, depth)) = open.pop() {
            for (part, path) in folders(&dir) {
                if part == "region" && !name.is_empty() {
                    let own = space == "minecraft"
                        && matches!(&*name, "overworld" | "the_nether" | "the_end");
                    if !own && region::any(&path) && found.len() < MAX_FOUND {
                        found.push((format!("{space}:{name}"), path));
                    }
                } else if depth < MAX_DEPTH {
                    let slash = if name.is_empty() { "" } else { "/" };
                    open.push((format!("{name}{slash}{part}"), path, depth + 1));
                }
            }
        }
    }
    found.sort();
    found
}

type Read<T> = Vec<(At, u64, T)>;

struct Pixels {
    rgba: Vec<u8>,
    /// Geçici bir okuma hatası olduysa `false`: karo saklanmaz.
    whole: bool,
}

impl Dimension {
    pub fn new(kind: World, world: &Path, cache: &Path) -> Self {
        let name = match kind {
            World::Overworld => "overworld",
            World::Nether => "nether",
            World::End => "end",
        };
        Self {
            kind,
            world: world.to_owned(),
            cache: cache.join(name),
            state: Mutex::default(),
            refreshing: Mutex::default(),
            building: Mutex::default(),
            places: Mutex::default(),
        }
    }

    pub fn tiles(&self, zoom: u8) -> Vec<At> {
        let state = lock(&self.state);
        let level = state.levels.get(zoom as usize);
        level.map_or(Vec::new(), |level| level.keys().copied().collect())
    }

    // ---- Yenileme ----

    pub fn refresh(&self) -> Vec<(u8, At)> {
        let _one = lock(&self.refreshing);
        let level = std::fs::metadata(self.world.join("level.dat")).ok();
        let level = level.map(|meta| (meta.modified().ok(), meta.len()));
        if lock(&self.state).level != level {
            let registry = Arc::new(Registry::open(&self.world));
            let mut state = lock(&self.state);
            (state.registry, state.level) = (registry, level);
        }
        let dir = region_dir(&self.world, self.kind);
        let (old_dir, stamps) = {
            let state = lock(&self.state);
            let stamps = state.regions.iter().map(|(at, k)| (*at, k.stamp));
            (state.dir.clone(), stamps.collect::<HashMap<_, _>>())
        };
        let moved = old_dir != dir;
        // Klasör okunamadıysa haritayı silme, sonraki sefere bak.
        let Ok(found) = region::scan(&dir) else {
            return Vec::new();
        };

        let mut seen = HashSet::new();
        let mut fresh = HashMap::new();
        for file in found {
            seen.insert(file.at);
            // Windows, açık dosyanın yazılma zamanını geç günceller; orada başlık hep okunur.
            let same = !moved && !cfg!(windows) && stamps.get(&file.at) == Some(&file.stamp);
            if !same && let Ok(region) = Region::open(&file.path) {
                fresh.insert(file.at, (file.stamp, region));
            }
        }

        // Yeniden kaydedilen chunk'ların çoğunda görünen bir şey değişmez (otomatik kayıt).
        // Yüzeyi bellekte olanları karşılaştır ki karoları boşuna çizilmesin.
        // Bekleyen bloğu olan chunk da okunur: diske geçenler bırakılacak.
        let mut again = Vec::new();
        {
            let mut state = lock(&self.state);
            let state = &mut *state;
            for (at, (_, region)) in &fresh {
                let Some(known) = state.regions.get(at) else {
                    continue;
                };
                for i in 0..1024 {
                    let chunk = (at.0 * 32 + i as i32 % 32, at.1 * 32 + i as i32 / 32);
                    let kept = state.surfaces.get(&chunk).map(|k| k.surface.clone());
                    let waits = state.live.serial(chunk).is_some();
                    if region.header[i] != 0
                        && region.header[i] != known.header[i]
                        && (kept.is_some() || waits)
                    {
                        again.push((chunk, kept));
                    }
                }
            }
        }
        let mut same = HashMap::new();
        let mut reread = Vec::new();
        for (chunk, old) in again {
            let (_, region) = fresh.get_mut(&region_of(chunk)).expect("yukarıda bulundu");
            let header = region.header[region::index(chunk)];
            if let Ok(Some((surface, serial))) = self.load(region, chunk, Some(header as u32)) {
                if old.is_some_and(|old| surface == *old) {
                    same.insert(chunk, serial);
                }
                reread.push((chunk, with_live(header, serial), surface));
            }
        }

        let mut state = lock(&self.state);
        let state = &mut *state;
        state.dir = dir;
        let mut dirty: HashSet<At> = HashSet::new();
        let mut touch = |chunk: At| dirty.extend(touched(chunk));
        let place = |at: At, i: usize| (at.0 * 32 + i as i32 % 32, at.1 * 32 + i as i32 / 32);

        let gone: Vec<At> = state.regions.keys().copied().collect();
        for at in gone.into_iter().filter(|at| !seen.contains(at)) {
            let known = state.regions.remove(&at).expect("anahtar az önce okundu");
            for i in (0..1024).filter(|i| known.prints[*i] != 0) {
                touch(place(at, i));
                state.surfaces.remove(&place(at, i));
            }
        }
        for (at, (stamp, region)) in fresh {
            let mut prints = region.header.clone();
            let known = state.regions.get(&at);
            for i in 0..1024 {
                let old = known.map_or((0, 0), |k| (k.header[i], k.prints[i]));
                if region.header[i] == old.0 {
                    prints[i] = old.1;
                } else if same
                    .get(&place(at, i))
                    // Karşılaştırmadan beri yeni blok geldiyse artık aynı değildir.
                    .is_some_and(|serial| *serial == state.live.serial(place(at, i)))
                {
                    prints[i] = old.1;
                    state.surfaces.remove(&place(at, i));
                } else {
                    let live = state.live.serial(place(at, i));
                    prints[i] = with_live(prints[i], live);
                    touch(place(at, i));
                    state.surfaces.remove(&place(at, i));
                }
            }
            let known = Known {
                stamp: region::settled(stamp),
                header: region.header,
                prints,
            };
            state.regions.insert(at, known);
        }
        for (chunk, entry, surface) in reread {
            if state.entry(chunk) == entry {
                state.keep(chunk, entry, Arc::new(surface));
            }
        }
        state.reprint(dirty)
    }

    // ---- Diske yazılmamış bloklar ----

    pub fn overlay(&self, changes: &[BlockChange], when: SystemTime) -> Vec<(u8, At)> {
        let mut state = lock(&self.state);
        let changed = state.live.put(changes, when);
        state.renew(changed)
    }

    pub fn clear_overlay(&self) -> Vec<(u8, At)> {
        let mut state = lock(&self.state);
        let changed = state.live.clear();
        state.renew(changed)
    }

    // ---- Karo ----

    /// Karonun izi; özgün dokuyla çizilen ayrı sayılır.
    fn print(&self, atlas: &Atlas, zoom: u8, at: At) -> Option<u64> {
        let print = lock(&self.state).print(zoom, at)?;
        Some(if atlas.id == 0 {
            print
        } else {
            blend(print, atlas.id)
        })
    }

    pub fn tile(&self, atlas: &Atlas, zoom: u8, at: At) -> Option<Vec<u8>> {
        let print = self.print(atlas, zoom, at)?;
        if let Some(png) = self.cached(zoom, at, print) {
            return Some(png);
        }
        if zoom == 0 {
            return self.render(atlas, at, print).1;
        }
        let _one = lock(&self.building);
        // Beklerken başkası kurmuş olabilir.
        let print = self.print(atlas, zoom, at)?;
        if let Some(png) = self.cached(zoom, at, print) {
            return Some(png);
        }
        self.prepare(atlas, zoom, at);
        self.compose(atlas, zoom, at, print).1
    }

    /// `at` altındaki işi çekirdeklere böler. Sonuç disk önbelleğindedir.
    fn prepare(&self, atlas: &Atlas, zoom: u8, at: At) {
        let level = zoom.saturating_sub(3);
        let side = 1 << (zoom - level);
        let jobs: Vec<At> = {
            let state = lock(&self.state);
            let (x, z) = (at.0 * side, at.1 * side);
            let all = (0..side * side).map(|i| (x + i % side, z + i / side));
            all.filter(|at| state.print(level, *at).is_some()).collect()
        };
        spread(jobs.len(), |i| self.fill(atlas, level, jobs[i]));
    }

    /// Karo diskte güncel değilse üretir.
    fn fill(&self, atlas: &Atlas, zoom: u8, at: At) {
        let Some(print) = self.print(atlas, zoom, at) else {
            return;
        };
        if self.cached(zoom, at, print).is_some() {
            return;
        }
        if zoom == 0 {
            self.render(atlas, at, print);
        } else {
            self.compose(atlas, zoom, at, print);
        }
    }

    fn pixels(&self, atlas: &Atlas, zoom: u8, at: At) -> Option<Pixels> {
        let print = self.print(atlas, zoom, at)?;
        if let Some(rgba) = self.cached(zoom, at, print).and_then(|png| decode(&png)) {
            return Some(Pixels { rgba, whole: true });
        }
        Some(if zoom == 0 {
            self.render(atlas, at, print).0
        } else {
            self.compose(atlas, zoom, at, print).0
        })
    }

    fn compose(&self, atlas: &Atlas, zoom: u8, at: At, print: u64) -> (Pixels, Option<Vec<u8>>) {
        let mut pixels = Pixels {
            rgba: vec![0; TILE * TILE * 4],
            whole: true,
        };
        for (i, j) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            let child = (at.0 * 2 + i as i32, at.1 * 2 + j as i32);
            if let Some(part) = self.pixels(atlas, zoom - 1, child) {
                shrink(&part.rgba, &mut pixels.rgba, (i, j));
                pixels.whole &= part.whole;
            }
        }
        let png = self.store(zoom, at, print, &pixels);
        (pixels, png)
    }

    fn render(&self, atlas: &Atlas, at: At, print: u64) -> (Pixels, Option<Vec<u8>>) {
        let (surfaces, whole) = self.surfaces(around(at));
        let rgba = draw::area(
            (at.0 * draw::BLOCKS, at.1 * draw::BLOCKS),
            (draw::BLOCKS, draw::BLOCKS),
            atlas,
            draw::SCALE,
            |x, z| surfaces.get(&(x, z)).map(|s| &**s),
        );
        let pixels = Pixels { rgba, whole };
        let png = self.store(0, at, print, &pixels);
        (pixels, png)
    }

    /// Yakın karo: 32×32 blok, blok başına 16 piksel. Yalnızca özgün dokuyla; diske yazılmaz.
    pub fn close(&self, atlas: &Atlas, at: At) -> Option<Vec<u8>> {
        const SIDE: i32 = CLOSE_BLOCKS;
        if !atlas.is_original() {
            return None;
        }
        // Üstündeki zoom 0 karosu yoksa burada chunk da yoktur.
        let above = (at.0.div_euclid(4), at.1.div_euclid(4));
        lock(&self.state).print(0, above)?;
        let first = (at.0 * 2, at.1 * 2);
        let chunks = (-1..3).flat_map(|z| (-1..3).map(move |x| (first.0 + x, first.1 + z)));
        let (surfaces, _) = self.surfaces(chunks);
        let inside = [(0, 0), (1, 0), (0, 1), (1, 1)];
        if !inside
            .iter()
            .any(|(x, z)| surfaces.contains_key(&(first.0 + x, first.1 + z)))
        {
            return None;
        }
        let origin = (at.0 * SIDE, at.1 * SIDE);
        let find = |x, z| surfaces.get(&(x, z)).map(|s| &**s);
        let rgba = draw::area(origin, (SIDE, SIDE), atlas, PIXELS, find);
        png_file::encode(&rgba, TILE)
    }

    /// Verilen chunk'ların yüzeyleri. Okunamayan chunk listede olmaz.
    fn surfaces(&self, chunks: impl Iterator<Item = At>) -> (HashMap<At, Arc<Surface>>, bool) {
        let mut found = HashMap::new();
        let mut missing: Vec<At> = Vec::new();
        let dir = {
            let mut state = lock(&self.state);
            for chunk in chunks {
                if state.entry(chunk) == 0 {
                    continue;
                }
                match state.surface(chunk) {
                    Some(surface) => drop(found.insert(chunk, surface)),
                    None => missing.push(chunk),
                }
            }
            state.dir.clone()
        };
        let (fresh, whole) = read_chunks(&dir, missing, |region, chunk| {
            let found = self.load(region, chunk, None)?;
            Ok(found.map(|(surface, serial)| (serial, Arc::new(surface))))
        });

        let mut state = lock(&self.state);
        for (chunk, header, (serial, surface)) in fresh {
            let entry = with_live(header, serial);
            // Son yenilemeden yeni olanı saklama: yenileme eskisiyle karşılaştırdığını sanır.
            if state.entry(chunk) == entry {
                state.keep(chunk, entry, surface.clone());
            }
            found.insert(chunk, surface);
        }
        (found, whole)
    }

    fn registry(&self) -> Arc<Registry> {
        lock(&self.state).registry.clone()
    }

    /// Bekleyen bloklarla birlikte yüzey ve hangi hâllerinin konduğu. `written`: chunk yeni
    /// yazılmış, artık diskte de olanlar önce bırakılır.
    fn load(
        &self,
        region: &mut Region,
        chunk: At,
        written: Option<u32>,
    ) -> Result<Option<(Surface, Option<u64>)>, ReadError> {
        let registry = self.registry();
        let Some(bytes) = region.chunk(chunk)? else {
            return Ok(None);
        };
        let read = || {
            let Some(disk) = surface::read(&bytes, chunk, self.kind, &registry)? else {
                return Ok(None);
            };
            let live = {
                let mut state = lock(&self.state);
                if let Some(written) = written {
                    state.live.settle(chunk, &disk, written);
                }
                state.live.snapshot(chunk)
            };
            let (serial, edits) = live.map_or((None, Arc::default()), |(s, e)| (Some(s), e));
            Ok(Some((disk.surface(&edits)?, serial)))
        };
        read().map_err(|_: Broken| ReadError::Broken)
    }

    pub fn far_stamp(&self, atlas: &Atlas, at: At) -> Option<u64> {
        let print = lock(&self.state).print(0, at)?;
        Some(blend(blend(print, atlas.id), SOLID_VERSION))
    }

    pub fn far(&self, atlas: &Atlas, at: At) -> Option<Piece> {
        lock(&self.state).print(0, at)?;
        let (surfaces, _) = self.surfaces(around(at));
        let piece = far::piece(at, atlas, |x, z| surfaces.get(&(x, z)).map(|s| &**s));
        // Karoda yalnızca yarım chunk varsa çizilecek bir şey de yoktur.
        (!piece.solid.is_empty()).then_some(piece)
    }

    /// Okunamayan ve olmayan chunk'ları tahminle tamamlar.
    pub fn far_with(&self, atlas: &Atlas, at: At, guess: &dyn Guess) -> Option<Piece> {
        let origin = guess::corner(at.0, at.1, draw::BLOCKS)?;
        let (surfaces, _) = self.surfaces(around(at));
        if self.kind != World::Overworld || around(at).all(|at| surfaces.contains_key(&at)) {
            return self.far(atlas, at);
        }
        let terrain = guess::terrain(guess, self.kind, origin, draw::BLOCKS)?;
        let piece = far::piece(at, atlas, |x, z| {
            let real = surfaces.get(&(x, z)).map(|s| &**s);
            real.or_else(|| terrain.get(&(x, z)))
        });
        (!piece.solid.is_empty()).then_some(piece)
    }

    /// Verilen chunk'lar için: biri kaydedilince değişir, hiçbiri olmasa da bir sayıdır.
    fn stamp_of(&self, atlas: &Atlas, chunks: impl Iterator<Item = At>) -> u64 {
        let state = lock(&self.state);
        let start = blend(SOLID_VERSION, atlas.id);
        chunks.fold(start, |hash, at| blend(hash, state.entry(at)))
    }

    pub fn far_stamp_with(&self, atlas: &Atlas, at: At) -> Option<u64> {
        guess::corner(at.0, at.1, draw::BLOCKS)?;
        Some(self.stamp_of(atlas, around(at)))
    }

    pub fn stamp_with(&self, atlas: &Atlas, x: i32, z: i32) -> Option<u64> {
        guess::corner(x, z, slice_proto::solid::SIDE)?;
        let chunks = (0..16).map(|i| (x * 2 - 1 + i % 4, z * 2 - 1 + i / 4));
        Some(self.stamp_of(atlas, chunks))
    }

    pub fn places(&self) -> Vec<Place> {
        lock(&self.places).read(&region_dir(&self.world, self.kind))
    }

    // ---- 3B ----

    pub fn stamp(&self, atlas: &Atlas, x: i32, z: i32) -> Option<u64> {
        if !SOLID_AREA.contains(&x) || !SOLID_AREA.contains(&z) {
            return None;
        }
        let state = lock(&self.state);
        let mut any = false;
        // Çevredeki chunk'lar da gölgeyi, ışığı ve mağara ağızlarını etkiler.
        let chunks = (0..16).map(|i| (i % 4 - 1, i / 4 - 1));
        let start = blend(SOLID_VERSION, atlas.id);
        let stamp = chunks.fold(start, |hash, (i, j)| {
            let entry = state.entry((x * 2 + i, z * 2 + j));
            any |= entry != 0 && (0..2).contains(&i) && (0..2).contains(&j);
            blend(hash, entry)
        });
        any.then_some(stamp)
    }

    /// `guess` verilirse olmayan chunk'lar onunla tamamlanır.
    pub fn solid(&self, atlas: &Atlas, x: i32, z: i32, guess: Option<&dyn Guess>) -> Option<Piece> {
        if !SOLID_AREA.contains(&x) || !SOLID_AREA.contains(&z) {
            return None;
        }
        let registry = self.registry();
        let dir = region_dir(&self.world, self.kind);
        let corner = (x * 2 - 1, z * 2 - 1);
        // Diskten önce alınır: arada bırakılan blok zaten okunacak dosyadadır.
        let live: [Option<Snapshot>; 16] = {
            let state = lock(&self.state);
            std::array::from_fn(|i| {
                let i = i as i32;
                state.live.snapshot((corner.0 + i % 4, corner.1 + i / 4))
            })
        };
        let load = |region: &mut Region, at: At| {
            let Some(bytes) = region.chunk(at)? else {
                return Ok(None);
            };
            // On altı dev chunk belleği doldurmasın.
            if bytes.len() > solid::MAX_CHUNK {
                return Err(ReadError::Broken);
            }
            let good = surface::read(&bytes, at, self.kind, &registry);
            Ok(good
                .map_err(|_| ReadError::Broken)?
                .is_some()
                .then_some(bytes))
        };
        let rows: [Mutex<Read<Vec<u8>>>; 4] = Default::default();
        spread(rows.len(), |row| {
            let chunks = (0..4).map(|i| (corner.0 + i, corner.1 + row as i32));
            *lock(&rows[row]) = read_chunks(&dir, chunks.collect(), load).0;
        });
        let rows = rows.map(|row| row.into_inner().unwrap_or_else(PoisonError::into_inner));
        let mut chunks: [Option<surface::Chunk>; 16] = Default::default();
        for (at, _, bytes) in rows.iter().flatten() {
            let place = (at.1 - corner.1) * 4 + at.0 - corner.0;
            chunks[place as usize] = surface::read(bytes, *at, self.kind, &registry)
                .ok()
                .flatten();
        }
        let ground = match guess {
            Some(guess) if chunks.iter().any(Option::is_none) => {
                Ground::guess(guess, self.kind, x, z)
            }
            _ => None,
        };
        // Tahmini chunk'a konmaz: arazisi başka olabilir.
        let live = Pending::new(&std::array::from_fn(|i| {
            live[i].clone().filter(|_| chunks[i].is_some())
        }));
        let blocks = ground.as_ref().map(Ground::palette);
        if let (Some(ground), Some(blocks)) = (&ground, &blocks) {
            for (i, chunk) in chunks.iter_mut().enumerate() {
                chunk.get_or_insert_with(|| ground.chunk(i, blocks));
            }
        }
        solid::piece(&chunks, &live, self.kind, atlas)
    }

    // ---- Sahne ----

    /// Alanın, her kare için ayrı değişikliklerle çizilmiş PNG'leri. Önbelleklere dokunmaz.
    pub fn scenes(
        &self,
        atlas: &Atlas,
        [x0, z0, x1, z1]: [i32; 4],
        scale: u32,
        frames: &[Vec<BlockChange>],
    ) -> Option<Vec<Vec<u8>>> {
        const FAR: i32 = 30_000_000;
        let inside = |v: i32| (-FAR..=FAR).contains(&v);
        if ![x0, z0, x1, z1].into_iter().all(inside)
            || !(1..=MAX_AREA).contains(&(x1 - x0))
            || !(1..=MAX_AREA).contains(&(z1 - z0))
            || !scale.is_multiple_of(draw::SCALE as u32)
            || !(1..=MAX_SCALE).contains(&scale)
            || (x1 - x0) as u64 * (z1 - z0) as u64 * scale as u64 * scale as u64 > MAX_PIXELS
            || frames.len() > MAX_FRAMES
            || frames.iter().map(Vec::len).sum::<usize>() > MAX_CHANGES
        {
            return None;
        }

        // Alanın gölgesini etkileyen çevre de okunur, oradaki değişiklikler de uygulanır.
        let span = |from: i32, to: i32| (from - draw::BORDER) >> 4..=(to + draw::BORDER - 1) >> 4;
        let (across, down) = (span(x0, x1), span(z0, z1));
        let mut edits: HashMap<At, Vec<Edits>> = HashMap::new();
        for (frame, changes) in frames.iter().enumerate() {
            for change in changes {
                let chunk = (change.x >> 4, change.z >> 4);
                if !across.contains(&chunk.0) || !down.contains(&chunk.1) {
                    continue;
                }
                let name = change.block.as_deref().unwrap_or("minecraft:air");
                let edit = Edit {
                    style: change.block.as_deref().map_or(AIR, blocks::parse),
                    look: name.to_owned(),
                };
                let column = ((change.z & 15) * 16 + (change.x & 15)) as usize;
                let edits = edits.entry(chunk);
                // Aynı bloğa ikinci değişiklik öncekini ezer.
                edits.or_insert_with(|| vec![Edits::new(); frames.len()])[frame]
                    .insert((change.y, column), edit);
            }
        }

        let registry = self.registry();
        let chunks = down.flat_map(|z| across.clone().map(move |x| (x, z)));
        let dir = region_dir(&self.world, self.kind);
        // Chunk bir kez açılır; yüzeyi yalnızca değişikliği farklı olan kareler için hesaplanır.
        let (read, _) = read_chunks(&dir, chunks.collect(), |region, at| {
            let Some(bytes) = region.chunk(at)? else {
                return Ok(None);
            };
            let read = || {
                let Some(chunk) = surface::read(&bytes, at, self.kind, &registry)? else {
                    return Ok(None);
                };
                let Some(edits) = edits.get(&at) else {
                    return Ok(Some(vec![Arc::new(chunk.surface(&Edits::new())?)]));
                };
                let mut surfaces: Vec<Arc<Surface>> = Vec::with_capacity(edits.len());
                for (i, edit) in edits.iter().enumerate() {
                    surfaces.push(match edits[..i].iter().position(|old| old == edit) {
                        Some(same) => surfaces[same].clone(),
                        None => Arc::new(chunk.surface(edit)?),
                    });
                }
                Ok(Some(surfaces))
            };
            read().map_err(|_: Broken| ReadError::Broken)
        });
        let surfaces: HashMap<At, Vec<Arc<Surface>>> =
            read.into_iter().map(|(at, _, each)| (at, each)).collect();
        let shown = |x: i32, z: i32| {
            (x0 >> 4..=(x1 - 1) >> 4).contains(&x) && (z0 >> 4..=(z1 - 1) >> 4).contains(&z)
        };
        if !surfaces.keys().any(|at| shown(at.0, at.1)) {
            return None;
        }

        let size = (x1 - x0, z1 - z0);
        // Özgün doku 16 pikselde gerçek ayrıntısıyla çizilir.
        let sharp = atlas.is_original() && scale.is_multiple_of(PIXELS as u32);
        let pixels = if sharp { PIXELS } else { draw::SCALE };
        let pngs: Vec<Mutex<Option<Vec<u8>>>> = frames.iter().map(|_| Mutex::default()).collect();
        spread(pngs.len(), |frame| {
            let rgba = draw::area((x0, z0), size, atlas, pixels, |x, z| {
                let each = surfaces.get(&(x, z))?;
                // Değişmeyen chunk'ın tek yüzeyi bütün karelerindir.
                each.get(frame).or(each.first()).map(|s| &**s)
            });
            let width = size.0 as usize * pixels;
            let times = scale as usize / pixels;
            *lock(&pngs[frame]) = png_file::encode(&enlarge(rgba, width, times), width * times);
        });
        let take = |png: Mutex<_>| png.into_inner().unwrap_or_else(PoisonError::into_inner);
        pngs.into_iter().map(take).collect()
    }

    // ---- Disk önbelleği: 8 bayt iz + PNG ----

    fn path(&self, zoom: u8, (x, z): At) -> PathBuf {
        self.cache.join(format!("{zoom}/{x}.{z}.karo"))
    }

    fn cached(&self, zoom: u8, at: At, print: u64) -> Option<Vec<u8>> {
        let mut bytes = std::fs::read(self.path(zoom, at)).ok()?;
        if bytes.first_chunk() != Some(&print.to_le_bytes()) {
            return None;
        }
        bytes.drain(..8);
        // Elektrik kesilmesiyle yarım kalmış dosyayı PNG'nin son parçasından tanı.
        bytes.ends_with(b"IEND\xae\x42\x60\x82").then_some(bytes)
    }

    fn store(&self, zoom: u8, at: At, print: u64, pixels: &Pixels) -> Option<Vec<u8>> {
        static COUNT: AtomicU64 = AtomicU64::new(0);
        let png = png_file::encode(&pixels.rgba, TILE)?;
        if pixels.whole {
            let path = self.path(zoom, at);
            let count = COUNT.fetch_add(1, Ordering::Relaxed);
            let part = path.with_extension(format!("{}-{count}.part", std::process::id()));
            let bytes = [&print.to_le_bytes()[..], &png].concat();
            // Yazılamayan önbellek haritayı durdurmaz, yalnızca yavaşlatır.
            let _ = std::fs::create_dir_all(self.cache.join(zoom.to_string()));
            let done = std::fs::write(&part, bytes).and_then(|()| std::fs::rename(&part, path));
            if done.is_err() {
                let _ = std::fs::remove_file(&part);
            }
        }
        Some(png)
    }
}

impl State {
    fn print(&self, zoom: u8, at: At) -> Option<u64> {
        self.levels.get(zoom as usize)?.get(&at).copied()
    }

    /// Chunk'ın diskteki ve üstüne konanlarla birlikte hâli; chunk yoksa 0.
    fn entry(&self, chunk: At) -> u64 {
        let known = self.regions.get(&region_of(chunk));
        let header = known.map_or(0, |known| known.header[region::index(chunk)]);
        with_live(header, self.live.serial(chunk))
    }

    /// Bekleyen blokları değişen chunk'ların izlerini ve karolarını yeniler.
    fn renew(&mut self, chunks: impl IntoIterator<Item = At>) -> Vec<(u8, At)> {
        let mut dirty = HashSet::new();
        for chunk in chunks {
            let entry = self.entry(chunk);
            if entry == 0 {
                continue;
            }
            if let Some(known) = self.regions.get_mut(&region_of(chunk)) {
                known.prints[region::index(chunk)] = entry;
            }
            self.surfaces.remove(&chunk);
            dirty.extend(touched(chunk));
        }
        self.reprint(dirty)
    }

    fn surface(&mut self, chunk: At) -> Option<Arc<Surface>> {
        self.clock += 1;
        let entry = self.entry(chunk);
        let kept = self.surfaces.get_mut(&chunk)?;
        kept.used = self.clock;
        (kept.entry == entry).then(|| kept.surface.clone())
    }

    fn keep(&mut self, chunk: At, entry: u64, surface: Arc<Surface>) {
        if self.surfaces.len() >= MAX_SURFACES {
            // En uzun süredir bakılmayan çeyreği at.
            let mut ages: Vec<u64> = self.surfaces.values().map(|kept| kept.used).collect();
            let (_, &mut limit, _) = ages.select_nth_unstable(MAX_SURFACES / 4);
            self.surfaces.retain(|_, kept| kept.used > limit);
        }
        self.clock += 1;
        let used = self.clock;
        let kept = Kept {
            entry,
            used,
            surface,
        };
        self.surfaces.insert(chunk, kept);
    }

    /// Verilen zoom 0 karolarının izlerini ve üstlerini yeniler; değişenleri döndürür.
    fn reprint(&mut self, mut dirty: HashSet<At>) -> Vec<(u8, At)> {
        let mut changed = Vec::new();
        for zoom in 0..=MAX_ZOOM {
            let mut above = HashSet::new();
            for at in dirty {
                let new = if zoom == 0 {
                    self.leaf(at)
                } else {
                    let below = &self.levels[zoom as usize - 1];
                    let children = [(0, 0), (1, 0), (0, 1), (1, 1)]
                        .map(|(i, j)| below.get(&(at.0 * 2 + i, at.1 * 2 + j)).copied());
                    children.iter().any(Option::is_some).then(|| {
                        let prints = children.iter().map(|c| c.unwrap_or(0));
                        prints.fold(RENDER_VERSION, blend)
                    })
                };
                let level = &mut self.levels[zoom as usize];
                let old = match new {
                    Some(print) => level.insert(at, print),
                    None => level.remove(&at),
                };
                if old != new {
                    changed.push((zoom, at));
                    above.insert((at.0.div_euclid(2), at.1.div_euclid(2)));
                }
            }
            dirty = above;
        }
        changed
    }

    fn leaf(&self, tile: At) -> Option<u64> {
        let mut any = false;
        let print = around(tile).fold(RENDER_VERSION, |hash, chunk| {
            let known = self.regions.get(&region_of(chunk));
            let print = known.map_or(0, |known| known.prints[region::index(chunk)]);
            let inside = (chunk.0.div_euclid(CHUNKS), chunk.1.div_euclid(CHUNKS)) == tile;
            any |= inside && print != 0;
            blend(hash, print)
        });
        any.then_some(print)
    }
}

/// Karoyu etkileyen chunk'lar.
fn around(tile: At) -> impl Iterator<Item = At> {
    let span = -draw::MARGIN..CHUNKS + draw::MARGIN;
    let xs = span.clone();
    span.flat_map(move |z| {
        xs.clone()
            .map(move |x| (tile.0 * CHUNKS + x, tile.1 * CHUNKS + z))
    })
}

// ---- Piksel ----

/// `from`'u yarıya küçültüp `to`'nun `(i, j)` çeyreğine yazar.
fn shrink(from: &[u8], to: &mut [u8], (i, j): (usize, usize)) {
    const HALF: usize = TILE / 2;
    let small = halve(from, TILE);
    for (z, row) in small.as_chunks::<{ HALF * 4 }>().0.iter().enumerate() {
        let at = ((j * HALF + z) * TILE + i * HALF) * 4;
        to[at..at + row.len()].copy_from_slice(row);
    }
}

/// Kare resmi yarı boyuta indirir; saydam pikseller rengi etkilemez.
pub fn halve(from: &[u8], width: usize) -> Vec<u8> {
    let half = width / 2;
    let mut to = vec![0; half * half * 4];
    for z in 0..half {
        for x in 0..half {
            let mut sum = [0u32; 4];
            for (u, v) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let at = ((z * 2 + v) * width + x * 2 + u) * 4;
                let alpha = from[at + 3] as u32;
                for (sum, value) in sum.iter_mut().zip(&from[at..at + 3]) {
                    *sum += *value as u32 * alpha;
                }
                sum[3] += alpha;
            }
            let at = (z * half + x) * 4;
            for c in 0..3 {
                to[at + c] = sum[c].checked_div(sum[3]).unwrap_or(0) as u8;
            }
            to[at + 3] = (sum[3] / 4) as u8;
        }
    }
    to
}

/// En yakın komşuyla `times` kat büyütür: pikseller keskin kalır.
fn enlarge(rgba: Vec<u8>, width: usize, times: usize) -> Vec<u8> {
    if times == 1 {
        return rgba;
    }
    let mut out = Vec::with_capacity(rgba.len() * times * times);
    for row in rgba.chunks_exact(width * 4) {
        let start = out.len();
        for pixel in row.as_chunks::<4>().0 {
            for _ in 0..times {
                out.extend(pixel);
            }
        }
        let end = out.len();
        for _ in 1..times {
            out.extend_from_within(start..end);
        }
    }
    out
}

/// Kendi önbelleğimizdeki PNG'yi açar; beklenmeyen boyut ya da biçim `None`.
fn decode(png: &[u8]) -> Option<Vec<u8>> {
    let mut reader = png::Decoder::new(std::io::Cursor::new(png))
        .read_info()
        .ok()?;
    let info = reader.info();
    if (info.width, info.height) != (TILE as u32, TILE as u32) {
        return None;
    }
    let mut bytes = vec![0; reader.output_buffer_size()?];
    let frame = reader.next_frame(&mut bytes).ok()?;
    match frame.color_type {
        png::ColorType::Rgba => Some(bytes),
        png::ColorType::Rgb => {
            let (pixels, _) = bytes.as_chunks::<3>();
            Some(
                pixels
                    .iter()
                    .flat_map(|p| [p[0], p[1], p[2], 255])
                    .collect(),
            )
        }
        _ => None,
    }
}
