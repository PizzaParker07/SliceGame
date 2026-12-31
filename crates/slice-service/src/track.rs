//! Oyuncu bilgisi ve TPS: sunucuya konsoldan sorar, yanıtları ayıklar.
//!
//! Sunucu komutları sırayla yürütür, yanıtlar da aynı sırayla gelir. Yine de her
//! yanıtın kime ve neye ait olduğu içeriğinden doğrulanır; doğrulanamayan atılır.

use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    time::{Duration, Instant},
};

use slice_proto::{GameMode, Item, LineKind, Player, Position, Software, World};
use tokio::sync::oneshot;

use crate::{
    agent::Agent,
    console::valid_name,
    oldest,
    snbt::{self, Value},
    software::numbers,
};

/// Kullanıcı komut yazınca bu kadar süre soru sormayız; çıktısı bizimkiyle karışmasın.
const QUIET: Duration = Duration::from_secs(1);
/// Komutlar ne kadar sık gelirse gelsin en geç bu kadar sonra yine sorulur.
const STARVED: Duration = Duration::from_secs(6);
const FAST: Duration = Duration::from_secs(2);
/// Açlık, seviye, oyun kipi. Kip değişimini konsol hemen söyler; bu yalnızca kaçanlar için.
const PART: Duration = Duration::from_secs(10);
/// Tam döküm bilinen tarifler yüzünden onlarca KB olabilir ve sunucunun günlük dosyasına da
/// yazılır. Oyuncu girince bir kez, sonra seyrek sorulur.
const FULL: Duration = Duration::from_secs(60);
/// Bu kadar yeni çanta yeniden sorulmaz.
const BAG: Duration = Duration::from_millis(700);
/// Yavaş sunucuya sorular bu kat seyrekleşir.
const SLOW: u32 = 3;
const SLOW_TPS: f32 = 15.0;
const TPS: Duration = Duration::from_secs(5);
/// Haritaya bakılırken dünyanın diske yazdırılma aralığı. Gerekçesi README'de.
const SAVE: Duration = Duration::from_secs(120);
/// 3B'ye ya da yakından haritaya bakılırken en sık; kayıt uzun sürüyorsa seyrekleşir.
const QUICK_SAVE: Duration = Duration::from_secs(1);
/// Kayıtlar ana iş parçacığının en çok yirmide birini alsın.
const SAVE_SHARE: u32 = 20;
/// Bunun altında sunucu yorulmaya başlamıştır: hızlı kayıt üç kat seyrekleşir.
const FRESH_TPS: f32 = 19.5;
/// Bu kadar yeni kayıt varken yeniden yazdırılmaz.
const SAVED: Duration = Duration::from_secs(10);
/// Sunucu bundan yavaşsa kayıtla daha da yavaşlatma.
const HEALTHY_TPS: f32 = 18.0;
/// Bu kadar sürede gelmeyen yanıttan vazgeçilir.
const GIVE_UP: Duration = Duration::from_secs(60);

const MARK: &str = " has the following entity data: ";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum What {
    World,
    Pos,
    Rotation,
    Health,
    Food,
    Level,
    Progress,
    Mode,
    /// 1.21.5'ten beri zırh ve ikinci el.
    Worn,
    Bag,
    Full,
    Tps,
    Save,
}

struct Pending {
    what: What,
    name: String,
    asked: Instant,
}

struct Tracked {
    player: Player,
    /// Son turda okunan dünya; konum yalnızca onunla birlikte anlamlıdır.
    world: Option<World>,
    fast: Option<Instant>,
    part: Option<Instant>,
    full: Option<Instant>,
    /// Son çanta ve okunduğu an.
    items: Option<(Instant, Vec<Item>)>,
    worn: Option<Value>,
}

type Waiter = (String, oneshot::Sender<Option<Vec<Item>>>);

#[derive(Default)]
pub struct Tracker {
    players: BTreeMap<String, Tracked>,
    uuids: HashMap<String, String>,
    old: bool,
    /// Zırh çantada değil, `equipment` altında.
    worn_apart: bool,
    pending: VecDeque<Pending>,
    waiters: Vec<Waiter>,
    quiet_until: Option<Instant>,
    /// Son soru. Art arda komut yazılırken bilgiler tamamen donmasın diye tutulur.
    asked_last: Option<Instant>,
    asked_tps: Option<Instant>,
    /// `None`: henüz bilinmiyor. Komut yoksa bir daha sorulmaz.
    has_tps: Option<bool>,
    /// `None`: Paper'ın `tps` komutu.
    tps_command: Option<&'static str>,
    error_tail: bool,
    asked_save: Option<Instant>,
    /// Son `save-all` komuttan yanıta kadar ne kadar sürdü.
    save_took: Duration,
    /// Bu sefer sık yazdırılabilir. Soruları soran, bakılan yere ve yetkililere göre belirler.
    pub quick_save: bool,
    /// Dünyanın hemen yazılmasını bekleyenler.
    save_waiters: Vec<oneshot::Sender<()>>,
    saved: Option<Instant>,
    /// Biri `save-off` yazdı; büyük olasılıkla yedek alıyor.
    saving_off: bool,
    pub tps: Option<f32>,
    /// Arayüz kapalıyken TPS'in sorulma aralığı; geçmiş ve uyarılar içindir.
    pub slow_tps: Duration,
    /// Konum oyunun içinden geliyor, konsoldan sorulmaz.
    live: bool,
    followed: Option<Instant>,
    /// Oyuncu listesi son `take_changed` çağrısından beri değişti.
    changed: bool,
}

