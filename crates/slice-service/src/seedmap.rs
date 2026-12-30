//! Tohum haritası: gezilmemiş yerler, sunucunun sürümü ve tohumundan hesaplanır. Oyun
//! sunucusuna dokunmaz, o kapalıyken de çalışır (bkz. docs/tohum.md).
//!
//! Hesabı `slice-seed`, çizimi `slice-mcmap` yapar. Burada sürümün kuralları bir kez çıkarılır
//! (`kurallar/<sürüm>/`), karolar diskte saklanır (`tohum/`) ve makine yorulmasın diye
//! yalnızca istenince, en çok iki düşük öncelikli iş parçacığında çizilir.

use std::{
    collections::HashMap,
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    io::{Seek, Write},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use sha1::{Digest, Sha1};
use slice_mcmap::{Atlas, Guess, GuessColumn, MAX_ZOOM, guess_tile};
use slice_proto::{Place, Software, World};
use slice_seed::{Preset, Rules};
use tokio::{process::Command, sync::Semaphore};

use crate::{
    Result, allow, files,
    install::Download,
    service::{Instance, Service},
    software::numbers,
};

/// Aynı anda çizilen karo.
const AT_ONCE: usize = 2;
/// Diskteki karoların toplamı; aşılınca en eskiler dörtte üçe kadar silinir.
const MOST: u64 = 256 << 20;
/// Kural çıkarma başarısızsa bu kadar süre yeniden denenmez.
const REST: Duration = Duration::from_secs(10 * 60);
const LONGEST: Duration = Duration::from_secs(10 * 60);
/// Bellekte hazır tutulan dünya.
const WORLDS: usize = 4;
/// Karoların görünüşü değişince artırılır, eskileri yeniden çizilir.
const DRAWING: u32 = 2;
/// Deniz yüzeyi, blok.
const SEA: i16 = 62;
/// Yapıları hesaplanan alanın en uzun kenarı, blok.
const WIDEST: i64 = 16_384;
/// Hesaplanan yapı, aynı türden kayıtlı olana bu kadar yakınsa odur.
const SAME: i32 = 3 * 16;
/// Yapı hesabı bundan uzun sürerse yalnızca kayıtlılar verilir.
const PATIENCE: Duration = Duration::from_secs(20);
const JAR: &str = "kurallar.jar";

/// Haritayı belirleyen her şey.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Kind {
    Normal,
    LargeBiomes,
    Amplified,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Recipe {
    version: String,
    seed: i64,
    kind: Kind,
    world: World,
}

#[derive(Default)]
struct Known {
    rules: HashMap<String, Arc<Rules>>,
    worlds: Vec<(Recipe, Arc<slice_seed::World>)>,
    /// Kuralları çıkarılmakta olan sürümler.
    busy: Vec<String>,
    failed: HashMap<String, Instant>,
}

pub struct SeedMaps {
    rules: PathBuf,
    tiles: PathBuf,
    known: Mutex<Known>,
    turns: Arc<Semaphore>,
    /// Diskteki karoların yaklaşık toplamı; `u64::MAX`: henüz sayılmadı.
    size: AtomicU64,
}

/// Bu sürüm hesaplanabiliyor mu?
fn supported(version: &str, world: World) -> bool {
    // Nether ve End'in kuralları 1.18.2'de dosyaya çıktı; 1.17 ve öncesinde koddadır.
    let hidden = [1, 18, 0]..[1, 18, 2];
    numbers(version).is_some_and(|v| world == World::Overworld || !hidden.contains(&v))
}

/// 1.18'den beri kurallar oyunun dosyalarından okunur, öncesini `slice-seed` kendi bilir.
fn needs_rules(version: &str) -> bool {
    numbers(version).is_none_or(|v| v >= [1, 18, 0])
}

/// 1.17 ve öncesinin biyom adlarından bazıları bugün başkadır; harita bugünküleri tanır.
fn modern_name(number: i32, name: &str) -> &str {
    match number {
        3 | 20 | 131 | 162 => "windswept_hills",
        18 => "forest",
        34 => "windswept_forest",
        140 => "snowy_ice_spikes",
        _ => name,
    }
}

/// `level-type`; düz, tek biyomlu ve veri paketinden gelen türler hesaplanmaz.
fn kind(level_type: Option<&str>) -> Option<Kind> {
    let name = level_type.unwrap_or("").to_ascii_lowercase();
    match name.strip_prefix("minecraft:").unwrap_or(&name) {
        "" | "default" | "normal" => Some(Kind::Normal),
        "large_biomes" | "largebiomes" => Some(Kind::LargeBiomes),
        "amplified" => Some(Kind::Amplified),
        _ => None,
    }
}

impl Recipe {
    fn of(instance: &Instance, world: World) -> Option<Self> {
        let folder = instance.folder();
        let (version, seed) = {
            let data = instance.lock();
            let version = data.record.installed.as_ref()?.version.clone();
            (version, data.record.seed.clone())
        };
        if !supported(&version, world) {
            return None;
        }
        let property = |key| allow::property(folder, key).map(|v| files::unescape_property(&v));
        let seed = match seed {
            Some(seed) => seed.parse().ok()?,
            // Hiç açılmamış sunucu: kullanıcı tohum yazdıysa dünya ondan kurulacak.
            None => {
                let text = property("level-seed").filter(|text| !text.trim().is_empty())?;
                slice_seed::parse_seed(&text)
            }
        };
        Some(Self {
            version,
            seed,
            kind: kind(property("level-type").as_deref())?,
            world,
        })
    }

    /// Aynı görünen karoların klasörü. Hesap ya da çizim değişince (yeni sürümümüz) değişir.
    fn key(&self, look: &[PathBuf]) -> String {
        let text = format!("{self:?} {look:?} {} {DRAWING}", env!("CARGO_PKG_VERSION"));
        files::hex(&Sha1::digest(text))[..20].to_owned()
    }
}

/// Bir sunucunun hesaplanan ana dünyası; 3B parçaların gezilmemiş yerlerini doldurur.
#[derive(Clone)]
pub struct Guessed {
    /// Tohum, sürüm ve dünya türü.
    pub key: u64,
    land: Arc<slice_seed::World>,
}

impl Guessed {
    pub fn land(&self, stop: Arc<AtomicBool>) -> Land {
        Land {
            world: self.land.clone(),
            stop,
        }
    }
}

/// Hesabı çizimin beklediği biçime çevirir.
pub struct Land {
    world: Arc<slice_seed::World>,
    stop: Arc<AtomicBool>,
}

impl Guess for Land {
    fn surface(&self, x0: i32, z0: i32, step: u32, n: u32) -> Vec<GuessColumn<'_>> {
        let names = self.world.biomes();
        let numbers = self.world.numbers();
        let name = |biome: usize| match numbers {
            Some(numbers) => modern_name(numbers[biome], &names[biome]),
            None => names[biome].as_str(),
        };
        let found = self
            .world
            .surface(x0, z0, step as i32, n as usize, &self.stop);
        // Boş liste: çizim de vazgeçer.
        let found = found.unwrap_or_default().into_iter();
        found
            .map(|s| GuessColumn {
                biome: name(usize::from(s.biome)),
                ground: s.height,
                water: s.water.then_some(SEA),
            })
            .collect()
    }
}

