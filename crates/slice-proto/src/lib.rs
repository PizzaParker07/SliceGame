//! Servis ile arayüzün konuştuğu dil. İki taraf da yalnızca bu türleri kullanır.
//!
//! Taşıma: `ws://127.0.0.1:<port>/v1`, her çerçeve bir [`ToService`] ya da [`ToClient`] (JSON).
//! Harita karoları: `GET /v1/servers/{server}/worlds/{world}/tiles/{zoom}/{x}/{z}.png`.
//! Rust'ta inşaat yasağı: aynı adresin `nobuild/{zoom}/{x}/{z}.png` hâli, saydam; yasak yoksa 404.
//! Rust'ta ağaçsız zemin: `ground/{x}/{z}.png`, zoom 0 karosunun adresi.
//! Yedeğin resmi: `GET /v1/servers/{server}/backups/{backup}.png`.
//! Eklenti simgesi: `GET /v1/plugins/{project}.png`, servis Modrinth'ten alıp küçültür.
//! Eşya simgesi: `GET /v1/items/{ad}.png`, örneğin `diamond_sword`.
//! Zararın resmi: `GET /v1/servers/{server}/harms/{harm}/{adım}.png`; adım `0..=steps` ya da
//! `now`.
//! Ayrıntılar: docs/mimari.md, docs/eklentiler.md, docs/zararlar.md

pub mod icons;
pub mod solid;

use serde::{Deserialize, Serialize};

pub const PROTOCOL: u32 = 10;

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

/// Sunucunun türü.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Software {
    /// Eklenti (plugin) çalıştırır.
    Paper,
    /// Mojang'ın kendi sunucusu; eklenti de mod da çalıştırmaz.
    Vanilla,
    /// Mod çalıştıranlar.
    Fabric,
    Forge,
    NeoForge,
    /// Rust oyununun Steam'den inen kendi sunucusu. Tek `Game::Rust` türü.
    Facepunch,
}

/// Bir sunucu türünün desteklediği Minecraft sürümü.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameVersion {
    /// "26.3"
    pub id: String,
    /// Bu tür için kararlı bir yapısı var mı? Yoksa deneme yapısı kurulur.
    pub stable: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Difficulty {
    Peaceful,
    Easy,
    Normal,
    Hard,
}

/// Oyun ayarları. Okurken `None`: bu sürümde yok ya da bilinmiyor. Değiştirirken `None`:
/// dokunma.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameSettings {
    pub difficulty: Option<Difficulty>,
    /// Yeni gelenlerin oyun kipi.
    pub mode: Option<GameMode>,
    pub pvp: Option<bool>,
    /// Ölünce eşyalar kalsın.
    pub keep_inventory: Option<bool>,
    /// Creeper ve benzerleri blok kırabilsin.
    pub mob_griefing: Option<bool>,
    pub fire_spreads: Option<bool>,
    pub monsters: Option<bool>,
    pub fall_damage: Option<bool>,
    /// Gece gündüz işlesin.
    pub time_passes: Option<bool>,
    pub weather_changes: Option<bool>,
    /// Hayatta kalma kipinde uçan atılmasın (bazı modlar ister).
    pub allow_flight: Option<bool>,
    /// Görüş uzaklığı, chunk: 2..=32.
    pub view_distance: Option<u32>,
    /// Büyüme hızı (random tick speed). Oyunun varsayılanı 3.
    pub growth: Option<u32>,
    /// Geceyi geçmek için uyuması gerekenlerin yüzdesi, 0..=100.
    pub sleepers: Option<u32>,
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
    Starting {
        /// Açılışın o anki aşaması, örneğin "Dünya üretiliyor". Bilinmiyorsa `None`.
        #[serde(default)]
        step: Option<String>,
    },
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
    pub software: Software,
    /// Gösterilecek ad, örneğin "Paper 26.3".
    pub version: String,
    /// Yalnızca Minecraft sürümü, örneğin "26.3". Kurulum bitmeden ve Rust'ta boştur.
    pub minecraft: String,
    pub port: u16,
    pub slots: u32,
    pub memory_mb: u32,
    /// Yalnızca izin verilenler girebilir. Minecraft 26.3'ten beri oyunun varsayılanı.
    pub invite_only: bool,
    /// Dünyanın tohumu; dünya kurulmadan bilinmez. JavaScript sayıları yuvarladığı için yazıdır.
    pub seed: Option<String>,
    /// Rust haritasının kenarı, metre. Minecraft'ta `None`.
    #[serde(default)]
    pub world_size: Option<u32>,
    /// Rust: sıfırlama planları.
    #[serde(default)]
    pub wipes: Vec<WipeState>,
    /// Rust: Steam'de daha yeni sürüm var; oyunu güncellenen oyuncular bu sunucuya giremez.
    /// `None`: henüz bakılamadı.
    #[serde(default)]
    pub outdated: Option<bool>,
    /// Rust sunucusu açıkken Steam'e bağlı mı? `Some(false)`: açılıştan sonraki bir dakikada
    /// bağlanamadı ya da bağlantı koptu; oyuncular giremeyebilir. `None`: henüz belli değil,
    /// kapalı ya da Minecraft.
    #[serde(default)]
    pub steam: Option<bool>,
    #[serde(default)]
    pub restarts: Option<RestartPlan>,
    /// Sıradaki yeniden başlatma: planınki ya da [`Ask::RestartIn`]'inki.
    #[serde(default)]
    pub restart_at_ms: Option<u64>,
    #[serde(default)]
    pub alarms: Alarms,
    /// Rust: dünyanın geldiği yer. `None`: Minecraft. `Made`'in tohumu ve boyu, henüz
    /// bilinmiyorsa yukarıdaki `seed` ve `world_size` ile birlikte dolar.
    #[serde(default)]
    pub map: Option<MapChoice>,
    /// Kullanıcının eklediği başlangıç parametreleri; yoksa boş (bkz. [`Change::extra`]).
    #[serde(default)]
    pub extra: String,
    #[serde(flatten)]
    pub state: State,
}

/// Sunucu klasöründeki bir dosya ya da klasör. SliceGame'in kendi kayıtları (`slice` ile
/// başlayanlar) hiç gönderilmez.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileItem {
    /// Sunucu klasörüne göre yolu, `/` ile: "plugins/Essentials/config.yml".
    pub path: String,
    pub folder: bool,
    /// Klasörde 0.
    pub bytes: u64,
    pub changed_ms: Option<u64>,
    /// Düzenleyicide açılabilir: metin dosyası ve yeterince küçük.
    pub text: bool,
    /// Şu an değiştirilemez, silinemez ve adı değişmez; nedeni.
    pub locked: Option<String>,
}