impl Tracker {
    /// `version` bilinmiyorsa yeni sayılır.
    pub fn new(software: Software, version: Option<&str>) -> Self {
        // Oyuncunun verisini soracak komut 1.13'te geldi.
        let old = oldest::is_old(version);
        Self {
            old,
            worn_apart: version.and_then(numbers).is_none_or(|v| v >= [1, 21, 5]),
            tps_command: match software {
                Software::Paper | Software::Facepunch => None,
                Software::Forge => Some("forge tps"),
                Software::NeoForge => Some("neoforge tps"),
                // 1.20.3'ten beri; eskilerde komut yoktur ve TPS bilinmez.
                Software::Vanilla | Software::Fabric => Some("tick query"),
            },
            // Olmayan komutu sorma: "Unknown command" yanıtı başka sorununkiyle karışabilir.
            has_tps: (old && matches!(software, Software::Vanilla | Software::Fabric))
                .then_some(false),
            slow_tps: Duration::from_secs(60),
            ..Self::default()
        }
    }

    /// Sırada TPS sorusu varsa yazıldığı an.
    pub fn tps_asked(&self) -> Option<Instant> {
        let first = self.pending.front().filter(|p| p.what == What::Tps)?;
        Some(first.asked)
    }

    pub fn uuid(&mut self, name: &str, uuid: &str) {
        // Giremeyen oyuncuların kayıtları birikmesin.
        if self.uuids.len() > 256 {
            self.uuids.clear();
        }
        self.uuids.insert(name.into(), uuid.into());
    }

    pub fn joined(&mut self, name: &str, now_ms: u64) {
        let player = Player {
            yaw: None,
            uuid: self.uuids.remove(name),
            name: name.into(),
            position: None,
            health: None,
            food: None,
            water: None,
            level: None,
            progress: None,
            mode: None,
            joined_ms: now_ms,
            ping: None,
        };
        let tracked = Tracked {
            player,
            world: None,
            fast: None,
            part: None,
            full: None,
            items: None,
            worn: None,
        };
        self.players.insert(name.into(), tracked);
        self.changed = true;
    }

    /// Konsol kipin değiştiğini söyledi; sıradaki soruyu bekleme.
    pub fn set_mode(&mut self, name: &str, mode: GameMode) {
        let same = |known: &&String| known.eq_ignore_ascii_case(name);
        let Some(name) = self.players.keys().find(same).cloned() else {
            return;
        };
        if let Some(tracked) = self.players.get_mut(&name)
            && tracked.player.mode != Some(mode)
        {
            tracked.player.mode = Some(mode);
            self.changed = true;
        }
    }

    /// Çantasını bekleyen var ve sorulabilir.
    pub fn bag_wanted(&self) -> bool {
        self.pending.is_empty() && !self.waiters.is_empty()
    }

    pub fn left(&mut self, name: &str) {
        self.changed |= self.players.remove(name).is_some();
        // Gönderen düşünce bekleyen `None` almış gibi olur.
        self.waiters.retain(|(waiting, _)| waiting != name);
    }

    pub fn players(&self) -> Vec<Player> {
        self.players.values().map(|t| t.player.clone()).collect()
    }

    pub fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    pub fn user_typed(&mut self, now: Instant) {
        self.quiet_until = Some(now + QUIET);
    }

    /// Envanteri taze okur. Oyuncu yoksa gönderen hemen düşer.
    pub fn want_inventory(&mut self, name: String, reply: oneshot::Sender<Option<Vec<Item>>>) {
        // Soracak komut yoksa gönderen düşer, soran `None` almış gibi olur.
        let Some(tracked) = self.players.get(&name).filter(|_| !self.old) else {
            return;
        };
        match &tracked.items {
            Some((at, items)) if at.elapsed() < BAG => {
                let _ = reply.send(Some(items.clone()));
            }
            _ => self.waiters.push((name, reply)),
        }
    }

    /// Konsoldan bir yere eşya kondu: son okunan çantalar eskidi.
    pub fn forget_bags(&mut self) {
        self.players
            .values_mut()
            .for_each(|tracked| tracked.items = None);
    }

    /// Az önce yazıldıysa ya da kayıt kapalıysa bekletmez.
    /// `fresh`: az önceki kayıt yetmez.
    pub fn want_save(&mut self, reply: oneshot::Sender<()>, fresh: bool, now: Instant) {
        let recent = !fresh && self.saved.is_some_and(|at| now.duration_since(at) < SAVED);
        if recent || self.saving_off {
            let _ = reply.send(());
        } else {
            self.save_waiters.push(reply);
        }
    }

    fn save_ended(&mut self, now: Instant) {
        self.saved = Some(now);
        self.save_took = self
            .asked_save
            .map_or(Duration::ZERO, |at| now.duration_since(at));
        for reply in self.save_waiters.drain(..) {
            let _ = reply.send(());
        }
    }

