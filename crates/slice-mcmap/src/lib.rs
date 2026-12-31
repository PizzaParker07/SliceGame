//! Minecraft Java dünya klasöründen kuşbakışı harita karosu üretir.
//!
//! ```no_run
//! use slice_mcmap::{Map, World};
//!
//! let map = Map::open("servers/koy-smp/world", "cache/koy-smp")?;
//! let png = map.tile(World::Overworld, 0, -1, 0);
//! // Sunucu dünyayı kaydettikten sonra:
//! for tile in map.refresh() {
//!     println!("değişti: {tile:?}");
//! }
//! # Ok::<(), slice_mcmap::Error>(())
//! ```
//!
//! Dünya klasörü yalnızca okunur. Bütün işler çağıran iş parçacığında ve beklemeli yapılır.

mod assets;
mod atlas;
mod biomes;
mod blocks;
mod draw;
mod far;
mod guess;
mod guess_solid;
mod model;
mod nbt;
mod numbers;
mod overlay;
mod places;
mod png_file;
mod region;
mod skins;
mod solid;
mod surface;
mod world;

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError, RwLock};
use std::time::SystemTime;

pub use atlas::Atlas;
pub use guess::{Guess, GuessColumn, VOID, guess_tile};
pub use guess_solid::{guess_far, guess_near};
pub use slice_proto::solid::Piece;
pub use slice_proto::{Place, World};

use world::Dimension;

/// En uzak zoom: karo kenarı 128 × 2⁸ = 32 768 blok.
pub const MAX_ZOOM: u8 = 8;

const WORLDS: [World; 3] = [World::Overworld, World::Nether, World::End];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Tile {
    pub world: World,
    pub zoom: u8,
    pub x: i32,
    pub z: i32,
}

/// [`Map::scenes`] sınırları: kenar (blok), blok başına piksel, kare ve bütün karelerdeki değişiklik.
pub const MAX_AREA: i32 = 256;
pub const MAX_SCALE: u32 = 32;
/// Tek karenin pikseli; örneğin 256×128 blok, blok başına 16.
pub const MAX_PIXELS: u64 = 1 << 23;
pub const MAX_FRAMES: usize = 64;
pub const MAX_CHANGES: usize = 200_000;

/// Dünyanın bölge dosyalarından en son yazılanın zamanı ve toplam boyutları. Oyun kaydı
/// bitirdi mi anlamak için art arda karşılaştırılır.
pub fn last_write(world: &Path) -> Option<(std::time::SystemTime, u64)> {
    let worlds = [World::Overworld, World::Nether, World::End];
    let dirs = worlds.map(|kind| world::region_dir(world, kind));
    let files = dirs.iter().filter_map(|dir| std::fs::read_dir(dir).ok());
    let stats = files.flatten().flatten().filter_map(|e| e.metadata().ok());
    let stats = stats.filter_map(|m| Some((m.modified().ok()?, m.len())));
    stats.reduce(|a, b| (a.0.max(b.0), a.1 + b.1))
}

/// Modların ve veri paketlerinin eklediği, en az bir bölgesi olan boyutlar: ("aether:the_aether",
/// bölge klasörü), ada göre sıralı. [`Map`] bunları henüz çizmez.
pub fn mod_dimensions(world: &Path) -> Vec<(String, PathBuf)> {
    world::mod_dimensions(world)
}

/// Diskteki dünyanın üstüne konan tek blok.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockChange {
    pub x: i32,
    pub y: i32,
    pub z: i32,
    /// "minecraft:oak_planks" ya da "minecraft:oak_stairs[facing=east]". `None` hava.
    pub block: Option<String>,
}

