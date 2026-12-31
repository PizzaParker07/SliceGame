//! Oyunun içindeki aracıyla (`agent/`) canlı bağlantı: değişen bloklar, yürüyen oyuncular ve seçili
//! oyuncunun çantası, diske yazılmaları ve konsoldan sorulmaları beklenmeden gelir.
//!
//! Aracı şart değildir. Takılamazsa ya da susarsa harita dünya dosyalarından, bilgiler konsoldan
//! okunmaya devam eder. Aracıyla açılamayan sunucu bir kez de onsuz denenir; onsuz açılırsa bu
//! SliceGame sürümünde aracı bir daha takılmaz.

use std::{
    collections::HashMap,
    fs,
    net::Ipv4Addr,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use slice_mcmap::BlockChange;
use slice_proto::{Event, Item, Move, Position, Software, World};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    sync::{mpsc, oneshot, watch},
};

use crate::{
    Result,
    files::{self, now_ms, random_hex},
    map::Maps,
    service::Instance,
    software::numbers,
};

const JAR: &[u8] = include_bytes!("../agent/slice-live.jar");
/// Kapı numarası ve sır; aracı açılışta okur.
pub(crate) const DOOR: &str = "slice-canli.txt";
/// Aracısız açılması gereken sunucu.
const WITHOUT: &str = "slice-canli.json";
/// Bir tikin bloklarını anlatan satır uzundur; bundan uzunu bozuktur.
const LONGEST: u64 = 8 * 1024 * 1024;
const REPLY: Duration = Duration::from_secs(5);