/// İstek yarıda kesilirse çizimi de durdurur.
#[derive(Default)]
pub struct StopOnDrop(pub Arc<AtomicBool>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

impl SeedMaps {
    pub fn new(home: &Path) -> Self {
        let rules = home.join("kurallar");
        for entry in fs::read_dir(&rules).into_iter().flatten().flatten() {
            // Yarıda kesilmiş çıkarma.
            if entry.file_name().to_string_lossy().starts_with('.')
                && entry.file_type().is_ok_and(|kind| kind.is_dir())
            {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
        Self {
            rules,
            tiles: home.join("tohum"),
            known: Mutex::default(),
            turns: Arc::new(Semaphore::new(AT_ONCE)),
            size: AtomicU64::new(u64::MAX),
        }
    }

    fn known(&self) -> MutexGuard<'_, Known> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn ready(&self, version: &str) -> bool {
        !needs_rules(version) || self.rules.join(version).join(JAR).is_file()
    }

    /// Arayüz kalmadı: kurallar ve dünyalar bellekte durmasın.
    pub fn rest(&self) {
        let mut known = self.known();
        known.rules.clear();
        known.worlds.clear();
    }

    /// Beklemelidir: kuralların ilk okunması yarım saniye sürebilir.
    fn world(&self, recipe: &Recipe) -> Result<Arc<slice_seed::World>> {
        // Kilit okuma boyunca durur: ikinci karo aynı kuralları baştan okumasın.
        let mut known = self.known();
        if let Some((_, world)) = known.worlds.iter().find(|(r, _)| r == recipe) {
            return Ok(world.clone());
        }
        let rules = match known.rules.get(&recipe.version) {
            _ if !needs_rules(&recipe.version) => None,
            Some(rules) => Some(rules.clone()),
            None => {
                let folder = self.rules.join(&recipe.version);
                let rules = Rules::load(&folder.join(JAR), &folder.join("reports"));
                let rules = Arc::new(rules.map_err(|e| e.to_string())?);
                known.rules.clear();
                known.rules.insert(recipe.version.clone(), rules.clone());
                Some(rules)
            }
        };
        let preset = match recipe.kind {
            Kind::Normal => Preset::Normal,
            Kind::LargeBiomes => Preset::LargeBiomes,
            Kind::Amplified => Preset::Amplified,
        };
        let world = slice_seed::World::new(
            &recipe.version,
            recipe.seed,
            recipe.world,
            preset,
            rules.as_deref(),
        );
        let world = Arc::new(world.map_err(|e| e.to_string())?);
        if known.worlds.len() == WORLDS {
            known.worlds.remove(0);
        }
        known.worlds.push((recipe.clone(), world.clone()));
        Ok(world)
    }

    /// Yeni yazılanı sayar, sınır aşıldıysa en eskileri siler.
    fn grown(&self, bytes: u64) {
        let before = self.size.load(Ordering::Relaxed);
        if before != u64::MAX && before + bytes <= MOST {
            self.size.fetch_add(bytes, Ordering::Relaxed);
            return;
        }
        let mut all = Vec::new();
        files_under(&self.tiles, &mut all);
        all.sort_by_key(|(at, ..)| *at);
        let mut total: u64 = all.iter().map(|(_, size, _)| size).sum();
        if total > MOST {
            for (_, size, path) in &all {
                if total <= MOST / 4 * 3 {
                    break;
                }
                if fs::remove_file(path).is_ok() {
                    total -= size;
                }
            }
        }
        self.size.store(total, Ordering::Relaxed);
    }
}

fn files_under(folder: &Path, found: &mut Vec<(std::time::SystemTime, u64, PathBuf)>) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let Ok(about) = entry.metadata() else {
            continue;
        };
        if about.is_dir() {
            files_under(&entry.path(), found);
        } else if let Ok(at) = about.modified() {
            found.push((at, about.len(), entry.path()));
        }
    }
}

