//! Rust sunucusunun içindeki uçla (`rustagent/`) canlı bağlantı: oyuncunun eşyaları, canı, açlığı,
//! suyu ve yürüyüşü. Konsol bunları söylemez ya da geç söyler.
//!
//! Uç, oyunun kendi `HarmonyMods` klasöründen yüklenir; Carbon gerekmez. Oyunun hiçbir işlevini
//! değiştirmez, sınıflarına adlarıyla ulaşır. Bir güncellemede adı değişen olursa sunucu yine
//! açılır, yalnız bu bilgiler gelmez. Gerekçe ve denenenler docs/rust.md'de.

use std::{
    ffi::OsString,
    fs,
    net::Ipv4Addr,
    path::Path,
    sync::{Arc, atomic::Ordering},
    time::Duration,
};

use slice_proto::{DeedKind, Event, Item, Move, Position, Reply, ServerId, Stack, World};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    sync::mpsc,
};

use crate::{
    Result,
    agent::{self, Vitals, lock},
    files::{self, now_ms, random_hex},
    itemlist,
    service::{Instance, Service},
    wine::Wine,
};

const DLL: &[u8] = include_bytes!("../rustagent/slice-canli.dll");
const PLACE: &str = "HarmonyMods/slice-canli.dll";
/// Oyuna kapının yerini söyleyen ortam değişkeni; olmayan sunucuda uç uyur.
pub const DOOR: &str = "SLICE_CANLI";
const LONGEST: u64 = 1024 * 1024;
/// Oyunun ana iş parçacığı kayıt sırasında birkaç saniye durabilir.
const BAG: Duration = Duration::from_secs(5);

/// Ucu ortak oyun klasörüne koyar. Bütün sunucular yükler, yalnız kapısı olan çalıştırır.
fn put_dll(game: &Path) -> Result<()> {
    let path = game.join(PLACE);
    if fs::read(&path).is_ok_and(|old| old == DLL) {
        return Ok(());
    }
    let folder = path.parent().unwrap_or(game);
    fs::create_dir_all(folder).map_err(|e| format!("HarmonyMods açılamadı: {e}"))?;
    files::write_atomic(&path, DLL)
}

impl Instance {
    /// Sunucu açılmadan önce: kapıyı açar, sürece verilecek ortam değişkeninin değerini döndürür.
    /// Olmazsa sunucu bunsuz açılır.
    pub async fn attach_rust(
        self: &Arc<Self>,
        game: &Path,
        wine: Option<&Wine>,
    ) -> Option<OsString> {
        self.agent.used.store(false, Ordering::SeqCst);
        let opened = async {
            put_dll(game)?;
            let door = self.folder().join(agent::DOOR);
            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await;
            let listener = listener.map_err(|e| e.to_string())?;
            let port = listener.local_addr().map_err(|e| e.to_string())?.port();
            let secret = random_hex(20)?;
            files::write_atomic(&door, format!("{port}\n{secret}\n").as_bytes())?;
            let seen = match wine {
                Some(wine) => wine.path(&door)?,
                None => door.into_os_string(),
            };
            Ok::<_, String>((seen, listener, secret))
        };
        match opened.await {
            Ok((door, listener, secret)) => {
                self.agent.used.store(true, Ordering::SeqCst);
                let instance = Arc::downgrade(self);
                tokio::spawn(async move {
                    if let Some(stream) = agent::meet(listener, &secret, &instance).await
                        && let Some(instance) = instance.upgrade()
                    {
                        serve(instance, stream).await;
                    }
                });
                Some(door)
            }
            Err(e) => {
                eprintln!("{}: canlı bağlantı kurulamadı: {e}", self.id.0);
                None
            }
        }
    }
}

