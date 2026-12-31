//! Rust sunucusundan düzenli sorulanlar ve yanıtlarının okunması. Biçimlerin aslı
//! `tests/veri-rust/` altında; `playerlist`'in dolu hâli gerçek oyuncuyla görülmedi, alanları
//! yayımlanmış örneklerdendir. Bu yüzden eksik alan hata değildir, `None` olur.

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use crate::agent::Agent;
use serde_json::Value;
use slice_proto::{Ban, Place, Player, Position, World};

const PLAYERS: Duration = Duration::from_secs(2);
/// Arayüz kapalıyken: yalnızca kimin oynadığı bilinsin.
const PLAYERS_UNSEEN: Duration = Duration::from_secs(15);
/// `find_entity` bütün varlıkları tarar: 44 bin varlıkta sunucuyu 13 ms durduruyor.
const PLACES: Duration = Duration::from_secs(5);
/// Bu kadar yanıtta oyuncu bulunamazsa öteki yola geçilir.
const MISSES: u8 = 3;
const STATUS: Duration = Duration::from_secs(20);
const INFO: Duration = Duration::from_secs(5);
/// Yanıtı gelmeyen soru bu kadar sonra yeniden sorulur.
const GIVE_UP: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum What {
    Players,
    /// Bağlı oyuncuların yerleri; varlıkları taramaz, ucuzdur.
    Direct,
    /// `Direct` okunamazsa: oyuncuların varlık kimlikleri.
    Status,
    /// Oyuncu varlıklarının yerleri.
    Where,
    Info,
    /// Önemli yerler. Dünya açıkken değişmez, bir kez sorulur.
    Monuments,
}

impl What {
    pub fn command(self) -> &'static str {
        match self {
            Self::Players => "playerlist",
            Self::Direct => "server.playerlistpos",
            Self::Status => "status",
            Self::Where => "entity.find_entity player/player",
            Self::Info => "serverinfo",
            Self::Monuments => "world.monuments",
        }
    }
}

#[derive(Default)]
struct Turn {
    /// Son sorulduğu an.
    asked: Option<Instant>,
    waits: bool,
}

#[derive(Default)]
pub struct Tracker {
    turns: HashMap<What, Turn>,
    players: Vec<Player>,
    /// `Direct`'in üst üste boş çıktığı sayı.
    misses: u8,
    /// SteamID64 → varlık kimliği.
    entities: HashMap<String, u64>,
    pub fps: Option<f32>,
    /// Konum ve can oyunun içinden geliyor, konsoldan sorulmaz.
    live: bool,
    followed: Option<Instant>,
    /// Arayüz kapalıyken kare hızının sorulma aralığı.
    pub slow_info: Duration,
    /// Dünyadaki varlık sayısı.
    pub entity_count: Option<u32>,
    /// Sunucunun sürümü, örneğin "2638".
    pub version: Option<String>,
    changed: bool,
    /// Yeni öğrenilen önemli yerler.
    pub places: Option<Vec<Place>>,
    has_places: bool,
}

impl Tracker {
    /// Şimdi sorulacaklar.
    pub fn questions(&mut self, now: Instant, watched: bool) -> Vec<What> {
        let anyone = !self.players.is_empty();
        let unknown = (self.players.iter())
            .any(|p| (p.uuid.as_ref()).is_some_and(|id| !self.entities.contains_key(id)));
        let direct = self.misses < MISSES;
        let every = [
            (
                What::Players,
                if watched { PLAYERS } else { PLAYERS_UNSEEN },
                true,
            ),
            (What::Monuments, GIVE_UP, !self.has_places),
            (
                What::Info,
                if watched || self.version.is_none() {
                    INFO
                } else {
                    self.slow_info
                },
                true,
            ),
            (
                What::Direct,
                PLAYERS,
                watched && anyone && direct && !self.live,
            ),
            // Yeni giren hemen bulunsun.
            (
                What::Status,
                if unknown { PLACES } else { STATUS },
                watched && anyone && !direct && !self.live,
            ),
            (
                What::Where,
                PLACES,
                watched && !direct && !self.entities.is_empty() && !self.live,
            ),
        ];
        let mut due = Vec::new();
        for (what, every, wanted) in every {
            let turn = self.turns.entry(what).or_default();
            let wait = if turn.waits { GIVE_UP } else { every };
            let due_now = turn.asked.is_none_or(|at| now.duration_since(at) >= wait);
            if wanted && due_now {
                (turn.asked, turn.waits) = (Some(now), true);
                due.push(what);
            }
        }
        due
    }