impl Service {
    /// Tohum haritası hazır mı? Değilse ve yapılabiliyorsa hazırlığı arkada başlatır.
    pub(crate) fn seeded(&self, instance: &Arc<Instance>, world: World) -> bool {
        let Some(recipe) = Recipe::of(instance, world) else {
            return false;
        };
        let maps = self.seed_maps();
        let version = recipe.version;
        if maps.ready(&version) {
            return true;
        }
        {
            let mut known = maps.known();
            let resting = (known.failed.get(&version)).is_some_and(|at| at.elapsed() < REST);
            if resting || known.busy.contains(&version) {
                return false;
            }
            known.busy.push(version.clone());
        }
        let service = self.clone();
        tokio::spawn(async move {
            let result = service.extract_rules(&version).await;
            let mut known = service.seed_maps().known();
            known.busy.retain(|busy| *busy != version);
            if let Err(e) = result {
                eprintln!("{version} için tohum haritası hazırlanamadı: {e}");
                known.failed.insert(version, Instant::now());
            }
        });
        false
    }

    /// Oyunun kendi veri üreticisiyle sürümün dünya kurallarını çıkarır. Sunucu açılmaz.
    async fn extract_rules(&self, version: &str) -> Result<()> {
        let maps = self.seed_maps();
        let failed = |e: std::io::Error| format!("Kurallar yazılamadı: {e}");
        let work = files::Temporary(maps.rules.join(format!(".{}", files::random_hex(8)?)));
        fs::create_dir_all(&work.0).map_err(failed)?;
        let game = self.web().vanilla(version).await?;
        let jar = work.0.join("server.jar");
        if let Some(own) = self.own_jar(version, &game).await {
            fs::copy(own, &jar).map_err(failed)?;
        } else {
            self.web().download(&game, &jar, |_| {}).await?;
        }
        let java = self.web().java_for(version).await?;
        let java = self.ensure_java(java, |_| {}).await?;
        let out = work.0.join("cikti");
        generate(&java, &work.0, &out).await?;
        let target = maps.rules.join(version);
        let keep = move || {
            let ready = work.0.join("hazir");
            fs::create_dir(&ready).map_err(failed)?;
            keep_rules(&jar, &ready.join(JAR))?;
            let reports = ready.join("reports");
            fs::rename(out.join("reports"), &reports).map_err(failed)?;
            prune(&reports);
            // Eksikse şimdi anlaşılsın, her karoda değil.
            Rules::load(&ready.join(JAR), &reports).map_err(|e| e.to_string())?;
            fs::rename(&ready, &target).map_err(failed)
        };
        tokio::task::spawn_blocking(keep)
            .await
            .map_err(|_| "Kurallar okunamadı.")?
    }

