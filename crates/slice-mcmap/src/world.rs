//! Bir boyutun (dünya, Nether, End) durumu: bölge başlıkları, karo izleri, yüzey ve disk önbelleği.
//!
//! Her karonun bir *izi* vardır: onu etkileyen bütün chunk'ların başlık girdilerinin özeti.
//! Üst zoom'un izi dört çocuğununkinden türer. İz diskteki karoyla birlikte saklanır; tutmuyorsa
//! karo eskidir. Böylece servis kapalıyken değişen dünya da kendiliğinden yenilenir.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use slice_proto::World;

use crate::MAX_ZOOM;
use crate::draw::{self, TILE};
use crate::region::{self, Header, ReadError, Region, Stamp};
use crate::surface::{self, Surface};

/// Çizim değişince artır: eski önbellek geçersiz olur.
const RENDER_VERSION: u64 = 1;
/// Bellekteki yüzey sayısı; biri yaklaşık 6 KB.
const MAX_SURFACES: usize = 4096;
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
    dir: PathBuf,
    regions: HashMap<At, Known>,
    /// Zoom başına karo → iz.
    levels: [HashMap<At, u64>; MAX_ZOOM as usize + 1],
    surfaces: HashMap<At, Kept>,
    clock: u64,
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
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn blend(hash: u64, value: u64) -> u64 {
    let hash = (hash ^ value).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    hash ^ hash >> 29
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
fn region_dir(world: &Path, kind: World) -> PathBuf {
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
    let found = places.iter().find(|dir| dir.is_dir());
    found.unwrap_or(&places[0]).clone()
}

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
        let mut again = Vec::new();
        {
            let state = lock(&self.state);
            for (at, (_, region)) in &fresh {
                let Some(known) = state.regions.get(at) else {
                    continue;
                };
                for i in 0..1024 {
                    let chunk = (at.0 * 32 + i as i32 % 32, at.1 * 32 + i as i32 / 32);
                    if region.header[i] != 0
                        && region.header[i] != known.header[i]
                        && let Some(kept) = state.surfaces.get(&chunk)
                    {
                        again.push((chunk, kept.surface.clone()));
                    }
                }
            }
        }
        let mut same = HashSet::new();
        let mut reread = Vec::new();
        for (chunk, old) in again {
            let (_, region) = fresh.get_mut(&region_of(chunk)).expect("yukarıda bulundu");
            if let Ok(Some(surface)) = self.load(region, chunk) {
                if surface == *old {
                    same.insert(chunk);
                }
                reread.push((chunk, region.header[region::index(chunk)], surface));
            }
        }

        let mut state = lock(&self.state);
        let state = &mut *state;
        state.dir = dir;
        let mut dirty: HashSet<At> = HashSet::new();
        let mut touch = |chunk: At| {
            // Chunk, komşu karoların gölgesini de etkiler.
            for x in (chunk.0 - draw::MARGIN)..=(chunk.0 + draw::MARGIN) {
                for z in (chunk.1 - draw::MARGIN)..=(chunk.1 + draw::MARGIN) {
                    dirty.insert((x.div_euclid(CHUNKS), z.div_euclid(CHUNKS)));
                }
            }
        };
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
                } else if same.contains(&place(at, i)) {
                    prints[i] = old.1;
                    state.surfaces.remove(&place(at, i));
                } else {
                    touch(place(at, i));
                    state.surfaces.remove(&place(at, i));
                }
            }
            let known = Known {
                stamp,
                header: region.header,
                prints,
            };
            state.regions.insert(at, known);
        }
        for (chunk, entry, surface) in reread {
            state.keep(chunk, entry, Arc::new(surface));
        }
        state.reprint(dirty)
    }

    // ---- Karo ----

    pub fn tile(&self, zoom: u8, at: At) -> Option<Vec<u8>> {
        let print = lock(&self.state).print(zoom, at)?;
        if let Some(png) = self.cached(zoom, at, print) {
            return Some(png);
        }
        if zoom == 0 {
            return self.render(at, print).1;
        }
        let _one = lock(&self.building);
        // Beklerken başkası kurmuş olabilir.
        let print = lock(&self.state).print(zoom, at)?;
        if let Some(png) = self.cached(zoom, at, print) {
            return Some(png);
        }
        self.prepare(zoom, at);
        self.compose(zoom, at, print).1
    }

    /// `at` altındaki işi çekirdeklere böler. Sonuç disk önbelleğindedir.
    fn prepare(&self, zoom: u8, at: At) {
        let level = zoom.saturating_sub(3);
        let side = 1 << (zoom - level);
        let jobs: Vec<At> = {
            let state = lock(&self.state);
            let (x, z) = (at.0 * side, at.1 * side);
            let all = (0..side * side).map(|i| (x + i % side, z + i / side));
            all.filter(|at| state.print(level, *at).is_some()).collect()
        };
        let next = AtomicUsize::new(0);
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get().min(8));
        std::thread::scope(|scope| {
            for _ in 0..cores.min(jobs.len()) {
                scope.spawn(|| {
                    while let Some(&at) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) {
                        self.fill(level, at);
                    }
                });
            }
        });
    }

    /// Karo diskte güncel değilse üretir.
    fn fill(&self, zoom: u8, at: At) {
        // Kilit bu satırda bırakılmalı; çizim onu yeniden ister.
        let print = lock(&self.state).print(zoom, at);
        let Some(print) = print else {
            return;
        };
        if self.cached(zoom, at, print).is_some() {
            return;
        }
        if zoom == 0 {
            self.render(at, print);
        } else {
            self.compose(zoom, at, print);
        }
    }

    fn pixels(&self, zoom: u8, at: At) -> Option<Pixels> {
        let print = lock(&self.state).print(zoom, at)?;
        if let Some(rgba) = self.cached(zoom, at, print).and_then(|png| decode(&png)) {
            return Some(Pixels { rgba, whole: true });
        }
        Some(if zoom == 0 {
            self.render(at, print).0
        } else {
            self.compose(zoom, at, print).0
        })
    }

    fn compose(&self, zoom: u8, at: At, print: u64) -> (Pixels, Option<Vec<u8>>) {
        let mut pixels = Pixels {
            rgba: vec![0; TILE * TILE * 4],
            whole: true,
        };
        for (i, j) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            let child = (at.0 * 2 + i as i32, at.1 * 2 + j as i32);
            if let Some(part) = self.pixels(zoom - 1, child) {
                shrink(&part.rgba, &mut pixels.rgba, (i, j));
                pixels.whole &= part.whole;
            }
        }
        let png = self.store(zoom, at, print, &pixels);
        (pixels, png)
    }

    fn render(&self, at: At, print: u64) -> (Pixels, Option<Vec<u8>>) {
        let (surfaces, whole) = self.surfaces(at);
        let rgba = draw::tile(at, |x, z| surfaces.get(&(x, z)).map(|s| &**s));
        let pixels = Pixels { rgba, whole };
        let png = self.store(0, at, print, &pixels);
        (pixels, png)
    }

    /// Karonun ve bir chunk çevresinin yüzeyleri. Okunamayan chunk listede olmaz.
    fn surfaces(&self, tile: At) -> (HashMap<At, Arc<Surface>>, bool) {
        let mut found = HashMap::new();
        let mut missing: Vec<At> = Vec::new();
        let dir = {
            let mut state = lock(&self.state);
            for chunk in around(tile) {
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
        missing.sort_by_key(|chunk| region_of(*chunk));

        let mut whole = true;
        let mut fresh = Vec::new();
        for group in missing.chunk_by(|a, b| region_of(*a) == region_of(*b)) {
            let path = dir.join(region::file_name(region_of(group[0])));
            let Ok(mut region) = Region::open(&path) else {
                whole = false;
                continue;
            };
            for &chunk in group {
                let mut result = self.load(&mut region, chunk);
                if result.is_err()
                    && let Ok(again) = Region::open(&path)
                {
                    // Tam okurken sunucu chunk'ı taşımış olabilir: taze başlıkla bir kez daha.
                    region = again;
                    result = self.load(&mut region, chunk);
                }
                match result {
                    Ok(Some(surface)) => {
                        let entry = region.header[region::index(chunk)];
                        fresh.push((chunk, entry, Arc::new(surface)));
                    }
                    Ok(None) | Err(ReadError::Broken) => {}
                    Err(ReadError::Io) => whole = false,
                }
            }
        }

        let mut state = lock(&self.state);
        for (chunk, entry, surface) in fresh {
            // Son yenilemeden yeni olanı saklama: yenileme eskisiyle karşılaştırdığını sanır.
            if state.entry(chunk) == entry {
                state.keep(chunk, entry, surface.clone());
            }
            found.insert(chunk, surface);
        }
        (found, whole)
    }

    fn load(&self, region: &mut Region, chunk: At) -> Result<Option<Surface>, ReadError> {
        let Some(bytes) = region.chunk(chunk)? else {
            return Ok(None);
        };
        surface::read(&bytes, chunk, self.kind).map_err(|_| ReadError::Broken)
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
        let png = encode(&pixels.rgba)?;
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

    fn entry(&self, chunk: At) -> u64 {
        let known = self.regions.get(&region_of(chunk));
        known.map_or(0, |known| known.header[region::index(chunk)])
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
    for z in 0..HALF {
        for x in 0..HALF {
            let mut sum = [0u32; 4];
            for (u, v) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let at = ((z * 2 + v) * TILE + x * 2 + u) * 4;
                let alpha = from[at + 3] as u32;
                for (sum, value) in sum.iter_mut().zip(&from[at..at + 3]) {
                    *sum += *value as u32 * alpha;
                }
                sum[3] += alpha;
            }
            let at = ((j * HALF + z) * TILE + i * HALF + x) * 4;
            for c in 0..3 {
                to[at + c] = sum[c].checked_div(sum[3]).unwrap_or(0) as u8;
            }
            to[at + 3] = (sum[3] / 4) as u8;
        }
    }
}

fn encode(rgba: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, TILE as u32, TILE as u32);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    let (pixels, _) = rgba.as_chunks::<4>();
    let opaque: Option<Vec<u8>> = pixels.iter().all(|p| p[3] == 255).then(|| {
        let rgb = pixels.iter().flat_map(|p| [p[0], p[1], p[2]]);
        rgb.collect()
    });
    encoder.set_color(match opaque {
        Some(_) => png::ColorType::Rgb,
        None => png::ColorType::Rgba,
    });
    let mut writer = encoder.write_header().ok()?;
    writer
        .write_image_data(opaque.as_deref().unwrap_or(rgba))
        .ok()?;
    writer.finish().ok()?;
    Some(out)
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
