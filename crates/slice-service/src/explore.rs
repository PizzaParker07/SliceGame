//! Arazi üretimi. Araziyi oyunun kendisi üretir: chunk'lar `forceload` ile zorla yüklenir,
//! bitince bırakılır. Böylece sürüm, tohum ve modlar kesin doğrudur.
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
    rules::Expect,
    service::{Instance, Service, not_restoring},
};

const JOURNAL: &str = "slice-uretim.json";
/// Hücrenin kenarı, chunk. Bir seferde yüklenen en küçük parça.
const CELL: i32 = 8;
/// Oyuncu varken hücre bu kenarda parçalara bölünür: 16 chunk.
const SMALL: i32 = 4;
/// Kimse yokken aynı anda en çok bu kadar chunk zorla yüklüdür.
const FAST: usize = 256;
pub const WIDEST: u32 = 2048;
const NARROWEST: u32 = 16;
/// Yeni dünyanın doğuş çevresi.
const FIRST: u32 = 128;
/// Bir chunk'ın diskte tutacağı yer; gerçekte genelde bunun altındadır.
const CHUNK_BYTES: u64 = 16 * 1024;
/// Oyunun izin verdiği en uzak yer.
const EDGE: i32 = 29_999_000;
const SAVE_EVERY: Duration = Duration::from_secs(10);
/// Üretim oyunu yorar, yanıt gecikebilir.
const PATIENCE: Duration = Duration::from_secs(120);
/// Bir hücre bu sürede bitmezse vazgeçilir.
const STUCK: Duration = Duration::from_secs(10 * 60);

type Chunk = (i32, i32);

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

    fn size(self) -> usize {
        let side = |low: i32, high: i32| (high - low + 1) as usize;
        side(self.low.0, self.high.0) * side(self.low.1, self.high.1)
    }

    /// En çok `SMALL` kenarlı parçaları.
    fn quarters(self) -> impl Iterator<Item = Cell> {
        let xs = (self.low.0..=self.high.0).step_by(SMALL as usize);
        xs.flat_map(move |x| {
            let zs = (self.low.1..=self.high.1).step_by(SMALL as usize);
            zs.map(move |z| Cell {
                low: (x, z),
                high: (
                    (x + SMALL - 1).min(self.high.0),
                    (z + SMALL - 1).min(self.high.1),
                ),
            })
        })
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
    /// Üretim bitip temizlenince düşer.
    over: mpsc::Receiver<()>,
}