    /// Mojang'ın bu sürümdeki jar'ı sunuculardan birinde zaten varsa.
    async fn own_jar(&self, version: &str, game: &Download) -> Option<PathBuf> {
        let mut places = Vec::new();
        for instance in self.all() {
            let data = instance.lock();
            if data
                .record
                .installed
                .as_ref()
                .is_some_and(|i| i.version == version)
            {
                places.push(match data.record.software {
                    Software::Paper => {
                        (instance.folder()).join(format!("cache/mojang_{version}.jar"))
                    }
                    _ => instance.folder().join("server.jar"),
                });
            }
        }
        let game = game.clone();
        let find = move || places.into_iter().find(|path| game.is_at(path));
        tokio::task::spawn_blocking(find).await.ok().flatten()
    }

    /// `None`: hazır değil, konum dünyanın dışında ya da istek yarıda kesildi.
    pub async fn seed_tile(
        &self,
        id: &slice_proto::ServerId,
        world: World,
        (zoom, x, z): (u8, i32, i32),
    ) -> Option<Vec<u8>> {
        let instance = self.instance(id).ok()?;
        let recipe = Recipe::of(&instance, world)?;
        let maps = self.seed_maps();
        if zoom > MAX_ZOOM || !maps.ready(&recipe.version) {
            return None;
        }
        let folder = self.map_folder(id)?;
        let (look, atlas) = {
            let (all, id) = (self.maps(), id.clone());
            let find = move || all.look(&id, &folder);
            tokio::task::spawn_blocking(find).await.ok()?
        };
        let place = format!("{}/{zoom}/{x}.{z}.png", recipe.key(&look));
        let path = maps.tiles.join(place);
        if let Ok(png) = tokio::fs::read(&path).await {
            return Some(png);
        }
        let service = self.clone();
        let draw = move |stop| service.draw_seed(&recipe, &atlas, (zoom, x, z), &path, stop);
        quietly(&maps.turns, draw).await?
    }

    /// Tohumdan hesaplanan yapılar; `known` ile aynı olanlar elenir. Hazır değilse boş.
    pub(crate) async fn guessed_places(
        &self,
        instance: &Arc<Instance>,
        world: World,
        area: [i32; 4],
        known: &[Place],
    ) -> Vec<Place> {
        let [x0, z0, x1, z1] = area.map(i64::from);
        let fits = |side: i64| (1..=WIDEST).contains(&side);
        let recipe = Recipe::of(instance, world);
        let recipe = recipe.filter(|r| self.seed_maps().ready(&r.version));
        let Some(recipe) = recipe.filter(|_| fits(x1 - x0) && fits(z1 - z0)) else {
            return Vec::new();
        };
        let service = self.clone();
        let find = move |stop: Arc<AtomicBool>| {
            let world = service.seed_maps().world(&recipe).ok()?;
            world.places(area, false, &stop)
        };
        let found = tokio::time::timeout(PATIENCE, quietly(&self.seed_maps().turns, find)).await;
        let mut found = found.ok().flatten().flatten().unwrap_or_default();
        found.retain(|place| !known.iter().any(|k| same(k, place)));
        for place in &mut found {
            place.guess = true;
        }
        found
    }

    /// 3B parçalar için; hazır değilse ya da Nether ve End'se `None`. Beklemelidir.
    pub(crate) fn guessed(&self, id: &slice_proto::ServerId, world: World) -> Option<Guessed> {
        if world != World::Overworld {
            return None;
        }
        let recipe = Recipe::of(&*self.instance(id).ok()?, world)?;
        let maps = self.seed_maps();
        if !maps.ready(&recipe.version) {
            return None;
        }
        let land = maps.world(&recipe).ok()?;
        let mut hash = DefaultHasher::new();
        (&recipe, DRAWING).hash(&mut hash);
        let key = hash.finish();
        Some(Guessed { key, land })
    }