/// Çöpteki bir şey ya da kaydederken saklanan eski hâl.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrashItem {
    pub id: String,
    /// Eski yolu.
    pub path: String,
    pub folder: bool,
    pub bytes: u64,
    pub at_ms: u64,
    /// Silinmedi; dosya kaydedilirken önceki hâli saklandı.
    pub old: bool,
}

/// Sunucuya nereden girilir. Dış bir hizmete sorulmaz; hepsi bu bilgisayardan ve modemden öğrenilir.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reach {
    /// Evdeki ağda bu bilgisayarın adresi: "192.168.1.20". Ağ yoksa `None`.
    pub home: Option<String>,
    /// Modemin internetteki adresi. Modem söylemediyse ya da henüz sorulmadıysa `None`.
    pub internet: Option<String>,
    pub port: u16,
    pub gate: Gate,
    /// Rust+ telefon uygulaması. `None`: kapalı ya da Minecraft.
    #[serde(default)]
    pub companion: Option<Companion>,
}

/// Rust+ açıkken bağlantısı.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Companion {
    /// TCP.
    pub port: u16,
    /// Modemdeki kapısı; [`Ask::OpenGate`] istenmişse oyununkiyle birlikte açılır.
    pub gate: Gate,
    /// Facepunch'ın sunucusu internetten bu porta ulaşabildi mi? Oyunun kendi denetimidir.
    /// `false` ise oyun Rust+'ı bu açılışta kapatmıştır. `None`: henüz belli değil.
    pub reached: Option<bool>,
}

/// Modemdeki kapının durumu. Kapı yalnız kullanıcı isterse açılır ([`Ask::OpenGate`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Gate {
    /// İstenmedi.
    Shut,
    /// İstendi, sunucu açılınca açılacak.
    Waiting,
    Opening,
    /// Modem portu açtı. Dışarıdan girilebildiği denenmiş değildir.
    Open,
    /// Modem bulunamadı ya da UPnP kapalı; port elle açılabilir.
    NoAnswer,
    /// Modemin kendisi de ortak bir adresin arkasında (CGNAT ya da ikinci modem): port açmak
    /// yetmez, dışarıdan girilemez.
    Shared,
    /// Modem istemedi, port başkasında ya da güvenlik duvarı izin vermiyor.
    Refused {
        reason: String,
    },
}

/// Rust sunucusunun ayarları. Okurken `None`: henüz bilinmiyor. Değiştirirken `None`: dokunma,
/// boş yazı: sil. `only_here`, `rust_plus` ve `rust_plus_port` dışındakiler açık sunucuda hemen geçerli
/// olur.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RustSettings {
    /// Sunucu listesindeki açıklama; çok satırlı olabilir, en çok 1000 karakter. `"` işareti `'` olur.
    pub description: Option<String>,
    /// Sunucunun sayfasındaki geniş resmin adresi, http ya da https.
    pub header_image: Option<String>,
    /// Sunucunun logosunun adresi, http ya da https.
    pub logo_image: Option<String>,
    pub website: Option<String>,
    /// Oyuncular birbirine zarar veremez.
    pub pve: Option<bool>,
    /// Bir oyun gününün uzunluğu, dakika: 1..=1440. Oyunun varsayılanı 80.
    pub day_minutes: Option<u32>,
    /// Gece gündüz işlesin.
    pub time_passes: Option<bool>,
    /// Yapıların çürüme hızı: 0 yok, 1 normal; 0..=100.
    pub decay: Option<f32>,
    /// Dolapta bakım malzemesi istensin.
    pub upkeep: Option<bool>,
    pub radiation: Option<bool>,
    /// Devriye helikopteri, kargo gemisi, hava desteği.
    pub events: Option<bool>,
    /// Kımıldamayan oyuncu bu kadar dakika sonra atılır; 0 kapalı.
    pub idle_kick_minutes: Option<u32>,
    /// Takım sınırı; 0 takımları kapatır.
    pub max_team: Option<u32>,
    /// Yalnız bu bilgisayardan girilebilir. Okurken hep doludur, seçileni söyler; açık sunucuda
    /// yeniden başlatınca geçerli olur.
    pub only_here: Option<bool>,
    /// Dünya kaç saniyede bir kaydedilsin: 60..=3600.
    pub save_seconds: Option<u32>,
    /// Rust+ telefon uygulaması bağlanabilsin. Okurken hep doludur; yeniden başlatınca geçerli olur.
    pub rust_plus: Option<bool>,
    /// Rust+ portu (TCP), 1024..=65535. Okurken hep doludur; yeniden başlatınca geçerli olur.
    pub rust_plus_port: Option<u16>,
}

/// Rust dünyası nereden gelsin.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "map", rename_all = "snake_case")]
pub enum MapChoice {
    /// Oyun üretir. `seed` yoksa rastgele.
    Made { seed: Option<u32>, size: u32 },
    /// Hazır `.map` dosyasının adresi. Oyuncular da haritayı buradan indirir, herkese açık olmalıdır.
    Url { url: String },
    /// Bu bilgisayardaki `.map` dosyası; servis kendine kopyalar. Oyuncular haritayı indiremez:
    /// yalnız bu bilgisayardan girilebilir. İsterken dosyanın yolu, okurken yalnızca adıdır.
    File { path: String },
}

/// Hazır harita dosyasının incelemesi.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MapCheck {
    /// Dosyanın adı.
    pub name: String,
    pub bytes: u64,
    /// Haritanın kenarı, metre.
    pub size: u32,
}

/// Rust: kendiliğinden sıfırlama (wipe) planı. Bir sunucuda birden çok olabilir; aynı ana düşenler
/// tek seferde yapılır.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WipePlan {
    /// Servis verir. Yeni planda boştur.
    #[serde(default)]
    pub id: String,
    /// En çok 40 karakter.
    pub name: String,
    #[serde(default)]
    pub about: String,
    pub on: bool,
    pub when: WipeWhen,
    pub parts: WipeParts,
    pub maps: WipeMaps,
    /// Ek silinecek dosyalar, sunucunun klasörüne göre: "oxide/data/Kits*.json". Yalnız dosyalar;
    /// `*` ve `?` klasör sınırını aşmaz.
    #[serde(default)]
    pub extra: Vec<String>,
    /// Kaç dakika kala duyurulsun, büyükten küçüğe.
    pub warn: Vec<u32>,
    /// Duyuruda "{dakika}" yerine kalan süre yazılır. Boşsa servisin kendi yazısı.
    #[serde(default)]
    pub message: String,
}

