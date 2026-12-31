//! Oyun ayarları: `gamerule`, `difficulty` ve `server.properties`.
//!
//! Gamerule'lar dünyanın içindedir; yalnız açık sunucudan okunup yazılır, kapalıyken son
//! bilinen gösterilir. `server.properties`'i açık oyun kendi belleğinden baştan yazabildiği
//! için o dosyaya çalışırken dokunulmaz: değişiklik bekletilir, süreç bitince yazılır.

use std::{
    collections::{BTreeMap, VecDeque},
    fs,
    path::Path,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use slice_proto::{DeedKind, Difficulty, Event, GameMode, GameSettings, Reply, ServerId};
use tokio::sync::{mpsc, oneshot};

use crate::{
    Result, allow, console, files, hands, mcstaff, oldest,
    process::Input,
    service::{Instance, Service, not_restoring},
    told::{self, Told},
};

const STORE: &str = "slice-oyun.json";
const REPLY: Duration = Duration::from_secs(15);
/// Eski sürümler bazı değişiklikleri sessizce uygular.
const SILENT: Duration = Duration::from_secs(3);
/// Ateşin yayıldığı uzaklığın oyundaki varsayılanı.
const FIRE: u32 = 128;

/// Gamerule olarak bulunabilen ayarlar: yeni adı, eski adı, varsa `server.properties` adı.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Rule {
    Pvp,
    KeepInventory,
    MobGriefing,
    Fire,
    Monsters,
    FallDamage,
    Time,
    Weather,
    Growth,
    Sleepers,
}

const RULES: [Rule; 10] = [
    Rule::Pvp,
    Rule::KeepInventory,
    Rule::MobGriefing,
    Rule::Fire,
    Rule::Monsters,
    Rule::FallDamage,
    Rule::Time,
    Rule::Weather,
    Rule::Growth,
    Rule::Sleepers,
];

impl Rule {
    fn name(self, names: Names) -> &'static str {
        let (new, old) = match self {
            Rule::Pvp => ("pvp", "pvp"),
            Rule::KeepInventory => ("keep_inventory", "keepInventory"),
            Rule::MobGriefing => ("mob_griefing", "mobGriefing"),
            Rule::Fire => ("fire_spread_radius_around_player", "doFireTick"),
            Rule::Monsters => ("spawn_monsters", "spawnMonsters"),
            Rule::FallDamage => ("fall_damage", "fallDamage"),
            Rule::Time => ("advance_time", "doDaylightCycle"),
            Rule::Weather => ("advance_weather", "doWeatherCycle"),
            Rule::Growth => ("random_tick_speed", "randomTickSpeed"),
            Rule::Sleepers => ("players_sleeping_percentage", "playersSleepingPercentage"),
        };
        match names {
            Names::New => new,
            Names::Old => old,
        }
    }

    /// Gamerule'u olmayan eski sürümlerde ayarın yeri.
    fn property(self) -> Option<&'static str> {
        match self {
            Rule::Pvp => Some("pvp"),
            Rule::Monsters => Some("spawn-monsters"),
            _ => None,
        }
    }

    /// Oyunun yazdığı değer; anlaşılmazsa `None` kalır.
    fn put(self, settings: &mut GameSettings, value: Option<&str>) {
        let flag = value.and_then(|v| v.parse::<bool>().ok());
        let number = value.and_then(|v| v.parse::<u32>().ok());
        match self {
            Rule::Pvp => settings.pvp = flag,
            Rule::KeepInventory => settings.keep_inventory = flag,
            Rule::MobGriefing => settings.mob_griefing = flag,
            // Yeni sürümlerde uzaklık: 0 kapalı, -1 sınırsız.
            Rule::Fire => {
                let far = value.and_then(|v| v.parse::<i64>().ok());
                settings.fire_spreads = flag.or(far.map(|n| n != 0));
            }
            Rule::Monsters => settings.monsters = flag,
            Rule::FallDamage => settings.fall_damage = flag,
            Rule::Time => settings.time_passes = flag,
            Rule::Weather => settings.weather_changes = flag,
            Rule::Growth => settings.growth = number,
            Rule::Sleepers => settings.sleepers = number,
        }
    }

    /// İstenen değer, oyunun yazdığı biçimde. `None`: dokunma.
    fn wanted(self, change: &GameSettings, names: Names, fire: u32) -> Option<String> {
        let flag = |on: Option<bool>| on.map(|on| on.to_string());
        match self {
            Rule::Pvp => flag(change.pvp),
            Rule::KeepInventory => flag(change.keep_inventory),
            Rule::MobGriefing => flag(change.mob_griefing),
            Rule::Fire if names == Names::New => {
                (change.fire_spreads).map(|on| if on { fire } else { 0 }.to_string())
            }
            Rule::Fire => flag(change.fire_spreads),
            Rule::Monsters => flag(change.monsters),
            Rule::FallDamage => flag(change.fall_damage),
            Rule::Time => flag(change.time_passes),
            Rule::Weather => flag(change.weather_changes),
            Rule::Growth => change.growth.map(|n| n.to_string()),
            Rule::Sleepers => change.sleepers.map(|n| n.to_string()),
        }
    }
}

