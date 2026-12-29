//! Haritayı `slice-mcmap`'e çizdirir: ne zaman açılır, yenilenir ve önceden hazırlanır.

use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Component, Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError, RwLock, TryLockError, Weak,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime},
};

use axum::body::Bytes;
use slice_mcmap::{Atlas, BlockChange, MAX_CHANGES, MAX_ZOOM, Map};
use slice_proto::{Event, MapInfo, Position, ServerId, Tile, World};
use tokio::sync::broadcast;

use crate::{PieceRequest, Result, TileRequest, TileSource, harm, level};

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
    /// Çizerken kullanılan özgün dokuların klasörü.
    textures: Option<PathBuf>,
}

#[derive(Default)]
struct Slot {
    map: Mutex<Option<Open>>,
    /// Kullanılması gereken doku klasörü; harita sonraki işte buna geçer.
    textures: Mutex<Option<PathBuf>>,
    /// Dünya yokken harita soruldu; oluşunca haber verilmeli.
    missed: AtomicBool,
    /// Kapatılmadan önceki karolar: yeniden açılınca kaybolanlar da duyurulsun.
    before: Mutex<[Vec<Tile>; 3]>,
    /// Sunucu siliniyor: yeni iş alma.
    closed: AtomicBool,
    /// Dosyaya dokunan her iş okur olarak tutar; silme hepsinin bitmesini bekler.
    busy: RwLock<()>,
    preparing: [AtomicBool; 3],
}

/// Dünyanın son yazılışı: zaman ve toplam boyut.
type Stamp = Option<(SystemTime, u64)>;
type Spot = (ServerId, World, i32, i32);

/// Örülmüş 3B parçalar. Dünya diske yeniden yazıldıysa parça eskimiştir: yer altındaki
/// değişiklik 2B karoyu değiştirmediği için `Map::refresh`'e bakmak yetmez.
#[derive(Default)]
struct Pieces {
    kept: HashMap<Spot, (Stamp, Bytes, u64)>,
    size: usize,
    clock: u64,
}

impl Pieces {
    fn get(&mut self, spot: &Spot, stamp: Stamp) -> Option<Bytes> {
        self.clock += 1;
        let (written, bytes, used) = self.kept.get_mut(spot)?;
        *used = self.clock;
        (*written == stamp).then(|| bytes.clone())
    }

    fn put(&mut self, spot: Spot, stamp: Stamp, bytes: Bytes) {
        self.clock += 1;
        self.size += bytes.len();
        if let Some((_, old, _)) = self.kept.insert(spot, (stamp, bytes, self.clock)) {
            self.size -= old.len();
        }
        while self.size > PIECES {
            let oldest = self.kept.iter().min_by_key(|(_, (.., used))| *used);
            let Some(spot) = oldest.map(|(spot, _)| spot.clone()) else {
                break;
            };
            if let Some((_, old, _)) = self.kept.remove(&spot) {
                self.size -= old.len();
            }
        }
    }

    fn drop_server(&mut self, server: &ServerId) {
        self.kept.retain(|(owner, ..), _| owner != server);
        self.size = self.kept.values().map(|(_, bytes, _)| bytes.len()).sum();
    }
}

