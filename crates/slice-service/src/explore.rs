//! Arazi üretimi. Araziyi oyunun kendisi üretir: chunk'lar `forceload` ile zorla yüklenir,
//! bitince bırakılır. Böylece sürüm, tohum ve modlar kesin doğrudur.
//!
//! Oyunu asla bekletmemeliyiz: bir adımı 60 saniye sürerse Vanilla kendini kapatır.
//!
//! - `forceload add`, chunk hazır değilse onu ana iş parçacığında bekler. Zorlanan chunk'ın iki
//!   chunk çevresi ise arka planda üretilir. Bu yüzden her adımda, önceki adımın ürettiği *hazır*
//!   bir chunk zorlanır; bekleten yalnızca en baştaki chunk olur.
//! - `execute if block` da üretilmekte olan chunk'ı bekler. Bittiği `save-all` sonrası bölge
//!   dosyasından anlaşılır (bkz. `region`).
//!
//! Zorla yüklenenler dünyaya kaydedilir. Bizimkiler geride kalmasın diye önce
//! `slice-uretim.json` dosyasına yazılır; sunucu ya da servis çökerse sonraki açılışta
//! temizlenir. Kullanıcının kendi `forceload`'ları sorulup korunur.

use std::{
    collections::{BTreeSet, HashSet, VecDeque},
    fs,
    path::Path,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use futures_util::future::try_join_all;
use serde::{Deserialize, Serialize};
use slice_proto::{Event, Explore, LineKind, Reply, ServerId, State, World};
use tokio::sync::{mpsc, oneshot};

use crate::{
    Result, backup, files, level,
    map::world_folder,
    process::Input,
    region::{self, Chunk},
    rules::Expect,
    service::{Instance, Service, not_restoring},
};

const JOURNAL: &str = "slice-uretim.json";
/// Zorlanan chunk'ın bu kadar chunk çevresi de tamamen üretilir (oyunun bilet düzeyi 31 → 33).
const REACH: i32 = 2;
/// Kimse yokken aynı anda en çok bu kadar zorlanmış chunk'ın çevresi üretilir; her biri çoğunlukla
/// 8 yeni chunk'tır.
const FAST: usize = 16;
/// Çevresi bitmiş ama komşusu daha zorlanmadığı için bırakılmayanlar.
const HELD: usize = 48;
pub const WIDEST: u32 = 2048;
const NARROWEST: u32 = 16;
/// Yeni dünyanın doğuş çevresi.
const FIRST: u32 = 128;
/// Bir chunk'ın diskte tutacağı yer; gerçekte genelde bunun altındadır.
const CHUNK_BYTES: u64 = 16 * 1024;
/// Oyunun izin verdiği en uzak yer.
const EDGE: i32 = 29_999_000;
/// Üretim oyunu yorar, yanıt gecikebilir.
const PATIENCE: Duration = Duration::from_secs(120);
/// Bir hücre bu sürede bitmezse vazgeçilir.
const STUCK: Duration = Duration::from_secs(10 * 60);

/// Zorla yüklediğimiz dikdörtgen: iki ucu dahil, chunk.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Cell {
    low: Chunk,
    high: Chunk,
}

impl Cell {
    fn chunks(self) -> impl Iterator<Item = Chunk> {
        let xs = self.low.0..=self.high.0;
        xs.flat_map(move |x| (self.low.1..=self.high.1).map(move |z| (x, z)))
    }

