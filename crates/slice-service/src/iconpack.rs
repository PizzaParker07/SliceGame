//! Sunucunun bütün simgeleri tek pakette, menü açılmadan hazır.
//!
//! Oyunun ve modların dosyaları zaten bilgisayardadır (bkz. `itemlist.rs`), simgeler onlardan
//! çizilir. Biçimi oyunun kodunda olanlar (sandık, yatak, kafa) siteden tamamlanır: paket önce
//! onlarsız verilir (`Rest::Coming`), gelince yenilenir. Aynı sürüm ve modlar aynı paketi paylaşır.

use std::{
    collections::HashSet,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use image::{RgbaImage, imageops};
use slice_proto::{
    Game, ServerId,
    icons::{self, Icon, Icons, Rest},
};

use crate::{
    Result, files,
    itempic::{Files, picture},
    modtex,
    service::{Instance, Service},
};

/// Çizim değişince artar.
const FORMAT: u32 = 2;
const SIDE: u32 = 64;
/// Çok modlu pakette simgeler küçülür; arayüzün belleği dolmasın.
const MANY: usize = 6000;
const SMALL: u32 = 32;
/// İstek bundan çok bekletilmez; iş arkada sürer.
pub const PATIENCE: Duration = Duration::from_secs(2);

#[derive(Default)]
pub struct Packs {
    /// Hazırlanan ya da siteden tamamlanan paketler.
    busy: Mutex<HashSet<String>>,
}

pub enum Pack {
    Ready(Vec<u8>),
    /// Biraz sonra yeniden sorulmalı.
    Later,
    /// Sunucu kurulu değil.
    Never,
}

/// Arayüzün anahtarı.
fn key(id: &str) -> &str {
    id.strip_prefix("minecraft:").unwrap_or(id)
}

pub fn icon(id: &str, image: RgbaImage, side: u32) -> Icon {
    let (width, height) = image.dimensions();
    let most = width.max(height);
    let image = if most > side {
        let part = |n: u32| (n * side / most).max(1);
        imageops::resize(
            &image,
            part(width),
            part(height),
            imageops::FilterType::Triangle,
        )
    } else {
        image
    };
    Icon {
        name: key(id).to_owned(),
        width: image.width() as u8,
        height: image.height() as u8,
        rgba: image.into_raw(),
    }
}

struct Drawn {
    icons: Vec<Icon>,
    /// Oyundakine benzemeyen ya da hiç çizilemeyen oyun eşyaları.
    rest: Vec<String>,
}

fn side(count: usize) -> u32 {
    if count > MANY { SMALL } else { SIDE }
}

/// İşi iş parçacıklarına böler. Bilgisayarın yarısı boş kalır; oyun sunucusu da burada çalışıyor.
/// `worker`: her iş parçacığının kendi çizeri. Bozuk dosya ötekileri engellemez.
pub fn shared<T: Send, W: FnMut(&String) -> Option<T>>(
    ids: &[String],
    worker: impl Fn() -> W + Sync,
) -> Vec<T> {
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get().div_ceil(2).min(6));
    let next = AtomicUsize::new(0);
    let work = || {
        let mut worker = worker();
        let mut done = Vec::new();
        while let Some(id) = ids.get(next.fetch_add(1, Ordering::Relaxed)) {
            let one = std::panic::AssertUnwindSafe(|| worker(id));
            done.extend(std::panic::catch_unwind(one).ok().flatten());
        }
        done
    };
    std::thread::scope(|scope| {
        let all: Vec<_> = (0..threads).map(|_| scope.spawn(work)).collect();
        let all = all.into_iter().filter_map(|thread| thread.join().ok());
        all.flatten().collect()
    })
}