    /// Yedek alınırken (`save-off`) dünyaya yazdırmamak için.
    pub fn saving(&mut self, text: &str, kind: LineKind) {
        if kind == LineKind::Info {
            self.saving_off = !crate::hold::saving(text).unwrap_or(!self.saving_off);
        }
    }

    pub fn is_saving_off(&self) -> bool {
        self.saving_off
    }

    /// Sık kaydın zamanı geldi mi? Dosyaya bakmadan önce sorulur.
    pub fn quick_save_due(&self, now: Instant) -> bool {
        let every = quick_save_every(self.save_took, self.tps);
        let due = self
            .asked_save
            .is_none_or(|at| now.duration_since(at) >= every);
        let healthy = self.tps.is_none_or(|tps| tps >= HEALTHY_TPS);
        due && healthy && !self.old && !self.saving_off && !self.players.is_empty()
    }

    /// Kayıt konsoldan değil yönetim protokolüyle isteniyor. Önceki isteğin anını döner.
    pub fn quiet_save_began(&mut self, now: Instant) -> Option<Instant> {
        self.asked_save.replace(now)
    }

    pub fn quiet_save_ended(&mut self, took: Duration, now: Instant) {
        self.saved = Some(now);
        self.save_took = took;
    }

    pub fn quiet_save_failed(&mut self, before: Option<Instant>) {
        self.asked_save = before;
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.players.keys().map(String::as_str)
    }

    /// Zamanı gelen soruların komutları. `watched`: açık bir arayüz var, `map`: haritaya
    /// da bakılıyor.
    pub fn questions(&mut self, now: Instant, watched: bool, map: bool) -> Vec<String> {
        self.waiters.retain(|(_, reply)| !reply.is_closed());
        if (self.pending.front()).is_some_and(|p| now.duration_since(p.asked) > GIVE_UP) {
            self.pending.clear();
        }
        // Takılan sunucuya soru yığma, kullanıcının komutunun önüne de geçme.
        let starved = (self.asked_last).is_some_and(|t| now.duration_since(t) > STARVED);
        let quiet = self.quiet_until.is_some_and(|until| now < until) && !starved;
        if !self.pending.is_empty() || quiet {
            return Vec::new();
        }
        let due =
            |last: Option<Instant>, every| last.is_none_or(|t| now.duration_since(t) >= every);
        let slow = self.tps.is_some_and(|tps| tps < SLOW_TPS);
        let calm = |every: Duration| if slow { every * SLOW } else { every };
        let mut commands = Vec::new();
        let mut ask = |what, name: &str, command: String| {
            self.pending.push_back(Pending {
                what,
                name: name.into(),
                asked: now,
            });
            commands.push(command);
        };
        for (name, tracked) in self.players.iter_mut().filter(|_| !self.old) {
            debug_assert!(valid_name(name));
            let wanted = self.waiters.iter().any(|(waiting, _)| waiting == name);
            let get = |path: &str| format!("data get entity {name}{path}");
            let since = tracked.items.as_ref().map(|(at, _)| *at);
            if (watched || wanted) && due(tracked.full, calm(FULL)) {
                tracked.full = Some(now);
                tracked.part = Some(now);
                tracked.fast = Some(now);
                ask(What::Full, name, get(""));
                continue;
            }
            if wanted && (!slow || due(since, FAST)) {
                ask(What::Mode, name, get(" playerGameType"));
                if self.worn_apart {
                    tracked.worn = None;
                    ask(What::Worn, name, get(" equipment"));
                }
                ask(What::Bag, name, get(" Inventory"));
            }
            if watched && due(tracked.fast, calm(FAST)) {
                tracked.fast = Some(now);
                if !self.live {
                    tracked.world = None;
                    ask(What::World, name, get(" Dimension"));
                    ask(What::Pos, name, get(" Pos"));
                    ask(What::Rotation, name, get(" Rotation"));
                }
                ask(What::Health, name, get(" Health"));
            }
            if watched && due(tracked.part, calm(PART)) {
                tracked.part = Some(now);
                ask(What::Food, name, get(" foodLevel"));
                ask(What::Level, name, get(" XpLevel"));
                ask(What::Progress, name, get(" XpP"));
                ask(What::Mode, name, get(" playerGameType"));
            }
        }
        let every = if watched { TPS } else { self.slow_tps };
        if self.has_tps != Some(false) && due(self.asked_tps, every) {
            self.asked_tps = Some(now);
            ask(What::Tps, "", self.tps_command.unwrap_or("tps").into());
        }
        // Oyuncu yokken dünya pek değişmez; oyunun kendi kaydı yeter.
        let healthy = self.tps.is_none_or(|tps| tps >= HEALTHY_TPS);
        let useful = map && healthy && !self.saving_off && !self.players.is_empty();
        self.save_waiters.retain(|reply| !reply.is_closed());
        let wanted = !self.save_waiters.is_empty() && !self.saving_off;
        let every = if self.quick_save {
            quick_save_every(self.save_took, self.tps)
        } else {
            SAVE
        };
        if wanted || useful && due(self.asked_save, every) {
            self.asked_save = Some(now);
            ask(What::Save, "", "save-all".into());
        }
        if !commands.is_empty() || self.asked_last.is_none() {
            self.asked_last = Some(now);
        }
        commands
    }

