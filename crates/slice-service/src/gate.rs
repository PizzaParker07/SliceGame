//! Arkadaşını çağır: sunucunun adresleri ve modemdeki kapısı (bkz. `docs/davet.md`).
//!
//! Kapı yalnız kullanıcı isterse, yalnız sunucu açıkken açıktır. Süreli açılır ve yenilenir;
//! servis çökerse modem süre dolunca kendisi kapatır. Süre kabul etmeyen modemde açılan kapı
//! [`BOOK`]'a yazılıdır, servis yeniden açılınca kapatılır.

use std::{
    collections::HashMap,
    fs,
    net::{Ipv4Addr, SocketAddr},
    path::PathBuf,
    sync::{Mutex, PoisonError},
    time::Duration,
};

use serde::{Deserialize, Serialize};
use slice_proto::{Ask, Companion, Event, Game, Gate, Reach, Reply, ServerId, State};
use tokio::{sync::Notify, time::Instant};

use crate::{
    Result,
    card::{self, Card},
    files::{self, now_ms},
    igd::{self, Fault, Igd, Modem, Rule},
    rcon::Access,
    rustplus, rustset,
    service::{Instance, Service},
};

/// Servisin açtığı ve henüz kapattığından emin olmadığı kapılar.
const BOOK: &str = "kapilar.json";
const LEASE: u32 = 3600;
/// Kapanışta modem beklenecek en uzun süre; açık kalan kapının süresi zaten dolar.
const GOODBYE: Duration = Duration::from_secs(8);

/// Ağ ayarları; testler sahte modeme yöneltir.
#[derive(Clone, Copy, Debug)]
pub struct Net {
    pub search: SocketAddr,
    pub cards: fn() -> Vec<Card>,
    /// Modemlerin yanıtı bu kadar beklenir.
    pub wait: Duration,
    /// Ağ kartlarına bakma aralığı.
    pub look: Duration,
    /// Açık kapıyı denetleme aralığı.
    pub check: Duration,
}