    fn draw_seed(
        &self,
        recipe: &Recipe,
        atlas: &Atlas,
        (zoom, x, z): (u8, i32, i32),
        path: &Path,
        stop: Arc<AtomicBool>,
    ) -> Option<Vec<u8>> {
        let maps = self.seed_maps();
        let world = match maps.world(recipe) {
            Ok(world) => world,
            Err(e) => {
                eprintln!("tohum haritası: {e}");
                return None;
            }
        };
        let land = Land { world, stop };
        let png = guess_tile(&land, atlas, recipe.world, zoom, x, z)?;
        let stored = path.parent().map(fs::create_dir_all);
        if stored.is_some_and(|made| made.is_ok()) && files::write_atomic(path, &png).is_ok() {
            maps.grown(png.len() as u64);
        }
        Some(png)
    }
}

fn same(a: &Place, b: &Place) -> bool {
    a.kind == b.kind && a.x.abs_diff(b.x) <= SAME as u32 && a.z.abs_diff(b.z) <= SAME as u32
}

/// Sırası gelince, düşük öncelikli bir iş parçacığında çalıştırır. Bekleyen vazgeçerse işin
/// aldığı bayrak yanar. Havuzdaki iş parçacığının önceliği düşük kalırdı, bu yüzden kendi
/// parçacığında.
pub async fn quietly<T: Send + 'static>(
    turns: &Arc<Semaphore>,
    work: impl FnOnce(Arc<AtomicBool>) -> T + Send + 'static,
) -> Option<T> {
    let turn = turns.clone().acquire_owned().await.ok()?;
    let stop = StopOnDrop(Arc::default());
    let (send, receive) = tokio::sync::oneshot::channel();
    let stopped = stop.0.clone();
    std::thread::Builder::new()
        .name("tohum".into())
        .spawn(move || {
            let _turn = turn;
            let lowest = thread_priority::ThreadPriority::Min;
            let _ = thread_priority::set_current_thread_priority(lowest);
            let _ = send.send(work(stopped));
        })
        .ok()?;
    receive.await.ok()
}

async fn generate(java: &Path, work: &Path, out: &Path) -> Result<()> {
    // Makine başka işle meşgulse beklesin.
    #[cfg(unix)]
    let mut command = {
        let mut command = Command::new("nice");
        command.args(["-n", "19"]).arg(java);
        command
    };
    #[cfg(not(unix))]
    let mut command = Command::new(java);
    #[cfg(windows)]
    command.creation_flags(0x0800_0000 | 0x0000_0040); // CREATE_NO_WINDOW | IDLE_PRIORITY_CLASS
    let mut child = command
        .args(["-Xmx1G", "-XX:ActiveProcessorCount=2"])
        .arg("-DbundlerMainClass=net.minecraft.data.Main")
        .args(["-jar", "server.jar", "--reports", "--output"])
        .arg(out)
        .current_dir(work)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("Veri üreticisi başlatılamadı: {e}"))?;
    match tokio::time::timeout(LONGEST, child.wait()).await {
        Ok(Ok(status)) if status.success() => Ok(()),
        Ok(_) => Err("Veri üreticisi hata verdi.".into()),
        Err(_) => Err("Veri üreticisi bitmedi, durduruldu.".into()),
    }
}

/// Oyunun jar'ından yalnızca dünya kurallarını ayırır: 60 MB yerine 1 MB kadar.
fn keep_rules(jar: &Path, to: &Path) -> Result<()> {
    let broken = |e: zip::result::ZipError| format!("Oyun dosyası okunamadı: {e}");
    let failed = |e: std::io::Error| format!("Kurallar yazılamadı: {e}");
    let mut outer = zip::ZipArchive::new(fs::File::open(jar).map_err(failed)?).map_err(broken)?;
    let inner = (outer.file_names())
        .find(|n| n.starts_with("META-INF/versions/") && n.ends_with(".jar"))
        .map(str::to_owned)
        .ok_or("Oyun dosyası beklenen biçimde değil.")?;
    // Belleği doldurmasın diye önce diske.
    let mut whole = fs::File::options()
        .read(true)
        .write(true)
        .create_new(true)
        .open(to.with_extension("ic"))
        .map_err(failed)?;
    std::io::copy(&mut outer.by_name(&inner).map_err(broken)?, &mut whole).map_err(failed)?;
    whole.rewind().map_err(failed)?;
    let mut inner = zip::ZipArchive::new(whole).map_err(broken)?;
    let mut out = zip::ZipWriter::new(fs::File::create(to).map_err(failed)?);
    for index in 0..inner.len() {
        let entry = inner.by_index_raw(index).map_err(broken)?;
        let name = entry.name();
        if name.starts_with("data/") && name.contains("worldgen/") && name.ends_with(".json") {
            out.raw_copy_file(entry).map_err(broken)?;
        }
    }
    let mut file = out.finish().map_err(broken)?;
    file.flush().map_err(failed)?;
    drop(inner);
    fs::remove_file(to.with_extension("ic")).map_err(failed)
}