/// Gamerule adlarının biçimi. Sürümden tahmin edilmez, oyuna sorulur.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Names {
    /// `keep_inventory`
    New,
    /// `keepInventory`
    Old,
}

/// `slice-oyun.json`
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Store {
    /// Son okunan gamerule'lar.
    last: GameSettings,
    names: Option<Names>,
    /// Ateş kapatılmadan önceki uzaklık.
    fire: Option<u32>,
    /// Süreç bitince `server.properties`'e yazılacaklar.
    pending: BTreeMap<String, String>,
}

#[derive(Default)]
pub struct Rules {
    store: Mutex<Option<Store>>,
    /// Aynı anda tek okuma ya da değişiklik.
    turn: tokio::sync::Mutex<()>,
}

impl Rules {
    fn store(&self, folder: &Path) -> MutexGuard<'_, Option<Store>> {
        let mut store = self.store.lock().unwrap_or_else(PoisonError::into_inner);
        store.get_or_insert_with(|| {
            let text = fs::read(folder.join(STORE)).ok();
            text.and_then(|text| serde_json::from_slice(&text).ok())
                .unwrap_or_default()
        });
        store
    }

    fn edit<T>(&self, folder: &Path, act: impl FnOnce(&mut Store) -> T) -> T {
        let mut guard = self.store(folder);
        let store = guard.get_or_insert_default();
        let before = serde_json::to_vec(store).ok();
        let result = act(store);
        let after = serde_json::to_vec(store).ok();
        if let Some(text) = after.filter(|after| Some(after) != before.as_ref())
            && let Err(e) = files::write_atomic(&folder.join(STORE), &text)
        {
            eprintln!("{e}");
        }
        result
    }

    /// Klasör değişti (geri dönüş): dosyadan yeniden okunsun.
    pub fn forget(&self) {
        *self.store.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// Süreç yokken: bekleyenleri `server.properties`'e yazar.
    pub fn settle(&self, folder: &Path) -> Result<()> {
        let pending = self.edit(folder, |store| {
            // Oyun zorluğu dosyadan okuyacak; önceki açılıştan hatırlanan geçersizdir.
            store.last.difficulty = None;
            store.pending.clone()
        });
        if pending.is_empty() {
            return Ok(());
        }
        let path = folder.join("server.properties");
        let values: Vec<_> = pending
            .iter()
            .map(|(k, v)| (k.as_str(), v.clone()))
            .collect();
        let text = files::set_properties(&files::read_or_empty(&path)?, &values);
        files::write_atomic(&path, text.as_bytes())?;
        self.edit(folder, |store| store.pending.clear());
        Ok(())
    }

    /// Kullanıcının ya da oyundaki bir yetkilinin değiştirdiği kural.
    pub fn heard(&self, folder: &Path, text: &str) -> bool {
        let text = console::said(text);
        let Some((name, value, _)) = rule_line(text) else {
            return false;
        };
        let matches = |rule: &&Rule| rule.name(Names::New) == name || rule.name(Names::Old) == name;
        let Some(rule) = RULES.iter().find(matches) else {
            return false;
        };
        self.edit(folder, |store| {
            let before = store.last;
            rule.put(&mut store.last, Some(value));
            store.last != before
        })
    }

    fn view(&self, folder: &Path) -> (GameSettings, bool) {
        let store = self.edit(folder, |store| store.clone());
        let mut settings = store.last;
        let property = |key: &str| {
            let waiting = store.pending.get(key).cloned();
            waiting.or_else(|| allow::property(folder, key))
        };
        let flag = |key: &str| property(key)?.parse().ok();
        // Gamerule'u olmayan sürümde ayar dosyadadır.
        settings.pvp = settings.pvp.or_else(|| flag("pvp"));
        settings.monsters = settings.monsters.or_else(|| flag("spawn-monsters"));
        settings.mode = property("gamemode").and_then(|v| mode(&v));
        settings.allow_flight = flag("allow-flight");
        settings.view_distance = property("view-distance").and_then(|v| v.parse().ok());
        settings.difficulty =
            (settings.difficulty).or_else(|| property("difficulty").and_then(|v| difficulty(&v)));
        // Zorluk açık sunucuda komutla hemen değişir; dosyaya yazılması bekler.
        let live = store.last.difficulty.is_some();
        let restart = (store.pending.keys()).any(|key| key != "difficulty" || !live);
        (settings, restart)
    }
}