/// Gün ve saat, servisin çalıştığı bilgisayarındır; yaz saatinde de yerinde kalır.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WipeWhen {
    pub every: WipeEvery,
    /// 1 pazartesi .. 7 pazar. `Forced` ve `Once` kullanmaz.
    pub day: u8,
    /// 0..=23. `Forced` kullanmaz, dakika da öyle.
    pub hour: u8,
    /// 0..=59
    pub minute: u8,
    /// Yalnız `Once`: yıl, ay, gün.
    #[serde(default)]
    pub date: Option<(i16, u8, u8)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WipeEvery {
    Weekly,
    /// Ayın birinci, üçüncü ve varsa beşinci haftasındaki o gün.
    Biweekly,
    /// Ayın ilk haftasındaki o gün.
    Monthly,
    /// Oyunun zorunlu güncelleme günü: ayın ilk perşembesi, 19.00 Londra saati. Güncelleme çıkınca
    /// önce o kurulur; bunun için öteki Rust sunucuları kapalı olmalıdır.
    Forced,
    /// Bir kez; yapılınca plan kapanır.
    Once,
}

/// Neler silinsin. En az biri ya da ek dosya seçili olmalıdır.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WipeParts {
    /// Harita, yapılar, eşyalar, takımlar, ölümler, tabela resimleri; oyuncu durumları da.
    pub world: bool,
    /// Yalnız oyuncu durumları (görevler, harita işaretleri).
    pub players: bool,
    pub clans: bool,
    /// Öğrenilen planlar (blueprint) kaç sıfırlamada bir silinsin; 1 her seferinde. `None`: hiç.
    pub blueprints_every: Option<u32>,
}

/// Dünya silinince hangi haritayla açılsın.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "next", rename_all = "snake_case")]
pub enum WipeMaps {
    Same,
    /// `size` yoksa boy aynı kalır.
    Random {
        size: Option<u32>,
    },
    /// Bitince başa döner. `shuffle`: her turda başka sırayla, hepsi bir kez.
    List {
        maps: Vec<MapChoice>,
        shuffle: bool,
    },
}

/// Planın şu anki hâli.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WipeState {
    pub plan: WipePlan,
    pub outlook: WipeOutlook,
    /// Bu tarih atlanacak ([`Ask::SkipWipe`]).
    pub skipped_ms: Option<u64>,
    /// Bu planla yapılmış sıfırlama.
    pub done: u32,
}

/// Sıradaki sıfırlama.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WipeOutlook {
    /// Sıradaki en çok üç tarih; atlanacak olan yoktur. Plan kapalıysa boş. İlki geçmişteyse
    /// yapılmak üzeredir.
    pub next_ms: Vec<u64>,
    /// Dünya silinmiyorsa `None`. Rastgeleyse `seed` boştur, o an seçilir.
    pub map: Option<MapChoice>,
    /// Sıradakinde öğrenilen planlar da silinecek mi?
    pub blueprints: bool,
}

/// Bir plan şimdi yapılsa ne silinirdi. Hiçbir şeye dokunmadan sayılır.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WipePreview {
    pub groups: Vec<WipeGroup>,
    /// Plan kapalı olsa da açıkmış gibi.
    pub outlook: WipeOutlook,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WipeGroup {
    pub kind: WipeKind,
    pub count: u32,
    pub bytes: u64,
    /// İlk 50 dosya, sunucunun klasörüne göre.
    pub files: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WipeKind {
    World,
    Players,
    Clans,
    Blueprints,
    Extra,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NewServer {
    pub name: String,
    pub game: Game,
    pub software: Software,
    /// Minecraft sürümü. Boşsa bu türün en yeni kararlı sürümü.
    pub version: Option<String>,
    pub port: u16,
    pub slots: u32,
    pub memory_mb: u32,
    pub invite_only: bool,
    /// Boşsa rastgele. Yazı da olabilir, oyun onu kendi sayıya çevirir. Rust'ta yalnızca
    /// 0..=2147483647.
    pub seed: Option<String>,
    /// Yalnızca Rust: haritanın kenarı, metre, 1000..=6000. Boşsa 3000, Mac'te 1000.
    #[serde(default)]
    pub world_size: Option<u32>,
    /// Yalnızca Rust: sunucuya yalnız bu bilgisayardan girilebilir.
    #[serde(default)]
    pub only_here: bool,
}

/// Çalışan sunucuda değişiklik bir sonraki açılışta geçerli olur. `None` olan alana dokunulmaz.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Change {
    pub name: Option<String>,
    pub port: Option<u16>,
    pub slots: Option<u32>,
    pub memory_mb: Option<u32>,
    /// Açık sunucuda hemen geçerli olur.
    pub invite_only: Option<bool>,
    /// Ek başlangıç parametreleri: Rust'ta `+server.x 5`, Minecraft'ta Java seçenekleri (`-XX:…`).
    /// Boş yazı siler. SliceGame'in yönettiklerini değiştiremez; o zaman nedeni söylenir.
    #[serde(default)]
    pub extra: Option<String>,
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

/// Oyuncunun o anki yeri. Yalnızca yer değişince ve harita izlenirken gelir; saniyede en çok 10.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Move {
    pub player: String,
    #[serde(flatten)]
    pub at: Position,
    /// [`Player::yaw`] ile aynı.
    pub yaw: Option<f32>,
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
    /// "minecraft:diamond_sword", Rust'ta kısa adı: "rifle.ak".
    pub id: String,
    pub count: u32,
    /// Minecraft: 0-8 hızlı çubuk, 9-35 çanta, 100-103 ayaktan başa zırh, -106 sol el.
    /// Rust: 0-5 kemer, 10-33 çanta, 100-107 giyilenler.
    pub slot: i32,
}

/// Bir yere konacak ya da orada görülen eşya.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stack {
    pub id: String,
    pub count: u32,
}

