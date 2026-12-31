//! Haritayı `slice-mcmap`'e çizdirir: ne zaman açılır, yenilenir ve önceden hazırlanır.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Component, Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError, RwLock, TryLockError, Weak,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime},
};

use axum::body::Bytes;
use slice_mcmap::{Atlas, BlockChange, MAX_CHANGES, MAX_ZOOM, Map, guess_far, guess_near};
use slice_proto::{Event, MapInfo, Place, Position, ServerId, Tile, World};
use tokio::sync::broadcast;

use crate::{
    PieceRequest, Result, TileRequest, TileSource, harm, level,
    modtex::{self, Jar},
    rustmaps::{self, Islands},
    seedmap::Guessed,
};

const CACHE: &str = "slice-harita";
const WORLDS: [World; 3] = [World::Overworld, World::Nether, World::End];

/// Zoom 0'da karonun kenarı, blok.
const BLOCKS: i32 = 128;
/// Karonun kenarı, piksel.
const SIDE: i32 = 512;
/// Bellekte tutulan 3B parçaların toplamı; yaklaşık 500 parça.
const PIECES: usize = 128 << 20;

struct Open {
    world: PathBuf,
    map: Arc<Map>,
    /// Çizerken kullanılan doku klasörleri: önce oyununki, sonra modlarınki.
    textures: Vec<PathBuf>,
}

#[derive(Default)]
struct Slot {
    map: Mutex<Option<Open>>,
    /// Kullanılması gereken doku klasörü; harita sonraki işte buna geçer.
    textures: Mutex<Option<PathBuf>>,
    /// Son bakılan mod jar'ları ve dokuları çıkarılanların klasörleri.
    mods: Mutex<(Vec<Jar>, Vec<PathBuf>)>,
    /// Son 3B parçanın tahmini; eskiyen parçalar aynısıyla yenilenir.
    guess: Mutex<Option<Guessed>>,
    /// Dünya yokken harita soruldu; oluşunca haber verilmeli.
    missed: AtomicBool,
    /// Kapatılmadan önceki karolar: yeniden açılınca kaybolanlar da duyurulsun.
    before: Mutex<[Vec<Tile>; 3]>,
    /// Sunucu siliniyor: yeni iş alma.
    closed: AtomicBool,
    /// Dosyaya dokunan her iş okur olarak tutar; silme hepsinin bitmesini bekler.
    busy: RwLock<()>,
    preparing: [AtomicBool; 3],
    prepared: Mutex<[Option<Instant>; 3]>,
}

/// Bir yenilemede eskimiş parçalar en çok bu kadar süre yeniden örülür. Gerisi sonraki
/// yenilemelere kalır; oyun kaydedince haber seli olmaz.
const RENEW: Duration = Duration::from_millis(500);
/// Uzak zoom'lar en çok bu sıklıkta baştan hazırlanır; arada istenen karo o an çizilir.
const PREPARE: Duration = Duration::from_secs(60);

fn mixed(a: impl Hash, b: impl Hash) -> u64 {
    let mut hash = DefaultHasher::new();
    (a, b).hash(&mut hash);
    hash.finish()
}