    /// `forceload` komutunun sonuna, blok olarak.
    fn blocks(self) -> String {
        let (low, high) = (self.low, self.high);
        format!(
            "{} {} {} {}",
            low.0 * 16,
            low.1 * 16,
            high.0 * 16 + 15,
            high.1 * 16 + 15
        )
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Forced {
    world: World,
    cells: Vec<Cell>,
    /// Kullanıcının zaten zorla yükledikleri: bizimkiler kaldırılırken bunlara dokunulmaz.
    keep: BTreeSet<Chunk>,
}

/// `slice-uretim.json`
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Journal {
    /// Dünya yeni kuruldu, doğuş çevresi henüz üretilmedi.
    first: bool,
    forced: Vec<Forced>,
}

/// Süren üretim.
struct Going {
    work: Explore,
    stop: Arc<AtomicBool>,
    /// Kapandıysa üretim, artık çalışmayan bir oyuna aittir.
    console: Console,
    /// Üretim bitip temizlenince düşer.
    over: mpsc::Receiver<()>,
}

#[derive(Default)]
pub struct Explorer {
    going: Mutex<Option<Going>>,
    journal: Mutex<()>,
    /// Sunucu fazla yavaşladığı için üretimin durdurulduğu an.
    tired: Mutex<Option<Instant>>,
    /// Başlatma ve durdurma sırayla olur.
    turn: tokio::sync::Mutex<()>,
}

fn game_name(world: World) -> &'static str {
    match world {
        World::Overworld => "minecraft:overworld",
        World::Nether => "minecraft:the_nether",
        World::End => "minecraft:the_end",
    }
}

fn command(world: World, rest: &str) -> String {
    format!("execute in {} run {rest}", game_name(world))
}

/// Kullanıcınınkileri atlayarak bizimkileri kaldıran komutlar.
fn removals(forced: &Forced) -> Vec<String> {
    let mut commands = Vec::new();
    let mut remove = |cell: Cell| {
        commands.push(command(
            forced.world,
            &format!("forceload remove {}", cell.blocks()),
        ));
    };
    for cell in &forced.cells {
        if !cell.chunks().any(|c| forced.keep.contains(&c)) {
            remove(*cell);
            continue;
        }
        // Aralarında kullanıcınınki var: sütun sütun, boşluklarla.
        for x in cell.low.0..=cell.high.0 {
            let mut start = None;
            for z in cell.low.1..=cell.high.1 + 1 {
                let ours = z <= cell.high.1 && !forced.keep.contains(&(x, z));
                match (ours, start) {
                    (true, None) => start = Some(z),
                    (false, Some(from)) => {
                        remove(Cell {
                            low: (x, from),
                            high: (x, z - 1),
                        });
                        start = None;
                    }
                    _ => {}
                }
            }
        }
    }
    commands
}

/// `... were found in minecraft:overworld at: [0, 0], [3, -4]`
pub fn listed(text: &str) -> Option<BTreeSet<Chunk>> {
    if text.starts_with("No force loaded chunks were found in ") {
        return Some(BTreeSet::new());
    }
    let (_, list) = text.split_once(" at: [")?;
    let chunk = |part: &str| {
        let (x, z) = part.trim_matches(['[', ']']).split_once(", ")?;
        Some((x.parse().ok()?, z.parse().ok()?))
    };
    list.split("], [").map(chunk).collect()
}

/// Zorlanan chunk'ın üretilen çevresi, kendisi dahil.
fn around((x, z): Chunk) -> impl Iterator<Item = Chunk> {
    let near = -REACH..=REACH;
    near.clone()
        .flat_map(move |dx| near.clone().map(move |dz| (x + dx, z + dz)))
}

fn near(a: Chunk, b: Chunk) -> bool {
    (a.0 - b.0).abs() <= REACH && (a.1 - b.1).abs() <= REACH
}

/// Çemberi kaplayan zorlanacak chunk'lar, ortadan dışa. İlki dışında her birinin iki chunk
/// yakınında daha içeride bir komşusu vardır: tarak gibi, ortada bir omurga ve ondan çıkan sıralar.
fn points(center: [i32; 2], radius: u32) -> Vec<Chunk> {
    let radius = i64::from(radius);
    let middle = center.map(|block| block.clamp(-EDGE, EDGE).div_euclid(16));
    let steps = radius as i32 / 32 + 2;
    let mut found = Vec::new();
    for j in -steps..=steps {
        for i in -steps..=steps {
            // Sıralar dört chunk arayla: her biri iki yanındaki ikişer chunk'ı da üretir.
            if j % 2 != 0 && i != 0 {
                continue;
            }
            let at = (middle[0] + i * REACH, middle[1] + j * REACH);
            let away = |chunk: i32, block: i32| {
                let (low, high) = ((chunk - REACH) * 16, (chunk + REACH) * 16 + 15);
                i64::from((low - block).max(block - high).max(0))
            };
            let (dx, dz) = (away(at.0, center[0]), away(at.1, center[1]));
            let inside = [at.0, at.1].iter().all(|c| (c * 16).abs() <= EDGE);
            if inside && dx * dx + dz * dz <= radius * radius {
                found.push((i64::from(i).pow(2) + i64::from(j).pow(2), at));
            }
        }
    }
    found.sort_by_key(|(far, _)| *far);
    found.into_iter().map(|(_, at)| at).collect()
}

impl Explorer {
    fn going(&self) -> MutexGuard<'_, Option<Going>> {
        self.going.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn tired(&self) -> MutexGuard<'_, Option<Instant>> {
        self.tired.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn work(&self) -> Option<Explore> {
        self.going().as_ref().map(|going| going.work)
    }