/// Bütün sunucuların haritaları. Çağrılar beklemelidir.
pub struct Maps {
    slots: Mutex<HashMap<ServerId, Arc<Slot>>>,
    pieces: Mutex<Pieces>,
    /// Aynı sürümdeki sunucular atlası paylaşır.
    atlases: Mutex<HashMap<PathBuf, Weak<Atlas>>>,
    events: broadcast::Sender<Event>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Maps {
    pub fn new(events: broadcast::Sender<Event>) -> Self {
        Self {
            slots: Mutex::default(),
            pieces: Mutex::default(),
            atlases: Mutex::default(),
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
        let textures = lock(&slot.textures).clone();
        if let Some(open) = &mut *open
            && open.world == world
        {
            if open.textures != textures {
                open.map.set_atlas(self.load_atlas(textures.as_deref()));
                open.textures = textures;
                lock(&self.pieces).drop_server(server);
                // Karolar da artık bu dokularla çizilir.
                for world in WORLDS {
                    self.announce(server, world, every_tile(&open.map, world));
                }
            }
            return Some(open.map.clone());
        }
        match Map::open(&world, folder.join(CACHE)) {
            Ok(map) => {
                let map = Arc::new(map);
                if textures.is_some() {
                    map.set_atlas(self.load_atlas(textures.as_deref()));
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

    fn load_atlas(&self, textures: Option<&Path>) -> Arc<Atlas> {
        let Some(folder) = textures else {
            return Arc::new(Atlas::plain());
        };
        // Kilit yükleme boyunca durur: ikinci isteyen baştan yüklemesin.
        let mut atlases = lock(&self.atlases);
        if let Some(atlas) = atlases.get(folder).and_then(Weak::upgrade) {
            return atlas;
        }
        atlases.retain(|_, atlas| atlas.strong_count() > 0);
        let atlas = Arc::new(Atlas::from_folder(folder));
        atlases.insert(folder.to_owned(), Arc::downgrade(&atlas));
        atlas
    }

    /// Sunucunun dokuları indi ya da sürümü değişti. Açık harita sonraki işte geçer.
    pub fn use_textures(&self, server: &ServerId, folder: Option<PathBuf>) {
        *lock(&self.slot(server).textures) = folder;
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
            spawn: (world == World::Overworld)
                .then(|| level::spawn(&world_folder(folder)?))
                .flatten(),
        }
    }

    /// Dünya dosyalarına yeniden bakar, değişen karoları dünya başına tek haberle
    /// duyurur. Haritası hiç sorulmamış sunucuya dokunmaz.
    pub fn refresh(&self, server: &ServerId, folder: &Path) {
        let Some(slot) = lock(&self.slots).get(server).cloned() else {
            return;
        };
        slot.work(|| {
            let Some(map) = self.open(server, &slot, folder) else {
                return;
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
        });
    }

    /// Yakından uzağa bütün karoları önbelleğe çizer; uzak zoom istendiğinde altı hazır
    /// olur. Tek iş parçacığıyla çalışır, bakan kalmayınca durur.
    pub fn prepare(&self, server: &ServerId, folder: &Path, world: World) {
        let slot = self.slot(server);
        let running = &slot.preparing[WORLDS.iter().position(|w| *w == world).unwrap_or(0)];
        if running.swap(true, Ordering::SeqCst) {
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
        const WIDE: i32 = 1536;
        const HIGH: i32 = 1024;
        // Az önce diske yazılanlar da görünsün.
        self.refresh(server, folder);
        let slot = self.slot(server);
        let mut out = vec![0; (WIDE * HIGH * 4) as usize];
        let mut any = false;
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
            for tz in top.div_euclid(SIDE)..=(top + HIGH - 1).div_euclid(SIDE) {
                for tx in left.div_euclid(SIDE)..=(left + WIDE - 1).div_euclid(SIDE) {
                    let Some(tile) = map.tile(world, 0, tx, tz).and_then(|png| decode(&png)) else {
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
            Some(())
        })??;
        any.then(|| encode(&out, WIDE as u32, HIGH as u32))?
    }

    /// Arayüz kalmadı: parçalar bellekte boşuna durmasın.
    pub fn rest(&self) {
        *lock(&self.pieces) = Pieces::default();
    }

    /// Kapatılan kayıt atılır; sunucu duruyorsa harita sonraki istekte yeniden açılır.
    pub fn forget(&self, server: &ServerId) {
        lock(&self.slots).remove(server);
    }
}

impl TileSource for Maps {
    fn tile(&self, request: &TileRequest) -> Option<Vec<u8>> {
        let slot = self.slot(&request.server);
        slot.work(|| {
            let map = self.open(&request.server, &slot, &request.folder)?;
            map.tile(request.world, request.zoom, request.x, request.z)
        })?
    }

    fn piece(&self, request: &PieceRequest) -> Option<Bytes> {
        let slot = self.slot(&request.server);
        slot.work(|| {
            let map = self.open(&request.server, &slot, &request.folder)?;
            let spot = (request.server.clone(), request.world, request.x, request.z);
            // Örmeden önce bakılır: bu sırada yazılırsa sonraki istek yeniden örer.
            let stamp = slice_mcmap::last_write(&world_folder(&request.folder)?);
            if let Some(piece) = lock(&self.pieces).get(&spot, stamp) {
                return Some(piece);
            }
            let atlas = map.atlas();
            let piece = map.solid(request.world, request.x, request.z)?;
            let bytes = Bytes::from(piece.write());
            let mut pieces = lock(&self.pieces);
            // Örerken dokular değiştiyse parça eskisine göredir.
            if Arc::ptr_eq(&atlas, &map.atlas()) {
                pieces.put(spot, stamp, bytes.clone());
            }
            Some(bytes)
        })?
    }

    fn atlas(&self, server: &ServerId, folder: &Path) -> Option<Vec<u8>> {
        let slot = self.slot(server);
        slot.work(|| match self.open(server, &slot, folder) {
            Some(map) => map.atlas().png(),
            None => {
                let textures = lock(&slot.textures).clone();
                self.load_atlas(textures.as_deref()).png()
            }
        })
    }
}

impl Slot {
    /// Sunucu siliniyorsa işi hiç yapmaz.
    fn work<T>(&self, job: impl FnOnce() -> T) -> Option<T> {
        let _busy = self.busy.read().unwrap_or_else(PoisonError::into_inner);
        (!self.closed.load(Ordering::SeqCst)).then(job)
    }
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
mod tests {
    use super::*;

    #[test]
    fn old_pieces_make_room() {
        let spot = |x| (ServerId("a".into()), World::Overworld, x, 0);
        let quarter = Bytes::from(vec![0; PIECES / 4]);
        let stamp = Some((SystemTime::UNIX_EPOCH, 1));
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
        assert!(pieces.get(&spot(0), None).is_none(), "dünya yazıldı");
        assert_eq!(pieces.size, PIECES);
        pieces.drop_server(&ServerId("a".into()));
        assert_eq!((pieces.size, pieces.kept.len()), (0, 0));
    }
}