fn finished(piece: Option<slice_mcmap::Piece>, stop: &AtomicBool) -> Option<Bytes> {
    let piece = piece.filter(|_| !stop.load(Ordering::Relaxed))?;
    Some(piece.write().into())
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct Spot {
    server: ServerId,
    world: World,
    /// Ufuk parçası: `x` ve `z` zoom 0 karosununki.
    far: bool,
    x: i32,
    z: i32,
}

impl Spot {
    /// `guess`: gezilmemiş yerler de hesaplanıp doldurulacak.
    fn stamp(&self, map: &Map, guess: Option<&Guessed>) -> Option<u64> {
        if let Some(guess) = guess {
            let stamp = if self.far {
                map.far_stamp_with(self.world, self.x, self.z)
            } else {
                map.stamp_with(self.world, self.x, self.z)
            };
            return Some(mixed(stamp?, guess.key));
        }
        if self.far {
            map.far_stamp(self.world, self.x, self.z)
        } else {
            map.stamp(self.world, self.x, self.z)
        }
    }

    fn draw(&self, map: &Map, guess: Option<&Guessed>, stop: &Arc<AtomicBool>) -> Option<Bytes> {
        if let Some(guess) = guess {
            let land = guess.land(stop.clone());
            let piece = if self.far {
                map.far_with(&land, self.world, self.x, self.z)
            } else {
                map.solid_with(&land, self.world, self.x, self.z)
            };
            // Yarıda kesilen hesap eksik parça verir.
            return finished(piece, stop);
        }
        let piece = if self.far {
            map.far(self.world, self.x, self.z)
        } else {
            map.solid(self.world, self.x, self.z)
        };
        Some(piece?.write().into())
    }

    /// Dünya klasörü yokken: yalnızca tahmin.
    fn dream(&self, atlas: &Atlas, guess: &Guessed, stop: &Arc<AtomicBool>) -> Option<Bytes> {
        let land = guess.land(stop.clone());
        let piece = if self.far {
            guess_far(&land, atlas, self.world, self.x, self.z)
        } else {
            guess_near(&land, atlas, self.world, self.x, self.z)
        };
        finished(piece, stop)
    }

    /// Parçanın içinde kaldığı zoom 0 karosu.
    fn tile(&self) -> (World, i32, i32) {
        let side = if self.far { 1 } else { 4 };
        (self.world, self.x.div_euclid(side), self.z.div_euclid(side))
    }
}

struct Kept {
    stamp: u64,
    bytes: Bytes,
    /// En son istendiği ve örüldüğü sıra.
    used: u64,
    drawn: u64,
}

/// Örülmüş 3B parçalar; `Map::stamp` değiştiyse eskimiştir.
#[derive(Default)]
struct Pieces {
    kept: HashMap<Spot, Kept>,
    size: usize,
    clock: u64,
}

impl Pieces {
    fn get(&mut self, spot: &Spot, stamp: u64) -> Option<Bytes> {
        self.clock += 1;
        let kept = self.kept.get_mut(spot)?;
        kept.used = self.clock;
        (kept.stamp == stamp).then(|| kept.bytes.clone())
    }

    fn put(&mut self, spot: Spot, stamp: u64, bytes: Bytes) {
        self.clock += 1;
        self.size += bytes.len();
        let kept = Kept {
            stamp,
            bytes,
            used: self.clock,
            drawn: self.clock,
        };
        if let Some(old) = self.kept.insert(spot, kept) {
            self.size -= old.bytes.len();
        }
        while self.size > PIECES {
            let oldest = self.kept.iter().min_by_key(|(_, kept)| kept.used);
            let Some(spot) = oldest.map(|(spot, _)| spot.clone()) else {
                break;
            };
            self.remove(&spot);
        }
    }

    /// Eskiyen parçanın yenisi. İstenmiş sayılmaz: yer açarken sırası değişmez.
    fn renew(&mut self, spot: Spot, stamp: u64, bytes: Bytes) {
        let used = self.kept.get(&spot).map(|kept| kept.used);
        self.put(spot.clone(), stamp, bytes);
        if let (Some(kept), Some(used)) = (self.kept.get_mut(&spot), used) {
            kept.used = used;
        }
    }

    fn remove(&mut self, spot: &Spot) {
        if let Some(old) = self.kept.remove(spot) {
            self.size -= old.bytes.len();
        }
    }

    fn drop_server(&mut self, server: &ServerId) {
        self.kept.retain(|spot, _| spot.server != *server);
        self.size = self.kept.values().map(|kept| kept.bytes.len()).sum();
    }
}

/// Canlı değişiklikler en çok bu sıklıkta duyurulur: patlama tek haber olur, pistonlu makine
/// parçaları saniyede sekiz kezden çok ördürmez.
const TELL: Duration = Duration::from_millis(125);
const TELL_FAR: Duration = Duration::from_secs(3);
/// Harita hiç açılmamışken tutulan blok.
const EARLY: usize = 50_000;
/// `Event::Tiles` içinde tek bir 3B parça: 32×32 blokluk yakın karonun ızgarası.
const PIECE: u8 = u8::MAX;

/// Oyunun içindeki aracıdan gelen değişiklikler.
#[derive(Default)]
struct Feed {
    waiting: Mutex<Waiting>,
}

#[derive(Default)]
struct Waiting {
    early: VecDeque<(SystemTime, World, Vec<BlockChange>)>,
    /// Duyurulacak yakın karolar ve parçalar, uzak karolar; dünya başına.
    near: [HashSet<Tile>; 3],
    far: [HashSet<Tile>; 3],
    told: Option<Instant>,
    told_far: Option<Instant>,
    /// Bir iş parçacığı süresi dolunca duyuracak.
    telling: bool,
}

impl Waiting {
    fn keep(&mut self, when: SystemTime, world: World, changes: Vec<BlockChange>) {
        self.early.push_back((when, world, changes));
        let mut count: usize = self.early.iter().map(|(.., all)| all.len()).sum();
        while count > EARLY
            && let Some((.., old)) = self.early.pop_front()
        {
            count -= old.len();
        }
    }
}

fn place_of(world: World) -> usize {
    WORLDS.iter().position(|w| *w == world).unwrap_or(0)
}

/// Bloğun göründüğü 3B parçalar: kenardaysa komşununki de, yan yüzü ve köşe gölgesi değişir.
/// Işığı daha uzağa düşerse o parçayı sıradaki yenileme bulur.
fn pieces_of(change: &BlockChange) -> impl Iterator<Item = Tile> + use<> {
    let near = |v: i32| (v.saturating_sub(1) >> 5)..=(v.saturating_add(1) >> 5);
    let (xs, zs) = (near(change.x), near(change.z));
    zs.flat_map(move |z| {
        let xs = xs.clone();
        xs.map(move |x| Tile { zoom: PIECE, x, z })
    })
}

/// Bütün sunucuların haritaları. Çağrılar beklemelidir.
pub struct Maps {
    slots: Mutex<HashMap<ServerId, Arc<Slot>>>,
    feeds: Mutex<HashMap<ServerId, Arc<Feed>>>,
    pieces: Mutex<Pieces>,
    /// Aynı sürümdeki sunucular atlası paylaşır.
    atlases: Mutex<HashMap<Vec<PathBuf>, Weak<Atlas>>>,
    /// Açılmış jar'lar; aynı anda tek jar açılır.
    unpacked: Mutex<HashMap<Jar, Option<PathBuf>>>,
    /// Rust sunucularınınkiler.
    islands: Islands,
    events: broadcast::Sender<Event>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Maps {
    pub fn new(events: broadcast::Sender<Event>) -> Self {
        Self {
            slots: Mutex::default(),
            feeds: Mutex::default(),
            pieces: Mutex::default(),
            atlases: Mutex::default(),
            unpacked: Mutex::default(),
            islands: Islands::default(),
            events,
        }
    }

    fn slot(&self, server: &ServerId) -> Arc<Slot> {
        lock(&self.slots).entry(server.clone()).or_default().clone()
    }

    /// Dünya henüz yoksa ya da okunamıyorsa `None`.
    fn open(&self, server: &ServerId, slot: &Slot, folder: &Path) -> Option<Arc<Map>> {
        let world = world_folder(folder)?;
        let mut open = lock(&slot.map);
        let textures = slot.look();
        if let Some(open) = &mut *open
            && open.world == world
        {
            if open.textures != textures {
                open.map.set_atlas(self.load_atlas(&textures));
                let mods = !open.textures.is_empty() && !textures.is_empty();
                open.textures = textures;
                lock(&self.pieces).drop_server(server);
                // Karolar da artık bu dokularla çizilir.
                for world in WORLDS {
                    self.announce(server, world, every_tile(&open.map, world));
                }
                // Oyununkiler inince haberi `Service` verir; burada yalnızca modlar değişti.
                if mods {
                    let _ = self.events.send(Event::Textures {
                        server: server.clone(),
                        textures: slice_proto::Textures::Ready,
                    });
                }
            }
            return Some(open.map.clone());
        }
        match Map::open(&world, folder.join(CACHE)) {
            Ok(map) => {
                let map = Arc::new(map);
                if !textures.is_empty() {
                    map.set_atlas(self.load_atlas(&textures));
                }
                // Harita açılmadan önce değişip belki hâlâ yazılmamış olanlar.
                let feed = self.feed(server);
                for (when, world, changes) in lock(&feed.waiting).early.drain(..) {
                    map.overlay(world, &changes, when);
                }
                *open = Some(Open {
                    world,
                    map: map.clone(),
                    textures,
                });
                if slot.missed.swap(false, Ordering::SeqCst) {
                    let before = std::mem::take(&mut *lock(&slot.before));
                    for (world, before) in WORLDS.into_iter().zip(before) {
                        let mut all = every_tile(&map, world);
                        let new: HashSet<Tile> = all.iter().copied().collect();
                        all.extend(before.into_iter().filter(|tile| !new.contains(tile)));
                        self.announce(server, world, all);
                    }
                }
                Some(map)
            }
            Err(e) => {
                slot.missed.store(true, Ordering::SeqCst);
                if !matches!(e, slice_mcmap::Error::NoWorld(_)) {
                    eprintln!("{}: {e}", server.0);
                }
                None
            }
        }
    }

    fn load_atlas(&self, textures: &[PathBuf]) -> Arc<Atlas> {
        if textures.is_empty() {
            return Arc::new(Atlas::plain());
        }
        // Kilit yükleme boyunca durur: ikinci isteyen baştan yüklemesin.
        let mut atlases = lock(&self.atlases);
        if let Some(atlas) = atlases.get(textures).and_then(Weak::upgrade) {
            return atlas;
        }
        atlases.retain(|_, atlas| atlas.strong_count() > 0);
        let atlas = Arc::new(Atlas::from_folders(textures));
        atlases.insert(textures.to_owned(), Arc::downgrade(&atlas));
        atlas
    }

    /// Sunucunun dokuları indi ya da sürümü değişti. Açık harita sonraki işte geçer.
    pub fn use_textures(&self, server: &ServerId, folder: Option<PathBuf>) {
        *lock(&self.slot(server).textures) = folder;
    }

    /// Modların dokularını çıkarır; jar'lar değişmediyse yalnızca klasöre bakar. Oyunun kendi
    /// dokuları inmemişse modlarınki de kullanılmaz, harita bir örnek görünsün.
    pub fn unpack_mods(&self, server: &ServerId, folder: &Path) {
        let slot = self.slot(server);
        let game = lock(&slot.textures).clone();
        let Some(shelf) = game.as_deref().and_then(Path::parent) else {
            return;
        };
        let jars = modtex::jars(folder);
        if lock(&slot.mods).0 == jars {
            return;
        }
        let mut found = Vec::new();
        for jar in &jars {
            // Sunucu siliniyorsa gerisi beklenmez.
            let one = slot.work(|| {
                let mut unpacked = lock(&self.unpacked);
                let known = unpacked.entry(jar.clone()).or_insert_with(|| {
                    modtex::unpack(&jar.path, shelf).unwrap_or_else(|e| {
                        eprintln!("mod dokuları alınamadı: {e}");
                        None
                    })
                });
                known.clone()
            });
            let Some(one) = one else { return };
            found.extend(one);
        }
        *lock(&slot.mods) = (jars, found);
    }

    fn announce(&self, server: &ServerId, world: World, tiles: Vec<Tile>) {
        if !tiles.is_empty() {
            let _ = self.events.send(Event::Tiles {
                server: server.clone(),
                world,
                tiles,
            });
        }
    }

    /// Karoların çizildiği doku klasörleri ve atlası. Dünya henüz yoksa da vardır.
    pub fn look(&self, server: &ServerId, folder: &Path) -> (Vec<PathBuf>, Arc<Atlas>) {
        let slot = self.slot(server);
        let open = slot.work(|| self.open(server, &slot, folder)).flatten();
        let look = slot.look();
        let atlas = open.map_or_else(|| self.load_atlas(&look), |map| map.atlas());
        (look, atlas)
    }

    pub fn info(&self, server: &ServerId, folder: &Path, world: World) -> MapInfo {
        let slot = self.slot(server);
        let area = slot.work(|| {
            let tiles = self.open(server, &slot, folder)?.tiles(world, 0);
            let xs = tiles.iter().map(|(x, _)| *x);
            let zs = tiles.iter().map(|(_, z)| *z);
            Some([
                xs.clone().min()? * BLOCKS,
                zs.clone().min()? * BLOCKS,
                (xs.max()? + 1) * BLOCKS,
                (zs.max()? + 1) * BLOCKS,
            ])
        });
        MapInfo {
            max_zoom: MAX_ZOOM,
            area: area.flatten(),
            seeded: false,
            no_build: None,
            spawn: (world == World::Overworld)
                .then(|| level::spawn(&world_folder(folder)?))
                .flatten(),
        }
    }

    /// Dünya dosyalarına yeniden bakar, değişen karoları dünya başına tek haberle
    /// duyurur. Haritası hiç sorulmamış sunucuya dokunmaz.
    /// `true`: eskimiş 3B parça kaldı, yeniden çağrılmalı.
    pub fn refresh(&self, server: &ServerId, folder: &Path) -> bool {
        let Some(slot) = lock(&self.slots).get(server).cloned() else {
            return false;
        };
        self.unpack_mods(server, folder);
        let more = slot.work(|| {
            let Some(map) = self.open(server, &slot, folder) else {
                return false;
            };
            let changed = map.refresh();
            for world in WORLDS {
                let tiles = changed.iter().filter(|t| t.world == world);
                let tiles = tiles.map(|t| Tile {
                    zoom: t.zoom,
                    x: t.x,
                    z: t.z,
                });
                self.announce(server, world, tiles.collect());
            }
            self.tell_far(server);
            let near = changed.iter().filter(|t| t.zoom == 0);
            self.renew_pieces(server, &map, near.map(|t| (t.world, t.x, t.z)).collect())
        });
        more.unwrap_or(false)
    }

    /// Oyunun belleğinde az önce değişen bloklar, diske yazılmaları beklenmeden. Bir tikin
    /// değişiklikleri tek çağrıda gelmeli, sırası değişim sırasıdır; `block` durumun tamamıdır,
    /// hava `None`. Çabuk döner ama kısa süre kilit bekleyebilir: `spawn_blocking` içinden çağır.
    pub fn live_blocks(
        self: &Arc<Self>,
        server: &ServerId,
        folder: &Path,
        world: World,
        changes: Vec<BlockChange>,
    ) {
        if changes.is_empty() {
            return;
        }
        let when = SystemTime::now();
        let slot = lock(&self.slots).get(server).cloned();
        let feed = self.feed(server);
        // Kilit sırası `open` ile aynı: önce harita, sonra akış. Harita bu arada açılırsa
        // bekleyenleri ya o alır ya da değişiklik doğrudan ona gider.
        let open = slot.as_ref().map(|slot| lock(&slot.map));
        let map = open.as_deref().and_then(Option::as_ref);
        let map = map.filter(|open| world_folder(folder).as_ref() == Some(&open.world));
        let mut waiting = lock(&feed.waiting);
        let Some(map) = map.map(|open| open.map.clone()) else {
            waiting.keep(when, world, changes);
            return;
        };
        drop(open);
        let tiles = map.overlay(world, &changes, when);
        let index = place_of(world);
        for tile in tiles {
            let tile = Tile {
                zoom: tile.zoom,
                x: tile.x,
                z: tile.z,
            };
            let list = if tile.zoom == 0 {
                &mut waiting.near
            } else {
                &mut waiting.far
            };
            list[index].insert(tile);
        }
        if waiting.near[index].is_empty() {
            return;
        }
        waiting.near[index].extend(changes.iter().flat_map(pieces_of));
        if waiting.telling {
            return;
        }
        let rest = waiting
            .told
            .map_or(Duration::ZERO, |at| TELL.saturating_sub(at.elapsed()));
        if rest.is_zero() {
            self.tell(server, &mut waiting);
            return;
        }
        waiting.telling = true;
        drop(waiting);
        let (maps, name) = (Arc::downgrade(self), server.clone());
        let server = name.clone();
        let later = move || {
            std::thread::sleep(rest);
            let mut waiting = lock(&feed.waiting);
            waiting.telling = false;
            if let Some(maps) = maps.upgrade() {
                maps.tell(&server, &mut waiting);
            }
        };
        let thread = std::thread::Builder::new().name("harita-haber".into());
        if thread.spawn(later).is_err() {
            // Sıradaki değişiklik duyurur.
            lock(&self.feed(&name).waiting).telling = false;
        }
    }

    fn feed(&self, server: &ServerId) -> Arc<Feed> {
        lock(&self.feeds).entry(server.clone()).or_default().clone()
    }

    /// Biriken yakın değişiklikleri duyurur.
    fn tell(&self, server: &ServerId, waiting: &mut Waiting) {
        waiting.told = Some(Instant::now());
        for (world, tiles) in WORLDS.into_iter().zip(&mut waiting.near) {
            self.announce(server, world, tiles.drain().collect());
        }
    }

    /// Canlı değişikliklerin uzak zoom'ları; yakını kadar sık çizilmez.
    fn tell_far(&self, server: &ServerId) {
        let feed = self.feed(server);
        let mut waiting = lock(&feed.waiting);
        if waiting.told_far.is_some_and(|at| at.elapsed() < TELL_FAR) {
            return;
        }
        waiting.told_far = Some(Instant::now());
        for (world, tiles) in WORLDS.into_iter().zip(&mut waiting.far) {
            self.announce(server, world, tiles.drain().collect());
        }
    }

    /// Sunucu kapandı ya da aracıyla bağlantı koptu: bundan sonra yalnız diske güvenilir.
    pub fn live_end(&self, server: &ServerId, folder: &Path) {
        *lock(&self.feed(server).waiting) = Waiting::default();
        let slot = lock(&self.slots).get(server).cloned();
        let Some(slot) = slot.filter(|slot| lock(&slot.map).is_some()) else {
            return;
        };
        // Diske geçenler görünüşü değiştirmeden bırakılsın.
        self.refresh(server, folder);
        let open = lock(&slot.map).as_ref().map(|open| open.map.clone());
        let gone = open.map(|map| map.clear_overlay()).unwrap_or_default();
        for world in WORLDS {
            let tiles = gone.iter().filter(|t| t.world == world);
            let tiles = tiles.map(|t| Tile {
                zoom: t.zoom,
                x: t.x,
                z: t.z,
            });
            self.announce(server, world, tiles.collect());
        }
    }

    /// Kuşbakışı aynı kalan ama yer altı ya da çatı altı değişen parçaları bulur, karosunu
    /// duyurur. Yalnızca istenmiş parçalara bakılır. `told`: zaten duyurulan
    /// karolar; arayüz oradaki parçaları kendisi yeniden isteyecek.
    fn renew_pieces(&self, server: &ServerId, map: &Map, told: HashSet<(World, i32, i32)>) -> bool {
        let mut kept: Vec<_> = (lock(&self.pieces).kept.iter())
            .filter(|(spot, _)| spot.server == *server)
            .map(|(spot, k)| (k.drawn, spot.clone(), k.stamp, k.bytes.clone()))
            .collect();
        // En uzun süredir örülmeyen önce: oyun durmadan yazsa da sıra hepsine gelir.
        kept.sort_by_key(|(drawn, ..)| *drawn);
        let start = Instant::now();
        let guess = lock(&self.slot(server).guess).clone();
        let stop = Arc::default();
        let mut changed = HashSet::new();
        let mut more = false;
        for (_, spot, stamp, old) in kept {
            let guess = guess.as_ref().filter(|_| spot.world == World::Overworld);
            let now = spot.stamp(map, guess);
            if now == Some(stamp) {
                continue;
            }
            let tile = spot.tile();
            if told.contains(&tile) {
                lock(&self.pieces).remove(&spot);
                continue;
            }
            if start.elapsed() > RENEW {
                more = true;
                break;
            }
            let new = now.and_then(|now| Some((now, spot.draw(map, guess, &stop)?)));
            if new.as_ref().is_none_or(|(_, bytes)| *bytes != old) {
                changed.insert(tile);
            }
            let mut pieces = lock(&self.pieces);
            match new {
                Some((now, bytes)) => pieces.renew(spot, now, bytes),
                None => pieces.remove(&spot),
            }
        }
        for world in WORLDS {
            let tiles = changed.iter().filter(|(of, ..)| *of == world);
            let tiles = tiles.map(|&(_, x, z)| Tile { zoom: 0, x, z });
            self.announce(server, world, tiles.collect());
        }
        more
    }

    /// Dünya yoksa boş. İlk çağrı büyük dünyada uzun sürebilir.
    pub fn places(&self, server: &ServerId, folder: &Path, world: World) -> Vec<Place> {
        let slot = self.slot(server);
        let found = slot.work(|| Some(self.open(server, &slot, folder)?.places(world)));
        found.flatten().unwrap_or_default()
    }

    /// Yakından uzağa bütün karoları önbelleğe çizer; uzak zoom istendiğinde altı hazır
    /// olur. Tek iş parçacığıyla çalışır, bakan kalmayınca durur.
    pub fn prepare(&self, server: &ServerId, folder: &Path, world: World) {
        let slot = self.slot(server);
        let index = WORLDS.iter().position(|w| *w == world).unwrap_or(0);
        let recent = lock(&slot.prepared)[index].is_some_and(|at| at.elapsed() < PREPARE);
        let running = &slot.preparing[index];
        if recent || running.swap(true, Ordering::SeqCst) {
            return;
        }
        if let Some(Some(map)) = slot.work(|| self.open(server, &slot, folder)) {
            'all: for zoom in 0..=MAX_ZOOM {
                let mut tiles = map.tiles(world, zoom);
                // Doğma noktasının çevresi önce.
                tiles.sort_by_key(|(x, z)| i64::from(*x).pow(2) + i64::from(*z).pow(2));
                for (x, z) in tiles {
                    let watched = self.events.receiver_count() > 0;
                    if !watched || slot.work(|| map.tile(world, zoom, x, z)).is_none() {
                        break 'all;
                    }
                }
            }
            lock(&slot.prepared)[index] = Some(Instant::now());
        }
        running.store(false, Ordering::SeqCst);
    }

    /// Süren çizimleri bekleyip haritayı kapatır. Süre yetmezse harita açık kalır.
    pub async fn close(&self, server: &ServerId) -> Result<()> {
        let slot = self.slot(server);
        slot.closed.store(true, Ordering::SeqCst);
        for _ in 0..100 {
            let free = !matches!(slot.busy.try_write(), Err(TryLockError::WouldBlock));
            if free {
                if let Some(open) = lock(&slot.map).take() {
                    *lock(&slot.before) = WORLDS.map(|world| every_tile(&open.map, world));
                    slot.missed.store(true, Ordering::SeqCst);
                }
                lock(&self.pieces).drop_server(server);
                self.islands.put_away(server);
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        slot.closed.store(false, Ordering::SeqCst);
        Err("Harita çiziliyor. Biraz sonra yeniden deneyin.".into())
    }

    /// `close`'dan sonra: dünya klasörü değişmiş olabilir, ilk işte baştan açılır.
    pub fn reopen(&self, server: &ServerId) {
        self.slot(server).closed.store(false, Ordering::SeqCst);
    }

    /// `area`'nın her adımdaki PNG'si; adımlar diskteki dünyanın üstüne konur.
    pub fn scenes(
        &self,
        server: &ServerId,
        folder: &Path,
        world: World,
        area: [i32; 4],
        steps: &[Vec<(harm::Place, Option<String>)>],
    ) -> Option<Vec<Vec<u8>>> {
        const WIDE: u32 = 1536;
        let wide = area[2].checked_sub(area[0])?.try_into().ok()?;
        // Çizim ölçüsü 4'ün katı olmalı.
        let scale = (WIDE.checked_div(wide)? / 4 * 4).clamp(4, 32);
        let frames: Vec<Vec<BlockChange>> = (steps.iter())
            .map(|places| {
                let change = |((x, y, z), block): &(harm::Place, Option<String>)| BlockChange {
                    x: *x,
                    y: *y,
                    z: *z,
                    block: block.clone(),
                };
                places.iter().map(change).collect()
            })
            .collect();
        let slot = self.slot(server);
        slot.work(|| {
            let map = self.open(server, &slot, folder)?;
            // Çok büyük olayda kareler birlikte sınıra sığmaz, tek tek çizilir.
            let together = frames.iter().map(Vec::len).sum::<usize>() <= MAX_CHANGES;
            let size = if together { frames.len().max(1) } else { 1 };
            let mut drawn = Vec::new();
            for part in frames.chunks(size) {
                drawn.extend(map.scenes(world, area, scale, part)?);
            }
            Some(drawn)
        })?
    }

    /// Yedeğin resmi: 384×256 blok, 1536×1024 PNG. Ortası `spot`, o yoksa dünyanın
    /// başlangıcına en yakın çizilmiş yer. Orada hiç karo yoksa `None`.
    pub fn picture(
        &self,
        server: &ServerId,
        folder: &Path,
        spot: Option<Position>,
    ) -> Option<Vec<u8>> {
        if rustmaps::data_folder(folder).is_dir() {
            return self.island_picture(server, folder);
        }
        // Az önce diske yazılanlar da görünsün.
        self.refresh(server, folder);
        let slot = self.slot(server);
        slot.work(|| {
            let map = self.open(server, &slot, folder)?;
            let world = spot.map_or(World::Overworld, |p| p.world);
            let (x, z) = match spot {
                Some(p) => (p.x as i32, p.z as i32),
                None => {
                    let tiles = map.tiles(world, 0);
                    let far = |t: &(i32, i32)| i64::from(t.0).pow(2) + i64::from(t.1).pow(2);
                    if tiles.contains(&(0, 0)) {
                        (0, 0)
                    } else {
                        let (x, z) = tiles.into_iter().min_by_key(far)?;
                        (x * BLOCKS + BLOCKS / 2, z * BLOCKS + BLOCKS / 2)
                    }
                }
            };
            // Resmin sol üst köşesi, haritanın pikseli olarak.
            let left = x.checked_mul(4)?.checked_sub(WIDE / 2)?;
            let top = z.checked_mul(4)?.checked_sub(HIGH / 2)?;
            mosaic(left, top, |tx, tz| map.tile(world, 0, tx, tz))
        })?
    }

    /// Bütün ada, ortası resmin ortasında.
    fn island_picture(&self, server: &ServerId, folder: &Path) -> Option<Vec<u8>> {
        let map = self.island(server, folder)?;
        let wide = |zoom: u8| (map.size() * 4) >> zoom;
        let zoom = (0..map.max_zoom()).find(|zoom| wide(*zoom) <= 1100);
        let zoom = zoom.unwrap_or(map.max_zoom());
        let slot = self.slot(server);
        slot.work(|| mosaic(-WIDE / 2, -HIGH / 2, |x, z| map.tile(zoom, x, z)))?
    }

    /// Arayüz kalmadı: parçalar bellekte boşuna durmasın.
    pub fn rest(&self) {
        *lock(&self.pieces) = Pieces::default();
        self.islands.rest();
    }

    /// Rust haritası: dosyası yoksa boş.
    pub fn island_info(&self, server: &ServerId, folder: &Path) -> MapInfo {
        let map = self.island(server, folder);
        map.map_or_else(rustmaps::nothing, |map| MapInfo {
            max_zoom: map.max_zoom(),
            area: Some(map.area()),
            no_build: Some(map.no_build_complete()),
            ..rustmaps::nothing()
        })
    }

    pub fn refresh_island(&self, server: &ServerId, folder: &Path, watched: bool) {
        let look = || (self.islands).refresh(server, folder, watched, &self.events);
        self.slot(server).work(look);
    }

    /// Minecraft sunucusunda ve öteki dünyalarda `None`.
    fn wanted_island(
        &self,
        server: &ServerId,
        folder: &Path,
        world: World,
    ) -> Option<Arc<slice_rustmap::RustMap>> {
        let rust = world == World::Overworld && rustmaps::data_folder(folder).is_dir();
        rust.then(|| self.island(server, folder))?
    }

    fn island(&self, server: &ServerId, folder: &Path) -> Option<Arc<slice_rustmap::RustMap>> {
        let slot = self.slot(server);
        slot.work(|| self.islands.map(server, folder, &self.events))?
    }

    /// Kapatılan kayıt atılır; sunucu duruyorsa harita sonraki istekte yeniden açılır.
    pub fn forget(&self, server: &ServerId) {
        lock(&self.slots).remove(server);
        lock(&self.feeds).remove(server);
        self.islands.forget(server);
    }
}

impl TileSource for Maps {
    fn tile(&self, request: &TileRequest) -> Option<Vec<u8>> {
        let slot = self.slot(&request.server);
        if rustmaps::data_folder(&request.folder).is_dir() {
            if request.world != World::Overworld {
                return None;
            }
            let map = self.island(&request.server, &request.folder)?;
            return slot.work(|| map.tile(request.zoom, request.x, request.z))?;
        }
        slot.work(|| {
            let map = self.open(&request.server, &slot, &request.folder)?;
            map.tile(request.world, request.zoom, request.x, request.z)
        })?
    }

    fn close(&self, request: &PieceRequest) -> Option<Vec<u8>> {
        let slot = self.slot(&request.server);
        slot.work(|| {
            let map = self.open(&request.server, &slot, &request.folder)?;
            map.close(request.world, request.x, request.z)
        })?
    }

    fn no_build(&self, request: &TileRequest) -> Option<Vec<u8>> {
        let map = self.wanted_island(&request.server, &request.folder, request.world)?;
        let draw = || map.no_build(request.zoom, request.x, request.z);
        self.slot(&request.server).work(draw)?
    }

    fn ground(&self, request: &PieceRequest) -> Option<Vec<u8>> {
        let map = self.wanted_island(&request.server, &request.folder, request.world)?;
        let draw = || map.ground(request.x, request.z);
        self.slot(&request.server).work(draw)?
    }

    fn piece(&self, request: &PieceRequest) -> Option<Bytes> {
        let slot = self.slot(&request.server);
        if rustmaps::data_folder(&request.folder).is_dir() {
            if request.world != World::Overworld {
                return None;
            }
            let map = self.island(&request.server, &request.folder)?;
            let piece = slot.work(|| match request.far {
                true => map.far(request.x, request.z),
                false => map.solid(request.x, request.z),
            })?;
            return Some(piece?.write().into());
        }
        slot.work(|| {
            let spot = Spot {
                server: request.server.clone(),
                world: request.world,
                far: request.far,
                x: request.x,
                z: request.z,
            };
            let guess = request.guess.as_ref();
            if guess.is_some() {
                *lock(&slot.guess) = guess.cloned();
            }
            let map = self.open(&request.server, &slot, &request.folder);
            // Örmeden önce bakılır: bu sırada yazılırsa sonraki yenileme parçayı eskitir.
            let stamp = match (&map, guess) {
                (Some(map), guess) => spot.stamp(map, guess),
                (None, Some(guess)) => Some(mixed(guess.key, slot.look())),
                (None, None) => return None,
            };
            if let Some(stamp) = stamp
                && let Some(piece) = lock(&self.pieces).get(&spot, stamp)
            {
                return Some(piece);
            }
            let bytes = match map {
                Some(map) => spot.draw(&map, guess, &request.stop)?,
                None => {
                    let atlas = self.load_atlas(&slot.look());
                    spot.dream(&atlas, guess?, &request.stop)?
                }
            };
            if let Some(stamp) = stamp {
                lock(&self.pieces).put(spot, stamp, bytes.clone());
            }
            Some(bytes)
        })?
    }

    fn atlas(&self, server: &ServerId, folder: &Path) -> Option<Vec<u8>> {
        if rustmaps::data_folder(folder).is_dir() {
            return Some(slice_rustmap::atlas());
        }
        let slot = self.slot(server);
        slot.work(|| match self.open(server, &slot, folder) {
            Some(map) => map.atlas().png(),
            None => self.load_atlas(&slot.look()).png(),
        })
    }
}

impl Slot {
    /// Kullanılacak doku klasörleri; boşsa kendi renklerimiz.
    fn look(&self) -> Vec<PathBuf> {
        let Some(game) = lock(&self.textures).clone() else {
            return Vec::new();
        };
        let mods = lock(&self.mods).1.clone();
        [game].into_iter().chain(mods).collect()
    }

    /// Sunucu siliniyorsa işi hiç yapmaz.
    fn work<T>(&self, job: impl FnOnce() -> T) -> Option<T> {
        let _busy = self.busy.read().unwrap_or_else(PoisonError::into_inner);
        (!self.closed.load(Ordering::SeqCst)).then(job)
    }
}

/// Yedek resminin boyu, piksel.
const WIDE: i32 = 1536;
const HIGH: i32 = 1024;

/// Karolardan tek resim; `left` ve `top` sol üst köşenin haritadaki pikseli. Hiç karo yoksa `None`.
fn mosaic(left: i32, top: i32, tile: impl Fn(i32, i32) -> Option<Vec<u8>>) -> Option<Vec<u8>> {
    let mut out = vec![0; (WIDE * HIGH * 4) as usize];
    let mut any = false;
    for tz in top.div_euclid(SIDE)..=(top + HIGH - 1).div_euclid(SIDE) {
        for tx in left.div_euclid(SIDE)..=(left + WIDE - 1).div_euclid(SIDE) {
            let Some(tile) = tile(tx, tz).and_then(|png| decode(&png)) else {
                continue;
            };
            any = true;
            for y in 0..SIDE {
                let to = tz * SIDE + y - top;
                let (from, until) = (
                    (left - tx * SIDE).max(0),
                    (left + WIDE - tx * SIDE).min(SIDE),
                );
                if !(0..HIGH).contains(&to) || from >= until {
                    continue;
                }
                let source =
                    (((y * SIDE + from) * 4) as usize)..(((y * SIDE + until) * 4) as usize);
                let start = ((to * WIDE + tx * SIDE + from - left) * 4) as usize;
                out[start..start + source.len()].copy_from_slice(&tile[source]);
            }
        }
    }
    any.then(|| encode(&out, WIDE as u32, HIGH as u32))?
}

fn every_tile(map: &Map, world: World) -> Vec<Tile> {
    let zooms = (0..=MAX_ZOOM).flat_map(|zoom| {
        let tiles = map.tiles(world, zoom).into_iter();
        tiles.map(move |(x, z)| Tile { zoom, x, z })
    });
    zooms.collect()
}

/// `slice-mcmap`'in karosu: 512×512, RGB ya da RGBA.
fn decode(png: &[u8]) -> Option<Vec<u8>> {
    let mut reader = png::Decoder::new(std::io::Cursor::new(png))
        .read_info()
        .ok()?;
    if (reader.info().width, reader.info().height) != (SIDE as u32, SIDE as u32) {
        return None;
    }
    let mut bytes = vec![0; reader.output_buffer_size()?];
    match reader.next_frame(&mut bytes).ok()?.color_type {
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

fn encode(rgba: &[u8], width: u32, height: u32) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().ok()?;
    writer.write_image_data(rgba).ok()?;
    writer.finish().ok()?;
    Some(out)
}

/// `server.properties` içindeki `level-name`. Sunucu klasörünün dışını göstereni okumayız.
pub fn world_folder(folder: &Path) -> Option<PathBuf> {
    let text = fs::read_to_string(folder.join("server.properties")).unwrap_or_default();
    let name = text
        .lines()
        .filter_map(|line| line.split_once('='))
        .filter(|(key, _)| key.trim() == "level-name")
        .map(|(_, value)| value.trim())
        .next_back()
        .filter(|name| !name.is_empty())
        .unwrap_or("world");
    let name = Path::new(name);
    name.components()
        .all(|part| matches!(part, Component::Normal(_)))
        .then(|| folder.join(name))
}

#[cfg(test)]
#[path = "../../slice-mcmap/tests/synth/mod.rs"]
mod synth;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_pieces_make_room() {
        let spot = |x| Spot {
            server: ServerId("a".into()),
            world: World::Overworld,
            far: false,
            x,
            z: 0,
        };
        let quarter = Bytes::from(vec![0; PIECES / 4]);
        let stamp = 1;
        let mut pieces = Pieces::default();
        for x in 0..4 {
            pieces.put(spot(x), stamp, quarter.clone());
        }
        // Aynı yer iki kez sayılmaz.
        pieces.put(spot(3), stamp, quarter.clone());
        assert!(pieces.get(&spot(0), stamp).is_some());
        pieces.put(spot(4), stamp, quarter);
        assert!(pieces.get(&spot(1), stamp).is_none(), "en eski kullanılan");
        assert!(pieces.get(&spot(0), stamp).is_some());
        assert!(pieces.get(&spot(0), 2).is_none(), "dünya yazıldı");
        assert_eq!(pieces.size, PIECES);
        pieces.drop_server(&ServerId("a".into()));
        assert_eq!((pieces.size, pieces.kept.len()), (0, 0));
    }

    struct Home(PathBuf);

    impl Home {
        fn new() -> Self {
            static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            let name = COUNT.fetch_add(1, Ordering::SeqCst);
            let name = format!("harita-gecikme-{}-{name}", std::process::id());
            Self(std::env::temp_dir().join(name))
        }

        fn region(&self, world: World) -> PathBuf {
            let name = match world {
                World::Overworld => "overworld",
                World::Nether => "the_nether",
                World::End => "the_end",
            };
            let dimensions = self.0.join("world/dimensions/minecraft");
            dimensions.join(name).join("region")
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// `side` blokluk kare, üstü örtülü: altındaki değişiklik kuşbakışı görünmez.
    fn roofed(side: i32) -> synth::Synth {
        let mut land = synth::Synth::new();
        for (x, z) in (-side..side).flat_map(|x| (-side..side).map(move |z| (x, z))) {
            land.column(x, z, 0, 40, "stone");
            // Dar yarıklardan ışık girer: tamamen kapalı yer 3B'de de çizilmez.
            if x.rem_euclid(4) != 2 {
                land.column(x, z, 60, 64, "stone");
            }
        }
        land
    }

    fn ask(maps: &Maps, home: &Home, world: World, (x, z): (i32, i32)) -> Bytes {
        let request = PieceRequest {
            server: ServerId("a".into()),
            folder: home.0.clone(),
            world,
            far: false,
            guess: None,
            stop: Arc::default(),
            x,
            z,
        };
        maps.piece(&request).unwrap()
    }

    /// Karo çizilince yüzey bellekte kalır; görünmeyen değişiklik ancak o zaman ayırt edilir.
    fn draw(maps: &Maps, home: &Home, world: World, reach: i32) {
        for (x, z) in (-reach..reach).flat_map(|x| (-reach..reach).map(move |z| (x, z))) {
            let request = TileRequest {
                server: ServerId("a".into()),
                folder: home.0.clone(),
                world,
                zoom: 0,
                x,
                z,
            };
            maps.tile(&request).unwrap();
        }
    }

    #[test]
    fn every_piece_gets_its_turn_while_the_game_keeps_saving() {
        let (home, world) = (Home::new(), World::Nether);
        let mut land = roofed(128);
        land.write(&home.region(world), synth::Format::New);
        let maps = Maps::new(broadcast::channel(1000).0);
        let server = ServerId("a".into());
        let all = || (-4..4).flat_map(|x| (-4..4).map(move |z| (x, z)));
        draw(&maps, &home, world, 1);
        all().for_each(|at| drop(ask(&maps, &home, world, at)));
        maps.refresh(&server, &home.0);

        // Her turda bütün chunk'lar yeniden yazılır; bir tur bütün parçalara yetmese de
        // birkaç turda hepsi en az bir kez yenilenmeli.
        let asked = lock(&maps.pieces).clock;
        let mut late: HashSet<_> = all().collect();
        let mut rounds = 0;
        while !late.is_empty() {
            rounds += 1;
            assert!(rounds < 60, "{} parça hiç yenilenmedi", late.len());
            for (x, z) in (-8..8).flat_map(|x| (-8..8).map(move |z| (x, z))) {
                let block = ["dirt", "gold_block"][rounds % 2];
                land.set(x * 16 + 3, 41, z * 16 + 3, block);
                land.save(x, z);
            }
            land.write(&home.region(world), synth::Format::New);
            maps.refresh(&server, &home.0);
            for (spot, kept) in &lock(&maps.pieces).kept {
                if kept.drawn > asked {
                    late.remove(&(spot.x, spot.z));
                }
            }
        }
    }

    /// İlk bakış haritayı açar; parça örülünce, yenileme hiç dönmeden yazılan blok da duyurulur.
    #[test]
    fn a_change_right_after_the_first_look_is_told() {
        for (world, high) in WORLDS.into_iter().flat_map(|w| [(w, false), (w, true)]) {
            let home = Home::new();
            let mut land = roofed(32);
            land.write(&home.region(world), synth::Format::New);
            let (send, mut events) = broadcast::channel(1000);
            let maps = Maps::new(send);
            let before = ask(&maps, &home, world, (0, 0));
            land.set(8, if high { 64 } else { 41 }, 8, "gold_block");
            land.save(0, 0);
            land.write(&home.region(world), synth::Format::New);
            maps.refresh(&ServerId("a".into()), &home.0);
            let mut told = false;
            while let Ok(event) = events.try_recv() {
                told |= matches!(event, Event::Tiles { world: of, tiles, .. }
                    if of == world && tiles.contains(&Tile { zoom: 0, x: 0, z: 0 }));
            }
            assert!(told, "{world:?} {high}");
            assert!(
                ask(&maps, &home, world, (0, 0)) != before,
                "{world:?} {high}"
            );
        }
    }

    fn stone(x: i32, y: i32, z: i32) -> BlockChange {
        BlockChange {
            x,
            y,
            z,
            block: Some("minecraft:gold_block".into()),
        }
    }

    fn told(events: &mut broadcast::Receiver<Event>) -> Vec<(World, HashSet<Tile>)> {
        let mut all = Vec::new();
        while let Ok(event) = events.try_recv() {
            if let Event::Tiles { world, tiles, .. } = event {
                all.push((world, tiles.into_iter().collect()));
            }
        }
        all
    }

    #[test]
    fn live_blocks_are_told_at_once_with_the_pieces_they_touch() {
        for world in WORLDS {
            let home = Home::new();
            roofed(64).write(&home.region(world), synth::Format::New);
            let (send, mut events) = broadcast::channel(1000);
            let maps = Arc::new(Maps::new(send));
            let server = ServerId("a".into());
            let sides = [(-1, 0), (0, 0)];
            let before = sides.map(|at| ask(&maps, &home, world, at));
            told(&mut events);
            // Karo sınırındaki parçanın kenarı.
            let hole = BlockChange {
                block: None,
                ..stone(0, 39, 8)
            };
            maps.live_blocks(&server, &home.0, world, vec![hole]);
            let [(of, tiles)] = &told(&mut events)[..] else {
                panic!("{world:?}: tek haber");
            };
            assert_eq!(*of, world);
            let pieces = tiles.iter().filter(|t| t.zoom == PIECE);
            let pieces: HashSet<_> = pieces.map(|t| (t.x, t.z)).collect();
            assert_eq!(pieces, HashSet::from(sides));
            assert!(tiles.iter().all(|t| t.zoom == 0 || t.zoom == PIECE));
            let after = sides.map(|at| ask(&maps, &home, world, at));
            assert!(before[0] != after[0] && before[1] != after[1], "{world:?}");

            // Uzak zoom'lar yenilemeyle, seyrek.
            maps.refresh(&server, &home.0);
            let far = told(&mut events);
            assert!(
                far.iter()
                    .any(|(_, tiles)| tiles.iter().any(|t| t.zoom == 8))
            );

            // Sunucu kapandı, blok hiç yazılmadı: diskteki hâl geri gelir.
            maps.live_end(&server, &home.0);
            assert!(!told(&mut events).is_empty());
            assert!(sides.map(|at| ask(&maps, &home, world, at)) == before);
        }
    }

    #[test]
    fn a_busy_machine_is_told_a_few_times_a_second() {
        let (home, world) = (Home::new(), World::Nether);
        roofed(32).write(&home.region(world), synth::Format::New);
        let (send, mut events) = broadcast::channel(1000);
        let maps = Arc::new(Maps::new(send));
        let server = ServerId("a".into());
        let before = ask(&maps, &home, world, (0, 0));
        let start = Instant::now();
        let mut y = 0;
        while start.elapsed() < Duration::from_secs(1) {
            y += 1;
            let mut piston = stone(8, 70, 8);
            piston.block = piston.block.filter(|_| y % 2 == 0);
            maps.live_blocks(&server, &home.0, world, vec![piston]);
            std::thread::sleep(Duration::from_millis(5));
        }
        let last = stone(20, 90, 20);
        maps.live_blocks(&server, &home.0, world, vec![last]);
        let before_last = told(&mut events).len();
        assert!((5..=9).contains(&before_last), "{before_last}");
        std::thread::sleep(TELL * 2);
        assert!(!told(&mut events).is_empty(), "sonuncusu da duyurulur");
        assert!(ask(&maps, &home, world, (0, 0)) != before);
    }

    #[test]
    fn blocks_changed_before_the_first_look_are_there() {
        let (home, world) = (Home::new(), World::End);
        roofed(32).write(&home.region(world), synth::Format::New);
        let maps = Arc::new(Maps::new(broadcast::channel(1000).0));
        let plain = ask(&maps, &home, world, (0, 0));
        let other = Arc::new(Maps::new(broadcast::channel(1000).0));
        let server = ServerId("a".into());
        other.live_blocks(&server, &home.0, world, vec![stone(8, 70, 8)]);
        // Haritasına bakılmamış sunucunun dosyaları açılmaz.
        assert!(!other.refresh(&server, &home.0) && lock(&other.slots).is_empty());
        assert!(ask(&other, &home, world, (0, 0)) != plain);
        // Akış sınırlıdır, en eskiler gider.
        let mut waiting = Waiting::default();
        for _ in 0..8 {
            waiting.keep(SystemTime::now(), world, vec![stone(0, 0, 0); EARLY / 4]);
        }
        assert_eq!(waiting.early.len(), 4);
    }

    #[test]
    fn a_hidden_change_at_the_edge_renews_both_sides_in_every_world() {
        for world in WORLDS {
            let home = Home::new();
            let mut land = roofed(64);
            land.write(&home.region(world), synth::Format::New);
            let (send, mut events) = broadcast::channel(1000);
            let maps = Maps::new(send);
            let server = ServerId("a".into());
            draw(&maps, &home, world, 1);
            // Chunk, parça ve karo sınırının iki yanı.
            let sides = [(-1, 0), (0, 0)];
            let before = sides.map(|at| ask(&maps, &home, world, at));
            maps.refresh(&server, &home.0);
            while events.try_recv().is_ok() {}
            // Sınırdaki blok kırılınca komşu parçadaki bloğun yanı açılır.
            land.set(0, 39, 8, "air");
            land.save(0, 0);
            land.write(&home.region(world), synth::Format::New);
            assert!(!maps.refresh(&server, &home.0));
            let mut told = HashSet::new();
            while let Ok(Event::Tiles {
                world: of, tiles, ..
            }) = events.try_recv()
            {
                assert_eq!(of, world);
                told.extend(tiles.iter().map(|t| (t.zoom, t.x, t.z)));
            }
            assert_eq!(told, HashSet::from([(0, -1, 0), (0, 0, 0)]), "{world:?}");
            let after = sides.map(|at| ask(&maps, &home, world, at));
            assert!(before[0] != after[0] && before[1] != after[1], "{world:?}");
        }
    }
}