    fn journal<T>(&self, folder: &Path, act: impl FnOnce(&mut Journal) -> T) -> Result<T> {
        let _one = self.journal.lock().unwrap_or_else(PoisonError::into_inner);
        let path = folder.join(JOURNAL);
        let text = fs::read(&path).ok();
        let mut journal: Journal = text
            .and_then(|text| serde_json::from_slice(&text).ok())
            .unwrap_or_default();
        let result = act(&mut journal);
        if !journal.first && journal.forced.is_empty() {
            let _ = fs::remove_file(path);
        } else {
            let text = serde_json::to_vec(&journal).map_err(|e| e.to_string())?;
            files::write_atomic(&path, &text)?;
        }
        Ok(result)
    }

    /// Doğuş çevresi üretildi ya da kullanıcı başka bir şey istedi.
    fn forget_first(&self, folder: &Path) -> Result<()> {
        self.journal(folder, |journal| journal.first = false)
    }

    /// Oyun başlatılmadan önce: dünya yoksa birazdan kurulacaktır.
    /// Öyleyse `true`.
    pub fn before_start(&self, folder: &Path) -> bool {
        let world = world_folder(folder);
        let new = world.is_some_and(|world| !level::file(&world).exists());
        if new && let Err(e) = self.journal(folder, |journal| journal.first = true) {
            eprintln!("{e}");
        }
        new
    }

    /// `stop`'tan hemen önce yazılacaklar: zorla yüklenenler dünyada kalmasın.
    pub fn farewell(&self, folder: &Path) -> Vec<String> {
        if let Some(going) = &*self.going() {
            going.stop.store(true, Ordering::SeqCst);
        }
        let commands = self.journal(folder, |j| j.forced.iter().flat_map(removals).collect());
        commands.unwrap_or_default()
    }

    /// Oyun düzgün kapandı: `farewell`'in yazdıkları işlendi.
    pub fn after_stop(&self, folder: &Path) {
        let _ = self.journal(folder, |journal| journal.forced.clear());
    }
}

// ---- Oyunla konuşma ----

type Console = mpsc::Sender<Input>;

const EXHAUSTED: &str = "sunucu çok yavaşladı, çökmesin diye durduruldu. \
                         Bilgisayar boşalınca yeniden deneyin.";
/// Yavaşlayan sunucu bu kadar dinlenir; yeni istek nedenini söyleyerek reddedilir.
const RECOVERY: Duration = Duration::from_secs(60);

fn still_tired(since: Duration) -> Option<String> {
    let left = RECOVERY.checked_sub(since)?.as_secs() + 1;
    Some(format!(
        "Az önce sunucu çok yavaşladığı için arazi üretimi durduruldu. \
         Toparlanması için {left} saniye sonra yeniden deneyin."
    ))
}

fn say(
    console: &Console,
    command: String,
    expect: Expect,
) -> Result<oneshot::Receiver<crate::rules::Answer>> {
    let (reply, answer) = oneshot::channel();
    let input = Input::Rule {
        command,
        expect,
        shown: false,
        patience: PATIENCE,
        reply,
    };
    (console.try_send(input)).map_err(|_| "Sunucu komutları okumuyor.")?;
    Ok(answer)
}

async fn ask(console: &Console, command: String, expect: Expect) -> Result<Option<String>> {
    let answer = say(console, command, expect)?;
    answer.await.map_err(|_| "Sunucu kapandı.")?
}

struct Loading {
    at: Chunk,
    left: Vec<Chunk>,
    since: Instant,
}

impl Service {
    fn explore_console(&self, instance: &Instance) -> Result<Console> {
        let data = instance.lock();
        not_restoring(&data)?;
        if !matches!(data.state, State::Running { .. }) {
            return Err("Araziyi üretmek için sunucu açık olmalı.".into());
        }
        if data.busy.is_some() {
            crate::work::not_busy(&data)?;
        }
        data.input.clone().ok_or_else(|| "Sunucu kapalı.".into())
    }

    pub(crate) async fn explore(
        &self,
        server: &ServerId,
        world: World,
        center: [i32; 2],
        radius: u32,
    ) -> Result<Reply> {
        if radius > WIDEST {
            return Err(format!(
                "En çok {WIDEST} blok yarıçapında arazi üretilebilir."
            ));
        }
        if center.iter().any(|at| !(-EDGE..=EDGE).contains(at)) {
            return Err("Burası dünyanın sınırının dışında.".into());
        }
        let radius = radius.max(NARROWEST);
        let instance = self.instance(server)?;
        self.explore_console(&instance)?;
        let tired = *instance.explorer.tired();
        if let Some(why) = tired.and_then(|at| still_tired(at.elapsed())) {
            return Err(why);
        }
        let _turn = instance.explorer.turn.lock().await;
        self.halt(&instance).await;
        instance.explorer.forget_first(instance.folder())?;
        self.begin_explore(&instance, world, center, radius).await?;
        Ok(Reply::Done)
    }