    /// Canlı gelenleri listeye işler. Adımlar `Event::Moves` ile zaten duyuruldu; onlar için liste
    /// iki saniyede bir, can değişince hemen yenilenir.
    pub fn follow(&mut self, agent: &Agent, now: Instant) {
        self.live = agent.tells_places();
        if !self.live {
            return;
        }
        let late = |at: Instant| now.duration_since(at) >= PLAYERS;
        let places = self.followed.is_none_or(late);
        if places {
            self.followed = Some(now);
        }
        for player in &mut self.players {
            let id = player.uuid.as_deref().unwrap_or_default();
            if let Some(vitals) = agent.vitals(id) {
                let new = (Some(vitals.health), Some(vitals.food), Some(vitals.water));
                self.changed |= (player.health, player.food, player.water) != new;
                (player.health, player.food, player.water) = new;
            }
            if places && let Some((at, yaw)) = agent.place(id) {
                self.changed |= (player.position, player.yaw) != (Some(at), yaw);
                (player.position, player.yaw) = (Some(at), yaw);
            }
        }
    }

    /// Bağlantı koptu: bekleyen yanıtlar gelmeyecek.
    pub fn cut(&mut self) {
        self.turns.clear();
        self.fps = None;
    }

    pub fn answer(&mut self, what: What, text: &str, now_ms: u64) {
        self.turns.entry(what).or_default().waits = false;
        match what {
            What::Players => {
                if let Some(new) = players(text, now_ms) {
                    self.meet(new);
                }
            }
            What::Direct => {
                let places = positions(text);
                let mut found = false;
                for player in &mut self.players {
                    let id = player.uuid.as_deref().unwrap_or("");
                    let place = places.get(id).copied();
                    found |= place.is_some();
                    if let Some((place, yaw)) = place {
                        let new = (Some(place), Some(yaw));
                        self.changed |= (player.position, player.yaw) != new;
                        (player.position, player.yaw) = new;
                    }
                }
                if !self.players.is_empty() {
                    self.misses = if found { 0 } else { self.misses + 1 };
                }
            }
            What::Status => {
                self.entities = entity_ids(text);
                self.entities
                    .retain(|id, _| self.players.iter().any(|p| p.uuid.as_ref() == Some(id)));
            }
            What::Where => {
                let places: HashMap<u64, Entity> =
                    entities(text).into_iter().map(|e| (e.id, e)).collect();
                for player in &mut self.players {
                    let entity = player.uuid.as_ref().and_then(|id| self.entities.get(id));
                    let entity = entity.and_then(|id| places.get(id));
                    let new = (
                        entity.map(Entity::position),
                        entity.map(|entity| yaw(entity.angle)),
                    );
                    self.changed |= (player.position, player.yaw) != new;
                    (player.position, player.yaw) = new;
                }
            }
            What::Monuments => {
                if let Some(places) = monuments(text) {
                    (self.places, self.has_places) = (Some(places), true);
                }
            }
            What::Info => {
                let Ok(info) = serde_json::from_str::<Value>(text) else {
                    return;
                };
                self.fps = info["Framerate"].as_f64().map(|fps| fps as f32);
                self.entity_count = info["EntityCount"].as_u64().and_then(|n| n.try_into().ok());
                if let Some(version) = info["Version"].as_u64() {
                    self.version = Some(version.to_string());
                }
            }
        }
    }