#[derive(Default)]
pub struct Explorer {
    going: Mutex<Option<Going>>,
    journal: Mutex<()>,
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

/// Ortadan dışa, çembere değen hücreler.
fn cells(center: [i32; 2], radius: u32) -> Vec<Cell> {
    let radius = radius as i32;
    let edge = |block: i32| block.clamp(-EDGE, EDGE).div_euclid(16);
    let low = (edge(center[0] - radius), edge(center[1] - radius));
    let high = (edge(center[0] + radius), edge(center[1] + radius));
    let mut found = Vec::new();
    for x in low.0.div_euclid(CELL)..=high.0.div_euclid(CELL) {
        for z in low.1.div_euclid(CELL)..=high.1.div_euclid(CELL) {
            let cell = Cell {
                low: ((x * CELL).max(low.0), (z * CELL).max(low.1)),
                high: (
                    (x * CELL + CELL - 1).min(high.0),
                    (z * CELL + CELL - 1).min(high.1),
                ),
            };
            let away = |at: i32, from: i32, to: i32| (from * 16 - at).max(at - to * 16 - 15).max(0);
            let dx = i64::from(away(center[0], cell.low.0, cell.high.0));
            let dz = i64::from(away(center[1], cell.low.1, cell.high.1));
            let far = dx * dx + dz * dz;
            if far <= i64::from(radius).pow(2) {
                let middle = |low: i32, high: i32| i64::from(low + high) * 8 + 8;
                let mx = middle(cell.low.0, cell.high.0) - i64::from(center[0]);
                let mz = middle(cell.low.1, cell.high.1) - i64::from(center[1]);
                found.push((mx * mx + mz * mz, cell));
            }
        }
    }
    found.sort_by_key(|(far, _)| *far);
    found.into_iter().map(|(_, cell)| cell).collect()
}

impl Explorer {
    fn going(&self) -> MutexGuard<'_, Option<Going>> {
        self.going.lock().unwrap_or_else(PoisonError::into_inner)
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

/// Verilen chunk'lardan henüz bitmemiş olanlar. Bitmemiş chunk'ta oyun "yüklü değil" der.
async fn unfinished(console: &Console, world: World, chunks: &[Chunk]) -> Result<Vec<Chunk>> {
    let mut left = Vec::new();
    // Konsol kuyruğu dolmasın diye öbek öbek.
    for part in chunks.chunks(128) {
        let mut asked = Vec::new();
        for chunk in part {
            let (x, z) = (chunk.0 * 16, chunk.1 * 16);
            let test = format!(
                "execute in {} if block {x} 64 {z} minecraft:air",
                game_name(world)
            );
            asked.push((*chunk, say(console, test, Expect::Loaded)?));
        }
        for (chunk, answer) in asked {
            let answer = answer.await.map_err(|_| "Sunucu kapandı.")??;
            if answer.as_deref() != Some("yes") {
                left.push(chunk);
            }
        }
    }
    Ok(left)
}

struct Loading {
    cell: Cell,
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
        let cells = cells(center, radius);
        let chunks: usize = cells.iter().map(|c| c.chunks().count()).sum();
        let free = self.config().free_space;
        backup::check_space(free(self.home()), chunks as u64 * CHUNK_BYTES)?;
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
            if let Err(e) = run.go(cells).await {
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
        let journal = instance
            .explorer
            .journal(&folder, |journal| journal.clone());
        let Ok(journal) = journal else { return };
        let _turn = instance.explorer.turn.lock().await;
        if !journal.forced.is_empty() {
            let Ok(console) = self.explore_console(&instance) else {
                return;
            };
            for command in journal.forced.iter().flat_map(removals) {
                if ask(&console, command, Expect::Forced).await.is_err() {
                    return; // Kayıt durur, sonraki açılışta yeniden denenir.
                }
            }
            instance.explorer.after_stop(&folder);
        }
        if !journal.first {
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
        if let Err(e) = self
            .begin_explore(&instance, World::Overworld, spawn, FIRST)
            .await
        {
            eprintln!("{}: doğuş çevresi üretilemedi: {e}", instance.id.0);
        }
    }
}

fn publish(instance: &Instance, work: Option<Explore>) {
    instance.send(Event::Explore {
        server: instance.id.clone(),
        work,
    });
}

/// Oyunu ne kadar yoracağımız.
#[derive(Default)]
struct Pace {
    /// Oyuncu varken aynı anda yüklenecek küçük parça sayısı; oyun rahatsa artar.
    share: usize,
}

impl Pace {
    /// En çok kaç chunk yüklü olsun, sonra ne kadar beklensin. `tick`: oyuncu varken oyunun bir
    /// adımının süresi; sağlıklı oyunda 50 ms'dir.
    fn next(&mut self, tick: Option<Duration>) -> (usize, Duration) {
        let Some(tick) = tick else {
            self.share = 0;
            return (FAST, Duration::from_millis(50));
        };
        let (share, rest) = match tick.as_millis() {
            100.. => (1, 5000),
            58.. => (1, 1000),
            _ => ((self.share + 1).min(4), 250),
        };
        self.share = share;
        let small = (SMALL * SMALL) as usize;
        (share * small, Duration::from_millis(rest))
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
        self.stop.load(Ordering::SeqCst)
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

    async fn add(&self, cell: Cell) -> Result<Loading> {
        // Önce kayıt: tam bu anda çökülürse de temizlenebilsin.
        self.record(|cells| cells.push(cell))?;
        let add = command(self.work.world, &format!("forceload add {}", cell.blocks()));
        ask(&self.console, add, Expect::Forced)
            .await?
            .ok_or("Sunucu araziyi yüklemeyi kabul etmedi.")?;
        Ok(Loading {
            cell,
            left: cell.chunks().collect(),
            since: Instant::now(),
        })
    }

    async fn remove(&self, cell: Cell) -> Result<()> {
        let ours = Forced {
            world: self.work.world,
            cells: vec![cell],
            keep: self.keep.clone(),
        };
        for command in removals(&ours) {
            ask(&self.console, command, Expect::Forced).await?;
        }
        self.record(|cells| cells.retain(|c| *c != cell))
    }

    async fn save(&self) {
        let (reply, saved) = oneshot::channel();
        if self
            .console
            .try_send(Input::Save { reply, fresh: true })
            .is_ok()
        {
            let _ = tokio::time::timeout(PATIENCE, saved).await;
        }
    }

    /// Oyunun bir adımı ne kadar sürüyor? Konsol her adımda bir okunur, art arda sorulan
    /// sorular bu yüzden adım sayar. Oyunun söylediği TPS dakikalık ortalamadır, geç kalır.
    async fn tick(&self) -> Result<Duration> {
        const ASKED: u32 = 10;
        let spot = [(self.work.center[0].div_euclid(16), 0)];
        let start = Instant::now();
        for _ in 0..ASKED {
            unfinished(&self.console, self.work.world, &spot).await?;
        }
        Ok(start.elapsed() / ASKED)
    }

    async fn go(mut self, cells: Vec<Cell>) -> Result<()> {
        let result = self.generate(&cells).await;
        // Yarıda kalanlar da bırakılır. Sunucu kapandıysa kayıt sonraki açılışı bekler.
        let left = self
            .instance
            .explorer
            .journal(self.instance.folder(), |journal| {
                let ours = journal.forced.iter().filter(|f| f.world == self.work.world);
                ours.flat_map(|f| f.cells.clone()).collect::<Vec<_>>()
            })?;
        for cell in left {
            if self.remove(cell).await.is_err() {
                break;
            }
        }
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

    async fn generate(&mut self, cells: &[Cell]) -> Result<()> {
        let mut waiting: VecDeque<Cell> = cells.iter().copied().collect();
        let all: usize = cells.iter().map(|cell| cell.size()).sum();
        let mut loading: Vec<Loading> = Vec::new();
        let mut finished = 0;
        let mut saved = Instant::now();
        let mut pace = Pace::default();
        while !self.stopped() {
            // Kimse yokken oyunun yavaşlaması kimseyi rahatsız etmez, hiç beklenmez.
            let crowded = !self.instance.lock().players.is_empty();
            let tick = if crowded {
                Some(self.tick().await?)
            } else {
                None
            };
            let (most, rest) = pace.next(tick);
            let mut adding = Vec::new();
            let mut loaded: usize = loading.iter().map(|part| part.cell.size()).sum();
            while let Some(cell) = waiting.pop_front() {
                if crowded && cell.size() > (SMALL * SMALL) as usize {
                    cell.quarters().for_each(|part| waiting.push_front(part));
                    continue;
                }
                if loaded > 0 && loaded + cell.size() > most {
                    waiting.push_front(cell);
                    break;
                }
                loaded += cell.size();
                adding.push(cell);
            }
            // Birlikte sorulanlar oyunun tek adımında yanıtlanır.
            loading.extend(try_join_all(adding.into_iter().map(|cell| self.add(cell))).await?);
            if loading.is_empty() {
                break;
            }
            tokio::time::sleep(rest).await;
            // Birkaçı bitmediyse hücrenin hepsini sormaya gerek yok.
            let few = |part: &Loading| {
                let step = (part.left.len() / 4).max(1);
                part.left.iter().copied().step_by(step).collect::<Vec<_>>()
            };
            let some: Vec<Chunk> = loading.iter().flat_map(few).collect();
            let left = unfinished(&self.console, self.work.world, &some).await?;
            let ready = |part: &Loading| !part.left.iter().any(|chunk| left.contains(chunk));
            let rest: Vec<Chunk> = (loading.iter().filter(|part| ready(part)))
                .flat_map(|part| part.left.iter().copied())
                .collect();
            let left: HashSet<Chunk> = unfinished(&self.console, self.work.world, &rest)
                .await?
                .into_iter()
                .chain(left)
                .collect();
            let asked: HashSet<Chunk> = rest.into_iter().collect();
            for part in &mut loading {
                part.left.retain(|c| !asked.contains(c) || left.contains(c));
            }
            let (over, still): (Vec<_>, Vec<_>) =
                loading.into_iter().partition(|part| part.left.is_empty());
            loading = still;
            try_join_all(over.iter().map(|part| self.remove(part.cell))).await?;
            finished += over.iter().map(|part| part.cell.size()).sum::<usize>();
            if loading.iter().any(|part| part.since.elapsed() > STUCK) {
                return Err("Oyun araziyi üretmiyor.".into());
            }
            let done = finished as f32 / all.max(1) as f32;
            if done - self.work.done >= 0.005 {
                self.work.done = done;
                if let Some(going) = &mut *self.instance.explorer.going() {
                    going.work = self.work;
                }
                publish(&self.instance, Some(self.work));
            }
            if saved.elapsed() > SAVE_EVERY {
                self.save().await;
                saved = Instant::now();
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
    fn cells_go_outwards_and_cover_the_circle() {
        let all = cells([-100, 37], 128);
        let first = all[0];
        assert!(first.low.0 * 16 <= -100 + 64 && first.high.0 * 16 >= -100 - 64);
        let chunks: BTreeSet<Chunk> = all.iter().flat_map(|c| c.chunks()).collect();
        let count: usize = all.iter().map(|c| c.chunks().count()).sum();
        assert_eq!(chunks.len(), count, "hücreler çakışmaz");
        assert!(all.iter().all(|c| c.chunks().count() <= 64));
        for x in (-100i32 - 128..=-100 + 128).step_by(16) {
            for z in (37i32 - 128..=37 + 128).step_by(16) {
                if (x + 100).pow(2) + (z - 37).pow(2) <= 128 * 128 {
                    assert!(
                        chunks.contains(&(x.div_euclid(16), z.div_euclid(16))),
                        "{x} {z}"
                    );
                }
            }
        }
        assert!(cells([0, 0], WIDEST).len() < 1200);
        assert!(!cells([EDGE, EDGE], 64).is_empty());
    }

    #[test]
    fn players_make_it_gentle() {
        let ms = Duration::from_millis;
        let mut pace = Pace::default();
        assert_eq!(pace.next(None).0, FAST);
        let sizes = [50, 51, 50, 50, 50].map(|t| pace.next(Some(ms(t))).0);
        assert_eq!(sizes, [16, 32, 48, 64, 64]);
        assert_eq!(pace.next(Some(ms(70))), (16, ms(1000)));
        assert_eq!(pace.next(Some(ms(160))), (16, ms(5000)));
        assert_eq!(pace.next(Some(ms(50))).0, 32);
        assert_eq!(pace.next(None).0, FAST);

        let cell = Cell {
            low: (-8, 0),
            high: (-1, 5),
        };
        let parts: Vec<Cell> = cell.quarters().collect();
        assert_eq!(parts.len(), 4);
        assert!(parts.iter().all(|part| part.size() <= 16));
        let chunks: BTreeSet<Chunk> = parts.iter().flat_map(|c| c.chunks()).collect();
        assert_eq!(chunks, cell.chunks().collect());
        assert_eq!(
            parts.iter().map(|part| part.size()).sum::<usize>(),
            cell.size()
        );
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