fn draw(ids: &[String], files: impl Fn() -> Files + Sync) -> Drawn {
    let side = side(ids.len());
    let done = shared(ids, || {
        let mut files = files();
        move |id: &String| {
            let one = std::panic::AssertUnwindSafe(|| picture(&mut files, id));
            Some((id.clone(), std::panic::catch_unwind(one).ok().flatten()))
        }
    });
    let mut drawn = Drawn {
        icons: Vec::new(),
        rest: Vec::new(),
    };
    for (id, made) in done {
        let exact = made.as_ref().is_some_and(|(_, exact)| *exact);
        if !exact && id.starts_with("minecraft:") {
            drawn.rest.push(id.clone());
        }
        drawn
            .icons
            .extend(made.map(|(image, _)| icon(&id, image, side)));
    }
    drawn
}

pub fn load(path: &Path) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    let file = fs::File::open(path).ok()?;
    flate2::bufread::ZlibDecoder::new(std::io::BufReader::new(file))
        .read_to_end(&mut bytes)
        .ok()?;
    Some(bytes)
}

pub fn save(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut out = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    let packed = out.write_all(bytes).and_then(|()| out.finish());
    files::write_atomic(path, &packed.map_err(|e| e.to_string())?)
}

/// Siteden gelenlerle yenilenmiş paket.
fn merge(old: Vec<u8>, ids: &[String], found: Vec<(String, RgbaImage)>, whole: bool) -> Vec<u8> {
    let Some(old) = Icons::read(old) else {
        return icons::write(&[], Rest::Coming);
    };
    let side = side(ids.len());
    let new: HashSet<String> = found.iter().map(|(id, _)| key(id).to_owned()).collect();
    let kept = ids
        .iter()
        .map(|id| key(id))
        .filter(|name| !new.contains(*name));
    let mut all: Vec<Icon> = kept
        .filter_map(|name| {
            let (width, height, rgba) = old.get(name)?;
            Some(Icon {
                name: name.to_owned(),
                width: width as u8,
                height: height as u8,
                rgba: rgba.to_vec(),
            })
        })
        .collect();
    all.extend(found.into_iter().map(|(id, image)| icon(&id, image, side)));
    icons::write(&all, if whole { Rest::None } else { Rest::Coming })
}

impl Service {
    /// Paket hazırsa hemen, değilse hazırlatır ve biraz bekler.
    pub(crate) async fn icon_pack(&self, server: &ServerId) -> Pack {
        let Ok(instance) = self.instance(server) else {
            return Pack::Never;
        };
        if instance.game == Game::Rust {
            return self.rust_pack().await;
        }
        if instance.version().is_none() {
            return Pack::Never;
        }
        let service = self.clone();
        // İstek bırakılsa da iş sürer.
        let work = tokio::spawn(async move { service.ready_pack(&instance).await });
        match tokio::time::timeout(PATIENCE, work).await {
            Ok(Ok(Ok(Some(bytes)))) => Pack::Ready(bytes),
            Ok(Ok(Err(e))) => {
                eprintln!("{}: simgeler hazırlanamadı: {e}", server.0);
                Pack::Later
            }
            _ => Pack::Later,
        }
    }

    /// `None`: başka bir istek zaten hazırlıyor.
    async fn ready_pack(&self, instance: &Arc<Instance>) -> Result<Option<Vec<u8>>> {
        let items = self.items_of(instance).await?;
        let (name, path) = self.pack_place(instance)?;
        let ready = path.clone();
        let blocking = |e: tokio::task::JoinError| e.to_string();
        let kept = tokio::task::spawn_blocking(move || load(&ready)).await;
        let kept = kept.map_err(blocking)?;
        let ids: Vec<String> = items.into_iter().map(|item| item.id).collect();
        if let Some(bytes) = kept {
            // Yarım kalmışsa (ağ yoktu) yeniden denenir.
            if bytes.get(4) == Some(&0) {
                self.finish_later(name, path, ids, None);
            }
            return Ok(Some(bytes));
        }
        let Some(turn) = self.begin(&name) else {
            return Ok(None);
        };
        let folder = instance.folder().to_owned();
        let version = instance.version().unwrap_or_default();
        let vanilla = self.item_shelf().models(&version);
        let pictures = self.item_pictures();
        let to = path.clone();
        let drawing = tokio::task::spawn_blocking(move || {
            let places = pictures.places(&modtex::jars(&folder), vanilla.as_deref());
            let drawn = draw(&ids, || Files::new(places.clone()));
            let whole = drawn.rest.is_empty();
            let bytes = icons::write(&drawn.icons, if whole { Rest::None } else { Rest::Coming });
            save(&to, &bytes)?;
            Ok::<_, String>((bytes, ids, drawn.rest))
        });
        let (bytes, ids, rest) = drawing.await.map_err(blocking)??;
        drop(turn);
        self.sweep_packs();
        if !rest.is_empty() {
            self.finish_later(name, path, ids, Some(rest));
        }
        Ok(Some(bytes))
    }