    /// Canlı gelen konumları listeye işler. Her adım `Event::Moves` ile zaten duyuruldu; liste iki
    /// saniyede bir yenilenir.
    pub fn follow(&mut self, agent: &Agent, now: Instant) {
        self.live = agent.tells_places();
        if !self.live
            || self
                .followed
                .is_some_and(|at| now.duration_since(at) < FAST)
        {
            return;
        }
        self.followed = Some(now);
        for (name, tracked) in &mut self.players {
            if let Some((at, yaw)) = agent.place(name) {
                let new = Some(at);
                self.changed |= tracked.player.position != new;
                tracked.player.position = new;
                tracked.player.yaw = yaw;
            }
        }
    }

    /// Satır bizim sorumuzun yanıtıysa `true`: kullanıcıya gösterilmez.
    pub fn swallow(&mut self, text: &str, now: Instant) -> bool {
        // Bilinmeyen komut iki satırdır: açıklama ve `tps<--[HERE]`.
        if std::mem::take(&mut self.error_tail) && text.ends_with("<--[HERE]") {
            return true;
        }
        if self.pending.is_empty() {
            return false;
        }
        let user_may_expect = self.quiet_until.is_some_and(|until| now < until);
        if let Some((who, data)) = text.split_once(MARK) {
            let known = self.entity_reply(who, data);
            return known || !user_may_expect;
        }
        if text == "No entity was found" || text.starts_with("Found no elements matching ") {
            if let Some(at) = self
                .pending
                .iter()
                .position(|p| !matches!(p.what, What::Tps | What::Save))
            {
                let lost = self.pending.remove(at);
                // Üstünde bir şey olmayanın `equipment`'ı da yoktur; sıra çantadadır.
                if let Some(Pending {
                    what: What::Full | What::Bag,
                    name,
                    ..
                }) = lost
                {
                    self.waiters.retain(|(waiting, _)| *waiting != name);
                }
                return true;
            }
            return false;
        }
        if let Some(at) = self.pending.iter().position(|p| p.what == What::Save) {
            if text.starts_with("Saving the game") {
                return true;
            }
            if text == "Saved the game" {
                self.pending.drain(..=at);
                self.save_ended(now);
                return true;
            }
            if text.starts_with("Unable to save the game") {
                self.pending.drain(..=at);
                self.save_ended(now);
                return false; // Bunu kullanıcı bilmeli.
            }
        }
        let Some(at) = self.pending.iter().position(|p| p.what == What::Tps) else {
            return false;
        };
        let (part, value) = tps_part(text);
        if part != Part::Other {
            self.has_tps = Some(true);
            self.tps = value.or(self.tps);
            if part == Part::Last {
                self.pending.drain(..=at);
            }
            return true;
        }
        if at == 0 && text.starts_with("Unknown ") && text.contains("command") {
            self.pending.pop_front();
            self.has_tps = Some(false);
            self.error_tail = true;
            return true;
        }
        false
    }

    fn entity_reply(&mut self, who: &str, data: &str) -> bool {
        let Some(value) = snbt::parse(data) else {
            return false;
        };
        // Görünen ada takım eki gelebilir: "[VIP] Ali"
        let is_named = |name: &str| {
            who.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .any(|word| word == name)
        };
        let Some(at) = (self.pending.iter()).position(|p| p.what.fits(&value) && is_named(&p.name))
        else {
            return false;
        };
        // Sıra korunduğu için öncekilerin yanıtı artık gelmez.
        let Some(Pending { what, name, .. }) = self.pending.drain(..=at).next_back() else {
            return false;
        };
        let Some(tracked) = self.players.get_mut(&name) else {
            return true; // Sorudan sonra çıkmış.
        };
        let before = tracked.player.clone();
        let mut answered = None;
        match what {
            What::World => tracked.world = world(&value),
            What::Pos => tracked.player.position = position(tracked.world, &value),
            What::Health => tracked.player.health = value.number().map(|n| n as f32),
            What::Rotation => tracked.player.yaw = yaw(&value),
            What::Food => tracked.player.food = unsigned(&value),
            What::Level => tracked.player.level = unsigned(&value),
            What::Progress => tracked.player.progress = value.number().map(|n| n as f32),
            What::Mode => tracked.player.mode = mode(&value).or(tracked.player.mode),
            What::Worn => tracked.worn = Some(value),
            What::Bag => {
                let items = inventory(Some(&value), tracked.worn.as_ref());
                answered = Some(items);
            }
            What::Full => {
                fill(&mut tracked.player, &value);
                answered = Some(inventory(value.get("Inventory"), value.get("equipment")));
            }
            What::Tps | What::Save => {}
        }
        self.changed |= tracked.player != before;
        if let Some(items) = answered {
            tracked.items = items.clone().map(|items| (Instant::now(), items));
            let (theirs, others): (Vec<_>, Vec<_>) = std::mem::take(&mut self.waiters)
                .into_iter()
                .partition(|(waiting, _)| *waiting == name);
            self.waiters = others;
            for (_, reply) in theirs {
                let _ = reply.send(items.clone());
            }
        }
        true
    }
}