/// `sure`: aracısız açıldığı görüldü. Değilse sıradaki açılış denemedir.
#[derive(Serialize, Deserialize)]
struct Without {
    jar: String,
    sure: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Vitals {
    pub health: f32,
    pub food: u32,
    pub water: u32,
}

#[derive(Default)]
pub struct Agent {
    /// Bağlıysa aracıya yazılan hat.
    pub(crate) line: Mutex<Option<mpsc::UnboundedSender<String>>>,
    /// Oyunun sınıfında bulunabilenler.
    blocks: AtomicBool,
    pub(crate) ticks: AtomicBool,
    /// Bu açılışta takıldı mı?
    pub(crate) used: AtomicBool,
    /// Bu açılışta sunucu açılabildi mi?
    opened: AtomicBool,
    /// Aracı bağlandı ve oyunda hata çıkarmadı: sunucu açılamazsa sorun başka yerdedir.
    fine: AtomicBool,
    /// Çantasına bakılan oyuncu ve en son bakıldığı an (ms).
    pub(crate) picked: Mutex<Option<String>>,
    pub(crate) picked_at: AtomicU64,
    pub(crate) places: Mutex<HashMap<String, (Position, Option<f32>)>>,
    /// Rust: SteamID → canı, açlığı, suyu.
    pub(crate) vitals: Mutex<HashMap<String, Vitals>>,
    /// Rust: bakılan oyuncu ve eşyaları.
    pub(crate) bag: watch::Sender<Option<(String, Vec<Item>)>>,
    pub(crate) swaps: Mutex<HashMap<u64, oneshot::Sender<Result<()>>>>,
    count: AtomicU64,
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Aracı oyunun kendi sınıf adlarını arar; yalnız adların açık olduğu sürümlere takılır.
fn fits(software: Software, version: &str) -> bool {
    let Some(version) = numbers(version) else {
        return false;
    };
    let from = match software {
        Software::Paper => [1, 20, 5],
        Software::Forge => [1, 20, 6],
        Software::NeoForge => [1, 20, 2],
        Software::Vanilla | Software::Fabric => [26, 1, 0],
        Software::Facepunch => return false,
    };
    version >= from
}

fn print() -> String {
    files::hex(&Sha256::digest(JAR)[..8])
}

fn without(folder: &Path) -> Option<Without> {
    let text = fs::read(folder.join(WITHOUT)).ok()?;
    let found: Without = serde_json::from_slice(&text).ok()?;
    // Yeni sürümün aracısı yeniden denenir.
    (found.jar == print()).then_some(found)
}

fn note(folder: &Path, sure: bool) {
    let without = Without { jar: print(), sure };
    let text = serde_json::to_vec(&without).unwrap_or_default();
    if let Err(e) = files::write_atomic(&folder.join(WITHOUT), &text) {
        eprintln!("{e}");
    }
}

/// Jar'ı ev klasörüne koyar.
fn place(home: &Path) -> Result<PathBuf> {
    let folder = home.join("canli");
    let path = folder.join("slice-live.jar");
    if fs::read(&path).is_ok_and(|old| old == JAR) {
        return Ok(path);
    }
    fs::create_dir_all(&folder).map_err(|e| format!("Klasör açılamadı: {e}"))?;
    files::write_atomic(&path, JAR)?;
    Ok(path)
}

impl Instance {
    /// Sunucu açılmadan önce: kapıyı açar, Java'ya verilecek seçeneği döndürür.
    pub async fn attach_agent(
        self: &Arc<Self>,
        home: &Path,
        software: Software,
        version: &str,
        maps: Arc<Maps>,
    ) -> Option<String> {
        let agent = &self.agent;
        agent.used.store(false, Ordering::SeqCst);
        agent.opened.store(false, Ordering::SeqCst);
        agent.fine.store(false, Ordering::SeqCst);
        if !fits(software, version) || without(self.folder()).is_some() {
            return None;
        }
        let opened = async {
            let jar = place(home)?;
            let door = self.folder().join(DOOR);
            // Java seçeneği ilk `=`'den ayırır.
            let (jar, path) = (jar.to_str(), door.to_str());
            let (Some(jar), Some(path)) = (jar.filter(|p| !p.contains('=')), path) else {
                return Err("yol okunamıyor".to_owned());
            };
            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await;
            let listener = listener.map_err(|e| e.to_string())?;
            let port = listener.local_addr().map_err(|e| e.to_string())?.port();
            let secret = random_hex(20)?;
            files::write_atomic(&door, format!("{port}\n{secret}\n").as_bytes())?;
            Ok((format!("-javaagent:{jar}={path}"), listener, secret))
        };
        match opened.await {
            Ok((option, listener, secret)) => {
                agent.used.store(true, Ordering::SeqCst);
                let instance = Arc::downgrade(self);
                tokio::spawn(async move {
                    let Some(stream) = meet(listener, &secret, &instance).await else {
                        return;
                    };
                    if let Some(instance) = instance.upgrade() {
                        serve(instance, stream, maps).await;
                    }
                });
                Some(option)
            }
            Err(e) => {
                eprintln!("{}: canlı bağlantı kurulamadı: {e}", self.id.0);
                None
            }
        }
    }

    /// Sunucu çöktü. `true`: açılamadan çöktü ve aracı suçlu olabilir, onsuz bir kez daha açılmalı.
    pub fn agent_blamed(&self) -> bool {
        let folder = self.folder();
        let used = self.agent.used.swap(false, Ordering::SeqCst);
        if self.agent.opened.load(Ordering::SeqCst)
            || used && self.agent.fine.load(Ordering::SeqCst)
        {
            return false;
        }
        if used {
            note(folder, false);
            return true;
        }
        // Onsuz da açılmadı: sorun başka yerdeymiş.
        if without(folder).is_some_and(|w| !w.sure) {
            let _ = fs::remove_file(folder.join(WITHOUT));
        }
        false
    }

    /// Sunucu açıldı.
    pub fn agent_cleared(&self) {
        if without(self.folder()).is_some_and(|w| !w.sure) {
            note(self.folder(), true);
        }
    }

    /// Çantasına bakılan oyuncu; değiştikçe `Event::Inventory` gelir.
    pub fn pick(&self, player: &str) {
        self.agent.picked_at.store(now_ms(), Ordering::Relaxed);
        let mut picked = lock(&self.agent.picked);
        if picked.as_deref() != Some(player) {
            *picked = Some(player.to_owned());
            self.agent.say(format!("S\t{player}"));
        }
    }