/// 1.13 ve öncesi dosyaya sayı yazar.
fn named<'a>(text: &'a str, names: [&'a str; 4]) -> &'a str {
    let number = text.trim().parse::<usize>().ok();
    number.and_then(|n| names.get(n).copied()).unwrap_or(text)
}

fn numbered(text: String, names: [&str; 4], on: bool) -> String {
    let at = names.iter().position(|name| *name == text);
    at.filter(|_| on).map_or(text, |at| at.to_string())
}

const MODES: [&str; 4] = ["survival", "creative", "adventure", "spectator"];
const LEVELS: [&str; 4] = ["peaceful", "easy", "normal", "hard"];

fn mode(text: &str) -> Option<GameMode> {
    let text = named(text, MODES);
    serde_json::from_value(text.trim().to_ascii_lowercase().into()).ok()
}

fn difficulty(text: &str) -> Option<Difficulty> {
    let text = named(text, LEVELS);
    serde_json::from_value(text.trim().to_ascii_lowercase().into()).ok()
}

/// Sözleşmedeki adı aynı zamanda oyunun yazdığı addır.
fn word(value: impl Serialize) -> String {
    let value = serde_json::to_value(value).ok();
    value
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// (kural, değer, şimdi mi değişti). Eski sürümler `Gamerule X is now set to: V` yazar.
fn rule_line(text: &str) -> Option<(&str, &str, bool)> {
    let rest = text
        .strip_prefix("Game rule ")
        .or_else(|| text.strip_prefix("Gamerule "))?;
    // Zaten öyle olan kural `is already set to` diye yanıtlanır.
    let now = [" is currently set to", " is already set to"];
    let (name, value, set) = match now.iter().find_map(|word| rest.split_once(word)) {
        Some((name, value)) => (name, value, false),
        None => {
            let (name, value) = rest.split_once(" is now set to")?;
            (name, value, true)
        }
    };
    let name = name.strip_prefix("minecraft:").unwrap_or(name);
    Some((name, value.trim_start_matches(':').trim(), set))
}

/// Oyun komutu hiç tanımadı. Hangi komutu olduğunu söylemez.
pub fn not_a_command(text: &str) -> bool {
    let starts = [
        "Incorrect argument for command",
        "Unknown or incomplete command",
        "Unknown command",
        "Unknown console command",
    ];
    starts.iter().any(|start| text.starts_with(start))
}

/// `Seed: [-4172144997902289642]`
fn seed_line(text: &str) -> Option<&str> {
    let seed = text.strip_prefix("Seed: ")?.trim_matches(['[', ']']);
    seed.parse::<i64>().is_ok().then_some(seed)
}

fn forced_line(text: &str) -> bool {
    let starts = [
        "Marked ",
        "Unmarked ",
        "No chunks were ",
        "No force loaded chunks ",
    ];
    starts.iter().any(|start| text.starts_with(start)) || text.contains("force loaded chunk")
}

fn difficulty_line(text: &str) -> Option<Difficulty> {
    const STARTS: [&str; 3] = [
        "The difficulty is ",
        "The difficulty has been set to ",
        "The difficulty did not change; it is already set to ",
    ];
    STARTS
        .iter()
        .find_map(|start| difficulty(text.strip_prefix(start)?))
}

// ---- Konsol ----

pub enum Expect {
    /// Bu gamerule'un değeri.
    Rule(&'static str),
    Difficulty,
    /// `forceload`'un herhangi bir yanıtı; metnin kendisi döner.
    Forced,
    /// Dünyanın tohumu.
    Seed,
    /// Bu oyuncuya yapılan iş; yapılmadıysa oyunun nedeni. Metnin kendisi döner.
    Deed(DeedKind, String),
    /// Oyuncunun bir yerinde duran eşya. Metnin kendisi döner.
    Slot {
        player: String,
        slot: i32,
        path: String,
    },
}

/// `None`: oyun böyle bir kural tanımıyor.
pub type Answer = Result<Option<String>>;

struct Question {
    asked: Instant,
    expect: Expect,
    /// Kullanıcının değişikliği: yanıtı konsolda görünür.
    shown: bool,
    until: Instant,
    reply: oneshot::Sender<Answer>,
}

/// Oyuna yazılan soru ve değişiklikler; yanıtlar yazılış sırasıyla gelir.
#[derive(Default)]
pub struct Dialog {
    questions: VecDeque<Question>,
    /// Bilinmeyen adın ikinci satırı: `...gamerule x<--[HERE]`.
    tail: Option<bool>,
}

impl Dialog {
    pub fn ask(
        &mut self,
        expect: Expect,
        shown: bool,
        reply: oneshot::Sender<Answer>,
        until: Instant,
    ) {
        self.questions.push_back(Question {
            asked: Instant::now(),
            expect,
            shown,
            until,
            reply,
        });
    }

    /// Sıradaki sorunun yazıldığı an.
    pub fn first(&self) -> Option<Instant> {
        self.questions.front().map(|question| question.asked)
    }

    /// `true`: satır gösterilmesin.
    pub fn line(&mut self, text: &str) -> bool {
        if let Some(shown) = self.tail.take()
            && text.ends_with("<--[HERE]")
        {
            return !shown;
        }
        let Some(question) = self.questions.front() else {
            return false;
        };
        let unknown = not_a_command(text)
            || text.starts_with("Unknown dimension ")
            || text.starts_with("No game rule called ")
            || text.starts_with("Usage: /difficulty ")
            || text.starts_with("/difficulty ");
        let answer = match &question.expect {
            // 1.8 ve öncesi hangi kural olduğunu söylemez.
            Expect::Rule(_) if text == "Game rule has been updated" => Some(String::new()),
            Expect::Rule(wanted) => rule_line(text)
                .filter(|(name, ..)| *name == *wanted)
                .map(|(_, v, _)| v.to_owned()),
            Expect::Difficulty => difficulty_line(text).map(word),
            Expect::Forced => forced_line(text).then(|| text.to_owned()),
            Expect::Seed => seed_line(text).map(str::to_owned),
            Expect::Deed(kind, name) => {
                let done = matches!(told::read(text, || None), Some(Told::Deed(deed))
                    if deed.kind == *kind && deed.player.eq_ignore_ascii_case(name));
                (done || mcstaff::refusal(text).is_some()).then(|| text.to_owned())
            }
            Expect::Slot { player, slot, path } => {
                let ours = hands::gone(text) || hands::heard(text, player, *slot, path).is_some();
                ours.then(|| text.to_owned())
            }
        };
        if answer.is_none() && !unknown {
            return false;
        }
        let shown = question.shown;
        if unknown {
            self.tail = Some(shown);
        }
        if let Some(question) = self.questions.pop_front() {
            let _ = question.reply.send(Ok(answer));
        }
        !shown
    }

    pub fn tick(&mut self, now: Instant) {
        let late = |q: &Question| now > q.until;
        if self.questions.front().is_some_and(late) {
            // Sıra bozulmuş olabilir: sonrakiler de yanlış eşleşmesin.
            for question in self.questions.drain(..) {
                let _ = question
                    .reply
                    .send(Err("Sunucu ayar komutuna yanıt vermedi.".into()));
            }
        }
    }
}

// ---- İstekler ----

type Console = mpsc::Sender<Input>;

async fn say(console: &Console, command: String, expect: Expect, shown: bool) -> Answer {
    say_within(console, command, expect, shown, REPLY).await
}

pub async fn say_within(
    console: &Console,
    command: String,
    expect: Expect,
    shown: bool,
    patience: Duration,
) -> Answer {
    let (reply, answer) = oneshot::channel();
    let input = Input::Rule {
        command,
        expect,
        shown,
        patience,
        reply,
    };
    (console.try_send(input)).map_err(|_| "Sunucu komutları okumuyor.")?;
    answer.await.map_err(|_| "Sunucu kapandı.")?
}

/// Kuralın değeri. Ad biçimi bilinmiyorsa ikisi de denenir ve tutan hatırlanır.
async fn names(instance: &Instance, console: &Console) -> Result<Option<Names>> {
    let folder = instance.folder();
    if let Some(names) = instance.rules.edit(folder, |store| store.names) {
        let name = Rule::KeepInventory.name(names);
        if say(
            console,
            format!("gamerule {name}"),
            Expect::Rule(name),
            false,
        )
        .await?
        .is_some()
        {
            return Ok(Some(names));
        }
        // Sunucu güncellenmiş: öteki biçime bak.
    }
    for names in [Names::New, Names::Old] {
        let name = Rule::KeepInventory.name(names);
        let known = say(
            console,
            format!("gamerule {name}"),
            Expect::Rule(name),
            false,
        )
        .await?;
        if known.is_some() {
            instance
                .rules
                .edit(folder, |store| store.names = Some(names));
            return Ok(Some(names));
        }
    }
    Ok(None)
}

async fn read(instance: &Instance, console: &Console) -> Result<Option<Names>> {
    let names = names(instance, console).await?;
    let mut absent = Vec::new();
    let mut fire = None;
    if let Some(names) = names {
        // Hepsi birlikte yazılır; yanıtlar aynı sırayla gelir.
        let asked: Vec<_> = (RULES.iter())
            .map(|rule| {
                let name = rule.name(names);
                let (reply, answer) = oneshot::channel();
                let input = Input::Rule {
                    command: format!("gamerule {name}"),
                    expect: Expect::Rule(name),
                    shown: false,
                    patience: REPLY,
                    reply,
                };
                (rule, console.try_send(input).map(|()| answer))
            })
            .collect();
        for (rule, answer) in asked {
            let answer = answer.map_err(|_| "Sunucu komutları okumuyor.")?;
            let value = answer.await.map_err(|_| "Sunucu kapandı.")??;
            if value.is_none() {
                absent.push(*rule);
            }
            if *rule == Rule::Fire {
                fire = value.and_then(|v| v.parse::<u32>().ok()).filter(|n| *n > 0);
            }
        }
    }
    if names.is_none() {
        absent.extend(RULES);
    }
    // 1.12 ve öncesinde sorulamaz, değer `server.properties`'tedir.
    let old = oldest::is_old(instance.version().as_deref());
    let level = if old {
        None
    } else {
        say(console, "difficulty".into(), Expect::Difficulty, false).await?
    };
    instance.rules.edit(instance.folder(), |store| {
        // Değerleri `heard` satırlar geldikçe yazdı; burada yeniden yazmak, okuma sürerken
        // yapılan bir değişikliği eskisiyle ezerdi.
        for rule in absent {
            rule.put(&mut store.last, None);
        }
        // 1.12 ve öncesinde zorluk sorulamaz; bizim değiştirdiğimiz hatırlanır.
        let level = level.as_deref().and_then(difficulty);
        store.last.difficulty = level.or(store.last.difficulty.filter(|_| old));
        store.fire = fire.or(store.fire);
    });
    Ok(names)
}

fn check(change: &GameSettings) -> Result<()> {
    if change.view_distance.is_some_and(|n| !(2..=32).contains(&n)) {
        return Err("Görüş uzaklığı 2 ile 32 arasında olmalı.".into());
    }
    if change.sleepers.is_some_and(|n| n > 100) {
        return Err("Uyuması gerekenler yüzde 0 ile 100 arasında olmalı.".into());
    }
    // Daha yükseği sunucuyu durma noktasına getirir.
    if change.growth.is_some_and(|n| n > 1000) {
        return Err("Büyüme hızı 0 ile 1000 arasında olmalı.".into());
    }
    Ok(())
}

/// Değişikliğin `server.properties`'e düşen kısmı.
fn properties(change: &GameSettings, version: Option<&str>) -> Vec<(&'static str, String)> {
    let on = oldest::numbered_properties(version);
    let all = [
        (
            "gamemode",
            change.mode.map(|m| numbered(word(m), MODES, on)),
        ),
        ("allow-flight", change.allow_flight.map(|on| on.to_string())),
        ("view-distance", change.view_distance.map(|n| n.to_string())),
        (
            "difficulty",
            change.difficulty.map(|d| numbered(word(d), LEVELS, on)),
        ),
    ];
    all.into_iter().filter_map(|(k, v)| Some((k, v?))).collect()
}

impl Service {
    /// Açıksa konsolu. Açılırken ve kapanırken hata.
    fn rule_console(&self, instance: &Instance) -> Result<Option<Console>> {
        let data = instance.lock();
        not_restoring(&data)?;
        let open = allow::by_command(&data)?;
        Ok(data.input.clone().filter(|_| open))
    }

    pub(crate) async fn game_settings(&self, server: &ServerId) -> Result<Reply> {
        let instance = self.instance(server)?;
        // Açılırken de son bilinen gösterilebilir.
        if let Ok(Some(console)) = self.rule_console(&instance) {
            // Kapalıyken yalnız zorluk değişmiş olabilir; kurallar hiç okunmadıysa beklenir.
            let names = instance.rules.edit(instance.folder(), |store| store.names);
            if names.is_none() {
                let _turn = instance.rules.turn.lock().await;
                read(&instance, &console).await?;
            } else {
                // Son bilinen hemen gider, tazesi haber olarak ardından.
                let instance = instance.clone();
                tokio::spawn(async move {
                    let _turn = instance.rules.turn.lock().await;
                    match read(&instance, &console).await {
                        Ok(_) => instance.publish_rules(),
                        Err(e) => eprintln!("{}: {e}", instance.id.0),
                    }
                });
            }
        }
        let (settings, restart) = instance.rules.view(instance.folder());
        Ok(Reply::GameSettings { settings, restart })
    }

    pub(crate) async fn set_game(&self, server: &ServerId, change: GameSettings) -> Result<Reply> {
        check(&change)?;
        let instance = self.instance(server)?;
        let _turn = instance.rules.turn.lock().await;
        let result = match self.rule_console(&instance)? {
            Some(console) => set_open(&instance, &console, &change).await,
            None => self.set_closed(&instance, &change),
        };
        // Bir kısmı uygulanmış olabilir.
        instance.publish_rules();
        result.map(|()| Reply::Done)
    }

    fn set_closed(&self, instance: &Arc<Instance>, change: &GameSettings) -> Result<()> {
        let folder = instance.folder();
        let mut values = properties(change, instance.version().as_deref());
        for rule in RULES {
            let Some(value) = rule.wanted(change, Names::Old, FIRE) else {
                continue;
            };
            // Dosyada duruyorsa bu sürümde ayarın yeri orasıdır.
            let property = rule
                .property()
                .filter(|key| allow::property(folder, key).is_some());
            let known = instance
                .rules
                .edit(folder, |store| rule.is_known(&store.last));
            match property.filter(|_| !known) {
                Some(key) => values.push((key, value)),
                None => {
                    return Err("Bu ayar dünyanın içinde duruyor. Sunucuyu açıp değiştirin.".into());
                }
            }
        }
        // Yazarken açılmasın.
        let data = instance.lock();
        if allow::by_command(&data)? {
            return Err("Sunucu bu sırada açıldı. Yeniden deneyin.".into());
        }
        instance.rules.edit(folder, |store| {
            store
                .pending
                .extend(values.into_iter().map(|(k, v)| (k.to_owned(), v)));
            store.last.difficulty = change.difficulty.or(store.last.difficulty);
        });
        instance.rules.settle(folder)
    }
}

async fn set_open(
    instance: &Arc<Instance>,
    console: &Console,
    change: &GameSettings,
) -> Result<()> {
    let folder = instance.folder();
    let names = read(instance, console).await?;
    let version = instance.version();
    let old = oldest::is_old(version.as_deref());
    let mut waiting = properties(change, version.as_deref());
    let fire = instance
        .rules
        .edit(folder, |store| store.fire)
        .unwrap_or(FIRE);
    let before = instance.rules.edit(folder, |store| store.last);
    if let Some(level) = change
        .difficulty
        .filter(|level| before.difficulty != Some(*level))
    {
        let command = format!("difficulty {}", word(level));
        let set = if old {
            // 1.4.7 sessizce uygular, 1.2.5 tanımaz: yanıt şart değildir.
            say_within(console, command, Expect::Difficulty, true, SILENT)
                .await
                .ok()
                .flatten()
        } else {
            say(console, command, Expect::Difficulty, true).await?
        };
        // Onaylanmadıysa dosyaya yazılan değer sonraki açılışta kesin geçerli olur.
        if set.is_some() {
            instance
                .rules
                .edit(folder, |store| store.last.difficulty = Some(level));
        } else if !old {
            return Err("Sunucu zorluğu değiştirmedi.".into());
        }
    }
    for rule in RULES {
        let Some(value) = rule.wanted(change, names.unwrap_or(Names::Old), fire) else {
            continue;
        };
        if rule.is_known(&before) {
            let mut after = before;
            rule.put(&mut after, Some(&value));
            if after == before {
                continue; // Zaten öyle.
            }
            let name = rule.name(names.unwrap_or(Names::Old));
            let command = format!("gamerule {name} {value}");
            let set = if old {
                let said = say_within(console, command, Expect::Rule(name), true, SILENT);
                match said.await {
                    Ok(set) => set,
                    // Yanıt yoksa uygulanıp uygulanmadığı sorulur.
                    Err(_) => {
                        let ask = format!("gamerule {name}");
                        let now = say(console, ask, Expect::Rule(name), false).await?;
                        now.filter(|now| *now == value)
                    }
                }
            } else {
                say(console, command, Expect::Rule(name), true).await?
            };
            let set = set.ok_or("Sunucu bu ayarı değiştirmedi.")?;
            let set = if set.is_empty() { value } else { set };
            instance
                .rules
                .edit(folder, |store| rule.put(&mut store.last, Some(&set)));
        } else if let Some(key) = (rule.property()).filter(|k| allow::property(folder, k).is_some())
        {
            waiting.push((key, value));
        } else {
            return Err("Bu Minecraft sürümünde bu ayar yok.".into());
        }
    }
    instance.rules.edit(folder, |store| {
        for (key, value) in waiting {
            // Çalışan sürecin değerine dönen ayar için yeniden başlatmak gerekmez.
            if allow::property(folder, key).as_deref() == Some(&value) {
                store.pending.remove(key);
            } else {
                store.pending.insert(key.into(), value);
            }
        }
    });
    Ok(())
}

impl Rule {
    fn is_known(self, settings: &GameSettings) -> bool {
        match self {
            Rule::Pvp => settings.pvp.is_some(),
            Rule::KeepInventory => settings.keep_inventory.is_some(),
            Rule::MobGriefing => settings.mob_griefing.is_some(),
            Rule::Fire => settings.fire_spreads.is_some(),
            Rule::Monsters => settings.monsters.is_some(),
            Rule::FallDamage => settings.fall_damage.is_some(),
            Rule::Time => settings.time_passes.is_some(),
            Rule::Weather => settings.weather_changes.is_some(),
            Rule::Growth => settings.growth.is_some(),
            Rule::Sleepers => settings.sleepers.is_some(),
        }
    }
}

impl Instance {
    pub fn publish_rules(&self) {
        let (settings, restart) = self.rules.view(self.folder());
        self.send(Event::GameSettings {
            server: self.id.clone(),
            settings,
            restart,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_generations_are_understood() {
        assert_eq!(
            rule_line("Game rule pvp is already set to true"),
            Some(("pvp", "true", false))
        );
        assert_eq!(
            rule_line("Game rule pvp is currently set to true"),
            Some(("pvp", "true", false))
        );
        assert_eq!(
            rule_line("Gamerule keepInventory is now set to: false"),
            Some(("keepInventory", "false", true))
        );
        assert_eq!(
            difficulty_line("The difficulty has been set to Hard"),
            Some(Difficulty::Hard)
        );
        assert_eq!(difficulty_line("The difficulty is Zor"), None);
        let mut settings = GameSettings::default();
        for (text, on) in [("0", false), ("128", true), ("-1", true), ("false", false)] {
            Rule::Fire.put(&mut settings, Some(text));
            assert_eq!(settings.fire_spreads, Some(on), "{text}");
        }
        Rule::Growth.put(&mut settings, Some("garip"));
        assert_eq!(settings.growth, None);
    }

    #[test]
    fn answers_match_in_order() {
        let now = Instant::now();
        let mut dialog = Dialog::default();
        let mut ask = |expect, shown| {
            let (send, receive) = oneshot::channel();
            dialog.ask(expect, shown, send, now);
            receive
        };
        let mut missing = ask(Expect::Rule("keep_inventory"), false);
        let mut old = ask(Expect::Rule("keepInventory"), false);
        let mut level = ask(Expect::Difficulty, true);
        assert!(!dialog.line("Ali joined the game"));
        assert!(dialog.line("Incorrect argument for command"));
        assert!(dialog.line("gamerule keep_inventory<--[HERE]"));
        assert_eq!(missing.try_recv().unwrap(), Ok(None));
        assert!(!dialog.line("Game rule pvp is currently set to true"));
        assert!(dialog.line("Gamerule keepInventory is currently set to: true"));
        assert_eq!(old.try_recv().unwrap(), Ok(Some("true".into())));
        assert!(
            !dialog.line("The difficulty has been set to Hard"),
            "kullanıcınınki görünür"
        );
        assert_eq!(level.try_recv().unwrap(), Ok(Some("hard".into())));
        assert!(!dialog.line("Incorrect argument for command"));
    }

    #[test]
    fn limits_are_checked() {
        let bad = [
            GameSettings {
                view_distance: Some(1),
                ..Default::default()
            },
            GameSettings {
                view_distance: Some(33),
                ..Default::default()
            },
            GameSettings {
                sleepers: Some(101),
                ..Default::default()
            },
            GameSettings {
                growth: Some(1001),
                ..Default::default()
            },
        ];
        assert!(bad.iter().all(|change| check(change).is_err()));
        assert!(
            check(&GameSettings {
                growth: Some(0),
                ..Default::default()
            })
            .is_ok()
        );
    }
}