    async fn begin_explore(
        &self,
        instance: &Arc<Instance>,
        world: World,
        center: [i32; 2],
        radius: u32,
    ) -> Result<()> {
        let console = self.explore_console(instance)?;
        let points = points(center, radius);
        let chunks: HashSet<Chunk> = points.iter().copied().flat_map(around).collect();
        let free = self.config().free_space;
        backup::check_space(free(self.home()), chunks.len() as u64 * CHUNK_BYTES)?;
        // Dünya kapalıysa (Nether kapatılabilir) burada anlaşılır.
        let list = ask(&console, command(world, "forceload query"), Expect::Forced).await?;
        let keep = (list.as_deref().and_then(listed)).ok_or("Sunucuda bu dünya açık değil.")?;
        let stop = Arc::new(AtomicBool::new(false));
        let (guard, over) = mpsc::channel(1);
        let work = Explore {
            world,
            center,
            radius,
            done: 0.0,
        };
        *instance.explorer.going() = Some(Going {
            work,
            stop: stop.clone(),
            console: console.clone(),
            over,
        });
        publish(instance, Some(work));
        let (service, instance) = (self.clone(), instance.clone());
        tokio::spawn(async move {
            let run = Run {
                service,
                instance: instance.clone(),
                console,
                stop,
                work,
                keep,
            };
            if let Err(e) = run.go(points).await {
                if e == EXHAUSTED {
                    *instance.explorer.tired() = Some(Instant::now());
                }
                instance.say(LineKind::Warn, format!("Arazi üretimi durdu: {e}"));
            }
            *instance.explorer.going() = None;
            publish(&instance, None);
            drop(guard);
        });
        Ok(())
    }

    pub(crate) async fn stop_explore(&self, server: &ServerId) -> Result<Reply> {
        let instance = self.instance(server)?;
        let _turn = instance.explorer.turn.lock().await;
        instance.explorer.forget_first(instance.folder())?;
        self.halt(&instance).await;
        Ok(Reply::Done)
    }

    /// Yedekten önce: üretimi durdurur, zorla yüklenenler bırakılana kadar bekler.
    pub(crate) async fn quiet_world(&self, instance: &Arc<Instance>) {
        let _turn = instance.explorer.turn.lock().await;
        self.halt(instance).await;
    }

    async fn halt(&self, instance: &Arc<Instance>) {
        let over = instance.explorer.going().as_mut().map(|going| {
            going.stop.store(true, Ordering::SeqCst);
            // Alıcı buraya geçer; üretim bitince gönderici düşer.
            std::mem::replace(&mut going.over, mpsc::channel(1).1)
        });
        if let Some(mut over) = over {
            let _ = tokio::time::timeout(PATIENCE, over.recv()).await;
        }
    }

    /// Tohumu oyunun kendisi söyler; dosya düzeni sürüme göre değişir.
    async fn learn_seed(&self, instance: &Arc<Instance>) {
        if let Ok(console) = self.explore_console(instance)
            && let Ok(Some(seed)) = ask(&console, "seed".into(), Expect::Seed).await
        {
            instance.set_seed(Some(seed));
        }
    }