    /// İki yerin eşyasını oyunun içinde değiştirir. `None`: aracı yok.
    pub async fn swap_items(&self, player: &str, from: i32, to: i32) -> Option<Result<()>> {
        let agent = &self.agent;
        if !agent.ticks.load(Ordering::Relaxed) {
            return None;
        }
        let (Some(from), Some(to)) = (inner(from), inner(to)) else {
            return Some(Err("Envanterde böyle bir yer yok.".into()));
        };
        agent
            .ask(|id| format!("M\t{id}\t{player}\t{from}\t{to}"))
            .await
    }
}

impl Agent {
    /// İsteği oyuna yazar, yanıtını bekler. `line` isteğin numarasını alır. `None`: bağlantı yok.
    pub(crate) async fn ask(&self, line: impl FnOnce(u64) -> String) -> Option<Result<()>> {
        if !self.tells_places() {
            return None;
        }
        let id = self.count.fetch_add(1, Ordering::Relaxed);
        let (send, reply) = oneshot::channel();
        lock(&self.swaps).insert(id, send);
        if !self.say(line(id)) {
            lock(&self.swaps).remove(&id);
            return None;
        }
        let reply = tokio::time::timeout(REPLY, reply).await;
        lock(&self.swaps).remove(&id);
        Some(match reply {
            Ok(Ok(done)) => done,
            _ => Err("Sunucu yanıt vermedi.".into()),
        })
    }

    pub fn vitals(&self, player: &str) -> Option<Vitals> {
        lock(&self.vitals).get(player).copied()
    }

    /// Değişen bloklar canlı geliyor mu? Geliyorsa dünya sık kaydettirilmez.
    pub fn tells_blocks(&self) -> bool {
        self.blocks.load(Ordering::Relaxed) && self.tells_places()
    }

    pub fn tells_places(&self) -> bool {
        self.ticks.load(Ordering::Relaxed)
    }

    /// Oyunun yazdığı satır eklediğimiz koddan mı yakınıyor?
    pub fn overhear(&self, line: &str) {
        const OURS: [&str; 3] = ["VerifyError", "ClassFormatError", "slicegame.live"];
        if OURS.iter().any(|word| line.contains(word)) {
            self.fine.store(false, Ordering::SeqCst);
        }
    }

    pub fn opened(&self) {
        self.opened.store(true, Ordering::SeqCst);
    }

    /// Süreç bitti, artık bağlanan olmaz.
    pub fn end(&self) {
        self.used.store(false, Ordering::SeqCst);
    }

    pub fn place(&self, player: &str) -> Option<(Position, Option<f32>)> {
        lock(&self.places).get(player).cloned()
    }