/// Bilinmeyen değer `None` olur; servis uydurmaz, arayüz o alanı göstermez.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Player {
    /// Rust'ta SteamID64.
    pub uuid: Option<String>,
    pub name: String,
    pub position: Option<Position>,
    /// Minecraft'ta 0..=20, Rust'ta 0..=100.
    pub health: Option<f32>,
    /// Minecraft'ta 0..=20, Rust'ta kalori 0..=500.
    pub food: Option<u32>,
    /// Rust: su, 0..=250.
    #[serde(default)]
    pub water: Option<u32>,
    pub level: Option<u32>,
    /// Sonraki seviyeye kalan yolun oranı, 0..=1.
    pub progress: Option<f32>,
    pub mode: Option<GameMode>,
    pub joined_ms: u64,
    /// Gecikme, milisaniye. Yalnızca Rust.
    #[serde(default)]
    pub ping: Option<u32>,
    /// Gövdesinin baktığı yön, derece; 0 güney, saat yönünde (Minecraft'ın kendi ölçüsü).
    #[serde(default)]
    pub yaw: Option<f32>,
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
    /// Rust: sıfırlamadan önce.
    BeforeWipe,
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Goods {
    /// "minecraft:diamond"
    pub id: String,
    pub count: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Cause {
    Player,
    /// Kimin patlattığı bilinmeyen TNT.
    Tnt,
    Creeper,
    Fire,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Culprit {
    pub cause: Cause,
    /// Oyuncunun adı; öteki nedenlerde kayıttaki ad.
    pub name: String,
    pub broken: u32,
    pub taken: Vec<Goods>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HarmState {
    /// Zarar duruyor.
    Open,
    /// Yalnızca sandıktan alınanlar geri kondu.
    ItemsBack,
    Undone,
}

/// Bir oyuncunun yaptığı yere başkasının verdiği zarar; yakın yer ve zamandakiler tek olaydır.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Harm {
    pub id: String,
    pub world: World,
    /// Yeri yapan oyuncu.
    pub victim: String,
    pub from_ms: u64,
    pub to_ms: u64,
    /// Resimlerin gösterdiği yer, blok: `[x0, z0, x1, z1)`, 3:2.
    pub view: [i32; 4],
    /// Çok zarar verenden aza.
    pub culprits: Vec<Culprit>,
    pub broken: u32,
    /// Kırılan bloklar ve alınan eşyalar, çoktan aza.
    pub lost: Vec<Goods>,
    /// Zararın olduğu anlar, `from_ms`..`to_ms` içinde 0..=1.
    pub marks: Vec<f32>,
    /// Oynatmanın son adımı. 0 zarardan öncesi, `steps` zararın tamamı.
    pub steps: u8,
    pub state: HarmState,
}

/// Blokları kaydeden eklentinin (CoreProtect) durumu.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "recorder", rename_all = "snake_case")]
pub enum Recorder {
    /// Bu sunucu türünde blok kaydı desteklenmiyor.
    Unsupported,
    Missing,
    /// Kurulu ama sunucu yeniden başlayınca kaydetmeye başlayacak.
    Waits,
    Ready,
    /// Kurulu ama kayıtları okunamıyor.
    Broken {
        reason: String,
    },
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
    /// Açık sunucuda bu değişiklik henüz geçerli değil, yeniden başlatmak gerekir. Rust'ta hep
    /// `false`: çatı eklentiyi çalışırken yükler.
    pub waits: bool,
    /// Son derleme ya da çalışma hatası. Yalnızca Rust.
    #[serde(default)]
    pub trouble: Option<String>,
    /// [`Ask::PluginSettings`] ile okunabilen ayar dosyası var. Yalnızca Rust.
    #[serde(default)]
    pub settings: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FrameworkKind {
    Carbon,
    Oxide,
}

/// Rust sunucusuna eklenti taktıran ayrı program; aynı anda yalnız biri kurulu olur. Kullanıcı
/// isteyince kendi adresinden iner. Kurulunca sunucu oyunun listesinde "Modded" bölümünde görünür.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Framework {
    pub kind: FrameworkKind,
    /// "Carbon" ya da "Oxide".
    pub name: String,
    pub installed: Option<String>,
    /// Oyun güncellendi, kurulu sürüm ona uymuyor: güncellenene ya da kaldırılana kadar sunucu
    /// açılmaz. Yalnızca Oxide.
    pub waits: bool,
    /// `latest` de kurulu oyuna uymuyor, yenisi beklenmeli. Dosya inmeden bilinemediği için
    /// `false` uyduğunu göstermez.
    pub misfit: bool,
    /// Kurulabilecek sürüm. Ağ yoksa `None`.
    pub latest: Option<String>,
    /// İnecek dosyanın boyu.
    pub bytes: Option<u64>,
    /// Kendi sayfası.
    pub page: String,
}

/// Rust: Carbon'la gelen çarpanlar. 1 oyunun kendi değeridir.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Modules {
    /// Ağaç, taş, hayvan, ekin, yerden toplanan, taş ocağı ve kazıcı.
    pub gather: f32,
    /// Bir yığına sığan eşya.
    pub stack: f32,
}

/// `None`: dokunma. Değerler 1..=100.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModuleChange {
    pub gather: Option<f32>,
    pub stack: Option<f32>,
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
    /// Mod oyuncuların bilgisayarında da kurulu olmalı.
    pub players_too: bool,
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
    /// Bunlar oyuncuların bilgisayarında da kurulu olmalı (kendisi dahil olabilir).
    pub players_too: Vec<String>,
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

/// Oyunun dünyada kurduğu bir yapı; o chunk'a henüz kimse gitmemiş olabilir.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    /// Oyundaki kimliği, örneğin "minecraft:village_plains". Modlardan da gelebilir. Rust'ta
    /// "rust:" ve prefab'ın adıdır, örneğin "rust:harbor_1".
    pub kind: String,
    /// Oyunun söylediği ad, örneğin "Large Fishing Village". Minecraft'ta `None`.
    #[serde(default)]
    pub name: Option<String>,
    pub x: i32,
    pub z: i32,
    /// Tohumdan hesaplandı; oraya henüz kimse gitmedi.
    #[serde(default)]
    pub guess: bool,
}

/// Sunucudan yasaklanan oyuncu.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ban {
    /// Rust'ta SteamID64, Minecraft'ta oyuncunun adı.
    pub player: String,
    pub name: Option<String>,
    pub reason: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// Bütün komutlar, yetki vermek dahil. Minecraft'ta 4. seviye.
    Owner,
    /// Atma ve yasaklama. Minecraft'ta 3. seviye.
    Moderator,
}

/// Sunucunun yetkilisi.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Staff {
    /// Rust'ta SteamID64, Minecraft'ta oyuncunun adı.
    pub player: String,
    pub name: Option<String>,
    pub role: Role,
    /// Yetki sunucu yeniden başlayınca geçerli olacak: Minecraft bunu açıkken veremedi.
    #[serde(default)]
    pub waits: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeedKind {
    Kick,
    Ban,
    Unban,
    /// Yetki verildi; hangisi olduğu [`Deed::role`]'dedir.
    Promote,
    Demote,
    /// Eşya verildi; ne olduğu [`Deed::note`]'tadır, örneğin "64 minecraft:oak_log".
    Give,
}

/// Bir oyuncuya yapılan işlem. Panelden de oyundan da yapılmış olabilir.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Deed {
    /// Sunucu içinde benzersiz, zamanla artar.
    pub id: u64,
    pub at_ms: u64,
    pub kind: DeedKind,
    /// Rust'ta SteamID64, Minecraft'ta oyuncunun adı.
    pub player: String,
    pub name: Option<String>,
    /// Oyunda yapan kişi. `None`: panelden ya da konsoldan.
    pub by: Option<String>,
    pub role: Option<Role>,
    /// Neden ya da ayrıntı.
    pub note: Option<String>,
}