    /// Yeni listeyi alır; yerleri ve giriş anlarını eskisinden taşır.
    fn meet(&mut self, mut new: Vec<Player>) {
        for player in &mut new {
            if let Some(old) = self.players.iter().find(|old| old.uuid == player.uuid) {
                (player.position, player.yaw) = (old.position, old.yaw);
                (player.food, player.water) = (old.food, old.water);
                if self.live {
                    // Listedeki yuvarlaktır; ikisi arasında gidip gelmesin.
                    player.health = old.health;
                }
                // Saniyeye yuvarlandığı için her seferinde biraz oynar.
                if old.joined_ms.abs_diff(player.joined_ms) < 5000 {
                    player.joined_ms = old.joined_ms;
                }
            }
        }
        self.entities
            .retain(|id, _| new.iter().any(|p| p.uuid.as_ref() == Some(id)));
        self.changed |= self.players != new;
        self.players = new;
    }

    pub fn take_changed(&mut self) -> Option<Vec<Player>> {
        std::mem::take(&mut self.changed).then(|| self.players.clone())
    }
}

/// `playerlist`. Oyuncunun IP adresi de gelir, bilerek alınmaz.
fn players(text: &str, now_ms: u64) -> Option<Vec<Player>> {
    let list: Vec<Value> = serde_json::from_str(text).ok()?;
    let read = |one: &Value| {
        let id = &one["SteamID"];
        let id = id
            .as_str()
            .map(str::to_owned)
            .or_else(|| Some(id.as_u64()?.to_string()));
        let played = one["ConnectedSeconds"].as_f64().unwrap_or(0.0).max(0.0);
        Some(Player {
            yaw: None,
            uuid: Some(id.filter(|id| steam_id(id))?),
            name: one["DisplayName"].as_str().unwrap_or("").to_owned(),
            position: None,
            health: one["Health"].as_f64().map(|health| health as f32),
            food: None,
            water: None,
            level: None,
            progress: None,
            mode: None,
            joined_ms: now_ms.saturating_sub((played * 1000.0) as u64),
            ping: one["Ping"].as_u64().and_then(|ping| ping.try_into().ok()),
        })
    };
    let mut players: Vec<Player> = list.iter().filter_map(read).collect();
    players.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.uuid.cmp(&b.uuid)));
    Some(players)
}

/// `playerlistpos` açı değil, gövdenin baktığı yönün birim vektörünü yazar.
fn facing([x, _, z]: [f32; 3]) -> f32 {
    yaw(x.atan2(z).to_degrees())
}

/// Oyunda 0 kuzey, bizde (Minecraft'taki gibi) güney; ikisi de saat yönünde. Tam dereceye
/// yuvarlanır: duran oyuncu her soruda değişmiş sayılmasın.
fn yaw(turn: f32) -> f32 {
    (turn.round() + 180.0).rem_euclid(360.0)
}

/// `server.playerlistpos`: SteamID, ad, yer, dönüş. Adda ayraç olabilir, sondan okunur.
fn positions(text: &str) -> HashMap<String, (Position, f32)> {
    let read = |line: &str| {
        let id = line.split_whitespace().next().filter(|id| steam_id(id))?;
        let mut groups = line.trim_end().rsplit('(').map(|g| g.split(')').next());
        let turn = triple(groups.next()??)?;
        let place = position(triple(groups.next()??)?);
        Some((id.to_owned(), (place, facing(turn))))
    };
    text.lines().filter_map(read).collect()
}

/// SteamID64; komuta giren her kimlik önce buradan geçer.
pub fn steam_id(text: &str) -> bool {
    text.len() == 17 && text.starts_with("7656119") && text.bytes().all(|b| b.is_ascii_digit())
}

/// `status` tablosu: ilk sütun SteamID, son sütun varlık kimliği. Aradaki adda boşluk olabilir.
fn entity_ids(text: &str) -> HashMap<String, u64> {
    let mut lines = text.lines().skip_while(|line| !line.starts_with("id "));
    let last = lines
        .next()
        .and_then(|header| header.split_whitespace().last());
    if last != Some("entityId") {
        return HashMap::new();
    }
    let read = |line: &str| {
        let mut words = line.split_whitespace();
        let id = words.next().filter(|id| steam_id(id))?;
        Some((id.to_owned(), words.next_back()?.parse().ok()?))
    };
    lines.filter_map(read).collect()
}

/// `entity.find_entity` tablosunun bir satırı.
#[derive(Clone, Debug, PartialEq)]
pub struct Entity {
    pub id: u64,
    /// Bağlı olduğu varlık; kendi başına duruyorsa 0.
    pub parent: u64,
    pub name: String,
    pub at: [f32; 3],
    /// Derece; 0 kuzey, saat yönünde.
    pub angle: f32,
}