/// Raporların çoğu (blok, eşya, komut listeleri) gerekmez.
fn prune(reports: &Path) {
    for entry in fs::read_dir(reports).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let path = entry.path();
        if name == "biome_parameters" || name == "worldgen" {
            continue;
        }
        if !path.is_dir() {
            let _ = fs::remove_file(path);
            continue;
        }
        for part in fs::read_dir(&path).into_iter().flatten().flatten() {
            let name = part.file_name();
            if name != "worldgen" && name != "dimension" {
                let _ = fs::remove_dir_all(part.path()).or_else(|_| fs::remove_file(part.path()));
            }
        }
        // Boş kaldıysa gider, doluysa durur.
        let _ = fs::remove_dir(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_worlds_are_guessed() {
        assert!(supported("1.18", World::Overworld) && supported("26.4.1", World::Overworld));
        assert!(!supported("1.18.1", World::Nether) && supported("1.2.5", World::End));
        assert!(supported("1.18.2", World::Nether) && supported("26.3", World::End));
        assert!(needs_rules("1.18") && !needs_rules("1.17.1"));
        assert_eq!(modern_name(3, "mountains"), "windswept_hills");
        assert_eq!(modern_name(1, "plains"), "plains");
        let place = |kind: &str, x| Place {
            kind: kind.into(),
            x,
            z: 0,
            guess: false,
            name: None,
        };
        assert!(same(&place("a", 0), &place("a", 48)));
        assert!(!same(&place("a", 0), &place("a", 49)) && !same(&place("a", 0), &place("b", 0)));
        assert_eq!(kind(None), Some(Kind::Normal));
        assert_eq!(kind(Some("minecraft:normal")), Some(Kind::Normal));
        assert_eq!(kind(Some("largeBiomes")), Some(Kind::LargeBiomes));
        assert_eq!(kind(Some("minecraft:amplified")), Some(Kind::Amplified));
        for other in [
            "flat",
            "minecraft:flat",
            "minecraft:single_biome_surface",
            "x:y",
        ] {
            assert_eq!(kind(Some(other)), None, "{other}");
        }
        let recipe = |seed| Recipe {
            version: "26.3".into(),
            seed,
            kind: Kind::Normal,
            world: World::Overworld,
        };
        assert_ne!(recipe(1).key(&[]), recipe(2).key(&[]));
        assert_ne!(recipe(1).key(&[]), recipe(1).key(&["a".into()]));
    }

    #[test]
    fn the_oldest_tiles_make_room() {
        let name = format!("slice-tohum-{}", files::random_hex(8).unwrap());
        let home = files::Temporary(std::env::temp_dir().join(name));
        let maps = SeedMaps::new(&home.0);
        fs::create_dir_all(maps.tiles.join("a/0")).unwrap();
        let put = |name: &str, age: u64| {
            let file = fs::File::create(maps.tiles.join("a/0").join(name)).unwrap();
            file.set_len(MOST / 8).unwrap();
            let at = std::time::SystemTime::now() - Duration::from_secs(age);
            file.set_modified(at).unwrap();
        };
        for i in 0..9 {
            put(&format!("{i}.png"), 100 - i);
        }
        maps.grown(MOST / 8);
        let mut left: Vec<_> = fs::read_dir(maps.tiles.join("a/0"))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(left, ["3.png", "4.png", "5.png", "6.png", "7.png", "8.png"]);
        assert_eq!(maps.size.load(Ordering::Relaxed), MOST / 8 * 6);
        maps.grown(5);
        assert_eq!(maps.size.load(Ordering::Relaxed), MOST / 8 * 6 + 5);
    }
}