/// Oyuncuya verilebilecek eşya; modlarınkiler dahil.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemKind {
    /// "minecraft:oak_log", Rust'ta kısa adı: "wood".
    pub id: String,
    /// Oyunun Türkçe adı; yoksa İngilizcesi.
    pub name: String,
    /// Aramada kullanılan İngilizce adı, `name` ondan farklıysa.
    pub alias: Option<String>,
    /// Bir yığına sığan. Bilinmiyorsa 64.
    pub stack: u32,
}

/// Sunucunun kendiliğinden yeniden başlaması. Saatler servisin çalıştığı bilgisayarındır.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestartPlan {
    /// 1 pazartesi .. 7 pazar. Boşsa her gün.
    pub days: Vec<u8>,
    /// (saat, dakika)
    pub times: Vec<(u8, u8)>,
    /// Kaç dakika kala duyurulsun, büyükten küçüğe: örneğin 10, 5, 1.
    pub warn: Vec<u32>,
    /// Duyuruda "{dakika}" yerine kalan süre yazılır. Boşsa servisin kendi yazısı.
    pub message: String,
}

/// Geçmişteki bir an. Boş alan o an ölçülmemiştir.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct StatPoint {
    pub at_ms: u64,
    pub tps: Option<f32>,
    /// Rust'ta kare hızı.
    pub fps: Option<f32>,
    pub memory_mb: Option<u32>,
    pub cpu: Option<f32>,
    pub players: u32,
}

/// Eşikler. `None`: uyarma.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Alarms {
    /// TPS (Rust'ta kare hızı) bunun altına inince.
    pub speed_below: Option<f32>,
    /// Bellek bunu geçince, MB.
    pub memory_above_mb: Option<u32>,
    /// Eşik bu kadar saniye aşılı kalırsa. 0 ise 30 sayılır.
    pub after_seconds: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlarmKind {
    Speed,
    Memory,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportKind {
    General,
    Bug,
    Cheat,
    Abuse,
    Idea,
}

/// Oyuncunun F7 ile yaptığı ihbar. Biçimi gerçek ihbarla doğrulanmadı: okunamayan alan `None`
/// olur, `raw` her zaman doludur.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    /// Sunucu içinde benzersiz. Aynı kimlikle ikinci kez gelirse öncekinin tamamlanmışıdır.
    pub id: u64,
    pub at_ms: u64,
    /// İhbar eden, SteamID64.
    pub by: Option<String>,
    pub by_name: Option<String>,
    /// İhbar edilen, SteamID64.
    pub target: Option<String>,
    pub target_name: Option<String>,
    pub kind: Option<ReportKind>,
    pub subject: Option<String>,
    pub message: Option<String>,
    /// Sunucunun yazdığının aslı.
    pub raw: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeathCause {
    Player,
    /// Bilim insanı, hayvan, taret gibi oyunun kendi varlığı.
    Npc,
    Suicide,
    Fall,
    Other,
}

/// Rust: bir oyuncunun ölümü. Kurbanı bot olanlar yoktur.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Death {
    pub at_ms: u64,
    /// SteamID64
    pub victim: String,
    pub victim_name: Option<String>,
    /// Öldüren oyuncu, SteamID64.
    pub by: Option<String>,
    /// Öldürenin adı; `Other`'da oyunun söylediği neden, örneğin "Hunger".
    pub by_name: Option<String>,
    pub cause: DeathCause,
    pub position: Option<Position>,
    /// Sunucunun yazdığı satır.
    pub raw: String,
}

/// Rust haritasında yeri değişebilen ya da oyuncunun kurduğu şey: araç, helikopter, dolap.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Thing {
    /// Oyunun varlık kimliği; aynı şey yer değiştirse de aynı kalır.
    pub id: u64,
    /// Prefab'ın adı, örneğin "cupboard.tool.deployed".
    pub kind: String,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    /// Baktığı yön, derece; 0 kuzey, saat yönünde.
    pub angle: f32,
}