impl What {
    /// Yanıt neyin sorulduğunu söylemez; türü tutmayan soruya ait değildir.
    fn fits(self, value: &Value) -> bool {
        let numbers = |list: &[Value]| list.iter().filter(|v| v.number().is_some()).count();
        match (self, value) {
            (Self::World, Value::Text(_)) => true,
            (Self::Pos, Value::List(list)) => list.len() == 3 && numbers(list) == 3,
            (Self::Rotation, Value::List(list)) => list.len() == 2 && numbers(list) == 2,
            (Self::Bag, Value::List(list)) => numbers(list) == 0,
            (Self::Full, Value::Map(_)) => value.get("Pos").is_some(),
            (Self::Worn, Value::Map(_)) => value.get("Pos").is_none(),
            (
                Self::Health | Self::Food | Self::Level | Self::Progress | Self::Mode,
                Value::Number(_),
            ) => true,
            _ => false,
        }
    }
}

fn unsigned(value: &Value) -> Option<u32> {
    value.int()?.try_into().ok()
}

/// Oyun açıyı sarmadan yazabilir: -540 ile 180 aynı yöndür.
fn yaw(rotation: &Value) -> Option<f32> {
    let angle = rotation.list()?.first()?.number()? as f32;
    angle.is_finite().then(|| angle.rem_euclid(360.0))
}

fn mode(value: &Value) -> Option<GameMode> {
    match value.int()? {
        0 => Some(GameMode::Survival),
        1 => Some(GameMode::Creative),
        2 => Some(GameMode::Adventure),
        3 => Some(GameMode::Spectator),
        _ => None,
    }
}

fn quick_save_every(took: Duration, tps: Option<f32>) -> Duration {
    let every = QUICK_SAVE.max(took * SAVE_SHARE);
    let tired = tps.is_some_and(|tps| tps < FRESH_TPS);
    (every * if tired { 3 } else { 1 }).min(SAVE)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Other,
    /// Yanıtın devamı var.
    More,
    Last,
}

/// TPS yanıtının bir satırı ve içindeki değer. Forge boyutları tek tek yazar, toplam sondadır.
fn tps_part(text: &str) -> (Part, Option<f32>) {
    let number = |text: &str| {
        let value: f32 = text.trim().replace(',', ".").parse().ok()?;
        (value.is_finite() && value >= 0.0).then_some(value)
    };
    if text.starts_with("TPS from last ") {
        return (Part::Last, tps(text));
    }
    // Forge: `Overall: Mean tick time: 0.523 ms. Mean TPS: 20.000`
    if let Some((_, value)) = text.split_once(" ms. Mean TPS: ") {
        let last = text.starts_with("Overall");
        return if last {
            (Part::Last, number(value))
        } else {
            (Part::More, None)
        };
    }
    // NeoForge: `Overall: 20.000 TPS (0.532 ms/tick)`
    if text.ends_with(" ms/tick)")
        && let Some((start, _)) = text.split_once(" TPS (")
    {
        return match start.strip_prefix("Overall: ") {
            Some(value) => (Part::Last, number(value)),
            None => (Part::More, None),
        };
    }
    // `tick query`: ortalama tick süresinden hesaplanır.
    if let Some(rest) = text.strip_prefix("Average time per tick: ") {
        let time = rest.split_once("ms").and_then(|(time, _)| number(time));
        let target = rest
            .split_once("(Target: ")
            .and_then(|(_, t)| number(t.split("ms").next()?));
        let slowest = target.unwrap_or(50.0).max(1.0);
        return (Part::More, time.map(|time| 1000.0 / time.max(slowest)));
    }
    if text.starts_with("Percentiles: P50: ") {
        return (Part::Last, None);
    }
    let status = text.starts_with("The game is ") || text.starts_with("Target tick rate: ");
    (if status { Part::More } else { Part::Other }, None)
}

/// `TPS from last 1m, 5m, 15m: *20.0, 19.9, 20.0` → son bir dakika
fn tps(text: &str) -> Option<f32> {
    let first = text.split_once(": ")?.1.split(", ").next()?;
    let value: f32 = first.trim().trim_start_matches('*').parse().ok()?;
    value.is_finite().then_some(value)
}

/// Eklentilerin açtığı başka dünyalar sözleşmede yok; bilinmiyor sayılır.
fn world(value: &Value) -> Option<World> {
    match value.text()? {
        "minecraft:overworld" => Some(World::Overworld),
        "minecraft:the_nether" => Some(World::Nether),
        "minecraft:the_end" => Some(World::End),
        _ => None,
    }
}

fn position(world: Option<World>, pos: &Value) -> Option<Position> {
    let [x, y, z] = pos.list()? else { return None };
    Some(Position {
        world: world?,
        x: x.number()?,
        y: y.number()?,
        z: z.number()?,
    })
}

fn fill(player: &mut Player, data: &Value) {
    let whole = |key| data.get(key).and_then(unsigned);
    let float = |key| Some(data.get(key)?.number()? as f32);
    player.position = data
        .get("Pos")
        .and_then(|pos| position(data.get("Dimension").and_then(world), pos));
    player.health = float("Health");
    player.food = whole("foodLevel");
    player.level = whole("XpLevel");
    player.progress = float("XpP");
    player.mode = data.get("playerGameType").and_then(mode);
    player.yaw = data.get("Rotation").and_then(yaw);
    if player.uuid.is_none() {
        player.uuid = data.get("UUID").and_then(uuid);
    }
}