    /// Sunucu hazır olunca: geçen seferden kalanı temizler, yeni dünyanın çevresini üretir.
    pub(crate) async fn settle_world(&self, instance: Arc<Instance>) {
        let folder = instance.folder().to_owned();
        self.learn_seed(&instance).await;
        let _turn = instance.explorer.turn.lock().await;
        // Kullanıcı bizden önce başlattıysa kayıttakiler eskiden kalma değil, onunkilerdir.
        let going = (instance.explorer.going().as_ref()).map(|going| going.console.is_closed());
        match going {
            Some(false) => return,
            Some(true) => self.halt(&instance).await,
            None => {}
        }
        let journal = instance
            .explorer
            .journal(&folder, |journal| journal.clone());
        let Ok(journal) = journal else { return };
        let crashed = !journal.forced.is_empty();
        if crashed {
            let Ok(console) = self.explore_console(&instance) else {
                return;
            };
            // Bırakıldığı oyunun yanıtıyla kesinleşmeyen dünyanın kaydı durur, sonraki açılışta
            // yeniden denenir. Örneğin Nether o sırada kapatılmış olabilir.
            for forced in &journal.forced {
                let mut gone = true;
                for command in removals(forced) {
                    match ask(&console, command, Expect::Forced).await {
                        Ok(answer) => gone &= answer.is_some(),
                        Err(_) => return,
                    }
                }
                let forget = |journal: &mut Journal| {
                    journal.forced.retain(|f| f.world != forced.world);
                };
                if gone && instance.explorer.journal(&folder, forget).is_err() {
                    return;
                }
            }
        }
        // Belki de üretim çökertti: her açılışta yeniden denemek sunucuyu açılmaz kılardı.
        if crashed && journal.first {
            let _ = instance.explorer.forget_first(&folder);
            instance.say(
                LineKind::Warn,
                "Arazi üretilirken sunucu beklenmedik biçimde kapanmış. Üretim sürdürülmedi, \
                 haritadan yeniden başlatabilirsiniz."
                    .into(),
            );
        }
        // Bu özellikten önce kurulmuş dünyaya bir kez bakılır, yeni dünyada zaten üretilir.
        let seen = instance.see_surroundings();
        if crashed {
            return;
        }
        if !journal.first {
            if !seen {
                self.fill_surroundings(&instance).await;
            }
            return;
        }
        // Doğuş noktası dosyaya ancak kayıtla geçer.
        self.save_world(&instance, true).await;
        let world = world_folder(&folder);
        let spawn = tokio::task::spawn_blocking(move || level::spawn(&world?)).await;
        let Some(spawn) = spawn.ok().flatten() else {
            instance.say(
                LineKind::Warn,
                "Doğuş noktası okunamadı, çevresi kendiliğinden üretilmedi.".into(),
            );
            return;
        };
        self.first_explore(&instance, spawn).await;
    }

    async fn first_explore(&self, instance: &Arc<Instance>, spawn: [i32; 2]) {
        if let Err(e) = self
            .begin_explore(instance, World::Overworld, spawn, FIRST)
            .await
        {
            eprintln!("{}: doğuş çevresi üretilemedi: {e}", instance.id.0);
        }
    }