async fn serve(instance: Arc<Instance>, stream: BufReader<TcpStream>) {
    let (send, mut lines) = mpsc::unbounded_channel::<String>();
    let agent = &instance.agent;
    *lock(&agent.line) = Some(send);
    *lock(&agent.picked) = None;
    let (read, mut write) = tokio::io::split(stream);
    let mut read = BufReader::new(read);
    let mut moves = Vec::new();
    let mut watching = false;
    let mut tick = tokio::time::interval(Duration::from_millis(250));
    let mut line = Vec::new();
    loop {
        tokio::select! {
            read = async { (&mut read).take(LONGEST).read_until(b'\n', &mut line).await } => {
                if !matches!(read, Ok(n) if n > 0) || line.last() != Some(&b'\n') {
                    break;
                }
                let text = String::from_utf8_lossy(&line);
                if let Some(heard) = parse(text.trim_end_matches(['\n', '\r'])) {
                    hear(&instance, heard, &mut moves);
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
    agent.ticks.store(false, Ordering::SeqCst);
    *lock(&agent.line) = None;
    lock(&agent.places).clear();
    lock(&agent.vitals).clear();
    lock(&agent.swaps).clear();
    agent.bag.send_replace(None);
}

#[derive(Debug, PartialEq)]
enum Heard {
    Ready,
    Step(Move),
    /// Bu turdaki adımların sonu.
    Moved,
    Vitals(String, Vitals),
    Bag(String, Vec<Item>),
    Done(u64, Result<()>),
    Trouble(String),
}

/// Anlaşılmayan satır atlanır.
fn parse(line: &str) -> Option<Heard> {
    let parts: Vec<&str> = line.split('\t').collect();
    Some(match parts[..] {
        ["H", _, "true"] => Heard::Ready,
        ["P", player, x, y, z, yaw] => Heard::Step(Move {
            player: player.to_owned(),
            at: Position {
                world: World::Overworld,
                x: x.parse().ok()?,
                y: y.parse().ok()?,
                // Oyunda z kuzeye, bizde güneye artar.
                z: 0.0 - z.parse::<f64>().ok()?,
            },
            yaw: yaw
                .parse::<f32>()
                .ok()
                .map(|a| (a + 180.0).rem_euclid(360.0)),
        }),
        ["G"] => Heard::Moved,
        ["V", player, health, food, water] => {
            let whole = |text: &str| Some(text.parse::<f32>().ok()?.max(0.0).round() as u32);
            let vitals = Vitals {
                health: health.parse::<f32>().ok()?.max(0.0),
                food: whole(food)?,
                water: whole(water)?,
            };
            Heard::Vitals(player.to_owned(), vitals)
        }
        ["E", player, items] => {
            let items = items.split(';').filter_map(|item| {
                let mut parts = item.split(' ');
                let slot = parts.next()?.parse().ok().filter(|slot| is_slot(*slot))?;
                let id = parts.next()?.to_owned();
                let count = parts.next()?.parse().ok()?;
                Some(Item { id, count, slot })
            });
            Heard::Bag(player.to_owned(), items.collect())
        }
        ["R", id, how, ref rest @ ..] => Heard::Done(id.parse().ok()?, answer(how, rest)),
        ["X", ref what @ ..] => Heard::Trouble(what.join(" ")),
        _ => return None,
    })
}

fn answer(how: &str, rest: &[&str]) -> Result<()> {
    let text = match how {
        "done" => return Ok(()),
        "gone" => "Oyuncu oyunda değil.",
        "dead" => "Oyuncu ölü. Doğduktan sonra yeniden deneyin.",
        "asleep" => "Oyuncu uyuyor. Uyanınca yeniden deneyin.",
        "slot" => "Oyuncunun envanterinde böyle bir yer yok.",
        "empty" => "Orada artık eşya yok.",
        "changed" => "Oyuncu o yeri az önce değiştirdi. Yeniden deneyin.",
        "locked" => "Oyuncunun envanteri şu an kilitli.",
        "clash" => "Bu giysi, oyuncunun üstündeki başka bir giysiyle birlikte giyilemiyor.",
        "refused" => "Bu eşya oraya konamıyor.",
        "full" => "Oradaki sırt çantasının içi dolu. Önce oyuncu boşaltmalı.",
        "unknown" => "Sunucuda böyle bir eşya yok.",
        "many" => {
            let most = rest.first().unwrap_or(&"?");
            return Err(format!("Bu eşyadan bir yere en çok {most} konabilir."));
        }
        _ => return Err(format!("Oyun bu isteği yapamadı: {}", rest.join(" "))),
    };
    Err(text.into())
}

fn hear(instance: &Instance, heard: Heard, moves: &mut Vec<Move>) {
    let agent = &instance.agent;
    match heard {
        Heard::Ready => {
            agent.ticks.store(true, Ordering::SeqCst);
            eprintln!("{}: canlı bağlantı kuruldu", instance.id.0);
        }
        Heard::Step(step) => {
            lock(&agent.places).insert(step.player.clone(), (step.at, step.yaw));
            moves.push(step);
        }
        Heard::Moved => instance.send(Event::Moves {
            server: instance.id.clone(),
            moves: std::mem::take(moves),
        }),
        Heard::Vitals(player, vitals) => {
            lock(&agent.vitals).insert(player, vitals);
        }
        Heard::Bag(player, items) => {
            agent
                .bag
                .send_replace(Some((player.clone(), items.clone())));
            instance.send(Event::Inventory {
                server: instance.id.clone(),
                player,
                items,
            });
        }
        Heard::Done(id, done) => {
            if let Some(reply) = lock(&agent.swaps).remove(&id) {
                let _ = reply.send(done);
            }
        }
        Heard::Trouble(what) => {
            eprintln!("{}: canlı bağlantı sustu: {what}", instance.id.0);
            agent.ticks.store(false, Ordering::SeqCst);
        }
    }
}

/// Oyunun yerleri: 0-5 kemer, 10-33 çanta, 100-107 giyilenler.
fn is_slot(slot: i32) -> bool {
    matches!(slot, 0..=5 | 10..=33 | 100..=107)
}

const NO_LINE: &str = "Sunucunun içine bağlanılamadı. Oyuncunun eşyaları görünmüyor; sunucuyu \
                       yeniden başlatmayı deneyin.";

impl Service {
    /// Ad ya da kimlikten ikisi birden. Rust'ta kimlik (SteamID) hep bilinir.
    fn playing(&self, instance: &Instance, player: &str) -> Result<(String, String)> {
        let data = instance.lock();
        let found = data
            .players
            .iter()
            .find(|p| p.uuid.as_deref() == Some(player) || p.name.eq_ignore_ascii_case(player));
        let found = found.ok_or("Oyuncu oyunda değil.")?;
        Ok((found.uuid.clone().unwrap_or_default(), found.name.clone()))
    }

    pub(crate) async fn rust_inventory(&self, server: &ServerId, player: &str) -> Result<Reply> {
        let instance = self.rust_only(server)?;
        let (id, _) = self.playing(&instance, player)?;
        if !instance.agent.tells_places() {
            return Err(NO_LINE.into());
        }
        let mut bag = instance.agent.bag.subscribe();
        if lock(&instance.agent.picked).as_ref() != Some(&id) {
            instance.agent.bag.send_replace(None);
        }
        instance.pick(&id);
        let ours = bag.wait_for(|bag| bag.as_ref().is_some_and(|(of, _)| *of == id));
        let found = match tokio::time::timeout(BAG, ours).await {
            Ok(Ok(found)) => found.clone(),
            _ => None,
        };
        let (_, items) = found.ok_or("Sunucu yanıt vermedi.")?;
        Ok(Reply::Inventory { items })
    }

    pub(crate) async fn rust_put(
        &self,
        server: &ServerId,
        player: &str,
        slot: i32,
        item: Option<&Stack>,
        was: Option<&Stack>,
    ) -> Result<Reply> {
        let instance = self.rust_only(server)?;
        let (id, name) = self.playing(&instance, player)?;
        if !is_slot(slot) {
            return Err("Envanterde böyle bir yer yok.".into());
        }
        for stack in [item, was].into_iter().flatten() {
            if !itemlist::valid_short(&stack.id) {
                return Err("Eşyanın adı geçersiz.".into());
            }
            if !(1..=i32::MAX as u32).contains(&stack.count) {
                return Err("Adet geçersiz.".into());
            }
        }
        let part = |stack: Option<&Stack>| {
            stack.map_or("\t0".into(), |stack| {
                format!("{}\t{}", stack.id, stack.count)
            })
        };
        let (new, old) = (part(item), part(was));
        let line = |n| format!("I\t{n}\t{id}\t{slot}\t{new}\t{old}");
        instance.agent.ask(line).await.ok_or(NO_LINE)??;
        if let Some(item) = item {
            let note = format!("{} {}", item.count, item.id);
            instance.note_rust(DeedKind::Give, &id, &name, None, Some(&note));
        }
        Ok(Reply::Done)
    }

    pub(crate) async fn rust_move(
        &self,
        server: &ServerId,
        player: &str,
        from: i32,
        to: i32,
    ) -> Result<Reply> {
        let instance = self.rust_only(server)?;
        let (id, _) = self.playing(&instance, player)?;
        if !is_slot(from) || !is_slot(to) {
            return Err("Envanterde böyle bir yer yok.".into());
        }
        let line = |n| format!("M\t{n}\t{id}\t{from}\t{to}");
        instance.agent.ask(line).await.ok_or(NO_LINE)??;
        Ok(Reply::Done)
    }

    /// İki oyunda da: canı, açlığı ve Rust'ta suyu değiştirir.
    pub(crate) async fn set_vitals(
        &self,
        server: &ServerId,
        player: &str,
        health: Option<f32>,
        food: Option<u32>,
        water: Option<u32>,
    ) -> Result<Reply> {
        let instance = self.instance(server)?;
        let rust = instance.game == slice_proto::Game::Rust;
        let (id, name) = self.playing(&instance, player)?;
        let (most_health, most_food) = if rust { (100.0, 500) } else { (20.0, 20) };
        // 0 can oyuncuyu öldürmez, yarım bırakırdı.
        if health.is_some_and(|n| !(1.0..=most_health).contains(&n)) {
            return Err(format!("Can 1 ile {most_health} arasında olmalı."));
        }
        if food.is_some_and(|n| n > most_food) {
            return Err(format!("Açlık 0 ile {most_food} arasında olmalı."));
        }
        if water.is_some() && !rust {
            return Err("Minecraft'ta su yok.".into());
        }
        if water.is_some_and(|n| n > 250) {
            return Err("Su 0 ile 250 arasında olmalı.".into());
        }
        let part = |value: Option<String>| value.unwrap_or("-".into());
        let health = part(health.map(|n| n.to_string()));
        let food = part(food.map(|n| n.to_string()));
        let water = part(water.map(|n| n.to_string()));
        let player = if rust { id } else { name };
        let line = |n| format!("V\t{n}\t{player}\t{health}\t{food}\t{water}");
        let no = "Sunucunun içine bağlanılamadı; can ve açlık değiştirilemiyor.";
        instance.agent.ask(line).await.ok_or(no)??;
        Ok(Reply::Done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALI: &str = "76561198000000001";

    /// Satırlar gerçek sunucudaki uçtan, 2638.
    #[test]
    fn real_lines_are_understood() {
        let line = format!("E\t{ALI}\t2 rock 1;11 wood 500;107 largebackpack 1;108 x 1;");
        let Some(Heard::Bag(who, items)) = parse(&line) else {
            panic!();
        };
        let seen: Vec<_> = items.iter().map(|i| (i.slot, &*i.id, i.count)).collect();
        assert_eq!(who, ALI);
        assert_eq!(
            seen,
            [(2, "rock", 1), (11, "wood", 500), (107, "largebackpack", 1)]
        );
        let empty = parse(&format!("E\t{ALI}\t"));
        assert_eq!(empty, Some(Heard::Bag(ALI.into(), Vec::new())));

        let step = parse(&format!("P\t{ALI}\t5.00\t60.00\t-12.50\t90"));
        let Some(Heard::Step(step)) = step else {
            panic!();
        };
        assert_eq!((step.at.x, step.at.z, step.yaw), (5.0, 12.5, Some(270.0)));
        let vitals = Vitals {
            health: 55.5,
            food: 300,
            water: 120,
        };
        let line = format!("V\t{ALI}\t55.5\t300\t120");
        assert_eq!(parse(&line), Some(Heard::Vitals(ALI.into(), vitals)));
        assert_eq!(parse("R\t10\tdone"), Some(Heard::Done(10, Ok(()))));
        let Some(Heard::Done(4, Err(many))) = parse("R\t4\tmany\t1000") else {
            panic!();
        };
        assert!(many.contains("1000"));
        assert_eq!(parse("Z\tx"), None);
    }
}
