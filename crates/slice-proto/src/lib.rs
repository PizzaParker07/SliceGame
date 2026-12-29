//! Servis ile arayüzün konuştuğu dil. İki taraf da yalnızca bu türleri kullanır.
//!
//! Taşıma: `ws://127.0.0.1:<port>/v1`, her çerçeve bir [`ToService`] ya da [`ToClient`] (JSON).
//! Harita karoları: `GET /v1/servers/{server}/worlds/{world}/tiles/{zoom}/{x}/{z}.png`.
//! Yedeğin resmi: `GET /v1/servers/{server}/backups/{backup}.png`.
//! Eklenti simgesi: `GET /v1/plugins/{project}.png`, servis Modrinth'ten alıp küçültür.
//! Ayrıntılar: docs/mimari.md, docs/eklentiler.md

use serde::{Deserialize, Serialize};

pub const PROTOCOL: u32 = 1;

/// Sunucunun kalıcı kimliği. Klasör adı olarak da kullanılır: `[a-z0-9-]`, 1..=40.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ServerId(pub String);

impl ServerId {
    pub fn parse(text: &str) -> Option<Self> {
        let ok = (1..=40).contains(&text.len())
            && text
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            && !text.starts_with('-');
        ok.then(|| Self(text.to_owned()))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Game {
    Minecraft,
    Rust,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum State {
    /// Dosyalar indiriliyor ya da güncelleniyor. `done` 0..=1.
    Installing {
        step: String,
        done: f32,
    },
    /// Kullanıcı Minecraft EULA'sını onaylamadan sunucu açılmaz.
    NeedsEula,
    Stopped,
    Starting,
    Running {
        since_ms: u64,
    },
    Stopping,
    /// Beklenmedik kapanış.
    Crashed {
        reason: String,
    },
    /// Kurulum ya da güncelleme tamamlanamadı. `Start` baştan dener.
    Failed {
        reason: String,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Server {
    pub id: ServerId,
    pub name: String,
    pub game: Game,
    /// Örneğin "Paper 26.4.1".
    pub version: String,
    pub port: u16,
    pub slots: u32,
    pub memory_mb: u32,
    #[serde(flatten)]
    pub state: State,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NewServer {
    pub name: String,
    pub game: Game,
    /// Boşsa en yeni kararlı sürüm.
    pub version: Option<String>,
    pub port: u16,
    pub slots: u32,
    pub memory_mb: u32,
}

/// Çalışan sunucuda değişiklik bir sonraki açılışta geçerli olur. `None` olan alana dokunulmaz.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Change {
    pub name: Option<String>,
    pub port: Option<u16>,
    pub slots: Option<u32>,
    pub memory_mb: Option<u32>,
}

/// Minecraft dünyaları. Rust'ta tek dünya vardır ve `Overworld` sayılır.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum World {
    Overworld,
    Nether,
    End,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Position {
    pub world: World,
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GameMode {
    Survival,
    Creative,
    Adventure,
    Spectator,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    /// "minecraft:diamond_sword"
    pub id: String,
    pub count: u32,
    pub slot: i32,
}

/// Bilinmeyen değer `None` olur; servis uydurmaz, arayüz o alanı göstermez.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Player {
    pub uuid: Option<String>,
    pub name: String,
    pub position: Option<Position>,
    /// 0..=20
    pub health: Option<f32>,
    /// 0..=20
    pub food: Option<u32>,
    pub level: Option<u32>,
    /// Sonraki seviyeye kalan yolun oranı, 0..=1.
    pub progress: Option<f32>,
    pub mode: Option<GameMode>,
    pub joined_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineKind {
    Info,
    Warn,
    Error,
    Chat,
    /// Arayüzden yazılan komut.
    Command,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Line {
    pub at_ms: u64,
    pub kind: LineKind,
    /// `Chat` için konuşan oyuncu.
    pub who: Option<String>,
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackupReason {
    /// Kullanıcı istedi.
    Manual,
    /// Zamanı geldi.
    Scheduled,
    BeforeUpdate,
    BeforeRestore,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Backup {
    /// Sunucu içinde benzersiz, [`ServerId`] ile aynı kurala uyar.
    pub id: String,
    pub made_ms: u64,
    pub reason: BackupReason,
    pub bytes: u64,
    /// Yedekteki sunucunun sürümü, örneğin "Paper 26.3".
    pub version: String,
    /// O an oyunda olan kişi sayısı. Kapalı sunucuda 0.
    pub players: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupPlan {
    /// Kaç saatte bir. `None`: otomatik yedek kapalı.
    pub every_hours: Option<u32>,
    /// Saklanacak `Scheduled` yedek sayısı. Ötekiler kendiliğinden silinmez.
    pub keep: u32,
}

/// Sunucuda duran bir eklenti dosyası.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plugin {
    /// Dosyanın açıkken adı, örneğin "Chunky-1.4.jar". Kimlik olarak kullanılır.
    pub file: String,
    pub name: String,
    pub version: String,
    pub about: Option<String>,
    pub authors: Vec<String>,
    pub on: bool,
    /// Modrinth'teki projesi. Elle konan dosya özetinden tanınamazsa `None`.
    pub project: Option<String>,
    /// Bu sunucuya uyan daha yeni sürüm.
    pub newer: Option<String>,
    /// Açık sunucuda bu değişiklik henüz geçerli değil, yeniden başlatmak gerekir.
    pub waits: bool,
}

/// Modrinth aramasında çıkan eklenti.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FoundPlugin {
    pub project: String,
    pub name: String,
    pub about: String,
    pub author: String,
    pub downloads: u64,
    pub installed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Channel {
    Release,
    Beta,
    Alpha,
}

/// Kurulmadan önce kullanıcıya gösterilen her şey.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginOffer {
    pub project: String,
    pub name: String,
    pub author: String,
    pub downloads: u64,
    /// Kurulacak sürümün Modrinth kimliği; onayda geri gönderilir.
    pub release: String,
    pub version: String,
    pub channel: Channel,
    pub bytes: u64,
    /// Modrinth'teki sayfası.
    pub page: String,
    /// Birlikte kurulacak zorunlu eklentiler, kurulu olmayanlar.
    pub needs: Vec<String>,
    /// Kurulu ama kapalı duran zorunlu eklentiler. Açılmazlarsa bu da yüklenmez.
    pub off: Vec<String>,
}

/// Süren iş. `done` 0..=1.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Work {
    pub step: String,
    pub done: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Tile {
    pub zoom: u8,
    pub x: i32,
    pub z: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MapInfo {
    pub max_zoom: u8,
    /// Üretilmiş alanın blok sınırları: `[x0, z0, x1, z1)`. Dünya henüz yoksa `None`.
    pub area: Option<[i32; 4]>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Stats {
    /// İşlemci, bütün çekirdeklerin yüzdesi 0..=100.
    pub cpu: f32,
    pub memory_mb: u32,
    pub tps: Option<f32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToService {
    pub id: u64,
    #[serde(flatten)]
    pub ask: Ask,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "ask", rename_all = "snake_case")]
pub enum Ask {
    /// Bağlantının ilk iletisi olmak zorunda.
    Hello {
        protocol: u32,
        token: String,
    },
    Servers,
    Create {
        server: NewServer,
    },
    /// Yalnızca kullanıcı arayüzde açıkça onaylayınca gönderilir.
    AcceptEula {
        server: ServerId,
    },
    Configure {
        server: ServerId,
        change: Change,
    },
    /// En yeni kararlı sürüme geçer. Yalnızca kapalı sunucuda. Önce yedek alır; yedek
    /// alınamazsa güncellemez.
    Update {
        server: ServerId,
    },
    /// Süren kurulumu durdurur.
    CancelInstall {
        server: ServerId,
    },
    /// Sunucuyu dünyasıyla birlikte siler. Yalnızca kapalı sunucuda. `name` kullanıcının
    /// yazdığı addır; sunucunun adıyla aynı değilse silinmez. Yedekler durur.
    Delete {
        server: ServerId,
        name: String,
    },
    Start {
        server: ServerId,
    },
    Stop {
        server: ServerId,
    },
    Restart {
        server: ServerId,
    },
    Console {
        server: ServerId,
        line: String,
    },
    /// Son satırlar, eskiden yeniye.
    History {
        server: ServerId,
        limit: u32,
    },
    Players {
        server: ServerId,
    },
    Inventory {
        server: ServerId,
        player: String,
    },
    Backups {
        server: ServerId,
    },
    /// Hemen yedek alır. Sunucu açık olabilir.
    BackUp {
        server: ServerId,
    },
    /// Yedekteki dünyaya, ayarlara ve sürüme döner. Yalnızca kapalı sunucuda. Önce şimdiki
    /// hâli yedekler; yedek alınamazsa ya da seçilen yedek bozuksa hiçbir şeye dokunmaz.
    Restore {
        server: ServerId,
        backup: String,
    },
    /// Süren yedeği ya da geri dönüşü bırakır.
    CancelBackup {
        server: ServerId,
    },
    DeleteBackup {
        server: ServerId,
        backup: String,
    },
    PlanBackups {
        server: ServerId,
        plan: BackupPlan,
    },
    Plugins {
        server: ServerId,
    },
    /// Sunucunun sürümüne uyan eklentiler. Boş metin en çok indirilenleri getirir.
    FindPlugins {
        server: ServerId,
        text: String,
        /// Atlanacak sonuç sayısı.
        skip: u32,
    },
    PluginOffer {
        server: ServerId,
        project: String,
    },
    /// Yalnızca kullanıcı `PluginOffer` içeriğini görüp onaylayınca gönderilir.
    InstallPlugin {
        server: ServerId,
        project: String,
        release: String,
    },
    SwitchPlugin {
        server: ServerId,
        file: String,
        on: bool,
    },
    /// Önce yedek alır.
    UpdatePlugin {
        server: ServerId,
        file: String,
    },
    /// Önce yedek alır. Eklentinin ayar klasörü durur.
    DeletePlugin {
        server: ServerId,
        file: String,
    },
    /// Haritanın sınırı ve en uzak zoom'u.
    Map {
        server: ServerId,
        world: World,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ToClient {
    Reply {
        id: u64,
        reply: Reply,
    },
    /// Kullanıcıya gösterilebilir Türkçe açıklama.
    Failed {
        id: u64,
        message: String,
    },
    Event {
        event: Event,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "reply", rename_all = "snake_case")]
pub enum Reply {
    /// İstek kabul edildi. Durum değişikliği `Event::Server` ile gelir.
    Done,
    Servers {
        servers: Vec<Server>,
    },
    Created {
        server: Server,
    },
    History {
        lines: Vec<Line>,
    },
    Players {
        players: Vec<Player>,
    },
    Inventory {
        items: Vec<Item>,
    },
    Map {
        map: MapInfo,
    },
    Backups {
        backups: Vec<Backup>,
        plan: BackupPlan,
    },
    Plugins {
        plugins: Vec<Plugin>,
        /// [`Event::Plugins`] ile aynı.
        restart: bool,
    },
    FoundPlugins {
        found: Vec<FoundPlugin>,
        /// Toplam sonuç.
        total: u32,
    },
    PluginOffer {
        offer: PluginOffer,
    },
}

/// İstenmeden gelen haberler. `Hello` sonrası hepsi yollanır.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    Server {
        server: Server,
    },
    Line {
        server: ServerId,
        line: Line,
    },
    /// Listenin tamamı, en çok saniyede iki kez.
    Players {
        server: ServerId,
        players: Vec<Player>,
    },
    Stats {
        server: ServerId,
        stats: Stats,
    },
    Deleted {
        server: ServerId,
    },
    /// Yedek listesinin ya da planın son hâli, eskiden yeniye.
    Backups {
        server: ServerId,
        backups: Vec<Backup>,
        plan: BackupPlan,
    },
    /// Eklenti listesinin son hâli, ada göre sıralı.
    Plugins {
        server: ServerId,
        plugins: Vec<Plugin>,
        /// Açık sunucuda çalışanlar listeden farklı: yeniden başlatmak gerekir. Silinen
        /// eklenti listede olmasa da yeniden başlatana kadar çalışır.
        restart: bool,
    },
    /// Eklenti kurma, güncelleme ya da silme ilerledi. `None`: bitti.
    PluginWork {
        server: ServerId,
        work: Option<Work>,
        error: Option<String>,
    },
    /// Yedekleme işi ilerledi. `None`: bitti. `error` varsa başarısız oldu.
    BackupWork {
        server: ServerId,
        work: Option<Work>,
        error: Option<String>,
    },
    /// Bu karolar değişti, görünenler yeniden istenmeli. 404 dönen karo silinmiştir.
    Tiles {
        server: ServerId,
        world: World,
        tiles: Vec<Tile>,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_ids_cannot_leave_their_folder() {
        assert!(ServerId::parse("koy-smp").is_some());
        for bad in ["", "..", "a/b", "Koy", "-x", "köy", &"a".repeat(41)] {
            assert!(ServerId::parse(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn messages_survive_the_wire() {
        let id = ServerId("koy-smp".into());
        let ask = ToService {
            id: 7,
            ask: Ask::Start { server: id.clone() },
        };
        let text = serde_json::to_string(&ask).unwrap();
        assert_eq!(text, r#"{"id":7,"ask":"start","server":"koy-smp"}"#);
        assert_eq!(serde_json::from_str::<ToService>(&text).unwrap(), ask);

        let server = Server {
            id,
            name: "Köy SMP".into(),
            game: Game::Minecraft,
            version: "Paper 26.4.1".into(),
            port: 25565,
            slots: 40,
            memory_mb: 4096,
            state: State::Running { since_ms: 5 },
        };
        let event = ToClient::Event {
            event: Event::Server { server },
        };
        let text = serde_json::to_string(&event).unwrap();
        assert_eq!(serde_json::from_str::<ToClient>(&text).unwrap(), event);

        // Silme isteği, yazılan adı taşımadan çözülmemeli.
        let bare = r#"{"id":8,"ask":"delete","server":"koy-smp"}"#;
        assert!(serde_json::from_str::<ToService>(bare).is_err());
        let failed: State =
            serde_json::from_str(r#"{"state":"failed","reason":"ağ yok"}"#).unwrap();
        assert!(matches!(failed, State::Failed { .. }));
    }
}