    /// Doğuş çevresinin yarısından azı üretilmişse gerisini de ürettirir.
    async fn fill_surroundings(&self, instance: &Arc<Instance>) {
        let world = world_folder(instance.folder());
        let look = move || {
            let world = world?;
            let spawn = level::spawn(&world)?;
            let chunks: HashSet<Chunk> =
                (points(spawn, FIRST).into_iter().flat_map(around)).collect();
            let chunks: Vec<Chunk> = chunks.into_iter().collect();
            let done = region::finished(&world, World::Overworld, &chunks).len();
            (done * 2 < chunks.len()).then_some(spawn)
        };
        let spawn = tokio::task::spawn_blocking(look).await.ok().flatten();
        if let Some(spawn) = spawn {
            // Yarıda kalırsa yeni dünyanınki gibi sonraki açılışta sürer.
            let mark = |journal: &mut Journal| journal.first = true;
            if instance.explorer.journal(instance.folder(), mark).is_ok() {
                self.first_explore(instance, spawn).await;
            }
        }
    }
}

fn publish(instance: &Instance, work: Option<Explore>) {
    instance.send(Event::Explore {
        server: instance.id.clone(),
        work,
    });
}

/// Oyunu ne kadar yoracağımız. İki ölçüye bakar: `forceload` ve `save-all` yanıtının gecikmesi
/// (oyunun en uzun adımı) ve oyuncu varken adımların olağan süresi.
struct Pace {
    /// Aynı anda çevresi üretilen zorlanmış chunk sayısı; oyun rahatsa artar.
    width: usize,
}

impl Pace {
    /// Genişlik ve bir sonraki tura kadar bekleme. `tick`: yalnızca oyuncu varken; sağlıklı oyunda
    /// 50 ms'dir. Oyun bekçisinin 60 saniyesine yaklaşmadan `Err`.
    fn next(&mut self, tick: Option<Duration>, lag: Duration) -> Result<(usize, Duration)> {
        if lag > Duration::from_secs(20) {
            return Err(EXHAUSTED.into());
        }
        let (most, rest) = match tick.map(|tick| tick.as_millis()) {
            None => (FAST, 1),
            Some(..58) => (4, 5),
            Some(..100) => (1, 10),
            Some(_) => (1, 15),
        };
        let wider = if tick.is_some() { 1 } else { 4 };
        self.width = if lag > Duration::from_secs(5) {
            1
        } else if lag > Duration::from_secs(1) {
            self.width / 2
        } else {
            self.width + wider
        }
        .clamp(1, most);
        let calm = if lag > Duration::from_secs(1) {
            lag * 2
        } else {
            Duration::ZERO
        };
        Ok((self.width, calm.max(Duration::from_secs(rest))))
    }
}

struct Run {
    service: Service,
    instance: Arc<Instance>,
    console: Console,
    stop: Arc<AtomicBool>,
    work: Explore,
    keep: BTreeSet<Chunk>,
}

impl Run {
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst) || self.console.is_closed()
    }

    fn record(&self, change: impl FnOnce(&mut Vec<Cell>)) -> Result<()> {
        let explorer = &self.instance.explorer;
        explorer.journal(self.instance.folder(), |journal| {
            let at = journal
                .forced
                .iter()
                .position(|f| f.world == self.work.world);
            let at = at.unwrap_or_else(|| {
                journal.forced.push(Forced {
                    world: self.work.world,
                    cells: Vec::new(),
                    keep: self.keep.clone(),
                });
                journal.forced.len() - 1
            });
            change(&mut journal.forced[at].cells);
            if journal.forced[at].cells.is_empty() {
                journal.forced.remove(at);
            }
        })
    }

    /// Yanıtın gelmesi, oyunun chunk'ı beklemesini de içerir.
    async fn add(&self, at: Chunk) -> Result<Duration> {
        let cell = Cell { low: at, high: at };
        // Önce kayıt: tam bu anda çökülürse de temizlenebilsin.
        self.record(|cells| cells.push(cell))?;
        let add = command(self.work.world, &format!("forceload add {}", cell.blocks()));
        let start = Instant::now();
        ask(&self.console, add, Expect::Forced)
            .await?
            .ok_or("Sunucu araziyi yüklemeyi kabul etmedi.")?;
        Ok(start.elapsed())
    }

    async fn remove(&self, cell: Cell) -> Result<()> {
        let ours = Forced {
            world: self.work.world,
            cells: vec![cell],
            keep: self.keep.clone(),
        };
        for command in removals(&ours) {
            // Reddedildiyse kayıt durur, sonraki açılışta yeniden denenir.
            ask(&self.console, command, Expect::Forced)
                .await?
                .ok_or("Sunucu araziyi bırakmayı kabul etmedi.")?;
        }
        self.record(|cells| cells.retain(|c| *c != cell))
    }

    /// Ne kadar sürdüğü. Üretilenler böylece bölge dosyasına geçer, harita da dolar.
    async fn save(&self) -> Duration {
        let start = Instant::now();
        let (reply, saved) = oneshot::channel();
        if self
            .console
            .try_send(Input::Save { reply, fresh: true })
            .is_ok()
        {
            let _ = tokio::time::timeout(PATIENCE, saved).await;
        }
        start.elapsed()
    }

    /// Oyunun bir adımı ne kadar sürüyor? Konsol her adımda bir okunur, art arda sorulan
    /// sorular bu yüzden adım sayar. Oyunun söylediği TPS dakikalık ortalamadır, geç kalır.
    async fn tick(&self) -> Result<Duration> {
        const ASKED: u32 = 10;
        let start = Instant::now();
        for _ in 0..ASKED {
            // Dünyaya dokunmayan, her sürümde olan bir soru.
            ask(&self.console, "seed".into(), Expect::Seed).await?;
        }
        Ok(start.elapsed() / ASKED)
    }

    async fn on_disk(&self, chunks: Vec<Chunk>) -> HashSet<Chunk> {
        let world = world_folder(self.instance.folder());
        let kind = self.work.world;
        let look = move || Some(region::finished(&world?, kind, &chunks));
        let found = tokio::task::spawn_blocking(look).await;
        found.ok().flatten().unwrap_or_default()
    }

    /// Durdurulunca erken döner.
    async fn wait(&self, time: Duration) {
        let end = Instant::now() + time;
        while !self.stopped() && Instant::now() < end {
            let left = end.saturating_duration_since(Instant::now());
            tokio::time::sleep(left.min(Duration::from_millis(100))).await;
        }
    }

    async fn go(mut self, points: Vec<Chunk>) -> Result<()> {
        let result = self.generate(points).await;
        // Yarıda kalanlar da bırakılır. Sunucu kapandıysa kayıt sonraki açılışı bekler.
        let left = self
            .instance
            .explorer
            .journal(self.instance.folder(), |journal| {
                let ours = journal.forced.iter().filter(|f| f.world == self.work.world);
                ours.flat_map(|f| f.cells.clone()).collect::<Vec<_>>()
            })?;
        // Bırakmak beklemez, birlikte yollanabilir. Kapanıyorsa kayıt durur.
        let _ = try_join_all(left.into_iter().map(|cell| self.remove(cell))).await;
        let open = matches!(self.instance.lock().state, State::Running { .. });
        if open {
            self.service.save_world(&self.instance, true).await;
            let (maps, instance) = (self.service.maps(), self.instance.clone());
            let look = move || maps.refresh(&instance.id, instance.folder());
            let _ = tokio::task::spawn_blocking(look).await;
        }
        match result {
            // Kapanırken yarım kalmak hata değildir.
            Err(_) if self.stopped() || !open => Ok(()),
            result => result,
        }
    }

    async fn generate(&mut self, mut waiting: Vec<Chunk>) -> Result<()> {
        let all = waiting.len().max(1);
        let mut loading: Vec<Loading> = Vec::new();
        let mut held: VecDeque<Chunk> = VecDeque::new();
        let mut ready: HashSet<Chunk> = HashSet::new();
        let mut pace = Pace { width: 0 };
        let mut lag = Duration::ZERO;
        while !self.stopped() {
            let crowded = !self.instance.lock().players.is_empty();
            let tick = if crowded {
                Some(self.tick().await?)
            } else {
                None
            };
            let (width, rest) = pace.next(tick, lag)?;
            lag = Duration::ZERO;
            // Hâlâ yüklü ve bitmiş olanlar: bunlardan birini zorlamak oyunu bekletmez.
            let warm: HashSet<Chunk> = (held.iter().copied())
                .chain(loading.iter().map(|part| part.at))
                .flat_map(around)
                .filter(|chunk| ready.contains(chunk))
                .collect();
            while loading.len() < width && !self.stopped() {
                let next = waiting.iter().position(|at| warm.contains(at));
                // Yüklü değilse oyun bekler: üretilmişse diskten okur, en baştaki ise üretilir.
                // Arkada iş yokken tek başına yapılır ki sıra beklemesin.
                let next = next.or_else(|| {
                    let known = waiting.iter().position(|at| ready.contains(at));
                    loading.is_empty().then_some(known.unwrap_or(0))
                });
                let Some(next) = next.filter(|next| *next < waiting.len()) else {
                    break;
                };
                let at = waiting.remove(next);
                let left: Vec<Chunk> = around(at).filter(|c| !ready.contains(c)).collect();
                let old = self.on_disk(left.clone()).await;
                let left: Vec<Chunk> = left.into_iter().filter(|c| !old.contains(c)).collect();
                ready.extend(old);
                if left.is_empty() {
                    continue;
                }
                // Tek tek: yanıt gelmeden ikincisi yazılmaz.
                let took = self.add(at).await?;
                loading.push(Loading {
                    at,
                    left,
                    since: Instant::now(),
                });
                lag = lag.max(took);
                if took > Duration::from_secs(1) {
                    break;
                }
            }
            // Komşularının hepsi zorlanmış olanlar artık gereksiz.
            let mut over: Vec<Chunk> = Vec::new();
            held.retain(|at| {
                let needed = waiting.iter().any(|next| near(*at, *next));
                if !needed {
                    over.push(*at);
                }
                needed
            });
            let extra = held.len().saturating_sub(HELD);
            over.extend(held.drain(..extra));
            let over = over.into_iter().map(|at| Cell { low: at, high: at });
            try_join_all(over.map(|cell| self.remove(cell))).await?;
            if loading.is_empty() && waiting.is_empty() {
                break;
            }
            if !loading.is_empty() {
                self.wait(rest).await;
                if self.stopped() {
                    break;
                }
                lag = lag.max(self.save().await);
                let left = loading.iter().flat_map(|part| part.left.iter().copied());
                ready.extend(self.on_disk(left.collect()).await);
                for part in &mut loading {
                    part.left.retain(|chunk| !ready.contains(chunk));
                }
                let (over, still): (Vec<_>, Vec<_>) =
                    loading.into_iter().partition(|part| part.left.is_empty());
                loading = still;
                held.extend(over.iter().map(|part| part.at));
                if loading.iter().any(|part| part.since.elapsed() > STUCK) {
                    return Err("oyun araziyi üretmiyor ya da kaydetmiyor.".into());
                }
            }
            let done = 1.0 - (waiting.len() + loading.len()) as f32 / all as f32;
            if done - self.work.done >= 0.005 {
                self.work.done = done;
                if let Some(going) = &mut *self.instance.explorer.going() {
                    going.work = self.work;
                }
                publish(&self.instance, Some(self.work));
            }
        }
        // Yedek için durdurulan ilk üretim bir sonraki açılışta sürer.
        if !self.stopped() {
            self.instance
                .explorer
                .forget_first(self.instance.folder())?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn points_go_outwards_and_cover_the_circle() {
        let all = points([-100, 37], 128);
        assert_eq!(all[0], (-7, 2), "ortadaki chunk");
        for (i, at) in all.iter().enumerate().skip(1) {
            let before = &all[..i];
            assert!(before.iter().any(|b| near(*b, *at)), "{at:?} kopuk");
        }
        let chunks: BTreeSet<Chunk> = all.iter().copied().flat_map(around).collect();
        for x in (-100i32 - 128..=-100 + 128).step_by(4) {
            for z in (37i32 - 128..=37 + 128).step_by(4) {
                if (x + 100).pow(2) + (z - 37).pow(2) <= 128 * 128 {
                    let chunk = (x.div_euclid(16), z.div_euclid(16));
                    assert!(chunks.contains(&chunk), "{x} {z}");
                }
            }
        }
        assert!(points([0, 0], WIDEST).len() < 8000);
        assert!(!points([EDGE, EDGE], 64).is_empty());
        assert!(!points([0, 0], NARROWEST).is_empty());
    }

    #[test]
    fn a_struggling_server_is_left_alone() {
        let (ms, secs) = (Duration::from_millis, Duration::from_secs);
        let mut pace = Pace { width: 0 };
        let widths = [0; 6].map(|_| pace.next(None, ms(60)).unwrap().0);
        assert_eq!(widths, [4, 8, 12, 16, 16, 16]);
        assert_eq!(pace.next(None, secs(2)), Ok((8, secs(4))));
        assert_eq!(pace.next(None, secs(6)), Ok((1, secs(12))));
        assert!(pace.next(None, secs(21)).is_err());
        assert_eq!(pace.next(None, ms(60)), Ok((5, secs(1))));
        // Oyuncu varken.
        let mut pace = Pace { width: 0 };
        let widths = [50; 6].map(|t| pace.next(Some(ms(t)), ms(60)).unwrap().0);
        assert_eq!(widths, [1, 2, 3, 4, 4, 4]);
        assert_eq!(pace.next(Some(ms(70)), ms(60)), Ok((1, secs(10))));
        assert_eq!(pace.next(Some(ms(160)), ms(60)), Ok((1, secs(15))));
        assert!(pace.next(Some(ms(50)), secs(21)).is_err());
    }

    #[test]
    fn a_tired_server_says_why_and_recovers() {
        let secs = Duration::from_secs;
        assert!(still_tired(secs(0)).unwrap().contains("yavaşladığı"));
        assert!(still_tired(secs(50)).unwrap().contains(" 11 saniye"));
        assert_eq!(still_tired(secs(61)), None);
        let mut pace = Pace { width: 0 };
        assert_eq!(pace.next(None, secs(21)), Err(EXHAUSTED.into()));
    }

    #[test]
    fn the_users_own_chunks_are_left_alone() {
        let cell = Cell {
            low: (0, 0),
            high: (1, 3),
        };
        let mut forced = Forced {
            world: World::Nether,
            cells: vec![cell],
            keep: BTreeSet::from([(9, 9)]),
        };
        let start = "execute in minecraft:the_nether run forceload remove";
        assert_eq!(removals(&forced), [format!("{start} 0 0 31 63")]);
        forced.keep.insert((1, 1));
        assert_eq!(
            removals(&forced),
            [
                format!("{start} 0 0 15 63"),
                format!("{start} 16 0 31 15"),
                format!("{start} 16 32 31 63")
            ]
        );
    }

    #[test]
    fn the_list_is_understood() {
        let many =
            "3 force loaded chunks were found in minecraft:overworld at: [0, 0], [-3, 14], [2, 2]";
        assert_eq!(
            listed(many),
            Some(BTreeSet::from([(0, 0), (-3, 14), (2, 2)]))
        );
        let one = "A force loaded chunk was found in minecraft:overworld at: [5, -6]";
        assert_eq!(listed(one), Some(BTreeSet::from([(5, -6)])));
        let none = "No force loaded chunks were found in minecraft:overworld";
        assert_eq!(listed(none), Some(BTreeSet::new()));
        assert_eq!(listed("Unknown dimension 'x'"), None);
    }
}