fn uuid(value: &Value) -> Option<String> {
    let [a, b, c, d] = value.list()? else {
        return None;
    };
    let hex: String = [a, b, c, d]
        .iter()
        .map(|part| part.int().map(|n| format!("{n:08x}")))
        .collect::<Option<_>>()?;
    Some(format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    ))
}

/// Yuva numaraları Minecraft'ın eski düzenindedir: 0..=35 çanta, 100..=103 zırh
/// (ayak, bacak, gövde, baş), -106 ikinci el. 1.21.5'ten beri zırh `equipment` altındadır.
fn inventory(bag: Option<&Value>, worn: Option<&Value>) -> Option<Vec<Item>> {
    let item = |value: &Value, slot: i32| {
        let count = value.get("count").or_else(|| value.get("Count"));
        Some(Item {
            id: value.get("id")?.text()?.to_owned(),
            // Oyunun kendi kuralı: yazılmamış adet 1'dir.
            count: count.map_or(Some(1), |c| c.int()?.try_into().ok())?,
            slot,
        })
    };
    let mut items: Vec<Item> = bag?
        .list()?
        .iter()
        .filter_map(|value| item(value, value.get("Slot")?.int()?))
        .collect();
    if let Some(worn) = worn {
        for (place, slot) in [
            ("feet", 100),
            ("legs", 101),
            ("chest", 102),
            ("head", 103),
            ("offhand", -106),
        ] {
            items.extend(worn.get(place).and_then(|value| item(value, slot)));
        }
    }
    Some(items)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL_REPLY: &str = r#"[VIP] Ali has the following entity data: {UUID: [I; 110787060, 1156138790, -1514210135, 238594805], Pos: [1.5d, 64.0d, -3.25d], Dimension: "minecraft:the_nether", Health: 18.5f, foodLevel: 17, XpLevel: 5, XpP: 0.25f, playerGameType: 1, Inventory: [{Slot: 0b, id: "minecraft:diamond_sword", count: 1, components: {"minecraft:damage": 3}}, {Slot: 9b, id: "minecraft:dirt", Count: 64b}], equipment: {head: {id: "minecraft:iron_helmet", count: 1}, offhand: {id: "minecraft:shield"}}}"#;

    fn with_ali() -> (Tracker, Instant) {
        let mut t = Tracker::new(Software::Paper, None);
        t.joined("Ali", 5);
        (t, Instant::now())
    }

    #[test]
    fn constant_typing_does_not_freeze_the_players() {
        let (mut t, start) = (Tracker::default(), Instant::now());
        t.joined("Ali", 0);
        assert!(!t.questions(start, true, false).is_empty());
        t.pending.clear();
        let asked = (1..=30).filter(|second| {
            let now = start + Duration::from_secs(*second);
            t.user_typed(now);
            let asked = !t.questions(now, true, false).is_empty();
            t.pending.clear();
            asked
        });
        let asked = asked.count();
        assert!((3..=8).contains(&asked), "{asked}");
    }

    #[test]
    fn full_reply_fills_everything() {
        let (mut t, now) = with_ali();
        let (send, mut receive) = oneshot::channel();
        t.want_inventory("Ali".into(), send);
        assert_eq!(
            t.questions(now, true, false),
            ["data get entity Ali", "tps"]
        );
        assert!(t.swallow(FULL_REPLY, now));
        let p = &t.players()[0];
        assert_eq!(
            p.uuid.as_deref(),
            Some("069a79f4-44e9-4726-a5be-fca90e38aaf5")
        );
        let at = p.position.unwrap();
        assert_eq!((at.world, at.x, at.z), (World::Nether, 1.5, -3.25));
        assert_eq!((p.health, p.food, p.level), (Some(18.5), Some(17), Some(5)));
        assert_eq!((p.progress, p.mode), (Some(0.25), Some(GameMode::Creative)));
        let items = receive.try_recv().unwrap().unwrap();
        let slots: Vec<_> = items.iter().map(|i| (i.slot, i.count)).collect();
        assert_eq!(slots, [(0, 1), (9, 64), (103, 1), (-106, 1)]);

        assert!(t.swallow("TPS from last 1m, 5m, 15m: *20.0, 19.5, 20.0", now));
        assert_eq!(t.tps, Some(20.0));
        assert!(
            !t.swallow(FULL_REPLY, now),
            "sormadığımız yanıt kullanıcınındır"
        );
    }

    #[test]
    fn missing_or_strange_values_stay_none() {
        let (mut t, now) = with_ali();
        t.questions(now, true, false);
        let strange = r#"Ali has the following entity data: {Pos: [1.0d], Dimension: "minecraft:ozel", Health: NaNf, foodLevel: -1, playerGameType: 9}"#;
        assert!(t.swallow(strange, now));
        let p = &t.players()[0];
        assert_eq!(
            (p.position, p.health, p.food, p.mode),
            (None, None, None, None)
        );
        assert_eq!(p.uuid, None);
    }

    #[test]
    fn position_needs_the_world_of_the_same_round() {
        let (mut t, now) = with_ali();
        t.questions(now, true, false);
        t.swallow(FULL_REPLY, now);
        t.swallow("TPS from last 1m, 5m, 15m: 20.0, 20.0, 20.0", now);
        let later = now + FAST;
        assert_eq!(t.questions(later, true, false).len(), 4);
        // Dünya yanıtı kayboldu: konum uydurulmaz.
        assert!(t.swallow(
            "Ali has the following entity data: [9.0d, 9.0d, 9.0d]",
            later
        ));
        assert_eq!(t.players()[0].position, None);
        // Dönüş iki sayıdır, konumla karışmaz.
        assert!(t.swallow("Ali has the following entity data: [-90.0f, 12.0f]", later));
        assert_eq!(t.players()[0].yaw, Some(270.0));
        assert!(t.swallow("Ali has the following entity data: 3.0f", later));
        assert_eq!(t.players()[0].health, Some(3.0));
    }

    #[test]
    fn the_users_own_question_stays_visible() {
        let (mut t, now) = with_ali();
        t.user_typed(now);
        assert!(t.questions(now, true, false).is_empty());
        assert!(!t.swallow(FULL_REPLY, now));
        assert!(!t.swallow("No entity was found", now));
        assert!(!t.questions(now + QUIET, true, false).is_empty());
    }

    #[test]
    fn nobody_watching_means_only_a_rare_question() {
        let (mut t, now) = with_ali();
        t.slow_tps = Duration::from_secs(60);
        // Geçmiş için yalnız hız, dakikada bir; oyuncular sorulmaz.
        t.asked_tps = Some(now);
        assert!(t.questions(now + TPS, false, false).is_empty());
        let later = now + Duration::from_secs(60);
        assert_eq!(t.questions(later, false, false), ["tps"]);
        assert!(t.swallow("TPS from last 1m, 5m, 15m: *19.5, 19.9, 20.0", later));
        assert_eq!(t.tps, Some(19.5));
        let soon = later + Duration::from_secs(59);
        assert!(t.questions(soon, false, false).is_empty());
    }

    #[test]
    fn unknown_tps_command_is_hidden_and_not_repeated() {
        let mut t = Tracker::default();
        let now = Instant::now();
        assert_eq!(t.questions(now, true, false), ["tps"]);
        assert!(t.swallow("Unknown or incomplete command, see below for error", now));
        assert!(t.swallow("tps<--[HERE]", now));
        assert!(t.questions(now + GIVE_UP, true, false).is_empty());
        assert_eq!(t.tps, None);
    }

    #[test]
    fn saves_for_the_map_but_not_during_a_backup() {
        let (mut t, now) = with_ali();
        t.has_tps = Some(false);
        let asks = |t: &mut Tracker, at| {
            let commands = t.questions(at, true, true);
            t.pending.retain(|p| p.what == What::Save);
            commands.iter().any(|c| c == "save-all")
        };
        assert!(asks(&mut t, now));
        assert!(t.swallow("Saving the game (this may take a moment!)", now));
        assert!(t.swallow("Saved the game", now));
        assert!(
            !t.swallow("Saved the game", now),
            "kullanıcının kendi kaydı görünür"
        );
        assert!(!asks(&mut t, now + SAVE / 2));

        t.saving("Automatic saving is now disabled", LineKind::Info);
        // Sohbete yazılan aynı söz durumu değiştirmez.
        t.saving("Automatic saving is now enabled", LineKind::Chat);
        assert!(!asks(&mut t, now + SAVE));
        t.saving("Automatic saving is now enabled", LineKind::Info);
        t.tps = Some(12.0);
        assert!(!asks(&mut t, now + SAVE));
        t.tps = Some(20.0);
        assert!(asks(&mut t, now + SAVE));
    }

    #[test]
    fn quick_saves_slow_down_with_the_server() {
        let (mut t, now) = with_ali();
        t.has_tps = Some(false);
        // `took` sürer; bir sonraki kaydın kaç saniye sonra istendiği.
        let gap = |t: &mut Tracker, from: Instant, took: u64| {
            t.asked_save = None;
            let asks = |t: &mut Tracker, at| {
                t.quick_save = t.quick_save_due(at);
                let commands = t.questions(at, true, true);
                t.pending.retain(|p| p.what == What::Save);
                commands.iter().any(|c| c == "save-all")
            };
            assert!(asks(t, from));
            assert!(t.swallow("Saved the game", from + Duration::from_millis(took)));
            (1..200).find(|s| asks(t, from + Duration::from_secs(*s)))
        };
        let later = |s| now + Duration::from_secs(s);
        assert_eq!(gap(&mut t, now, 10), Some(1));
        assert_eq!(gap(&mut t, later(150), 200), Some(4));
        assert_eq!(gap(&mut t, later(300), 1000), Some(20));
        assert_eq!(gap(&mut t, later(600), 30_000), Some(120));
        t.tps = Some(19.0);
        assert_eq!(gap(&mut t, later(900), 200), Some(12));
        t.tps = Some(17.0);
        t.asked_save = None;
        t.quick_save = true;
        assert!(
            !t.questions(later(1200), true, true)
                .contains(&"save-all".into())
        );
        t.tps = Some(20.0);
        t.saving("Automatic saving is now disabled", LineKind::Info);
        assert!(!t.quick_save_due(later(1300)));
        t.saving("Automatic saving is now enabled", LineKind::Info);
        assert!(t.quick_save_due(later(1300)));
        t.old = true;
        assert!(
            !t.quick_save_due(later(1300)),
            "eski sürümde kural değişmez"
        );
    }

    #[test]
    fn every_kind_reports_its_speed() {
        for (software, command, lines, tps) in [
            (
                Software::Forge,
                "forge tps",
                &[
                    "Dim minecraft:overworld (minecraft:overworld): Mean tick time: 0.4 ms. Mean TPS: 20.000",
                    "Overall: Mean tick time: 55.523 ms. Mean TPS: 18.010",
                ][..],
                18.01,
            ),
            (
                Software::NeoForge,
                "neoforge tps",
                &[
                    "Overworld: 20.000 TPS (0.4 ms/tick)",
                    "Overall: 19.500 TPS (0.532 ms/tick)",
                ][..],
                19.5,
            ),
            (
                Software::Vanilla,
                "tick query",
                &[
                    "The game is running normally",
                    "Target tick rate: 20.0 per second.",
                    "Average time per tick: 100.0ms (Target: 50.0ms)",
                    "Percentiles: P50: 1.0ms P95: 2.0ms P99: 3.0ms. Sample: 100",
                ][..],
                10.0,
            ),
        ] {
            let mut t = Tracker::new(software, None);
            let now = Instant::now();
            assert_eq!(t.questions(now, true, false), [command]);
            for line in lines {
                assert!(t.swallow(line, now), "{line}");
            }
            assert_eq!(t.tps, Some(tps));
            assert!(t.pending.is_empty(), "{command}");
        }
        assert_eq!(
            tps_part("Average time per tick: 3.2ms (Target: 50.0ms)").1,
            Some(20.0)
        );
    }

    #[test]
    fn an_open_bag_is_asked_alone() {
        let (mut t, start) = with_ali();
        t.has_tps = Some(false);
        t.questions(start, true, false);
        assert!(t.swallow(FULL_REPLY, start));
        // Az önce okunan yeniden sorulmaz.
        let (send, mut fresh) = oneshot::channel();
        t.want_inventory("Ali".into(), send);
        assert_eq!(fresh.try_recv().unwrap().unwrap().len(), 4);

        let old = |t: &mut Tracker| t.players.get_mut("Ali").unwrap().items = None;
        old(&mut t);
        let (send, mut receive) = oneshot::channel();
        t.want_inventory("Ali".into(), send);
        let now = start + Duration::from_millis(1000);
        assert_eq!(
            t.questions(now, true, false),
            [
                "data get entity Ali playerGameType",
                "data get entity Ali equipment",
                "data get entity Ali Inventory",
            ]
        );
        let say = |t: &mut Tracker, data: &str| {
            assert!(t.swallow(&format!("Ali has the following entity data: {data}"), now));
        };
        say(&mut t, "3");
        assert_eq!(t.players()[0].mode, Some(GameMode::Spectator));
        say(&mut t, r#"{head: {id: "minecraft:iron_helmet", count: 1}}"#);
        say(&mut t, r#"[{Slot: 2b, id: "minecraft:dirt", count: 7}]"#);
        let items = receive.try_recv().unwrap().unwrap();
        let slots: Vec<_> = items.iter().map(|i| (i.slot, i.count)).collect();
        assert_eq!(slots, [(2, 7), (103, 1)]);

        // Üstünde bir şey olmayanın `equipment`'ı yoktur; çanta yine gelir ve eski zırh kalmaz.
        old(&mut t);
        let (send, mut receive) = oneshot::channel();
        t.want_inventory("Ali".into(), send);
        t.questions(now, false, false);
        say(&mut t, "0");
        assert!(t.swallow("Found no elements matching equipment", now));
        say(&mut t, "[]");
        assert_eq!(receive.try_recv().unwrap().unwrap(), []);
    }

    #[test]
    fn a_slow_server_is_asked_less() {
        let count = |tps| {
            let (mut t, start) = with_ali();
            (t.tps, t.has_tps) = (tps, Some(false));
            let mut asked = 0;
            for second in 0..30 {
                let now = start + Duration::from_secs(second);
                asked += t.questions(now, true, false).len();
                t.pending.clear();
            }
            asked
        };
        assert!(count(Some(8.0)) * 2 < count(Some(20.0)));
    }

    #[test]
    fn the_console_tells_the_mode_first() {
        let (mut t, _) = with_ali();
        t.changed = false;
        t.set_mode("ali", GameMode::Creative);
        assert!(t.changed);
        assert_eq!(t.players()[0].mode, Some(GameMode::Creative));
        t.set_mode("Veli", GameMode::Creative);
        assert_eq!(t.players().len(), 1);
    }

    #[test]
    fn leaving_ends_the_wait() {
        let (mut t, now) = with_ali();
        let (send, mut receive) = oneshot::channel();
        t.want_inventory("Ali".into(), send);
        t.questions(now, false, false);
        t.left("Ali");
        assert!(matches!(
            receive.try_recv(),
            Err(oneshot::error::TryRecvError::Closed)
        ));
        assert!(t.swallow("No entity was found", now));
        assert!(t.players().is_empty());
    }
}