impl Default for Net {
    fn default() -> Self {
        Self {
            search: igd::EVERYONE,
            cards: card::cards,
            wait: Duration::from_millis(2500),
            look: Duration::from_secs(10),
            check: Duration::from_secs(5 * 60),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Door {
    port: u16,
    tcp: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Entry {
    door: Door,
    client: Ipv4Addr,
    /// Modem bundan sonra kendisi kapatır. `None`: süresiz.
    until_ms: Option<u64>,
}

#[derive(Default, Serialize, Deserialize)]
struct Book {
    /// Bu kurulumun imzası: evdeki başka bir SliceGame'in kapısına dokunulmasın.
    mark: String,
    doors: Vec<Entry>,
}

struct Held {
    doors: Vec<Door>,
    next: Instant,
}

/// Modemle konuşan tek yer; hepsi sırayla.
#[derive(Default)]
struct Work {
    book: Option<Book>,
    modem: Option<Modem>,
    held: HashMap<Key, Held>,
    looked: Option<Instant>,
    leftovers: Option<Instant>,
    told: HashMap<ServerId, Reach>,
}

#[derive(Default)]
struct Seen {
    home: Option<Ipv4Addr>,
    internet: Option<Ipv4Addr>,
    gates: HashMap<Key, Gate>,
    /// Kullanıcı yeniden istedi: sıradaki deneme beklenmez.
    again: Vec<ServerId>,
}

pub struct Gates {
    net: Net,
    igd: Igd,
    file: PathBuf,
    work: tokio::sync::Mutex<Work>,
    seen: Mutex<Seen>,
    wake: Notify,
}

/// Hangi sunucunun, oyununun mu Rust+'ının mı kapısı?
type Key = (ServerId, bool);

/// Bir sunucunun kapıyla ilgili hâli. Rust+'ınki ayrıdır: açılamazsa oyununkini düşürmesin.
struct Want {
    id: ServerId,
    /// Rust+'ın kapısı.
    plus: bool,
    /// Facepunch Rust+'a ulaşabildi mi? Yalnız Rust+'ınkinde.
    reached: Option<bool>,
    on: bool,
    running: bool,
    /// Kapı açılamayacaksa nedeni.
    barred: Option<&'static str>,
    doors: Vec<Door>,
    port: u16,
}

impl Want {
    fn key(&self) -> Key {
        (self.id.clone(), self.plus)
    }

    fn open(&self) -> bool {
        self.on && self.running && self.barred.is_none() && !self.doors.is_empty()
    }
}

/// Rust+ açıksa onun kapısı.
fn want_plus(instance: &Instance) -> Option<Want> {
    if instance.game != Game::Rust {
        return None;
    }
    let game = want(instance);
    let data = instance.lock();
    // Açık sunucuda, açılırken verilen geçerlidir.
    let port = match data.opened.as_ref().filter(|_| game.running) {
        Some(opened) => opened.plus,
        None => rustplus::wanted(&data.record),
    }?;
    Some(Want {
        plus: true,
        reached: data.companion.filter(|_| game.running),
        doors: vec![Door { port, tcp: true }],
        port,
        ..game
    })
}

fn want(instance: &Instance) -> Want {
    let data = instance.lock();
    let record = &data.record;
    // Kapanırken oyuncular daha içeride olabilir.
    let running = matches!(data.state, State::Running { .. } | State::Stopping);
    let only_here = (data.opened.as_ref())
        .filter(|_| running)
        .map(|opened| opened.only_here);
    let only_here = only_here.unwrap_or_else(|| rustset::only_here(record));
    let rust = instance.game == Game::Rust;
    let doors = match instance.game {
        Game::Minecraft => vec![Door {
            port: record.port,
            tcp: true,
        }],
        // Yönetim portu (WebRCON) burada yoktur, hiç açılmaz. Rust+ için bkz. [`want_plus`].
        Game::Rust => {
            let query = Access::read(instance.folder()).map(|access| access.query);
            let ports = [Some(record.port), query].into_iter().flatten();
            ports.map(|port| Door { port, tcp: false }).collect()
        }
    };
    Want {
        id: instance.id.clone(),
        plus: false,
        reached: None,
        on: record.gate,
        running,
        barred: (rust && only_here).then_some(
            "\"Yalnız bu bilgisayar\" açık olduğu için dışarıdan girilemez. Önce onu kapatıp \
             sunucuyu yeniden başlatın.",
        ),
        doors,
        port: record.port,
    }
}

/// Modemdeki kural kimin?
#[derive(Debug, PartialEq, Eq)]
enum Owner {
    Us,
    /// Kullanıcı elle yazmış, bu bilgisayara gidiyor: işe yarar ama kapatılmaz.
    User,
    Other,
}

fn owner(rule: &Rule, door: Door, local: Ipv4Addr, book: &Book) -> Owner {
    let ours = rule.label.starts_with("SliceGame");
    let marked = ours && rule.label.ends_with(&book.mark);
    let here = rule.client == local.to_string();
    // Bazı modemler adı değiştirir; o zaman defterdekine bakılır.
    let known = |entry: &Entry| entry.door == door && entry.client.to_string() == rule.client;
    let written = book.doors.iter().any(known);
    if marked || here && ours || !ours && written {
        Owner::Us
    } else if here && rule.port == door.port && rule.enabled {
        Owner::User
    } else {
        Owner::Other
    }
}

fn refused(reason: impl Into<String>) -> Gate {
    Gate::Refused {
        reason: reason.into(),
    }
}

fn why(code: u32, port: u16) -> Gate {
    refused(match code {
        718 => format!("{port} portu modemde başka bir cihaza ayrılmış."),
        606 | 401 | 402 | 501 => {
            format!(
                "Modem port açmaya izin vermedi (hata {code}). Portu modem ayarından elle açın."
            )
        }
        _ => format!("Modem portu açmadı (hata {code})."),
    })
}

impl Gates {
    pub fn new(net: Net, home: &std::path::Path) -> Result<Self> {
        Ok(Self {
            net,
            igd: Igd::new()?,
            file: home.join(BOOK),
            work: Default::default(),
            seen: Default::default(),
            wake: Notify::new(),
        })
    }

    fn seen(&self) -> std::sync::MutexGuard<'_, Seen> {
        self.seen.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn save(&self, book: &Book) {
        let text = serde_json::to_vec(book).map_err(|e| e.to_string());
        if let Err(e) = text.and_then(|text| files::write_atomic(&self.file, &text)) {
            eprintln!("Modemde açılan portların kaydı yazılamadı: {e}");
        }
    }

    fn reach(&self, want: &Want, plus: Option<&Want>) -> Reach {
        let seen = self.seen();
        let gate = |want: &Want| {
            if !want.on {
                Gate::Shut
            } else if let Some(reason) = want.barred {
                refused(reason)
            } else if !want.running {
                Gate::Waiting
            } else {
                (seen.gates.get(&want.key()).cloned()).unwrap_or(Gate::Opening)
            }
        };
        Reach {
            home: seen.home.map(|address| address.to_string()),
            internet: seen.internet.map(|address| address.to_string()),
            port: want.port,
            gate: gate(want),
            companion: plus.map(|plus| Companion {
                port: plus.port,
                gate: gate(plus),
                reached: plus.reached,
            }),
        }
    }

    /// Kartlar değiştiyse eski modem unutulur: başka ağdayız.
    async fn look_around(&self, work: &mut Work) {
        let due = (work.looked).is_none_or(|at| at.elapsed() >= self.net.look);
        if !due {
            return;
        }
        let read = self.net.cards;
        let cards = tokio::task::spawn_blocking(read).await.unwrap_or_default();
        work.looked = Some(Instant::now());
        let gone = |modem: &Modem| cards.iter().all(|card| card.address != modem.local);
        if work.modem.as_ref().is_some_and(gone) {
            self.lose(work);
            work.held.clear();
            self.seen().gates.clear();
        }
        // Yanıt veren modeme giden kart, tahminden iyidir.
        let guess = cards.first().filter(|card| card.rank >= 0);
        let home = (work.modem.as_ref().map(|modem| modem.local)).or(guess.map(|c| c.address));
        self.seen().home = home;
    }

    fn lose(&self, work: &mut Work) {
        work.modem = None;
        self.seen().internet = None;
    }

    /// Modemi bulur ya da duruyorsa dış adresini yeniler. `Some(true)`: modem de ortak adreste.
    async fn meet(&self, work: &mut Work) -> Option<bool> {
        if let Some(modem) = &work.modem {
            match self.igd.outside(modem).await {
                Ok(outside) => return Some(self.remember(outside)),
                // Yeniden başlamış, adresi değişmiş olabilir.
                Err(_) => self.lose(work),
            }
        }
        let read = self.net.cards;
        let cards = tokio::task::spawn_blocking(read).await.unwrap_or_default();
        let found = self.igd.find(&cards, self.net.search, self.net.wait).await;
        let mut best: Option<(u8, Modem, Option<Ipv4Addr>)> = None;
        for modem in found {
            let Ok(outside) = self.igd.outside(&modem).await else {
                continue;
            };
            // Birden çok modem varsa internete doğrudan bağlı olan işe yarar.
            let rank = match outside {
                Some(address) if !igd::behind_another(address) => 2,
                None => 1,
                Some(_) => 0,
            };
            if best.as_ref().is_none_or(|(old, ..)| rank > *old) {
                best = Some((rank, modem, outside));
            }
        }
        let (_, modem, outside) = best?;
        self.seen().home = Some(modem.local);
        work.modem = Some(modem);
        Some(self.remember(outside))
    }

    fn remember(&self, outside: Option<Ipv4Addr>) -> bool {
        let shared = outside.is_some_and(igd::behind_another);
        self.seen().internet = outside.filter(|_| !shared);
        shared
    }

    /// Kapıyı açar ya da açık olduğunu denetler.
    async fn open(&self, work: &mut Work, doors: &[Door]) -> Gate {
        let mut gate = self.try_open(work, doors).await;
        if gate == Gate::NoAnswer && work.modem.is_some() {
            // Modem az önce yanıt veriyordu; bir kez baştan aranır.
            self.lose(work);
            gate = self.try_open(work, doors).await;
        }
        if gate == Gate::NoAnswer {
            self.lose(work);
        }
        // Rust'ın iki portundan yalnız biri açık kalmasın.
        if matches!(gate, Gate::Refused { .. } | Gate::Shared) {
            for door in doors {
                self.close(work, *door).await;
            }
        }
        gate
    }

    async fn try_open(&self, work: &mut Work, doors: &[Door]) -> Gate {
        match self.meet(work).await {
            None => return Gate::NoAnswer,
            Some(true) => return Gate::Shared,
            Some(false) => {}
        }
        let (Some(modem), Some(book)) = (&work.modem, &mut work.book) else {
            return Gate::NoAnswer;
        };
        for door in doors {
            match self.open_one(modem, book, *door).await {
                Ok(()) => {}
                Err(gate) => return gate,
            }
        }
        Gate::Open
    }

    async fn open_one(&self, modem: &Modem, book: &mut Book, door: Door) -> Result<(), Gate> {
        let lost = |fault| match fault {
            Fault::Lost => Gate::NoAnswer,
            Fault::Code(code) => why(code, door.port),
        };
        let rule = self.igd.rule(modem, door.port, door.tcp).await;
        let rule = rule.map_err(lost)?;
        if let Some(rule) = rule {
            match owner(&rule, door, modem.local, book) {
                Owner::User => return Ok(()),
                Owner::Other => {
                    return Err(refused(format!(
                        "{} portu modemde başka bir cihaza ya da kurala ayrılmış. Orada başka bir \
                         sunucu varsa bu sunucuya başka port verin.",
                        door.port
                    )));
                }
                Owner::Us => {
                    // Kira yarılandıysa yenilenir; süresizse durması yeter.
                    let entry = book.doors.iter().find(|entry| entry.door == door);
                    let half = u64::from(LEASE) * 500;
                    let fresh = entry.is_some_and(|entry| {
                        entry.client == modem.local
                            && entry.until_ms.is_none_or(|until| until > now_ms() + half)
                    });
                    let right = rule.client == modem.local.to_string()
                        && rule.port == door.port
                        && rule.enabled;
                    if fresh && right {
                        return Ok(());
                    }
                    if !right {
                        // Bilgisayarın adresi değişmiş; modem eskisinin üstüne yazmaz.
                        let removed = self.igd.remove(modem, door.port, door.tcp).await;
                        removed.map_err(lost)?;
                    }
                }
            }
        }
        // Önce deftere: tam bu sırada çökersek kapı sahipsiz kalmasın.
        let write = |book: &mut Book, until_ms| {
            book.doors.retain(|entry| entry.door != door);
            book.doors.push(Entry {
                door,
                client: modem.local,
                until_ms,
            });
            self.save(book);
        };
        write(book, None);
        let label = format!("SliceGame {}", book.mark);
        let until = now_ms() + u64::from(LEASE) * 1000;
        let mut leased = true;
        let mut done = (self.igd)
            .add(modem, door.port, door.tcp, &label, LEASE)
            .await;
        // 725: yalnız süresiz. Bazıları bunu 402 ya da 501 ile söyler.
        if let Err(Fault::Code(725 | 402 | 501)) = done {
            leased = false;
            done = self.igd.add(modem, door.port, door.tcp, &label, 0).await;
        }
        if let Err(fault) = done {
            if fault != Fault::Lost {
                book.doors.retain(|entry| entry.door != door);
                self.save(book);
            }
            return Err(lost(fault));
        }
        // Modem "oldu" deyip yapmamış olabilir.
        match self.igd.rule(modem, door.port, door.tcp).await {
            Ok(Some(rule)) if rule.client == modem.local.to_string() => {}
            Ok(_) => {
                book.doors.retain(|entry| entry.door != door);
                self.save(book);
                return Err(refused(
                    "Modem portu açtığını söyledi ama kurallarında görünmüyor. Portu modem \
                     ayarından elle açın.",
                ));
            }
            Err(fault) => return Err(lost(fault)),
        }
        if leased {
            write(book, Some(until));
        }
        Ok(())
    }

    /// Yalnız bizim açtığımızı kapatır. Emin olunamazsa defterde kalır, sonra yeniden denenir.
    async fn close(&self, work: &mut Work, door: Door) {
        let (Some(modem), Some(book)) = (&work.modem, &mut work.book) else {
            return;
        };
        if !book.doors.iter().any(|entry| entry.door == door) {
            return;
        }
        let gone = match self.igd.rule(modem, door.port, door.tcp).await {
            Ok(Some(rule)) if owner(&rule, door, modem.local, book) == Owner::Us => {
                self.igd.remove(modem, door.port, door.tcp).await.is_ok()
            }
            Ok(_) => true,
            Err(_) => false,
        };
        if gone {
            book.doors.retain(|entry| entry.door != door);
            self.save(book);
        }
    }

    /// Önceki çalışmadan ya da ulaşılamayan modemden kalanlar.
    async fn sweep(&self, work: &mut Work) {
        let Some(book) = &mut work.book else { return };
        let before = book.doors.len();
        // Süresi dolanı modem kapatmıştır.
        (book.doors).retain(|entry| entry.until_ms.is_none_or(|until| until > now_ms()));
        if book.doors.len() != before {
            self.save(book);
        }
        let held = |door: &Door| work.held.values().any(|held| held.doors.contains(door));
        let left: Vec<Door> = book.doors.iter().map(|entry| entry.door).collect();
        let left: Vec<Door> = left.into_iter().filter(|door| !held(door)).collect();
        if left.is_empty() || work.leftovers.is_some_and(|at| at > Instant::now()) {
            return;
        }
        work.leftovers = Some(Instant::now() + self.net.check);
        if self.meet(work).await.is_none() {
            // O modem artık hiç olmayabilir; ağ boşuna aranıp durmasın.
            work.leftovers = Some(Instant::now() + self.net.check * 12);
            return;
        }
        for door in left {
            self.close(work, door).await;
        }
    }
}

impl Service {
    fn gates(&self) -> &Gates {
        &self.0.gates
    }

    /// Kapıları sunucuların durumuna uydurur; süreli olanları yeniler.
    pub async fn keep_gates(self) {
        loop {
            self.tend_gates(false).await;
            let wake = self.gates().wake.notified();
            let _ = tokio::time::timeout(Duration::from_millis(500), wake).await;
        }
    }

    async fn tend_gates(&self, leaving: bool) {
        let gates = self.gates();
        let mut work = gates.work.lock().await;
        let work = &mut *work;
        if work.book.is_none() {
            let text = fs::read(&gates.file).ok();
            let mut book: Book = text
                .and_then(|text| serde_json::from_slice(&text).ok())
                .unwrap_or_default();
            if book.mark.is_empty() {
                // İmza olmadan başkasınınkini ayıramayız.
                let Ok(mark) = files::random_hex(4) else {
                    return;
                };
                book.mark = mark;
            }
            work.book = Some(book);
        }
        gates.look_around(work).await;
        let all = self.all();
        let wants = all.iter().flat_map(|one| [Some(want(one)), want_plus(one)]);
        let wants: Vec<Want> = wants.flatten().collect();

        // Önce kapanacaklar.
        let stays = |key: &Key, held: &Held| {
            let same = |want: &Want| want.key() == *key && want.open() && want.doors == held.doors;
            !leaving && wants.iter().any(same)
        };
        let ended: Vec<Key> = (work.held.iter())
            .filter(|(key, held)| !stays(key, held))
            .map(|(key, _)| key.clone())
            .collect();
        for id in ended {
            gates.seen().gates.remove(&id);
            if let Some(held) = work.held.remove(&id) {
                for door in held.doors {
                    gates.close(work, door).await;
                }
            }
        }
        if leaving {
            return;
        }
        for id in std::mem::take(&mut gates.seen().again) {
            for (_, held) in work.held.iter_mut().filter(|(key, _)| key.0 == id) {
                held.next = Instant::now();
            }
        }
        gates.sweep(work).await;
        self.tell_reach(work, &wants);
        for want in wants.iter().filter(|want| want.open()) {
            let due = work
                .held
                .get(&want.key())
                .is_none_or(|held| held.next <= Instant::now());
            if !due {
                continue;
            }
            let gate = gates.open(work, &want.doors).await;
            let check = gates.net.check;
            let next = if gate == Gate::NoAnswer {
                check / 5
            } else {
                check
            };
            work.held.insert(
                want.key(),
                Held {
                    doors: want.doors.clone(),
                    next: Instant::now() + next,
                },
            );
            let old = gates.seen().gates.insert(want.key(), gate.clone());
            if want.plus
                && gate == Gate::Open
                && old != Some(Gate::Open)
                && let Ok(instance) = self.instance(&want.id)
            {
                self.try_companion_again(&instance);
            }
            self.tell_reach(work, &wants);
        }
    }

    /// Kapı istenmiş sunucuların değişen durumunu duyurur; kapatılınca bir kez daha.
    fn tell_reach(&self, work: &mut Work, wants: &[Want]) {
        work.told
            .retain(|id, _| wants.iter().any(|want| want.id == *id));
        for want in wants.iter().filter(|want| !want.plus) {
            let plus = wants.iter().find(|plus| plus.plus && plus.id == want.id);
            let reach = self.gates().reach(want, plus);
            let told = work.told.get(&want.id);
            let quiet = !want.on && plus.is_none();
            if told == Some(&reach) || told.is_none() && quiet {
                continue;
            }
            self.publish(Event::Reach {
                server: want.id.clone(),
                reach: reach.clone(),
            });
            if !quiet {
                work.told.insert(want.id.clone(), reach);
            } else {
                work.told.remove(&want.id);
            }
        }
    }

    /// Servis kapanırken.
    pub(crate) async fn close_gates(&self) {
        let _ = tokio::time::timeout(GOODBYE, self.tend_gates(true)).await;
    }

    /// Sunucunun adresleri ve kapı isteği.
    pub(crate) async fn gate_answer(&self, ask: &Ask) -> Result<Reply> {
        match ask {
            Ask::Reach { server, ask_router } => {
                let instance = self.instance(server)?;
                let gates = self.gates();
                {
                    // Bekleyen modem işi, yalnız ev adresini soranı oyalamasın.
                    let work = if *ask_router {
                        Some(gates.work.lock().await)
                    } else {
                        gates.work.try_lock().ok()
                    };
                    if let Some(mut work) = work {
                        gates.look_around(&mut work).await;
                        if *ask_router {
                            gates.meet(&mut work).await;
                        }
                    }
                }
                Ok(Reply::Reach {
                    reach: gates.reach(&want(&instance), want_plus(&instance).as_ref()),
                })
            }
            Ask::OpenGate { server, on } => {
                let instance = self.instance(server)?;
                {
                    let mut data = instance.lock();
                    let mut record = data.record.clone();
                    record.gate = *on;
                    instance.save(&record)?;
                    data.record = record;
                }
                if *on {
                    self.gates().seen().again.push(server.clone());
                }
                self.gates().wake.notify_one();
                Ok(Reply::Done)
            }
            _ => Err("Bu istek karşılanamadı.".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_our_own_rule_is_ours() {
        let door = Door {
            port: 25565,
            tcp: true,
        };
        let local = Ipv4Addr::new(192, 168, 1, 20);
        let old = Ipv4Addr::new(192, 168, 1, 9);
        let mut book = Book {
            mark: "aabbccdd".into(),
            doors: Vec::new(),
        };
        let rule = |client: Ipv4Addr, label: &str| Rule {
            client: client.to_string(),
            port: 25565,
            enabled: true,
            label: label.into(),
        };
        let ask = |rule: Rule, book: &Book| owner(&rule, door, local, book);
        assert_eq!(ask(rule(local, "SliceGame aabbccdd"), &book), Owner::Us);
        // Adresimiz değişmiş olsa da bizim.
        assert_eq!(ask(rule(old, "SliceGame aabbccdd"), &book), Owner::Us);
        // Evdeki başka SliceGame.
        assert_eq!(ask(rule(old, "SliceGame 11223344"), &book), Owner::Other);
        assert_eq!(ask(rule(local, "elle"), &book), Owner::User);
        assert_eq!(ask(rule(old, "elle"), &book), Owner::Other);
        let off = Rule {
            enabled: false,
            ..rule(local, "elle")
        };
        assert_eq!(ask(off, &book), Owner::Other);
        // Modem adı değiştirmişse defter söyler.
        book.doors.push(Entry {
            door,
            client: old,
            until_ms: None,
        });
        assert_eq!(ask(rule(old, "UPnP"), &book), Owner::Us);
        assert_eq!(ask(rule(old, "SliceGame 11223344"), &book), Owner::Other);
    }
}