    pub(crate) fn say(&self, line: String) -> bool {
        let sender = lock(&self.line);
        sender.as_ref().is_some_and(|s| s.send(line).is_ok())
    }
}

/// Oyunun çanta sırası: 0-35 çanta, 36-39 ayaktan başa zırh, 40 sol el.
fn inner(slot: i32) -> Option<i32> {
    match slot {
        0..=35 => Some(slot),
        100..=103 => Some(slot - 64),
        -106 => Some(40),
        _ => None,
    }
}

fn outer(slot: i32) -> Option<i32> {
    match slot {
        0..=35 => Some(slot),
        36..=39 => Some(slot + 64),
        40 => Some(-106),
        _ => None,
    }
}

/// Sırrı bilen ilk bağlantı. Süreç kapanırsa beklemez.
pub(crate) async fn meet(
    listener: TcpListener,
    secret: &str,
    instance: &std::sync::Weak<Instance>,
) -> Option<BufReader<TcpStream>> {
    loop {
        let wait = tokio::time::timeout(Duration::from_secs(2), listener.accept());
        let Ok(accepted) = wait.await else {
            if !instance.upgrade()?.agent.used.load(Ordering::SeqCst) {
                return None;
            }
            continue;
        };
        let (stream, _) = accepted.ok()?;
        let _ = stream.set_nodelay(true);
        let mut stream = BufReader::new(stream);
        let mut first = String::new();
        let mut short = (&mut stream).take(128);
        let read = tokio::time::timeout(Duration::from_secs(5), short.read_line(&mut first));
        if read.await.is_ok_and(|r| r.is_ok()) && first.trim_end() == secret {
            return Some(stream);
        }
    }
}

async fn serve(instance: Arc<Instance>, stream: BufReader<TcpStream>, maps: Arc<Maps>) {
    let (send, mut lines) = mpsc::unbounded_channel::<String>();
    let agent = &instance.agent;
    agent.fine.store(true, Ordering::SeqCst);
    *lock(&agent.line) = Some(send);
    *lock(&agent.picked) = None;
    let (read, mut write) = tokio::io::split(stream);
    let mut read = BufReader::new(read);
    // Sıra bozulmasın diye haritaya tek iş parçacığından verilir.
    let (blocks, queue) = std::sync::mpsc::channel::<(World, Vec<BlockChange>)>();
    let (server, folder) = (instance.id.clone(), instance.folder().to_owned());
    let drawn = maps.clone();
    let drawing = tokio::task::spawn_blocking(move || {
        for (world, changes) in queue {
            drawn.live_blocks(&server, &folder, world, changes);
        }
        drawn.live_end(&server, &folder);
    });

    let mut reader = Reader::default();
    let mut watching = false;
    let mut tick = tokio::time::interval(Duration::from_millis(250));
    let mut line = Vec::new();
    loop {
        tokio::select! {
            read = async { (&mut read).take(LONGEST).read_until(b'\n', &mut line).await } => {
                // Yarım satır: hat koptu ya da satır sınırı aştı.
                if !matches!(read, Ok(n) if n > 0) || line.last() != Some(&b'\n') {
                    break;
                }
                let text = String::from_utf8_lossy(&line);
                for got in reader.read(text.trim_end()) {
                    hear(&instance, got, &blocks);
                }
                line.clear();
            }
            Some(text) = lines.recv() => {
                if write.write_all(format!("{text}\n").as_bytes()).await.is_err() {
                    break;
                }
            }
            _ = tick.tick() => {
                let watched = instance.watched();
                if watched != watching {
                    watching = watched;
                    agent.say(format!("W\t{}", u8::from(watched)));
                }
                let seen = agent.picked_at.load(Ordering::Relaxed);
                if now_ms().saturating_sub(seen) > 5000 && lock(&agent.picked).take().is_some() {
                    agent.say("S\t".into());
                }
            }
        }
    }
    agent.blocks.store(false, Ordering::SeqCst);
    agent.ticks.store(false, Ordering::SeqCst);
    *lock(&agent.line) = None;
    lock(&agent.places).clear();
    lock(&agent.swaps).clear();
    drop(blocks);
    let _ = drawing.await;
}

/// Aracının bir satırından ya da biriken satırlarından çıkan haber.
#[derive(Debug, PartialEq)]
enum Heard {
    /// Kanca oyunda yerini buldu mu?
    Hook {
        blocks: bool,
        found: bool,
    },
    Blocks(World, Vec<BlockChange>),
    Moves(Vec<Move>),
    Bag(String, Vec<Item>),
    Swap(u64, Result<()>),
    Trouble(String),
}

#[derive(Default)]
struct Reader {
    blocks: Vec<(World, Vec<BlockChange>)>,
    moves: Vec<Move>,
}

impl Reader {
    /// Anlaşılmayan satır atlanır.
    fn read(&mut self, line: &str) -> Vec<Heard> {
        let mut parts = line.split('\t');
        let kind = parts.next().unwrap_or_default();
        let parts: Vec<&str> = parts.collect();
        match (kind, &parts[..]) {
            ("H", [what, found, ..]) => vec![Heard::Hook {
                blocks: *what == "block",
                found: *found == "true",
            }],
            ("B", [world, state, spots]) => {
                if let (Some(world), Some(block)) = (dimension(world), state_of(state)) {
                    let changes = spots.split(';').filter_map(|spot| {
                        let mut at = spot.split(',').map(|n| n.parse().ok());
                        Some(BlockChange {
                            x: at.next()??,
                            y: at.next()??,
                            z: at.next()??,
                            block: block.clone(),
                        })
                    });
                    match self.blocks.iter_mut().find(|(of, _)| *of == world) {
                        Some((_, all)) => all.extend(changes),
                        None => self.blocks.push((world, changes.collect())),
                    }
                }
                Vec::new()
            }
            ("F", _) => std::mem::take(&mut self.blocks)
                .into_iter()
                .map(|(world, changes)| Heard::Blocks(world, changes))
                .collect(),
            ("P", [player, world, x, y, z, yaw]) => {
                let at = || {
                    Some(Move {
                        player: (*player).to_owned(),
                        at: Position {
                            world: dimension(world)?,
                            x: x.parse().ok()?,
                            y: y.parse().ok()?,
                            z: z.parse().ok()?,
                        },
                        yaw: yaw.parse::<f32>().ok().map(|a| a.rem_euclid(360.0)),
                    })
                };
                self.moves.extend(at());
                Vec::new()
            }
            ("G", _) if !self.moves.is_empty() => {
                vec![Heard::Moves(std::mem::take(&mut self.moves))]
            }
            ("E", [player, items]) => {
                let items = items.split(';').filter_map(|item| {
                    let mut parts = item.split(' ');
                    let slot = outer(parts.next()?.parse().ok()?)?;
                    let id = parts.next()?;
                    let id = match id.contains(':') {
                        true => id.to_owned(),
                        false => format!("minecraft:{id}"),
                    };
                    let count = parts.next()?.parse().ok()?;
                    Some(Item { id, count, slot })
                });
                vec![Heard::Bag((*player).to_owned(), items.collect())]
            }
            ("M", [id, how, rest @ ..]) => {
                let done = match *how {
                    "done" => Ok(()),
                    "gone" => Err("Oyuncu oyunda değil.".into()),
                    "dead" => Err("Oyuncu ölü. Doğduktan sonra yeniden deneyin.".into()),
                    _ => Err(format!("Oyun bunu yapamadı: {}", rest.join(" "))),
                };
                let id = id.parse().ok();
                id.map(|id| Heard::Swap(id, done)).into_iter().collect()
            }
            ("X", what) => vec![Heard::Trouble(what.join(" "))],
            // Bir şeyler kayboldu; yarım kalan tik gösterilmez, dosyadan tamamlanır.
            ("K", _) => {
                *self = Self::default();
                Vec::new()
            }
            _ => Vec::new(),
        }
    }
}

fn dimension(name: &str) -> Option<World> {
    match name {
        "minecraft:overworld" => Some(World::Overworld),
        "minecraft:the_nether" => Some(World::Nether),
        "minecraft:the_end" => Some(World::End),
        _ => None,
    }
}

/// "Block{minecraft:oak_stairs}[facing=east]" → "minecraft:oak_stairs[facing=east]"; hava `None`.
fn state_of(text: &str) -> Option<Option<String>> {
    let (name, rest) = text.strip_prefix("Block{")?.split_once('}')?;
    let air = matches!(
        name,
        "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
    );
    Some((!air).then(|| format!("{name}{rest}")))
}

fn hear(
    instance: &Instance,
    heard: Heard,
    blocks: &std::sync::mpsc::Sender<(World, Vec<BlockChange>)>,
) {
    let agent = &instance.agent;
    match heard {
        Heard::Hook {
            blocks: true,
            found,
        } => agent.blocks.store(found, Ordering::SeqCst),
        Heard::Hook { found, .. } => {
            agent.ticks.store(found, Ordering::SeqCst);
            let blocks = agent.blocks.load(Ordering::SeqCst);
            eprintln!(
                "{}: canlı bağlantı (konum: {found}, blok: {blocks})",
                instance.id.0
            );
        }
        Heard::Blocks(world, changes) => {
            let _ = blocks.send((world, changes));
        }
        Heard::Moves(moves) => {
            {
                let mut places = lock(&agent.places);
                for step in &moves {
                    places.insert(step.player.clone(), (step.at, step.yaw));
                }
            }
            instance.send(Event::Moves {
                server: instance.id.clone(),
                moves,
            });
        }
        Heard::Bag(player, items) => instance.send(Event::Inventory {
            server: instance.id.clone(),
            player,
            items,
        }),
        Heard::Swap(id, done) => {
            if let Some(reply) = lock(&agent.swaps).remove(&id) {
                let _ = reply.send(done);
            }
        }
        Heard::Trouble(what) => {
            eprintln!("{}: canlı bağlantı sustu: {what}", instance.id.0);
            agent.blocks.store(false, Ordering::SeqCst);
            agent.ticks.store(false, Ordering::SeqCst);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_tick_is_one_piece_of_news() {
        let mut reader = Reader::default();
        let stairs = "B\tminecraft:the_nether\tBlock{minecraft:oak_stairs}[facing=east]\t1,2,-3";
        assert!(reader.read(stairs).is_empty());
        assert!(
            reader
                .read("B\tminecraft:the_nether\tBlock{minecraft:air}\t4,5,6;bozuk;7,8,9")
                .is_empty()
        );
        let block = |x, y, z, block: Option<&str>| BlockChange {
            x,
            y,
            z,
            block: block.map(Into::into),
        };
        let all = vec![
            block(1, 2, -3, Some("minecraft:oak_stairs[facing=east]")),
            block(4, 5, 6, None),
            block(7, 8, 9, None),
        ];
        assert_eq!(reader.read("F"), [Heard::Blocks(World::Nether, all)]);
        assert!(reader.read("F").is_empty());
    }

    #[test]
    fn people_come_together_and_modded_worlds_are_left_out() {
        let mut reader = Reader::default();
        reader.read("P\tBaran\tminecraft:overworld\t1.500\t64.000\t-2.250\t-90.0");
        reader.read("P\tMira\taether:aether\t0\t0\t0\t0");
        let heard = reader.read("G");
        let [Heard::Moves(moves)] = &heard[..] else {
            panic!("{heard:?}");
        };
        assert_eq!(moves.len(), 1);
        assert_eq!((moves[0].at.z, moves[0].yaw), (-2.25, Some(270.0)));
        assert!(reader.read("G").is_empty());
    }

    #[test]
    fn slots_match_the_console_numbers() {
        let mut reader = Reader::default();
        let line = "E\tBaran\t0 minecraft:apple 7;39 minecraft:iron_helmet 1;40 shield 1;41 x 1;";
        let heard = reader.read(line);
        let [Heard::Bag(_, items)] = &heard[..] else {
            panic!("{heard:?}");
        };
        let slots: Vec<_> = items.iter().map(|i| (i.slot, i.id.as_str())).collect();
        let helmet = (103, "minecraft:iron_helmet");
        assert_eq!(
            slots,
            [(0, "minecraft:apple"), helmet, (-106, "minecraft:shield")]
        );
        for slot in (0..36).chain(100..104).chain([-106]) {
            assert_eq!(inner(slot).and_then(outer), Some(slot));
        }
    }

    #[test]
    fn only_readable_games_get_the_agent() {
        assert!(fits(Software::NeoForge, "26.3") && fits(Software::Vanilla, "26.1.2"));
        assert!(fits(Software::Paper, "1.21.4") && !fits(Software::Paper, "1.20.1"));
        assert!(!fits(Software::Forge, "1.16.5") && !fits(Software::Fabric, "1.21.1"));
    }
}