impl Entity {
    pub fn position(&self) -> Position {
        position(self.at)
    }
}

/// Oyunda z kuzeye, bizde güneye artar.
pub fn position([x, y, z]: [f32; 3]) -> Position {
    Position {
        world: World::Overworld,
        x: x.into(),
        y: y.into(),
        z: (-z).into(),
    }
}

/// `(10.00, 20.00, -300.00)`
pub fn triple(text: &str) -> Option<[f32; 3]> {
    let mut numbers = text.split(',').map(|n| n.trim().parse::<f32>().ok());
    let found = [numbers.next()??, numbers.next()??, numbers.next()??];
    (numbers.next().is_none() && found.iter().all(|n| n.is_finite())).then_some(found)
}

/// Sütunların eni içeriğe göre değişir: başta beş sözcük, sonra ayraç içinde yer, yerel yer,
/// dönüş. Bozuk satır atlanır.
pub fn entities(text: &str) -> Vec<Entity> {
    let read = |line: &str| {
        let (head, rest) = line.split_once('(')?;
        let mut words = head.split_whitespace();
        let id = words.nth(1)?.parse().ok()?;
        let parent = words.nth(1)?.parse().ok()?;
        let name = words.collect::<Vec<_>>().join(" ");
        let mut groups = rest.split('(').map(|group| group.split(')').next());
        let at = triple(groups.next()??)?;
        let turn = triple(groups.nth(1)??)?;
        Some(Entity {
            id,
            parent,
            name: Some(name).filter(|name| !name.is_empty())?,
            at,
            angle: turn[1].rem_euclid(360.0),
        })
    };
    text.lines().filter_map(read).collect()
}

/// `world.monuments`: tür, ad, prefab, yer. Ad ve prefab yolu boşluk içerebilir. Başlık yoksa `None`.
fn monuments(text: &str) -> Option<Vec<Place>> {
    const ROOT: &str = " assets/";
    let mut lines = text.lines();
    lines.next().filter(|header| header.starts_with("type "))?;
    let read = |line: &str| {
        let (head, rest) = line.split_at_checked(line.find(ROOT)?)?;
        let (prefab, place) = rest.rsplit_once('(')?;
        let [x, _, z] = triple(place.split(')').next()?)?;
        let file = prefab.trim().rsplit('/').next()?;
        let name = head.split_once(' ').map_or("", |(_, name)| name.trim());
        Some(Place {
            kind: format!("rust:{}", file.strip_suffix(".prefab").unwrap_or(file)),
            name: Some(name.to_owned()).filter(|name| !name.is_empty()),
            x: x.round() as i32,
            z: -z.round() as i32,
            guess: false,
        })
    };
    Some(lines.filter_map(read).collect())
}

/// `bans`
pub fn bans(text: &str) -> Option<Vec<Ban>> {
    let list: Vec<Value> = serde_json::from_str(text).ok()?;
    let filled = |value: &Value| value.as_str().filter(|s| !s.is_empty()).map(str::to_owned);
    let read = |one: &Value| {
        let id = &one["steamid"];
        let id = id
            .as_str()
            .map(str::to_owned)
            .or_else(|| Some(id.as_u64()?.to_string()));
        Some(Ban {
            player: id?,
            name: filled(&one["username"]),
            reason: filled(&one["notes"]),
        })
    };
    Some(list.iter().filter_map(read).collect())
}

/// Kapalı sunucunun `bans.cfg` dosyası: `banid 7656... "ad" "neden" -1`.
pub fn saved_bans(text: &str) -> Vec<Ban> {
    let read = |line: &str| {
        let rest = line.strip_prefix("banid ")?;
        let (id, rest) = rest.split_once(' ')?;
        let mut parts = rest.split('"');
        let filled = |text: Option<&str>| text.filter(|t| !t.is_empty()).map(str::to_owned);
        let name = filled(parts.nth(1));
        Some(Ban {
            player: Some(id).filter(|id| steam_id(id))?.to_owned(),
            name,
            reason: filled(parts.nth(1)),
        })
    };
    text.lines().filter_map(read).collect()
}

