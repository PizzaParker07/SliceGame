//! Rust sunucularının haritası: `slice-rustmap` ne zaman açılır, ne zaman yenilenir.
//!
//! Harita dosyasını oyun ilk açılışta yazar ve temizliğe (wipe) kadar değiştirmez. Klasörde birden
//! çok varsa en son yazılan geçerlidir.

use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::SystemTime,
};

use slice_proto::{Event, MapInfo, ServerId, Tile, World};
use slice_rustmap::RustMap;
use tokio::sync::broadcast;

use crate::rustrun::IDENTITY;

const CACHE: &str = "slice-harita";

/// Dosyanın kendisi ve en son hâli.
#[derive(Clone, PartialEq)]
struct Stamp(PathBuf, u64, SystemTime);

#[derive(Default)]
enum Now {
    /// Dosya yok ya da okunamadı.
    #[default]
    Missing,
    Ready(Arc<RustMap>),
    /// Bir süredir bakılmıyor, bellekten çıkarıldı.
    Asleep,
}

#[derive(Default)]
struct Island {
    stamp: Option<Stamp>,
    now: Now,
    /// Arayüzün elinde olabilecek karolar.
    shown: Vec<Tile>,
    /// Dosya yokken soruldu; oluşunca haber verilmeli.
    missed: bool,
}

#[derive(Default)]
pub struct Islands {
    open: Mutex<HashMap<ServerId, Arc<Mutex<Island>>>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn data_folder(folder: &Path) -> PathBuf {
    folder.join("server").join(IDENTITY)
}

fn newest(folder: &Path) -> Option<Stamp> {
    let entries = fs::read_dir(data_folder(folder)).ok()?.flatten();
    let maps = entries.filter(|entry| {
        let name = entry.file_name();
        let name = name.to_str().unwrap_or("");
        name.starts_with("proceduralmap.") && name.ends_with(".map")
    });
    let stamp = |entry: fs::DirEntry| {
        let data = entry.metadata().ok()?;
        Some(Stamp(entry.path(), data.len(), data.modified().ok()?))
    };
    maps.filter_map(stamp).max_by_key(|Stamp(.., at)| *at)
}

/// Geçerli harita dosyasının adı; boyu ve tohumu içerir.
pub fn map_name(folder: &Path) -> Option<String> {
    let Stamp(file, ..) = newest(folder)?;
    Some(file.file_name()?.to_str()?.to_owned())
}

fn every_tile(map: &RustMap) -> Vec<Tile> {
    let [x0, z0, x1, z1] = map.area();
    let zooms = (0..=map.max_zoom()).flat_map(|zoom| {
        let wide = slice_rustmap::METRES << zoom;
        let span = move |from: i32, to: i32| from.div_euclid(wide)..=(to - 1).div_euclid(wide);
        span(x0, x1).flat_map(move |x| span(z0, z1).map(move |z| Tile { zoom, x, z }))
    });
    zooms.collect()
}

/// Harita yokken.
pub fn nothing() -> MapInfo {
    MapInfo {
        max_zoom: 0,
        area: None,
        spawn: None,
        seeded: false,
        no_build: None,
    }
}

impl Islands {
    fn island(&self, server: &ServerId) -> Arc<Mutex<Island>> {
        lock(&self.open).entry(server.clone()).or_default().clone()
    }

    pub fn map(
        &self,
        server: &ServerId,
        folder: &Path,
        events: &broadcast::Sender<Event>,
    ) -> Option<Arc<RustMap>> {
        let island = self.island(server);
        let mut island = lock(&island);
        let stamp = newest(folder);
        if stamp == island.stamp {
            match &island.now {
                Now::Ready(map) => return Some(map.clone()),
                Now::Missing => {
                    island.missed = true;
                    return None;
                }
                Now::Asleep => {}
            }
        }
        // Yarım yazılmış dosya okunamaz; değişince yeniden denenir.
        let map = stamp.as_ref().and_then(|Stamp(file, ..)| {
            match RustMap::open(file, folder.join(CACHE)) {
                Ok(map) => Some(Arc::new(map)),
                Err(e) => {
                    eprintln!("{}: harita okunamadı: {e}", server.0);
                    None
                }
            }
        });
        island.stamp = stamp;
        let Some(map) = map else {
            island.now = Now::Missing;
            island.missed = true;
            return None;
        };
        let woke = matches!(island.now, Now::Asleep) && !island.missed;
        let tiles = every_tile(&map);
        let news = island.missed || !island.shown.is_empty();
        if news && !(woke && tiles == island.shown) {
            // Yeni harita küçükse eskisinin artan karoları da silinsin.
            let new: HashSet<Tile> = tiles.iter().copied().collect();
            let old = island.shown.iter().filter(|tile| !new.contains(tile));
            let _ = events.send(Event::Tiles {
                server: server.clone(),
                world: World::Overworld,
                tiles: tiles.iter().chain(old).copied().collect(),
            });
        }
        (island.shown, island.missed) = (tiles, false);
        island.now = Now::Ready(map.clone());
        Some(map)
    }

    /// Yalnızca haritası sorulmuş sunucuya bakar. `watched` değilse bellekten çıkarır, ama yeni
    /// dosyayı yine de haber verir.
    pub fn refresh(
        &self,
        server: &ServerId,
        folder: &Path,
        watched: bool,
        events: &broadcast::Sender<Event>,
    ) {
        let Some(island) = lock(&self.open).get(server).cloned() else {
            return;
        };
        let changed = lock(&island).stamp != newest(folder);
        if changed {
            self.map(server, folder, events);
        }
        let mut island = lock(&island);
        if !watched && matches!(island.now, Now::Ready(_)) {
            island.now = Now::Asleep;
        }
    }

    /// Klasör değişecek (geri dönüş): açık harita bırakılır, yenisi açılınca haber verilir.
    pub fn put_away(&self, server: &ServerId) {
        if let Some(island) = lock(&self.open).get(server) {
            let mut island = lock(island);
            (island.stamp, island.now) = (None, Now::Missing);
            island.missed |= !island.shown.is_empty();
        }
    }

    pub fn forget(&self, server: &ServerId) {
        lock(&self.open).remove(server);
    }

    /// Bakan kalmadı: bellekteki haritalar atılır.
    pub fn rest(&self) {
        lock(&self.open).clear();
    }
}