/// Sunucunun sürümüne ait özgün dokular. Mojang'ın kendi adresinden bu bilgisayara iner;
/// SliceGame dokuları dağıtmaz.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "textures", rename_all = "snake_case")]
pub enum Textures {
    /// Kullanıcı henüz istemedi: harita kendi renkleriyle çizilir.
    Missing,
    Loading {
        done: f32,
    },
    Ready,
    Failed {
        reason: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MapInfo {
    pub max_zoom: u8,
    /// Üretilmiş alanın blok sınırları: `[x0, z0, x1, z1)`. Dünya henüz yoksa `None`.
    pub area: Option<[i32; 4]>,
    /// Oyuncuların doğduğu yer, `[x, z]`. Yalnızca ana dünyada bilinir.
    #[serde(default)]
    pub spawn: Option<[i32; 2]>,
    /// Tohum haritası hazır: gezilmemiş yerler de `/seed/` karolarıyla çizilir, dünya sınırsız gezilir.
    #[serde(default)]
    pub seeded: bool,
    /// Rust: inşaat yasağı katmanı (`/nobuild/` karoları). `None`: yok. `false`: yaklaşık, haritada
    /// yasağı bilinmeyen yerler var.
    #[serde(default)]
    pub no_build: Option<bool>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Stats {
    /// İşlemci, bütün çekirdeklerin yüzdesi 0..=100.
    pub cpu: f32,
    pub memory_mb: u32,
    pub tps: Option<f32>,
    /// Rust sunucusunun saniyedeki kare sayısı.
    #[serde(default)]
    pub fps: Option<f32>,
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
    /// Bu türün desteklediği Minecraft sürümleri, yeniden eskiye.
    Versions {
        software: Software,
    },
    GameSettings {
        server: ServerId,
    },
    /// Yalnızca dolu alanları değiştirir.
    SetGame {
        server: ServerId,
        change: GameSettings,
    },
    /// Verilen Minecraft sürümüne, boşsa en yeni kararlıya geçer. Yalnızca kapalı sunucuda ve
    /// yalnızca ileriye: eski sürüm yeni dünyayı açamaz. Önce yedek alır; yedek alınamazsa
    /// güncellemez.
    Update {
        server: ServerId,
        version: Option<String>,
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
    /// Rust'ta `player` SteamID64, Minecraft'ta oyuncunun adıdır.
    Kick {
        server: ServerId,
        player: String,
        reason: Option<String>,
    },
    Ban {
        server: ServerId,
        player: String,
        reason: Option<String>,
    },
    Unban {
        server: ServerId,
        player: String,
    },
    /// Rust: yeni dünya. Harita, yapılar, eşyalar, ölümler ve tabela resimleri silinir; klanlar ve
    /// yasaklar durur. Önce yedek alınır, alınamazsa dokunulmaz. Açık sunucu duyurup kapanır ve
    /// yeniden açılır. İlerlemesi [`Event::BackupWork`] ile gelir; silme başlayana dek
    /// `CancelBackup` ile bırakılır.
    Wipe {
        server: ServerId,
        /// Öğrenilen planlar da silinsin.
        blueprints: bool,
        /// `None`: aynı harita. Boş yazı: rastgele.
        #[serde(default)]
        seed: Option<String>,
        /// `None`: aynı boy.
        #[serde(default)]
        world_size: Option<u32>,
    },
    /// Rust: dünyayı başka bir haritayla değiştirir. [`Ask::Wipe`] gibi eski dünyayı siler ve aynı
    /// yolu izler: önce yedek, sonra duyuru, kapanış, yeni dünya.
    SetMap {
        server: ServerId,
        map: MapChoice,
        /// Öğrenilen planlar da silinsin.
        blueprints: bool,
    },
    /// `.map` dosyasını ya da adresini inceler, bir şey değiştirmez. Adresteki dosya indirilir.
    CheckMap {
        map: MapChoice,
    },
    Bans {
        server: ServerId,
    },
    /// Atma, yasaklama, yetki ve eşya verme geçmişi: son 500, eskiden yeniye.
    Deeds {
        server: ServerId,
    },
    /// Verilebilecek eşyalar. Sunucu hiç açılmadıysa modlarınki eksik olabilir.
    Items {
        server: ServerId,
    },
    /// `count` 1..=6400. Oyuncu oyunda olmalı. Yanıt oyun verdiğini söyleyince gelir.
    Give {
        server: ServerId,
        player: String,
        item: String,
        count: u32,
    },
    /// `None`: planı kaldırır.
    PlanRestarts {
        server: ServerId,
        plan: Option<RestartPlan>,
    },
    /// Duyurup bu kadar dakika sonra bir kez yeniden başlatır; 1..=120.
    RestartIn {
        server: ServerId,
        minutes: u32,
    },
    /// Sayılmakta olan yeniden başlatmayı bırakır. Planınki ise yalnız bu seferki atlanır.
    CancelRestart {
        server: ServerId,
    },
    /// Son `hours` saatin ölçümleri, eskiden yeniye, en çok 720 nokta; 1..=168.
    StatsPast {
        server: ServerId,
        hours: u32,
    },
    SetAlarms {
        server: ServerId,
        alarms: Alarms,
    },
    /// Adresler. Modeme yalnızca kapı istenmişse ya da `ask_router` ise sorulur.
    Reach {
        server: ServerId,
        ask_router: bool,
    },
    /// Modemde sunucunun portunu aç ya da kapat. İstek kalıcıdır: sunucu her açıldığında açılır,
    /// kapanınca kapatılır. Sonuç `Event::Reach` ile gelir.
    OpenGate {
        server: ServerId,
        on: bool,
    },
    /// Klasörün içi, önce klasörler, ada göre. Boş yol sunucunun klasörüdür.
    ///
    /// Dosya isteklerinde bütün yollar sunucu klasörüne göredir ve `/` ile ayrılır; dışarı çıkan,
    /// bağdan geçen ya da gizli yol hatadır.
    Files {
        server: ServerId,
        folder: String,
    },
    /// Adında bu yazı geçenler, bütün alt klasörlerde; en çok 200.
    FindFiles {
        server: ServerId,
        text: String,
    },
    ReadFile {
        server: ServerId,
        path: String,
    },
    /// `stamp` son okunan hâlindir; dosya o arada değiştiyse yazılmaz. `None`: yeni dosya, aynı
    /// adda bir şey varsa hata. Eski hâli çöpe konur.
    SaveFile {
        server: ServerId,
        path: String,
        text: String,
        stamp: Option<String>,
    },
    MakeFolder {
        server: ServerId,
        path: String,
    },
    /// Yalnız adı değişir, yeri değişmez.
    RenameFile {
        server: ServerId,
        path: String,
        name: String,
    },
    /// Çöpe taşır.
    DeleteFile {
        server: ServerId,
        path: String,
    },
    /// Bu bilgisayardaki bir dosyayı `folder` içine kopyalar. `replace` yoksa aynı adlısı hatadır,
    /// varsa eskisi çöpe konur.
    BringFile {
        server: ServerId,
        folder: String,
        from: std::path::PathBuf,
        replace: bool,
    },
    /// Zip'i yanında, kendi adında yeni bir klasöre açar. Yanıt o klasörü gösterir.
    Unzip {
        server: ServerId,
        path: String,
    },
    /// Yeniden eskiye. Toplam 5 GB'ı aşınca en eskiler kalıcı olarak silinir.
    Trash {
        server: ServerId,
    },
    /// Eski yerine koyar. Orada bir şey varsa: eski hâl ise yer değiştirirler, silinen ise hata.
    Untrash {
        server: ServerId,
        /// [`TrashItem::id`]. Adı `id` olamaz: iletinin kendi numarasıyla çakışır.
        item: String,
    },
    /// Kalıcı olarak siler. `None`: hepsini.
    EmptyTrash {
        server: ServerId,
        item: Option<String>,
    },
    /// Sunucunun yetkilileri. Minecraft'ta oyunun `ops.json`'ı.
    Staff {
        server: ServerId,
    },
    /// `role` yoksa yetkisini alır. Açık sunucuda hemen geçerli olur.
    SetStaff {
        server: ServerId,
        /// Rust'ta SteamID64, Minecraft'ta oyuncunun adı.
        player: String,
        /// Boşsa bilinen adı kalır.
        #[serde(default)]
        name: Option<String>,
        role: Option<Role>,
    },
    /// Rust: son 500 oyuncu ölümü, eskiden yeniye. Sıfırlamada silinir.
    Deaths {
        server: ServerId,
    },
    /// Rust: son 100 ihbar, eskiden yeniye.
    Reports {
        server: ServerId,
    },
    RustSettings {
        server: ServerId,
    },
    /// Yalnızca dolu alanları değiştirir.
    SetRust {
        server: ServerId,
        change: RustSettings,
    },
    /// Planı ekler ya da değiştirir; hiçbir şey silmez. Yeni hâli [`Event::Server`] ile gelir.
    SaveWipe {
        server: ServerId,
        plan: WipePlan,
    },
    /// `wipe`: [`WipePlan::id`]. Zarfın `id`'siyle karışmasın diye adı başkadır.
    DeleteWipe {
        server: ServerId,
        wipe: String,
    },
    /// Sıradakini atlar; `skip: false` vazgeçer.
    SkipWipe {
        server: ServerId,
        wipe: String,
        skip: bool,
    },
    /// Planı şimdi yapar, tarihini ve harita sırasını da ilerletir. Yedek, duyuru ve ilerleme
    /// [`Ask::Wipe`]'taki gibi.
    RunWipe {
        server: ServerId,
        wipe: String,
    },
    /// Kaydedilmemiş plan için de sorulabilir. Planın geçersiz yanı hata olarak döner.
    PreviewWipe {
        server: ServerId,
        plan: WipePlan,
    },
    /// Rust: haritadaki araçlar, helikopterler ve dolaplar. Açık değilse boş liste.
    Things {
        server: ServerId,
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
    /// Oyuncunun canı, açlığı, suyu; sınırlar [`Player`]'daki gibi. `None`: dokunma. Yalnızca oyunun
    /// içindeki bağlantı varken.
    SetVitals {
        server: ServerId,
        player: String,
        health: Option<f32>,
        food: Option<u32>,
        water: Option<u32>,
    },
    /// Oyuncunun `slot`'una koy; `None` boşaltır. Orada ne varsa yerine geçer. `was`:
    /// arayüzün o yerde gördüğü; oyuncu o arada değiştirdiyse dokunulmaz, hata döner.
    PutItem {
        server: ServerId,
        player: String,
        slot: i32,
        item: Option<Stack>,
        was: Option<Stack>,
    },
    /// Eşyayı bütün özellikleriyle (büyü, ad, içindekiler) taşır; `to` doluysa yer
    /// değiştirirler. Hiçbir durumda eşya kaybolmaz: yapılamıyorsa hata döner.
    MoveItem {
        server: ServerId,
        player: String,
        from: i32,
        to: i32,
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
    /// İzin listesi.
    Allowed {
        server: ServerId,
    },
    /// Oyuncuya girme izni verir ya da iznini alır.
    Allow {
        server: ServerId,
        name: String,
        on: bool,
    },
    /// Son 30 günün zararları, yeniden eskiye.
    Harms {
        server: ServerId,
    },
    /// Yalnızca bu olayın yerini ve kişilerini geri alır. Sunucu açık olmalı.
    UndoHarm {
        server: ServerId,
        harm: String,
        /// Yalnızca sandıktan alınanlar.
        items_only: bool,
    },
    /// Geri almayı bozar.
    RedoHarm {
        server: ServerId,
        harm: String,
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
    /// Yalnızca Rust. Minecraft sunucusunda hata döner.
    Framework {
        server: ServerId,
    },
    /// Kurar, günceller ya da ötekinin yerine geçirir; sunucu kapalı olmalı. Yalnızca
    /// [`Reply::Framework`]'te gösterilen sürüm kurulur. Geçişte önce yedek alınır; eklentiler,
    /// ayarları, verileri ve dilleri taşınır, oyunculara verilmiş izinler taşınmaz. İlerleme
    /// `Event::PluginWork` ile gelir.
    InstallFramework {
        server: ServerId,
        framework: FrameworkKind,
        version: String,
    },
    /// Sunucu kapalı olmalı, önce yedek alır. Eklentiler ve ayarları durur, ama çalışmaz.
    RemoveFramework {
        server: ServerId,
    },
    /// Bu bilgisayardaki eklenti dosyasını okur; eklemez, çalıştırmaz. Rust'ta `.cs` ya da
    /// içinde `.cs` olan `.zip`, Minecraft'ta `.jar`.
    ReadPlugin {
        server: ServerId,
        path: std::path::PathBuf,
        /// Paketteki hangi eklenti: [`Reply::PluginFile`]'ın `more`'undan. `None`: ilki.
        #[serde(default)]
        inside: Option<String>,
    },
    /// Yalnızca kullanıcı [`Reply::PluginFile`] içeriğini ve uyarıyı görüp onaylayınca gönderilir.
    /// Dosya o arada değiştiyse eklenmez.
    AddPlugin {
        server: ServerId,
        path: std::path::PathBuf,
        #[serde(default)]
        inside: Option<String>,
        sha256: String,
    },
    PluginSettings {
        server: ServerId,
        file: String,
    },
    /// Bozuk JSON kaydedilmez. `stamp` eskiyse (eklenti dosyayı kendisi yazdıysa) hata döner.
    SavePluginSettings {
        server: ServerId,
        file: String,
        text: String,
        stamp: String,
    },
    /// Yalnızca Rust. Carbon kurulu değilse hata döner.
    Modules {
        server: ServerId,
    },
    /// Açık sunucuda hemen geçerli olur; açılırken değiştirilemez. Kullanıcının dosyada eşya
    /// başına yazdığı değerler durur.
    SetModules {
        server: ServerId,
        change: ModuleChange,
    },
    /// Alandaki yapılar: dünya dosyasında kayıtlı olanlar ve tohumdan hesaplananlar.
    Places {
        server: ServerId,
        world: World,
        /// Blok, `[x0, z0, x1, z1)`.
        area: [i32; 4],
    },
    Textures {
        server: ServerId,
    },
    /// Dokuları indirir. Yalnızca kullanıcı açıkça isteyince gönderilir.
    GetTextures {
        server: ServerId,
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
    Deeds {
        deeds: Vec<Deed>,
    },
    Items {
        items: Vec<ItemKind>,
    },
    StatsPast {
        points: Vec<StatPoint>,
    },
    MapCheck {
        check: MapCheck,
    },
    Reach {
        reach: Reach,
    },
    Files {
        folder: String,
        files: Vec<FileItem>,
        /// Hepsi gönderilmedi.
        #[serde(default)]
        more: bool,
    },
    File {
        path: String,
        /// Satır sonları `\n`'dir. Şifre taşıyan satırların değeri `(gizli)` yazar; öyle bırakılırsa
        /// kaydederken gerçek değer korunur.
        text: String,
        /// Kaydederken geri gönderilir.
        stamp: String,
        locked: Option<String>,
    },
    FileSaved {
        path: String,
        stamp: String,
        /// Kaydedildi ama biçimi bozuk görünüyor, örneğin "12. satırda virgül eksik".
        warning: Option<String>,
    },
    /// Dosyanın ya da klasörün yeni yolu.
    FilePlace {
        path: String,
    },
    Trash {
        items: Vec<TrashItem>,
    },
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
    Places {
        places: Vec<Place>,
    },
    WipePreview {
        preview: WipePreview,
    },
    Bans {
        bans: Vec<Ban>,
    },
    RustSettings {
        settings: RustSettings,
        /// Yalnız açılışta verilen bir ayar değişti, yeniden başlatınca geçerli olacak.
        #[serde(default)]
        restart: bool,
    },
    Staff {
        staff: Vec<Staff>,
    },
    Reports {
        reports: Vec<Report>,
    },
    Deaths {
        deaths: Vec<Death>,
    },
    Things {
        things: Vec<Thing>,
    },
    Textures {
        textures: Textures,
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
    Framework {
        frameworks: Vec<Framework>,
        /// Öteki çatıya geçilirse taşınacak eklenti sayısı.
        plugins: usize,
        /// Taşınsa da Oxide'da çalışmayacak olanların adı: yalnız Carbon için yazılmışlar.
        only_carbon: Vec<String>,
    },
    PluginFile {
        /// `file` eklenince alacağı addır, okunan dosyanınki değil.
        plugin: Plugin,
        /// Yerine geçeceği kurulu eklentinin sürümü.
        replaces: Option<String>,
        sha256: String,
        /// Paketteki yeri ve pakette bundan sonra gelen eklentiler. Tek `.cs` dosyasında boştur.
        #[serde(default)]
        inside: Option<String>,
        #[serde(default)]
        more: Vec<String>,
        /// Paketteki, eklenmeyecek başka dosyalar (ayar, resim, harita). Belgeler sayılmaz.
        #[serde(default)]
        extras: usize,
    },
    PluginSettings {
        text: String,
        /// Metnin kimliği; kaydederken geri gönderilir.
        stamp: String,
    },
    Modules {
        modules: Modules,
    },
    Versions {
        versions: Vec<GameVersion>,
    },
    GameSettings {
        settings: GameSettings,
        /// Değişenlerden bazıları yeniden başlatınca geçerli olacak.
        restart: bool,
    },
    Allowed {
        names: Vec<String>,
    },
    Harms {
        #[serde(flatten)]
        recorder: Recorder,
        harms: Vec<Harm>,
    },
}

/// İstenmeden gelen haberler. `Hello` sonrası hepsi yollanır.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
// En büyüğü `Server`; seyrek gider, kutulamak bütün kullananları zorlaştırırdı.
#[allow(clippy::large_enum_variant)]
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
    Deed {
        server: ServerId,
        deed: Deed,
    },
    Reach {
        server: ServerId,
        reach: Reach,
    },
    /// Bakılan oyuncunun çantası değişti. Oyunla canlı bağlantı varken gelir; yoksa
    /// [`Ask::Inventory`] ile sorulur.
    Inventory {
        server: ServerId,
        player: String,
        items: Vec<Item>,
    },
    /// Yeri değişen oyuncular. Listede olmayan yerinde duruyordur.
    Moves {
        server: ServerId,
        moves: Vec<Move>,
    },
    /// Eşik aşıldı (`on`) ya da geri dönüldü.
    Alarm {
        server: ServerId,
        kind: AlarmKind,
        on: bool,
        /// O anki değer.
        value: f32,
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
    GameSettings {
        server: ServerId,
        settings: GameSettings,
        restart: bool,
    },
    RustSettings {
        server: ServerId,
        settings: RustSettings,
        #[serde(default)]
        restart: bool,
    },
    /// Çarpanlar değişti.
    Modules {
        server: ServerId,
        modules: Modules,
    },
    Report {
        server: ServerId,
        report: Report,
    },
    Death {
        server: ServerId,
        death: Death,
    },
    /// İzin listesinin son hâli.
    Allowed {
        server: ServerId,
        names: Vec<String>,
    },
    /// Listede olmayan biri girmek istedi ve geri çevrildi.
    Knock {
        server: ServerId,
        name: String,
    },
    Harms {
        server: ServerId,
        #[serde(flatten)]
        recorder: Recorder,
        harms: Vec<Harm>,
    },
    /// Geri alma ilerledi. `None`: bitti.
    HarmWork {
        server: ServerId,
        work: Option<Work>,
        error: Option<String>,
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
    Textures {
        server: ServerId,
        textures: Textures,
    },
    /// Bu karolar değişti, görünenler yeniden istenmeli. 404 dönen karo silinmiştir.
    /// `zoom` 255 ise 32×32 blokluk yakın karo ve aynı yerdeki 3B parçadır: haberde bunlardan
    /// varsa yalnızca onlar değişmiştir, zoom 0 karosunun öbür parçaları durur.
    Tiles {
        server: ServerId,
        world: World,
        tiles: Vec<Tile>,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Zarf ile istek tek düzeyde yazılır; alan adları çakışırsa istek çözülemez.
    #[test]
    fn wipe_asks_survive_the_envelope() {
        let server = ServerId("ada".into());
        let wipe = "a1".to_owned();
        let plan = WipePlan {
            id: wipe.clone(),
            name: "Haftalık".into(),
            about: String::new(),
            on: true,
            when: WipeWhen {
                every: WipeEvery::Once,
                day: 1,
                hour: 20,
                minute: 0,
                date: Some((2027, 1, 1)),
            },
            parts: WipeParts::default(),
            maps: WipeMaps::List {
                maps: vec![
                    MapChoice::Made {
                        seed: None,
                        size: 4000,
                    },
                    MapChoice::Url {
                        url: "https://a.b/c.map".into(),
                    },
                ],
                shuffle: true,
            },
            extra: vec!["oxide/data/Kits.json".into()],
            warn: vec![10],
            message: String::new(),
        };
        let asks = [
            Ask::SaveWipe {
                server: server.clone(),
                plan: plan.clone(),
            },
            Ask::PreviewWipe {
                server: server.clone(),
                plan,
            },
            Ask::DeleteWipe {
                server: server.clone(),
                wipe: wipe.clone(),
            },
            Ask::SkipWipe {
                server: server.clone(),
                wipe: wipe.clone(),
                skip: true,
            },
            Ask::RunWipe { server, wipe },
        ];
        for ask in asks {
            let sent = ToService { id: 7, ask };
            let text = serde_json::to_string(&sent).unwrap();
            assert_eq!(
                serde_json::from_str::<ToService>(&text).unwrap(),
                sent,
                "{text}"
            );
        }
        for maps in [WipeMaps::Same, WipeMaps::Random { size: None }] {
            let text = serde_json::to_string(&maps).unwrap();
            assert_eq!(serde_json::from_str::<WipeMaps>(&text).unwrap(), maps);
        }
    }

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
            software: Software::NeoForge,
            version: "NeoForge 26.4.1".into(),
            minecraft: "26.4.1".into(),
            port: 25565,
            slots: 40,
            memory_mb: 4096,
            invite_only: true,
            seed: Some("-4172144997902289642".into()),
            state: State::Running { since_ms: 5 },
            world_size: None,
            wipes: Vec::new(),
            outdated: None,
            steam: None,
            restarts: None,
            restart_at_ms: None,
            alarms: Alarms::default(),
            map: None,
            extra: String::new(),
        };
        let event = ToClient::Event {
            event: Event::Server { server },
        };
        let text = serde_json::to_string(&event).unwrap();
        assert_eq!(serde_json::from_str::<ToClient>(&text).unwrap(), event);

        let event = ToClient::Event {
            event: Event::Harms {
                server: ServerId("koy-smp".into()),
                recorder: Recorder::Broken {
                    reason: "kilitli".into(),
                },
                harms: Vec::new(),
            },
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