/// Komuta tırnak içinde girecek yazı: tırnaktan çıkamaz, tek satırdır.
pub fn quoted(text: &str) -> String {
    let clean = text.replace('"', "'").replace('\\', "/");
    let clean = clean.chars().filter(|c| !c.is_control()).take(200);
    format!("\"{}\"", clean.collect::<String>().trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(text: &str) -> String {
        let value: Value = serde_json::from_str(text).unwrap();
        value["Message"].as_str().unwrap().to_owned()
    }

    #[test]
    fn real_tables_are_read() {
        let found = entities(&message(include_str!(
            "../tests/veri-rust/find_cargo.jsonl"
        )));
        assert_eq!(found.len(), 1);
        let ship = &found[0];
        assert_eq!((ship.id, ship.parent), (12312, 0));
        assert_eq!(ship.name, "cargoshiptest");
        assert_eq!((ship.at, ship.angle), ([900.0, -0.35, 900.0], 359.75));
        // Kuzeydoğudaki gemi bizde z'si eksi olan yerdedir.
        assert_eq!(ship.position().z, -900.0);
        for empty in [
            include_str!("../tests/veri-rust/find_heli.jsonl"),
            include_str!("../tests/veri-rust/status.jsonl"),
        ] {
            assert_eq!(entities(&message(empty)), []);
        }
        // 1000 metrelik dünyadan: bağlı parça ve boşluksuz sütun.
        let table = "realm entity group     parent name            position                 local\n\
                     sv    2549   272565509 2548   rowboat_storage (-120.90, 0.10, 161.39) \
                     (0.01, 0.28, 1.16) (357.35, 216.23, 91.81) (0.00, 270.00, 90.00) child\n\
                     sv    x      1 0 bozuk (1, 2, 3) (1, 2, 3) (1, 2, 3)\n\
                     sv    1      1 0 yarım (1, 2\n";
        let found = entities(table);
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].parent, found[0].angle), (2548, 216.23));
    }

    const ALI: &str = "76561198000000001";

    /// Alan adları yayımlanmış örneklerden; satır bizim.
    fn list(health: f32) -> String {
        format!(
            r#"[{{"SteamID":"{ALI}","OwnerSteamID":"0","DisplayName":"Ali \"Veli\" 7","Ping":42,
            "Address":"1.2.3.4:5","ConnectedSeconds":60,"ViolationLevel":0.0,"CurrentLevel":0.0,
            "UnspentXp":0.0,"Health":{health}}},{{"SteamID":"bozuk","DisplayName":"x"}}]"#
        )
    }

    #[test]
    fn a_player_is_found_on_the_map() {
        let mut tracker = Tracker::default();
        let now = Instant::now();
        assert_eq!(
            tracker.questions(now, true),
            [What::Players, What::Monuments, What::Info]
        );
        // Yanıt gelmeden aynısı sorulmaz, ama sonsuza dek de beklenmez.
        assert_eq!(tracker.questions(now + PLAYERS, true), []);
        assert_eq!(tracker.questions(now + GIVE_UP, true).len(), 3);

        tracker.answer(What::Players, &list(87.5), 100_000);
        let player = tracker.take_changed().unwrap().remove(0);
        assert_eq!(player.uuid.as_deref(), Some(ALI));
        assert_eq!((player.health, player.ping), (Some(87.5), Some(42)));
        assert_eq!((player.joined_ms, player.position), (40_000, None));

        let row = format!(
            "SteamID DisplayName POS ROT \n{ALI} Ali (1, 2) (3.50, 60.00, -300.00) (0.00, 9.00, 0.00) \n"
        );
        assert!(
            tracker
                .questions(now + GIVE_UP, true)
                .contains(&What::Direct)
        );
        tracker.answer(What::Direct, &row, 100_000);
        let at = tracker.take_changed().unwrap()[0].position.unwrap();
        assert_eq!((at.x, at.y, at.z), (3.5, 60.0, 300.0));

        // Okunamıyorsa öteki yol.
        for _ in 0..MISSES {
            tracker.answer(What::Direct, "SteamID DisplayName POS ROT \n", 100_000);
        }
        let asked = tracker.questions(now + GIVE_UP * 2, true);
        assert!(asked.contains(&What::Status) && !asked.contains(&What::Direct));
        let status = format!(
            "players : 1\n\nid                name            ping connected addr      owner violation \
             kicks entityId \n{ALI} \"Ali \"Veli\" 7\" 42   60s       1.2.3.4:5       0.0       0     12299 \n"
        );
        tracker.answer(What::Status, &status, 100_000);
        let table = message(include_str!("../tests/veri-rust/find_player.jsonl"));
        tracker.answer(What::Where, &table, 100_000);
        let at = tracker.take_changed().unwrap()[0].position.unwrap();
        assert_eq!((at.x, at.y, at.z), (0.0, 60.0, 300.0));

        // Aynı liste haber değildir; bir saniyelik oynama da.
        tracker.answer(What::Players, &list(87.5), 101_000);
        assert_eq!(tracker.take_changed(), None);
        tracker.answer(What::Players, &list(50.0), 101_000);
        assert!(tracker.take_changed().unwrap()[0].position.is_some());
        tracker.answer(What::Players, "[]", 101_000);
        assert_eq!(tracker.take_changed(), Some(Vec::new()));
        assert!(tracker.entities.is_empty());
        // Anlaşılmayan yanıt listeyi boşaltmaz.
        tracker.answer(What::Players, &list(50.0), 101_000);
        tracker.answer(What::Players, "hata", 101_000);
        assert_eq!(tracker.players.len(), 1);
    }

    #[test]
    fn monuments_are_named_and_placed() {
        let mut tracker = Tracker::default();
        let text = message(include_str!("../tests/veri-rust/monuments.jsonl"));
        tracker.answer(What::Monuments, &text, 0);
        let places = tracker.places.take().unwrap();
        assert_eq!(places.len(), 24);
        let harbor = &places[1];
        assert_eq!(harbor.kind, "rust:harbor_1");
        assert_eq!(harbor.name.as_deref(), Some("Harbor"));
        // Oyunda z 418, yani kuzeyde.
        assert_eq!((harbor.x, harbor.z), (-313, -418));
        // Yolunda boşluk olan prefab.
        let power = &places[10];
        assert_eq!(power.kind, "rust:power_sub_small_2");
        assert_eq!(power.name.as_deref(), Some("Substation"));
        let asked = tracker.questions(Instant::now(), true);
        assert!(!asked.contains(&What::Monuments));
        assert_eq!(monuments("Unknown"), None);
    }

    #[test]
    fn server_info_gives_fps_and_version() {
        let mut tracker = Tracker::default();
        let info = message(include_str!("../tests/veri-rust/serverinfo.jsonl"));
        tracker.answer(What::Info, &info, 0);
        assert_eq!(tracker.fps, Some(236.0));
        assert_eq!(tracker.version.as_deref(), Some("2638"));
    }

    /// 30 Aralık 2026'da gerçek sunucunun yanıtı ve yazdığı dosya.
    #[test]
    fn bans_are_read_open_and_closed() {
        let open = r#"[{"steamid":76561198000000001,"group":"Banned","username":"Ali Veli",
            "notes":"kötü söz","expiry":-1},{"steamid":76561198000000002,"group":"Banned",
            "username":"","notes":"","expiry":-1}]"#;
        let closed = "banid 76561198000000001 \"Ali Veli\" \"kötü söz\" -1\n\
                      banid 76561198000000002 \"\" \"\" -1\n";
        let found = bans(open).unwrap();
        assert_eq!(found, saved_bans(closed));
        assert_eq!(found[0].player, ALI);
        assert_eq!(found[0].reason.as_deref(), Some("kötü söz"));
        assert_eq!(found[1].name, None);
        assert_eq!(bans("[]"), Some(Vec::new()));
    }

    #[test]
    fn text_cannot_leave_its_quotes() {
        assert_eq!(quoted("a\" \"b\\\nquit"), "\"a' 'b/quit\"");
        assert!(steam_id(ALI));
        for bad in ["", "76561198", "7656119800000000x", "12345678901234567"] {
            assert!(!steam_id(bad), "{bad}");
        }
    }
}