#[derive(Debug)]
pub enum Error {
    /// Dünya klasörü yok ya da klasör değil.
    NoWorld(PathBuf),
    /// Önbellek dünya klasörünün içine konmak istendi.
    CacheInWorld(PathBuf),
    Io(io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::NoWorld(path) => write!(f, "Dünya klasörü bulunamadı: {}", path.display()),
            Self::CacheInWorld(path) => write!(
                f,
                "Harita önbelleği dünya klasörünün içinde olamaz: {}",
                path.display()
            ),
            Self::Io(error) => write!(f, "Harita önbelleği açılamadı: {error}"),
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

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// Bir dünyanın haritası. Birden çok iş parçacığından aynı anda kullanılabilir.
pub struct Map {
    dimensions: [Dimension; 3],
    atlas: RwLock<Arc<Atlas>>,
}

impl Map {
    /// `world`: `server.properties` içindeki `level-name` klasörü. Bölge başlıklarını okur,
    /// karo çizmez. Dünya henüz üretilmemişse (boş klasör) de açılır; sonraki [`Map::refresh`]
    /// yeni bölgeleri bulur.
    pub fn open(world: impl AsRef<Path>, cache: impl AsRef<Path>) -> Result<Self, Error> {
        let world = world.as_ref();
        if !world.is_dir() {
            return Err(Error::NoWorld(world.to_owned()));
        }
        let world = world.canonicalize()?;
        // Klasör oluşturmadan önce bak: yanlış yol dünyaya tek dosya bile yazdırmasın.
        let cache = std::path::absolute(cache)?;
        let roots = world::roots(&world);
        if roots.iter().any(|root| resolved(&cache).starts_with(root)) {
            return Err(Error::CacheInWorld(cache));
        }
        std::fs::create_dir_all(&cache)?;
        let map = Self {
            dimensions: WORLDS.map(|kind| Dimension::new(kind, &world, &cache)),
            atlas: RwLock::new(Arc::new(Atlas::plain())),
        };
        map.refresh();
        Ok(map)
    }

    /// Karonun PNG'si (512×512). Orada hiç chunk yoksa `None`.
    ///
    /// Önbellekte günceli varsa diskten okunur, yoksa çizilir. Üst zoom'da eksik alt karoların
    /// hepsi çizilir; büyük dünyada ilk istek uzun sürebilir.
    pub fn tile(&self, world: World, zoom: u8, x: i32, z: i32) -> Option<Vec<u8>> {
        self.dimension(world).tile(&self.atlas(), zoom, (x, z))
    }

    /// Zoom 0'dan yakın karo: 32×32 blok, blok başına 16 piksel özgün doku (512×512 PNG). `x` ve
    /// `z` blok konumunun 32'ye bölümüdür; bir zoom 0 karosunda 4×4 tanesi vardır.
    ///
    /// Özgün dokular yüklü değilse `None`: zoom 0'ı büyütmek aynı görüntüyü verir. Diske saklanmaz.
    pub fn close(&self, world: World, x: i32, z: i32) -> Option<Vec<u8>> {
        // Dünya sınırı ±30 milyon blok.
        let inside = |v: i32| (-1_000_000..=1_000_000).contains(&v);
        if !inside(x) || !inside(z) {
            return None;
        }
        self.dimension(world).close(&self.atlas(), (x, z))
    }

    /// Dünya dosyalarına yeniden bakar; son bakıştan beri değişen, eklenen ve silinen karoları
    /// bütün zoom'larıyla döndürür. Karo çizmez.
    pub fn refresh(&self) -> Vec<Tile> {
        let each = self.dimensions.iter().zip(WORLDS);
        each.flat_map(|(dimension, world)| {
            let changed = dimension.refresh().into_iter();
            changed.map(move |(zoom, (x, z))| Tile { world, zoom, x, z })
        })
        .collect()
    }

    /// Oyunun belleğinde değişen ama belki henüz diske yazılmayan bloklar. Bundan sonra karolar,
    /// 3B parçalar ve kimlikleri (`stamp`...) bunları diskin üstüne konmuş görür. Değişen karoları
    /// bütün zoom'larıyla döndürür, bir şey çizmez.
    ///
    /// `when`: değişikliğin anı. Blok, chunk ondan sonra yazılınca (ya da diskte aynısı görününce)
    /// [`Map::refresh`] içinde bırakılır. Dünya başına en çok 200.000 blok tutulur, taşınca en
    /// eskiler atılır. Diskte hiç olmayan chunk'takiler, chunk yazılınca görünür.
    pub fn overlay(&self, world: World, changes: &[BlockChange], when: SystemTime) -> Vec<Tile> {
        let changed = self.dimension(world).overlay(changes, when).into_iter();
        changed
            .map(|(zoom, (x, z))| Tile { world, zoom, x, z })
            .collect()
    }

    /// Bekleyen bütün blokları bırakır (sunucu kapandı): yalnız diske güvenilir. Değişen karoları
    /// döndürür.
    pub fn clear_overlay(&self) -> Vec<Tile> {
        let each = self.dimensions.iter().zip(WORLDS);
        each.flat_map(|(dimension, world)| {
            let changed = dimension.clear_overlay().into_iter();
            changed.map(move |(zoom, (x, z))| Tile { world, zoom, x, z })
        })
        .collect()
    }

    /// Bu zoom'da içinde chunk olan karolar, sırasız.
    pub fn tiles(&self, world: World, zoom: u8) -> Vec<(i32, i32)> {
        self.dimension(world).tiles(zoom)
    }

    /// Dünyanın bir parçasının, `changes` uygulanmış gibi çizilmiş PNG'si. Bkz. [`Map::scenes`].
    pub fn scene(
        &self,
        world: World,
        area: [i32; 4],
        scale: u32,
        changes: &[BlockChange],
    ) -> Option<Vec<u8>> {
        self.scenes(world, area, scale, &[changes.to_vec()])?.pop()
    }

    /// Aynı alanın birden çok karesi; chunk'lar bir kez okunur.
    ///
    /// - `area`: blok, `[x0, z0, x1, z1)`.
    /// - `scale`: blok başına piksel, 4 ve katları. Büyütme keskindir.
    /// - Her kare diskteki dünyadan başlar; bir önceki karenin değişikliklerini taşımaz. Karede aynı
    ///   bloğa birden çok değişiklik varsa sonuncusu geçerlidir.
    ///
    /// Dosyayı her çağrıda yeniden okur, karo önbelleğine dokunmaz. Alanda hiç chunk yoksa ya da
    /// bir sınır aşılmışsa `None`; alanın üretilmemiş kısmı saydamdır.
    pub fn scenes(
        &self,
        world: World,
        area: [i32; 4],
        scale: u32,
        frames: &[Vec<BlockChange>],
    ) -> Option<Vec<Vec<u8>>> {
        self.dimension(world)
            .scenes(&self.atlas(), area, scale, frames)
    }

    /// 3B parçaların dokusu. Parçalardaki doku yerleri bu atlasa göredir.
    pub fn atlas(&self) -> Arc<Atlas> {
        let atlas = self.atlas.read().unwrap_or_else(PoisonError::into_inner);
        atlas.clone()
    }

    /// Dokular indirilince. Önceki 3B parçalar yeni atlasla kullanılamaz; 2B karolar da artık bu
    /// dokularla çizilir, `refresh` bunu ayrıca bildirmez.
    pub fn set_atlas(&self, atlas: Arc<Atlas>) {
        *self.atlas.write().unwrap_or_else(PoisonError::into_inner) = atlas;
    }

    /// [`Map::solid`]'in vereceği parçanın kimliği; saklanan parça geçerli mi anlamak için. Parçanın
    /// ve çevresinin chunk'larından biri kaydedilince ya da atlas değişince değişir, görünüşü
    /// aynı kalsa bile. Orada kayıtlı chunk yoksa `None`.
    ///
    /// Diske bakmaz, son [`Map::refresh`]'teki hâli söyler. Parçayla saklarken önce bunu, sonra
    /// `solid`'i çağır: arada dünya değişirse sonraki yenilemede kimlik değişir, parça yeniden örülür.
    pub fn stamp(&self, world: World, x: i32, z: i32) -> Option<u64> {
        self.dimension(world).stamp(&self.atlas(), x, z)
    }

    /// 32×32 blokluk 3B parça; `x` ve `z` blok konumunun 32'ye bölümüdür. Orada tamamlanmış chunk
    /// yoksa `None`.
    ///
    /// Diski her çağrıda yeniden okur, sonucu saklamaz; saklayan [`Map::stamp`] kullanmalı.
    pub fn solid(&self, world: World, x: i32, z: i32) -> Option<Piece> {
        self.dimension(world).solid(&self.atlas(), x, z, None)
    }

    /// Ufuk için kaba 3B parça: 128×128 blok, 4 blokluk hücreler, yalnızca yüzey. `x` ve `z` zoom 0
    /// karosununkiyle aynıdır (blok / 128); o karo değişince bu da eskir. Birim [`Map::solid`] ile
    /// aynı: bloğun 1/16'sı.
    ///
    /// Doku yoktur, renk `tint`'tedir. Dörtgenler 32 blokluk kareleri aşmaz: yakın parçası olan
    /// karenin dörtgenleri çizilmeyebilir.
    pub fn far(&self, world: World, x: i32, z: i32) -> Option<Piece> {
        self.dimension(world).far(&self.atlas(), (x, z))
    }

    /// [`Map::far`] için [`Map::stamp`]. Yalnızca görünen yüzey değişince değişir.
    pub fn far_stamp(&self, world: World, x: i32, z: i32) -> Option<u64> {
        self.dimension(world).far_stamp(&self.atlas(), (x, z))
    }

    /// [`Map::solid`], ama kaydedilmemiş chunk'lar tahminle tamamlanır: gezilen yerin sınırında
    /// yarık kalmaz. Hiç kayıt yoksa [`guess_near`], hepsi kayıtlıysa `solid` ile aynıdır.
    pub fn solid_with(&self, guess: &dyn Guess, world: World, x: i32, z: i32) -> Option<Piece> {
        self.dimension(world)
            .solid(&self.atlas(), x, z, Some(guess))
    }

    /// [`Map::far`], ama kaydedilmemiş chunk'lar tahminle tamamlanır. Hiç kayıt yoksa
    /// [`guess_far`], hepsi kayıtlıysa `far` ile aynıdır.
    pub fn far_with(&self, guess: &dyn Guess, world: World, x: i32, z: i32) -> Option<Piece> {
        self.dimension(world).far_with(&self.atlas(), (x, z), guess)
    }

    /// [`Map::solid_with`] için [`Map::stamp`]: chunk olmasa da sayı verir, çevredeki ilk chunk
    /// kaydedilince değişir. Tahmini yapanın kimliğini (tohum, sürüm) saklayan eklemelidir.
    pub fn stamp_with(&self, world: World, x: i32, z: i32) -> Option<u64> {
        self.dimension(world).stamp_with(&self.atlas(), x, z)
    }

    /// [`Map::far_with`] için [`Map::stamp_with`].
    pub fn far_stamp_with(&self, world: World, x: i32, z: i32) -> Option<u64> {
        self.dimension(world).far_stamp_with(&self.atlas(), (x, z))
    }

    /// Oyunun yerleştirdiği yapılar (köy, tapınak, kale...), ada ve yere göre sıralı, tekrarsız.
    /// Henüz kimsenin gitmediği yarım chunk'lardakiler de vardır.
    ///
    /// İlk çağrı bütün chunk'ları okur ve uzun sürebilir; sonrakiler yalnızca yenileri.
    pub fn places(&self, world: World) -> Vec<Place> {
        self.dimension(world).places()
    }

    fn dimension(&self, world: World) -> &Dimension {
        &self.dimensions[match world {
            World::Overworld => 0,
            World::Nether => 1,
            World::End => 2,
        }]
    }
}

/// Henüz olmayan yolun, var olan en yakın atasına göre gerçek yeri (simge bağları çözülmüş).
fn resolved(path: &Path) -> PathBuf {
    let mut missing = Vec::new();
    for parent in path.ancestors() {
        if let Ok(real) = parent.canonicalize() {
            return missing.iter().rev().fold(real, |p, part| p.join(part));
        }
        missing.extend(parent.file_name());
    }
    path.to_owned()
}