    fn pack_place(&self, instance: &Instance) -> Result<(String, PathBuf)> {
        let key = (self.kept_key(&instance.id)).ok_or("Eşya listesi hazır değil.")?;
        let name = format!("simge-{FORMAT}-{key}.paket");
        let path = self.item_shelf().folder().join(&name);
        Ok((name, path))
    }

    /// Aynı paketi iki kişi hazırlamasın.
    pub(crate) fn begin(&self, name: &str) -> Option<Turn> {
        let packs = self.icon_packs();
        let mut busy = packs.busy.lock().unwrap_or_else(PoisonError::into_inner);
        let first = busy.insert(name.to_owned());
        drop(busy);
        first.then(|| Turn(packs, name.to_owned()))
    }

    /// `rest`: siteden alınacaklar; bilinmiyorsa yeniden bulunur.
    fn finish_later(
        &self,
        name: String,
        path: PathBuf,
        ids: Vec<String>,
        rest: Option<Vec<String>>,
    ) {
        let Some(turn) = self.begin(&name) else {
            return;
        };
        let service = self.clone();
        tokio::spawn(async move {
            let _turn = turn;
            let rest = match rest {
                Some(rest) => rest,
                None => fs::read(path.with_extension("eksik"))
                    .ok()
                    .and_then(|text| serde_json::from_slice(&text).ok())
                    .unwrap_or_default(),
            };
            if let Ok(text) = serde_json::to_vec(&rest) {
                let _ = files::write_atomic(&path.with_extension("eksik"), &text);
            }
            let asked = rest.iter().map(|id| async {
                let png = service.items().find(key(id)).await?;
                let image = png.and_then(|png| image::load_from_memory(&png).ok());
                Ok::<_, String>(image.map(|image| (id.clone(), image.into_rgba8())))
            });
            let asked = futures_util::future::join_all(asked).await;
            let whole = asked.iter().all(Result::is_ok);
            let found: Vec<_> = asked.into_iter().flatten().flatten().collect();
            if found.is_empty() && !whole {
                return;
            }
            let work = move || {
                let old = load(&path)?;
                let bytes = merge(old, &ids, found, whole);
                save(&path, &bytes).ok()?;
                if whole {
                    let _ = fs::remove_file(path.with_extension("eksik"));
                }
                Some(())
            };
            let _ = tokio::task::spawn_blocking(work).await;
        });
    }

    /// Artık hiçbir sunucunun kullanmadığı paketler.
    fn sweep_packs(&self) {
        let used: HashSet<String> = (self.all().iter())
            .filter_map(|instance| Some(self.pack_place(instance).ok()?.0))
            .filter_map(|name| Some(name.strip_suffix(".paket")?.to_owned()))
            .collect();
        for entry in fs::read_dir(self.item_shelf().folder())
            .into_iter()
            .flatten()
            .flatten()
        {
            let name = entry.file_name().to_string_lossy().into_owned();
            let stem = name.split('.').next().unwrap_or_default();
            if name.starts_with("simge-") && !used.contains(stem) {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}

pub struct Turn(Arc<Packs>, String);

impl Drop for Turn {
    fn drop(&mut self) {
        let mut busy = self.0.busy.lock().unwrap_or_else(PoisonError::into_inner);
        busy.remove(&self.1);
    }
}
