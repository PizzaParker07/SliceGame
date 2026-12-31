//! Sunucuların listesi, durumları ve arayüzden gelen isteklerin karşılığı.

use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    fs,
    net::{Ipv4Addr, TcpListener},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError, RwLock, RwLockReadGuard,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use slice_proto::{
    Ask, BackupReason, Change, Event, Game, Item, Line, LineKind, MapInfo, NewServer, Player,
    Plugin, Reply, Server, ServerId, Software, State, World,
};
use tokio::sync::{broadcast, mpsc, oneshot};

use crate::{
    Result,
    agent::Agent,
    allow,
    backup::Shelf,
    console,
    deeds::{self, Deeds},
    extra, facepunch,
    faces::Faces,
    files::{self, now_ms},
    gate::{Gates, Net},
    harmwork::Harms,
    iconpack,
    install::{Sources, Web},
    itemlist, itempic,
    items::Items,
    java, leftover, level,
    manage::{self, Manager},
    map::{self, Maps},
    mcstaff,
    modrinth::{self, Modrinth},
    oldest::{self, LogConfig},
    plugins::{Loaded, Plugins},
    process::{self, Input, Running},
    rules::Rules,
    rustdeath, rustmaps, rustreport,
    seedmap::SeedMaps,
    software::{self, Release},
    steam, textures, wipe,
    wipeplan::{OldPlan, Planned, Wiping},
    work::{self, Busy, not_busy},
};

pub const RECORD: &str = "slice.json";
/// Yedek için `save-off` yazıldı ve henüz geri alınmadı.
const SAVING_OFF: &str = "slice-kayit-kapali";
const RUNNING: &str = "slice-calisan.json";
const DELETING: &str = ".siliniyor-";
const HISTORY: usize = 2000;

pub struct Config {
    pub home: PathBuf,
    pub sources: Sources,
    /// Bilgisayarda kurulu Java da kullanılabilir.
    pub system_java: bool,
    /// `stop` komutundan sonra zorla kapatmadan önce beklenen süre.
    pub stop_after: Duration,
    /// Verilen klasörün diskinde boş kalan bayt.
    pub free_space: fn(&Path) -> Option<u64>,
    /// Eklenti dosyası kilitli mi? İşletim sisteminin verdiği hataya ek; testler için.
    pub plugin_locked: fn(&Path) -> bool,
    /// Rust sunucusunun oyun portu da yalnız bu bilgisayara açılsın; testler için.
    pub local_only: bool,
    /// Açılan Rust sunucusunun Steam'e bağlanması bu kadar beklenir.
    pub steam_after: Duration,
    /// Sıfırlama duyurusundan sonra kapatmadan önce beklenen süre.
    pub wipe_notice: Duration,
    /// Rust sunucusu Mac'teki gibi bu Wine ile açılsın; Mac'i Linux'ta denemek için.
    pub rust_wine: Option<PathBuf>,
    /// Evdeki ağ ve modem.
    pub net: Net,
}

impl Config {
    pub fn new(home: PathBuf) -> Self {
        Self {
            home,
            sources: Sources::default(),
            system_java: true,
            stop_after: Duration::from_secs(90),
            free_space: |path| fs4::available_space(path).ok(),
            plugin_locked: |_| false,
            local_only: false,
            steam_after: Duration::from_secs(60),
            wipe_notice: Duration::from_secs(15),
            rust_wine: None,
            net: Net::default(),
        }
    }
}

/// `servers/<id>/slice.json`
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Record {
    pub name: String,
    pub game: Game,
    /// Eski kayıtlarda yoktur; o zamanlar yalnızca Paper vardı.
    #[serde(default = "paper")]
    pub software: Software,
    /// Kullanıcının istediği sürüm; `None` en yeni kararlı.
    pub wanted: Option<String>,
    pub port: u16,
    pub slots: u32,
    memory_mb: u32,
    /// Kurulum bitince dolar.
    pub installed: Option<Installed>,
    /// Birinin oyunda olduğu bilinen son an; otomatik yedek buna bakar.
    #[serde(default)]
    pub played_ms: Option<u64>,
    /// Dünyanın tohumu; dünya kurulunca öğrenilir.
    #[serde(default)]
    pub seed: Option<String>,
    /// Rust haritasının kenarı, metre.
    #[serde(default)]
    pub world_size: Option<u32>,
    #[serde(default)]
    pub wipe_plans: Vec<Planned>,
    /// 0.4 ve öncesinin tek takvimi, sıradaki anı ve sayacı; okununca `wipe_plans`'a geçer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wipe_plan: Option<OldPlan>,
    #[serde(default, skip_serializing)]
    wipe_at: Option<u64>,
    #[serde(default, skip_serializing)]
    wipes: u32,
    /// Kullanıcının verdiği Rust ayarları; her açılışta oyuna yeniden verilir.
    #[serde(default)]
    pub rust: slice_proto::RustSettings,
    /// Oyundan en son okunanlar.
    #[serde(default)]
    pub rust_seen: slice_proto::RustSettings,
    #[serde(default)]
    pub upkeep: crate::restart::Upkeep,
    /// Kullanıcı modemde kapı açılsın istedi.
    #[serde(default)]
    pub gate: bool,
    /// Rust: hazır harita. `None`: oyun üretir.
    #[serde(default)]
    pub map: Option<crate::rustmapsource::Source>,
    /// Ek başlangıç parametreleri (bkz. `extra.rs`).
    #[serde(default)]
    pub extra: String,
}

impl Record {
    /// Eski kaydın tek takvimi kaybolmaz.
    pub fn renew_old_plan(&mut self) {
        if let Some(old) = self.wipe_plan.take()
            && self.wipe_plans.is_empty()
        {
            let planned = old.renewed(self.wipe_at, self.wipes, self.world_size);
            self.wipe_plans.push(planned);
        }
    }
}

fn paper() -> Software {
    Software::Paper
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Installed {
    /// Minecraft sürümü. Rust'ta sunucunun açılınca söylediği sürüm; o zamana kadar boş.
    pub version: String,
    pub build: u32,
    pub java: u32,
    /// Fabric yükleyicisinin, Forge ya da NeoForge'un sürümü.
    #[serde(default)]
    pub loader: Option<String>,
}

pub struct Data {
    pub record: Record,
    pub state: State,
    lines: VecDeque<Line>,
    pub players: Vec<Player>,
    /// Açılırken ya da çalışırken dolu.
    pub input: Option<mpsc::Sender<Input>>,
    /// Önceki servisten açık kalan süreç.
    pub orphan: Option<Running>,
    /// Süren yedek ya da geri dönüş.
    pub busy: Option<Busy>,
    /// Başarısız otomatik yedeğin denendiği an.
    pub backup_tried: Option<Instant>,
    /// Süreç varken dolu: başlarken yüklediği eklentiler.
    pub loaded: Option<Loaded>,
    /// Rust: sonraki kurulum, dosyalar tamam olsa da en yenisini alsın.
    pub refresh: bool,
    /// Rust: sıfırlama için biz kapattık, bitince açılmalı.
    pub reopen: bool,
    /// Rust: zamanı gelen sıfırlamanın bellekteki hâli.
    pub wiping: Wiping,
    /// Rust: Steam'deki yapı kurulu olandan yeni mi?
    pub outdated: Option<bool>,
    /// Rust: çalışan sunucunun Steam bağlantısı, bkz. [`Server::steam`].
    pub steam: Option<bool>,
    /// Rust: sunucunun en son açılırken aldığı, sonradan değişmeyen ayarlar.
    pub opened: Option<crate::rustset::Opened>,
    /// Rust+: Facepunch internetten ulaşabildi mi?
    pub companion: Option<bool>,
    /// Süren yeniden başlatma sayımı.
    pub count: crate::restart::Count,
    pub gauge: crate::gauge::Gauge,
    /// Son okunan TPS; süreç yokken `None`.
    pub tps: Option<f32>,
    /// `server.properties` içindekinin son okunan hâli.
    invite_only: bool,
    restart: bool,
    /// Kurulum sürerken dolu; gönderilince kurulum bırakılır.
    cancel: Option<oneshot::Sender<()>>,
}

pub struct Instance {
    pub id: ServerId,
    pub game: Game,
    folder: PathBuf,
    data: Mutex<Data>,
    events: broadcast::Sender<Event>,
    /// Haritasına en son bakılan an (ms).
    map_seen: AtomicU64,
    /// 3B'ye ya da yakın 2B'ye en son bakılan an (ms).
    near_seen: AtomicU64,
    pub plugins: Plugins,
    /// Arayüze son gösterilen liste. `None`: hiç sorulmadı.
    /// Son gösterilen liste ve yeniden başlatmak gerekip gerekmediği.
    shown_plugins: Mutex<Option<(Vec<Plugin>, bool)>>,
    offers: Mutex<Vec<modrinth::Plan>>,
    /// Eklentilerin son hataları. Yalnızca Rust.
    pub troubles: Mutex<crate::carbon::Troubles>,
    /// Rust: modül ayarları sırayla değişsin.
    pub modules: tokio::sync::Mutex<()>,
    /// Oyuncuların eşyaları sırayla yer değiştirsin.
    pub hands: tokio::sync::Mutex<()>,
    pub harms: Harms,
    pub rules: Rules,
    pub deeds: Deeds,
    /// Yetki ve yasak değişiklikleri sırayla.
    pub people: tokio::sync::Mutex<()>,
    /// Dosya sayfasının değişiklikleri sırayla.
    pub filing: tokio::sync::Mutex<()>,
    /// Minecraft'ın yönetim protokolü.
    pub manager: Manager,
    /// Oyunun içinden canlı haber.
    pub agent: Agent,
}

impl Instance {
    /// İzin ayarını dosyadan yeniden okur.
    pub fn read_invite_only(&self, data: &mut Data) {
        if self.game == Game::Rust {
            return;
        }
        let version = data.record.installed.as_ref().map(|i| i.version.as_str());
        data.invite_only = allow::invite_only(&self.folder, version);
    }

    /// Kurulu Minecraft sürümü.
    pub fn version(&self) -> Option<String> {
        let data = self.lock();
        data.record.installed.as_ref().map(|i| i.version.clone())
    }

    pub fn set_seed(&self, seed: Option<String>) {
        let mut data = self.lock();
        if data.record.seed != seed {
            data.record.seed = seed;
            if let Err(e) = self.save(&data.record) {
                eprintln!("{e}");
            }
            let state = data.state.clone();
            self.set(&mut data, state);
        }
    }

    /// Tohumu dünya dosyasından okur; sunucu kapalıyken de bilinsin.
    pub fn read_seed(&self, data: &mut Data) {
        let world = map::world_folder(&self.folder);
        if let Some(seed) = world.and_then(|world| level::seed(&world)) {
            data.record.seed = Some(seed.to_string());
        }
    }

    /// Oyun ayarın değiştiğini söyledi.
    pub fn set_invite_only(&self, on: bool) {
        let mut data = self.lock();
        if data.invite_only != on {
            data.invite_only = on;
            let state = data.state.clone();
            self.set(&mut data, state);
        }
    }

    pub fn publish_allowed(&self) {
        match allow::names(&self.folder, self.version().as_deref()) {
            Ok(names) => self.send(Event::Allowed {
                server: self.id.clone(),
                names,
            }),
            Err(e) => eprintln!("{}: {e}", self.id.0),
        }
    }

    pub fn show_plugins(&self, plugins: &[Plugin], restart: bool) {
        let mut shown = self
            .shown_plugins
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *shown = Some((plugins.to_vec(), restart));
    }

    pub fn shown_plugins(&self) -> Option<(Vec<Plugin>, bool)> {
        let shown = self.shown_plugins.lock();
        shown.unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub fn offers(&self) -> MutexGuard<'_, Vec<modrinth::Plan>> {
        self.offers.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn tell(&self, event: Option<Event>) {
        if let Some(event) = event {
            self.send(event);
        }
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub fn data(&self) -> &Mutex<Data> {
        &self.data
    }

    /// Servis çökerse açık kalan süreç tanınsın.
    pub fn remember(&self, pid: Option<u32>) {
        if let Some(running) = pid.and_then(Running::of)
            && let Ok(text) = serde_json::to_vec(&running)
            && let Err(e) = files::write_atomic(&self.folder.join(RUNNING), &text)
        {
            eprintln!("{e}");
        }
    }

    /// Kaydı yazılmış süreç hâlâ yaşıyor mu?
    pub fn is_remembered(&self) -> bool {
        let text = fs::read(self.folder.join(RUNNING)).ok();
        let running = text.and_then(|text| serde_json::from_slice::<Running>(&text).ok());
        running.is_some_and(Running::alive)
    }

    pub fn forget(&self) {
        let _ = fs::remove_file(self.folder.join(RUNNING));
    }

    /// Rust sunucusu sürümünü açılınca söyler.
    pub fn learn_version(&self, version: &str) {
        let mut data = self.lock();
        match &mut data.record.installed {
            Some(installed) if installed.version != version => {
                installed.version = version.to_owned();
            }
            _ => return,
        }
        if let Err(e) = self.save(&data.record) {
            eprintln!("{e}");
        }
        let state = data.state.clone();
        self.set(&mut data, state);
    }

    pub fn mark_saving_off(&self, off: bool) {
        let path = self.folder.join(SAVING_OFF);
        let _ = if off {
            fs::write(path, "")
        } else {
            fs::remove_file(path)
        };
    }

    /// Yedek alınırken oyunda biri varsa oyun yedekten sonra da sürüyor demektir.
    pub fn note_players_after_backup(&self, made_ms: u64) {
        let mut data = self.lock();
        if !data.players.is_empty() {
            data.record.played_ms = Some(now_ms().max(made_ms + 1));
            if let Err(e) = self.save(&data.record) {
                eprintln!("{e}");
            }
        }
    }

    pub fn lock(&self) -> MutexGuard<'_, Data> {
        self.data.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn view(&self, data: &Data) -> Server {
        let record = &data.record;
        let version = (record.installed.as_ref().map(|i| &i.version)).or(record.wanted.as_ref());
        let version = version.filter(|version| !version.is_empty());
        Server {
            restarts: record.upkeep.restarts.clone(),
            restart_at_ms: data.count.at(),
            alarms: record.upkeep.alarms,
            map: (record.game == Game::Rust).then(|| crate::rustmapsource::shown(record)),
            extra: record.extra.clone(),
            id: self.id.clone(),
            name: record.name.clone(),
            game: record.game,
            software: record.software,
            minecraft: match record.game {
                Game::Minecraft => version.cloned().unwrap_or_default(),
                Game::Rust => String::new(),
            },
            version: match version {
                Some(version) => format!("{} {version}", software::label(record.software)),
                None => software::label(record.software).into(),
            },
            port: record.port,
            slots: record.slots,
            memory_mb: record.memory_mb,
            invite_only: data.invite_only,
            seed: record.seed.clone(),
            state: data.state.clone(),
            world_size: record.world_size,
            wipes: record.wipe_plans.iter().map(|p| p.view(record)).collect(),
            outdated: data.outdated,
            steam: data
                .steam
                .filter(|_| matches!(data.state, State::Running { .. })),
        }
    }

    fn server(&self) -> Server {
        self.view(&self.lock())
    }

    /// Kilit altında yayınlar: olaylar durumların gerçek sırasıyla gider.
    pub fn set(&self, data: &mut Data, state: State) {
        data.state = state;
        self.send(Event::Server {
            server: self.view(data),
        });
    }

    pub fn send(&self, event: Event) {
        let _ = self.events.send(event);
    }

    /// Bağlı bir arayüz var mı?
    pub fn watched(&self) -> bool {
        self.events.receiver_count() > 0
    }

    /// Bağlı arayüz son beş dakikada haritayı kullandı mı?
    pub fn map_watched(&self) -> bool {
        let seen = self.map_seen.load(Ordering::Relaxed);
        self.watched() && now_ms().saturating_sub(seen) < 5 * 60 * 1000
    }

    /// Şu an 3B'ye ya da yakından haritaya bakan var mı? Arayüz baktıkça yineler.
    pub fn near_watched(&self) -> bool {
        let seen = self.near_seen.load(Ordering::Relaxed);
        self.watched() && now_ms().saturating_sub(seen) < 40 * 1000
    }

    pub fn say(&self, kind: LineKind, text: String) {
        self.push(Line {
            at_ms: now_ms(),
            kind,
            who: None,
            text,
        });
    }

    pub fn push(&self, line: Line) {
        let mut data = self.lock();
        if data.lines.len() == HISTORY {
            data.lines.pop_front();
        }
        data.lines.push_back(line.clone());
        self.send(Event::Line {
            server: self.id.clone(),
            line,
        });
    }

    pub fn set_players(&self, players: Vec<Player>) {
        let mut data = self.lock();
        // Yalnızca giriş çıkışta diske yazılır, her adımda değil.
        if data.players.len() != players.len() {
            data.record.played_ms = Some(now_ms());
            if let Err(e) = self.save(&data.record) {
                eprintln!("{e}");
            }
        }
        if data.players != players {
            data.players.clone_from(&players);
            self.send(Event::Players {
                server: self.id.clone(),
                players,
            });
        }
    }

    pub fn became_ready(&self) {
        let mut data = self.lock();
        if matches!(data.state, State::Starting { .. }) {
            // Bundan sonraki çöküş canlı bağlantının suçu değildir.
            self.agent.opened();
            self.set(&mut data, State::Running { since_ms: now_ms() });
        }
    }

    /// Steam bağlantısı kuruldu, koptu ya da henüz bilinmiyor.
    pub fn show_steam(&self, steam: Option<bool>) {
        let mut data = self.lock();
        if data.steam != steam {
            data.steam = steam;
            if matches!(data.state, State::Running { .. }) {
                let state = data.state.clone();
                self.set(&mut data, state);
            }
        }
    }

    /// Açılışın aşaması.
    pub fn show_step(&self, step: &str) {
        let mut data = self.lock();
        if let State::Starting { step: old } = &data.state
            && old.as_deref() != Some(step)
        {
            let step = Some(step.to_owned());
            self.set(&mut data, State::Starting { step });
        }
    }

    fn eula_accepted(&self) -> bool {
        fs::read_to_string(self.folder.join("eula.txt")).is_ok_and(|text| {
            text.lines()
                .filter_map(|line| line.split_once('='))
                .any(|(k, v)| k.trim() == "eula" && v.trim().eq_ignore_ascii_case("true"))
        })
    }

    pub fn save(&self, record: &Record) -> Result<()> {
        let text = serde_json::to_vec_pretty(record).map_err(|e| e.to_string())?;
        files::write_atomic(&self.folder.join(RECORD), &text)
    }

    pub fn resting(&self) -> State {
        // Rust'ta onaylanacak bir EULA sorulmuyor.
        if self.game == Game::Rust || self.eula_accepted() {
            State::Stopped
        } else {
            State::NeedsEula
        }
    }
}

pub struct Inner {
    config: Config,
    web: Web,
    servers: RwLock<BTreeMap<ServerId, Arc<Instance>>>,
    events: broadcast::Sender<Event>,
    /// Aynı Java iki kez indirilmesin.
    java: tokio::sync::Mutex<()>,
    /// Rust sunucularının ortak dosyalarına aynı anda tek SteamCMD dokunsun.
    pub(crate) steam: tokio::sync::Mutex<()>,
    /// Wine öneki hazırlanırken ya da kapatılırken sunucu açılmasın.
    pub(crate) wine: tokio::sync::Mutex<()>,
    /// Steam'de son görülen yapı; 0: bakılmadı.
    pub(crate) rust_latest: AtomicU32,
    closing: AtomicBool,
    retired: tokio::sync::Notify,
    maps: Arc<Maps>,
    modrinth: Modrinth,
    items: Items,
    rust_items: Items,
    item_shelf: itemlist::Items,
    item_pictures: Arc<itempic::Pictures>,
    icon_packs: Arc<iconpack::Packs>,
    faces: Faces,
    pub(crate) steam_faces: crate::steamface::SteamFaces,
    textures: textures::Shelf,
    seed_maps: SeedMaps,
    pub(crate) gates: Gates,
}

#[derive(Clone)]
pub struct Service(pub(crate) Arc<Inner>);

/// Dünya dosyalarına iki bakışın başları arasındaki süre. Yakından bakılıyorsa saniyede bir;
/// bakmak uzun sürüyorsa (büyük dünya, yavaş disk) zamanın en çok beşte biri. Uzaktan bakıldığından
/// daha seyrek olmaz: ilk bakış mod dokularını da açar, saniyeler sürebilir.
fn look_gap(near: bool, took: Duration) -> Duration {
    const NEAR: Duration = Duration::from_millis(900);
    const FAR: Duration = Duration::from_millis(2900);
    if near {
        (took * 5).clamp(NEAR, FAR)
    } else {
        FAR
    }
}

impl Service {
    /// Kayıtlı sunucuları yükler. Hiçbirini kendiliğinden başlatmaz.
    pub fn open(config: Config) -> Result<Self> {
        let root = config.home.join("servers");
        fs::create_dir_all(&root).map_err(|e| format!("{} açılamadı: {e}", root.display()))?;
        work::recover(&root);
        let (events, _) = broadcast::channel(4096);
        let maps = Arc::new(Maps::new(events.clone()));
        let mut servers = BTreeMap::new();
        let entries = fs::read_dir(&root).map_err(|e| format!("Sunucular okunamadı: {e}"))?;
        for entry in entries.flatten() {
            let name = entry.file_name();
            // Yarıda kalmış silme. Klasör değil bağ ise dokunma.
            if name.to_str().is_some_and(|n| n.starts_with(DELETING))
                && entry.file_type().is_ok_and(|kind| kind.is_dir())
            {
                let _ = fs::remove_dir_all(entry.path());
            }
            let Some(id) = name.to_str().and_then(ServerId::parse) else {
                continue;
            };
            let folder = entry.path();
            let Ok(text) = fs::read(folder.join(RECORD)) else {
                continue;
            };
            match serde_json::from_slice(&text) {
                Ok(record) => {
                    Shelf::new(&config.home, &id).clean();
                    let instance = load(id.clone(), folder, record, events.clone(), &config);
                    servers.insert(id, Arc::new(instance));
                }
                Err(e) => eprintln!("{} kaydı okunamadı, atlandı: {e}", id.0),
            }
        }
        let service = Self(Arc::new(Inner {
            web: Web::new(config.sources.clone())?,
            items: Items::new(&config.sources.items, &config.home)?,
            rust_items: Items::rust(&config.sources.rust_items, &config.home)?,
            item_shelf: itemlist::Items::new(&config.home),
            item_pictures: Arc::default(),
            icon_packs: Arc::default(),
            faces: Faces::new(
                &config.sources.sessions,
                &config.sources.skins,
                &config.home,
            )?,
            steam_faces: crate::steamface::SteamFaces::new(&config.sources.steam_site)?,
            textures: textures::Shelf::new(&config.home),
            seed_maps: SeedMaps::new(&config.home),
            gates: Gates::new(config.net, &config.home)?,
            modrinth: Modrinth::new(
                &config.sources.modrinth,
                &config.sources.modrinth_files,
                &config.home,
            )?,
            config,
            servers: RwLock::new(servers),
            events,
            java: tokio::sync::Mutex::new(()),
            steam: tokio::sync::Mutex::new(()),
            wine: tokio::sync::Mutex::new(()),
            rust_latest: AtomicU32::new(0),
            closing: AtomicBool::new(false),
            retired: tokio::sync::Notify::new(),
            maps,
        }));
        for instance in service.all() {
            service.dress(&instance);
        }
        Ok(service)
    }

    pub fn home(&self) -> &Path {
        &self.0.config.home
    }

    pub fn events(&self) -> broadcast::Receiver<Event> {
        self.0.events.subscribe()
    }

    /// Harita gibi başka parçaların haberleri için.
    pub fn publish(&self, event: Event) {
        let _ = self.0.events.send(event);
    }

    pub fn servers(&self) -> Vec<Server> {
        self.all().iter().map(|i| i.server()).collect()
    }

    /// Geride kalan arayüze baştan anlatmak için bütün güncel durum.
    pub fn snapshot(&self) -> Vec<Event> {
        self.all()
            .iter()
            .flat_map(|instance| {
                let backups = self.backups_event(&instance.id);
                let data = instance.lock();
                let work = data.busy.as_ref().and_then(|busy| busy.event(&instance.id));
                let plugins = instance
                    .shown_plugins()
                    .map(|(plugins, restart)| Event::Plugins {
                        server: instance.id.clone(),
                        plugins,
                        restart,
                    });
                [
                    Event::Server {
                        server: instance.view(&data),
                    },
                    Event::Players {
                        server: instance.id.clone(),
                        players: data.players.clone(),
                    },
                    Event::Textures {
                        server: instance.id.clone(),
                        textures: (data.record.installed.as_ref()).map_or(
                            slice_proto::Textures::Missing,
                            |i| match instance.game {
                                Game::Minecraft => self.0.textures.state(&i.version),
                                Game::Rust => slice_proto::Textures::Missing,
                            },
                        ),
                    },
                    backups,
                ]
                .into_iter()
                .chain(work)
                .chain(plugins)
                .chain(data.gauge.active(&instance.id))
                .collect::<Vec<_>>()
            })
            .collect()
    }

    pub fn maps(&self) -> Arc<Maps> {
        self.0.maps.clone()
    }

    pub fn folder(&self, id: &ServerId) -> Option<PathBuf> {
        self.instance(id).ok().map(|i| i.folder.clone())
    }

    pub(crate) fn config(&self) -> &Config {
        &self.0.config
    }

    pub(crate) fn seed_maps(&self) -> &SeedMaps {
        &self.0.seed_maps
    }

    pub(crate) fn texture_shelf(&self) -> &textures::Shelf {
        &self.0.textures
    }

    pub(crate) fn web(&self) -> &Web {
        &self.0.web
    }

    pub(crate) fn modrinth(&self) -> &Modrinth {
        &self.0.modrinth
    }

    pub(crate) fn faces(&self) -> &Faces {
        &self.0.faces
    }

    pub(crate) fn items(&self) -> &Items {
        &self.0.items
    }

    pub(crate) fn item_shelf(&self) -> &itemlist::Items {
        &self.0.item_shelf
    }

    pub(crate) fn rust_items(&self) -> &Items {
        &self.0.rust_items
    }

    pub(crate) fn icon_packs(&self) -> Arc<iconpack::Packs> {
        self.0.icon_packs.clone()
    }

    pub(crate) fn item_pictures(&self) -> Arc<itempic::Pictures> {
        self.0.item_pictures.clone()
    }

    pub(crate) fn not_closing(&self) -> Result<()> {
        if self.0.closing.load(Ordering::SeqCst) {
            return Err("Servis kapanıyor.".into());
        }
        Ok(())
    }

    pub(crate) fn read_servers(&self) -> RwLockReadGuard<'_, BTreeMap<ServerId, Arc<Instance>>> {
        self.0
            .servers
            .read()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Karosu istenen sunucunun klasörü; haritaya bakıldığını da not eder.
    pub fn map_folder(&self, id: &ServerId) -> Option<PathBuf> {
        let instance = self.instance(id).ok()?;
        instance.map_seen.store(now_ms(), Ordering::Relaxed);
        Some(instance.folder.clone())
    }

    /// Haritaya yakından bakılıyor: değişiklikler hemen görünmeli.
    pub fn look_near(&self, id: &ServerId) {
        if let Ok(instance) = self.instance(id) {
            instance.map_seen.store(now_ms(), Ordering::Relaxed);
            instance.near_seen.store(now_ms(), Ordering::Relaxed);
        }
    }

    async fn map(&self, id: ServerId, world: World) -> Result<MapInfo> {
        let folder = self.map_folder(&id).ok_or("Böyle bir sunucu yok.")?;
        let maps = self.maps();
        if self.instance(&id)?.game == Game::Rust {
            if world != World::Overworld {
                return Ok(rustmaps::nothing());
            }
            let info = tokio::task::spawn_blocking(move || maps.island_info(&id, &folder));
            return info.await.map_err(|_| "Harita okunamadı.".into());
        }
        let (drawer, server, place) = (maps.clone(), id.clone(), folder.clone());
        let seeded = self.seeded(&self.instance(&id)?, world);
        let info = tokio::task::spawn_blocking(move || maps.info(&id, &folder, world))
            .await
            .map_err(|_| "Harita okunamadı.")?;
        if info.area.is_some() {
            tokio::task::spawn_blocking(move || {
                // Yeni mod dokusu çıktıysa karolar yenilenir, sonra uzak zoom'lar hazırlanır.
                drawer.refresh(&server, &place);
                drawer.prepare(&server, &place, world);
            });
        }
        Ok(MapInfo { seeded, ..info })
    }

    /// Arayüz bağlıyken açık sunucuların haritasını tazeler. Kapanan sunucuya bir kez
    /// daha bakılır: oyun son kaydını kapanırken yapar.
    pub async fn keep_maps_fresh(self) {
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut were_open = HashSet::new();
        // Son bakışın başı ve süresi.
        let mut looks: HashMap<ServerId, (Instant, Duration)> = HashMap::new();
        loop {
            tick.tick().await;
            if self.0.events.receiver_count() == 0 {
                self.0.maps.rest();
                self.0.seed_maps.rest();
                continue;
            }
            for instance in self.all() {
                let start = Instant::now();
                let near = instance.near_watched();
                if let Some((last, took)) = looks.get(&instance.id)
                    && start - *last < look_gap(near, *took)
                {
                    continue;
                }
                looks.insert(instance.id.clone(), (start, Duration::ZERO));
                if instance.game == Game::Rust {
                    let maps = self.maps();
                    let look = move || {
                        let watched = instance.map_watched();
                        maps.refresh_island(&instance.id, &instance.folder, watched);
                    };
                    let _ = tokio::task::spawn_blocking(look).await;
                    continue;
                }
                let open = matches!(
                    instance.lock().state,
                    State::Starting { .. } | State::Running { .. } | State::Stopping
                );
                let was_open = if open {
                    were_open.insert(instance.id.clone());
                    true
                } else {
                    were_open.remove(&instance.id)
                };
                if was_open {
                    let maps = self.maps();
                    let id = instance.id.clone();
                    let look = move || {
                        if !open {
                            maps.live_end(&instance.id, &instance.folder);
                        }
                        maps.refresh(&instance.id, &instance.folder)
                    };
                    let more = tokio::task::spawn_blocking(look).await;
                    if more.unwrap_or(false) {
                        were_open.insert(id.clone());
                    }
                    looks.insert(id, (start, start.elapsed()));
                }
            }
        }
    }

    pub(crate) fn all(&self) -> Vec<Arc<Instance>> {
        self.read_servers().values().cloned().collect()
    }

    pub(crate) fn instance(&self, id: &ServerId) -> Result<Arc<Instance>> {
        (self.read_servers().get(id).cloned()).ok_or_else(|| "Böyle bir sunucu yok.".into())
    }

    pub async fn answer(&self, ask: Ask) -> Result<Reply> {
        let addons = match &ask {
            Ask::Plugins { server }
            | Ask::FindPlugins { server, .. }
            | Ask::PluginOffer { server, .. }
            | Ask::InstallPlugin { server, .. }
            | Ask::SwitchPlugin { server, .. }
            | Ask::UpdatePlugin { server, .. }
            | Ask::DeletePlugin { server, .. }
            | Ask::Framework { server }
            | Ask::InstallFramework { server, .. }
            | Ask::RemoveFramework { server }
            | Ask::ReadPlugin { server, .. }
            | Ask::AddPlugin { server, .. }
            | Ask::PluginSettings { server, .. }
            | Ask::SavePluginSettings { server, .. }
            | Ask::Modules { server }
            | Ask::SetModules { server, .. } => self.instance(server).ok(),
            _ => None,
        };
        let result = self.carry_out(ask).await;
        match addons {
            Some(instance) => result.map_err(|e| {
                let software = instance.lock().record.software;
                software::wording(software, e)
            }),
            None => result,
        }
    }

    async fn carry_out(&self, ask: Ask) -> Result<Reply> {
        if let Some(answer) = self.carbon_answer(&ask).await {
            return answer;
        }
        if let Some(answer) = self.staff_answer(&ask).await {
            return answer;
        }
        if let Some(answer) = self.rust_answer(&ask) {
            return answer;
        }
        match ask {
            Ask::Hello { .. } => Err("Zaten bağlısınız.".into()),
            Ask::Servers => Ok(Reply::Servers {
                servers: self.servers(),
            }),
            Ask::Create { server } => Ok(Reply::Created {
                server: self.create(server)?,
            }),
            Ask::AcceptEula { server } => self.accept_eula(&server),
            Ask::Configure { server, change } => {
                self.check_extra(&server, &change).await?;
                self.configure(&server, change)
            }
            Ask::Update { server, version } => self.update(&server, version),
            Ask::Versions { software } => Ok(Reply::Versions {
                versions: self.web().versions(software).await?,
            }),
            Ask::GameSettings { server } => self.game_settings(&server).await,
            Ask::SetGame { server, change } => self.set_game(&server, change).await,
            Ask::CancelInstall { server } => self.cancel_install(&server),
            Ask::Delete { server, name } => self.delete(&server, &name).await,
            Ask::Map { server, world } => Ok(Reply::Map {
                map: self.map(server, world).await?,
            }),
            Ask::Backups { server } => self.backups(&server),
            Ask::BackUp { server } => self.back_up(&server, BackupReason::Manual),
            Ask::Restore { server, backup } => self.restore(&server, &backup),
            Ask::Allowed { server } => self.allowed(&server),
            Ask::Allow { server, name, on } => self.allow(&server, name, on).await,
            Ask::Harms { server } => self.harms(&server).await,
            Ask::UndoHarm {
                server,
                harm,
                items_only,
            } => self.change_harm(&server, harm, true, items_only),
            Ask::RedoHarm { server, harm } => self.change_harm(&server, harm, false, false),
            Ask::CancelBackup { server } => self.cancel_backup(&server),
            Ask::Plugins { server } => self.plugins(&server).await,
            Ask::FindPlugins { server, text, skip } => {
                self.find_plugins(&server, &text, skip).await
            }
            Ask::PluginOffer { server, project } => self.plugin_offer(&server, &project).await,
            Ask::InstallPlugin {
                server,
                project,
                release,
            } => self.install_plugin(&server, &project, &release),
            Ask::SwitchPlugin { server, file, on } => self.switch_plugin(&server, file, on).await,
            Ask::UpdatePlugin { server, file } => self.update_plugin(&server, file),
            Ask::DeletePlugin { server, file } => self.delete_plugin(&server, file),
            Ask::Items { server } => self.item_kinds(&server).await,
            Ask::Give {
                server,
                player,
                item,
                count,
            } => self.give(&server, &player, &item, count).await,
            // Sözleşmesi yazıldı, kendisi yazılıyor.
            Ask::Deeds { server } => Ok(Reply::Deeds {
                deeds: deeds::list(self.instance(&server)?.folder()),
            }),
            Ask::ReadPlugin { server, path, .. } => self.read_plugin(&server, path).await,
            Ask::AddPlugin {
                server,
                path,
                sha256,
                ..
            } => self.add_plugin(&server, path, sha256),
            Ask::Framework { .. }
            | Ask::InstallFramework { .. }
            | Ask::RemoveFramework { .. }
            | Ask::PluginSettings { .. }
            | Ask::Modules { .. }
            | Ask::SetModules { .. }
            // `carbon_answer` karşıladı.
            | Ask::SavePluginSettings { .. } => Err("Bu istek karşılanamadı.".into()),
            Ask::DeleteBackup { server, backup } => self.delete_backup(&server, &backup),
            Ask::PlanBackups { server, plan } => self.plan_backups(&server, &plan),
            Ask::Kick {
                server,
                player,
                reason,
            } => self.kick(&server, &player, reason.as_deref()).await,
            Ask::Ban {
                server,
                player,
                reason,
            } => self.ban(&server, &player, reason.as_deref()).await,
            Ask::Unban { server, player } => self.unban(&server, &player).await,
            Ask::Bans { server } => self.bans(&server).await,
            Ask::Wipe {
                server,
                blueprints,
                seed,
                world_size,
            } => self.wipe(&server, blueprints, seed.as_deref(), world_size),
            Ask::SaveWipe { server, plan } => self.save_wipe(&server, plan).await,
            Ask::DeleteWipe { server, wipe } => self.delete_wipe(&server, &wipe).await,
            Ask::SkipWipe { server, wipe, skip } => self.skip_wipe(&server, &wipe, skip).await,
            Ask::RunWipe { server, wipe } => self.run_wipe(&server, &wipe).await,
            Ask::PreviewWipe { server, plan } => self.preview_wipe(&server, plan).await,
            Ask::SetMap {
                server,
                map,
                blueprints,
            } => self.set_map(&server, map, blueprints).await,
            Ask::CheckMap { map } => self.check_map(&map).await,
            Ask::Staff { server } => self.staff(&server).await,
            Ask::SetStaff {
                server,
                player,
                name,
                role,
            } => {
                self.set_staff(&server, &player, name.as_deref(), role)
                    .await
            }
            Ask::Deaths { server } => Ok(Reply::Deaths {
                deaths: rustdeath::list(self.rust_only(&server)?.folder()),
            }),
            Ask::Reports { server } => Ok(Reply::Reports {
                reports: rustreport::list(self.rust_only(&server)?.folder()),
            }),
            Ask::RustSettings { server } => self.rust_settings(&server).await,
            Ask::SetRust { server, change } => self.set_rust(&server, change).await,
            Ask::Things { server } => self.things(&server).await,
            Ask::Places {
                server,
                world,
                area,
            } => {
                let folder = self.map_folder(&server).ok_or("Böyle bir sunucu yok.")?;
                let instance = self.instance(&server)?;
                let maps = self.maps();
                let read = move || maps.places(&server, &folder, world);
                let known = tokio::task::spawn_blocking(read).await;
                let mut places = known.map_err(|_| "Yapılar okunamadı.")?;
                // Kenardaki bir yapının hesaplanan yeri alanın içine düşebilir, hepsine bakılır.
                let guessed = (self.guessed_places(&instance, world, area, &places)).await;
                let [x0, z0, x1, z1] = area;
                places.retain(|p| (x0..x1).contains(&p.x) && (z0..z1).contains(&p.z));
                places.extend(guessed);
                Ok(Reply::Places { places })
            }
            Ask::Textures { server } => Ok(Reply::Textures {
                textures: self.textures(&server)?,
            }),
            Ask::GetTextures { server } => {
                self.get_textures(&server)?;
                Ok(Reply::Done)
            }
            Ask::Start { server } => self.start(&self.instance(&server)?),
            Ask::Stop { server } => self.stop(&self.instance(&server)?, false),
            Ask::Restart { server } => self.restart(&self.instance(&server)?),
            Ask::StatsPast { server, hours } => self.stats_past(&server, hours).await,
            Ask::SetAlarms { server, alarms } => self.set_alarms(&server, alarms),
            Ask::PutItem {
                server,
                player,
                slot,
                item,
                was,
            } if self.is_rust(&server) => {
                let (item, was) = (item.as_ref(), was.as_ref());
                self.rust_put(&server, &player, slot, item, was).await
            }
            Ask::MoveItem {
                server,
                player,
                from,
                to,
            } if self.is_rust(&server) => self.rust_move(&server, &player, from, to).await,
            Ask::Inventory { server, player } if self.is_rust(&server) => {
                self.rust_inventory(&server, &player).await
            }
            Ask::PutItem {
                server,
                player,
                slot,
                item,
                was,
            } => self.put_item(&server, &player, slot, item, was).await,
            Ask::MoveItem {
                server,
                player,
                from,
                to,
            } => match self.instance(&server)?.swap_items(&player, from, to).await {
                // Oyunun içindeki bağlantı ikisini tek seferde değiştirir.
                Some(done) => done.map(|()| Reply::Done),
                None => self.move_item(&server, &player, from, to).await,
            },
            Ask::Reach { .. } | Ask::OpenGate { .. } => self.gate_answer(&ask).await,
            Ask::SetVitals {
                server,
                player,
                health,
                food,
                water,
            } => {
                self.set_vitals(&server, &player, health, food, water)
                    .await
            }
            ask @ (Ask::Files { .. }
            | Ask::FindFiles { .. }
            | Ask::ReadFile { .. }
            | Ask::SaveFile { .. }
            | Ask::MakeFolder { .. }
            | Ask::RenameFile { .. }
            | Ask::DeleteFile { .. }
            | Ask::BringFile { .. }
            | Ask::Unzip { .. }
            | Ask::Trash { .. }
            | Ask::Untrash { .. }
            | Ask::EmptyTrash { .. }) => self.file_answer(ask).await,
            Ask::PlanRestarts { server, plan } => self.plan_restarts(&server, plan),
            Ask::RestartIn { server, minutes } => self.restart_in(&server, minutes),
            Ask::CancelRestart { server } => self.cancel_restart(&server),
            Ask::Console { server, line } => self.console(&server, &line),
            Ask::History { server, limit } => {
                let instance = self.instance(&server)?;
                let data = instance.lock();
                let skip = data.lines.len().saturating_sub(limit as usize);
                Ok(Reply::History {
                    lines: data.lines.iter().skip(skip).cloned().collect(),
                })
            }
            Ask::Players { server } => Ok(Reply::Players {
                players: self.instance(&server)?.lock().players.clone(),
            }),
            Ask::Inventory { server, player } => Ok(Reply::Inventory {
                items: self.inventory(&server, player).await?,
            }),
        }
    }

    pub(crate) fn is_rust(&self, id: &ServerId) -> bool {
        self.instance(id).is_ok_and(|i| i.game == Game::Rust)
    }

    fn create(&self, new: NewServer) -> Result<Server> {
        if (new.game == Game::Rust) != (new.software == Software::Facepunch) {
            return Err("Sunucu türü bu oyuna ait değil.".into());
        }
        let name = checked_name(&new.name)?;
        let seed = new.seed.as_deref().map(str::trim).filter(|s| !s.is_empty());
        let land = match new.game {
            Game::Minecraft => None,
            Game::Rust => Some(facepunch::land(seed, new.world_size)?),
        };
        if seed.is_some_and(|s| s.chars().count() > 100 || s.chars().any(char::is_control)) {
            return Err("Tohum en çok 100 karakterlik tek satır olabilir.".into());
        }
        // Rust sunucusuna bellek sınırı verilemiyor.
        let memory = land.is_none().then_some(new.memory_mb);
        check_limits(new.port, new.slots, memory)?;
        let mut servers = self
            .0
            .servers
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        let root = self.0.config.home.join("servers");
        let id = free_id(&name, |id| {
            // Silinmiş bir sunucunun yedekleri yenisine karışmasın.
            servers.contains_key(id)
                || root.join(&id.0).exists()
                || Shelf::new(self.home(), id).dir().exists()
        })?;
        check_port(&servers, &id, new.port)?;
        let folder = root.join(&id.0);
        fs::create_dir(&folder).map_err(|e| format!("Sunucu klasörü açılamadı: {e}"))?;
        let record = Record {
            name,
            game: new.game,
            software: new.software,
            wanted: (new.version).filter(|v| land.is_none() && !v.trim().is_empty()),
            port: new.port,
            slots: new.slots,
            memory_mb: new.memory_mb,
            installed: None,
            played_ms: None,
            seed: land.map(|(seed, _)| seed.to_string()),
            world_size: land.map(|(_, size)| size),
            wipe_plans: Vec::new(),
            wipe_plan: None,
            wipe_at: None,
            wipes: 0,
            rust: slice_proto::RustSettings {
                only_here: (land.is_some() && new.only_here).then_some(true),
                ..Default::default()
            },
            rust_seen: Default::default(),
            gate: false,
            map: None,
            extra: String::new(),
            upkeep: Default::default(),
        };
        let instance = Arc::new(Instance {
            id: id.clone(),
            game: new.game,
            plugins: Plugins::new(
                folder.clone(),
                software::addons(new.software),
                self.0.config.plugin_locked,
            ),
            shown_plugins: Mutex::default(),
            offers: Mutex::default(),
            troubles: Mutex::default(),
            modules: Default::default(),
            hands: Default::default(),
            harms: Harms::default(),
            deeds: Deeds::default(),
            people: Default::default(),
            filing: Default::default(),
            manager: Manager::default(),
            agent: Agent::default(),
            rules: Rules::default(),
            folder,
            data: Mutex::new(Data::new(record.clone(), installing("Hazırlanıyor", 0.0))),
            events: self.0.events.clone(),
            map_seen: AtomicU64::new(0),
            near_seen: AtomicU64::new(0),
        });
        instance.save(&record)?;
        if new.game == Game::Minecraft {
            // Baştan yazılır: yazılmazsa oyunun varsayılanı sürümden sürüme değişir.
            write_properties(&instance.folder, &record, true)?;
            allow::set_invite_only(&instance.folder, new.invite_only)?;
            instance.lock().invite_only = new.invite_only;
        }
        if let Some(seed) = seed.filter(|_| new.game == Game::Minecraft) {
            // Oyun bunu yalnızca dünyayı kurarken okur.
            let path = instance.folder.join("server.properties");
            let text = files::read_or_empty(&path)?;
            let text = files::set_properties(&text, &[("level-seed", seed.to_owned())]);
            files::write_atomic(&path, text.as_bytes())?;
        }
        servers.insert(id, instance.clone());
        drop(servers);
        self.begin_install(&instance, &mut instance.lock(), None);
        Ok(instance.server())
    }

    fn configure(&self, id: &ServerId, change: Change) -> Result<Reply> {
        // Port çakışmasına bakarken başka sunucu eklenmesin.
        let servers = self
            .0
            .servers
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        let instance = servers.get(id).ok_or("Böyle bir sunucu yok.")?;
        let mut record = {
            let data = instance.lock();
            not_restoring(&data)?;
            data.record.clone()
        };
        if let Some(name) = change.name {
            record.name = checked_name(&name)?;
        }
        record.port = change.port.unwrap_or(record.port);
        record.slots = change.slots.unwrap_or(record.slots);
        record.memory_mb = change.memory_mb.unwrap_or(record.memory_mb);
        if let Some(extra) = &change.extra {
            record.extra = extra::check(instance.game, extra)?;
        }
        let memory = (instance.game == Game::Minecraft).then_some(record.memory_mb);
        check_limits(record.port, record.slots, memory)?;
        check_port(&servers, id, record.port)?;
        let mut data = instance.lock();
        not_restoring(&data)?;
        let invite = change.invite_only.filter(|on| *on != data.invite_only);
        if invite.is_some() && instance.game == Game::Rust {
            return Err("Rust sunucusunda izin listesi yok.".into());
        }
        if let Some(on) = invite {
            if allow::by_command(&data)? {
                let (reply, _) = oneshot::channel();
                let ask = Input::Allow {
                    name: None,
                    on,
                    reply,
                };
                let sent = data.input.as_ref().map(|input| input.try_send(ask));
                if !matches!(sent, Some(Ok(()))) {
                    return Err("Sunucu komutları okumuyor.".into());
                }
                // Yeni hâlini oyunun yanıtı bildirir.
            } else {
                allow::set_invite_only(&instance.folder, on)?;
                data.invite_only = on;
            }
        }
        // Arada biten kurulumun ve oyuncuların yazdıkları kaybolmasın.
        record.installed.clone_from(&data.record.installed);
        record.played_ms = data.record.played_ms;
        record.seed.clone_from(&data.record.seed);
        record.world_size = data.record.world_size;
        record.wipe_plans.clone_from(&data.record.wipe_plans);
        record.rust.clone_from(&data.record.rust);
        record.rust_seen.clone_from(&data.record.rust_seen);
        record.upkeep.clone_from(&data.record.upkeep);
        record.map.clone_from(&data.record.map);
        record.gate = data.record.gate;
        instance.save(&record)?;
        data.record = record;
        let state = data.state.clone();
        instance.set(&mut data, state);
        drop(data);
        if instance.game == Game::Rust {
            // Ek parametre yeniden başlatmayı bekliyor olabilir.
            crate::rustset::tell(instance);
        }
        self.rename_open_rust(instance);
        Ok(Reply::Done)
    }

    fn cancel_install(&self, id: &ServerId) -> Result<Reply> {
        let cancel = {
            let instance = self.instance(id)?;
            let mut data = instance.lock();
            // Güncellemenin henüz yedek aşamasıysa.
            if data.busy.as_ref().is_some_and(Busy::cancel_update) {
                return Ok(Reply::Done);
            }
            data.cancel.take()
        };
        // Alıcı gittiyse kurulum tam bu anda bitmiştir.
        cancel
            .and_then(|cancel| cancel.send(()).ok())
            .map(|()| Reply::Done)
            .ok_or_else(|| "Süren bir kurulum yok.".into())
    }

    /// Yalnızca `servers/<id>` klasörünü siler. `remove_dir_all` içindeki sembolik
    /// bağları izlemez, bağın kendisini kaldırır.
    async fn delete(&self, id: &ServerId, name: &str) -> Result<Reply> {
        may_delete(&self.instance(id)?.lock(), name)?;
        // Süren çizim, silinen klasörü önbelleğiyle yeniden oluşturmasın.
        self.0.maps.close(id).await?;
        let result = self.delete_closed(id, name);
        self.0.maps.forget(id);
        result
    }

    fn delete_closed(&self, id: &ServerId, name: &str) -> Result<Reply> {
        let mut servers = self
            .0
            .servers
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        let instance = servers.get(id).cloned().ok_or("Böyle bir sunucu yok.")?;
        let mut data = instance.lock();
        may_delete(&data, name)?;
        let id = ServerId::parse(&id.0).ok_or("Sunucu kimliği geçersiz.")?;
        let root = self.0.config.home.join("servers");
        let folder = root.join(&id.0);
        work::refuse_link(&folder)?;
        // Önce tek adımda yana taşınır: yarım silinmiş sunucu listede kalmaz.
        let trash = root.join(format!("{DELETING}{}", files::random_hex(6)?));
        fs::rename(&folder, &trash).map_err(|e| format!("Sunucu silinemedi: {e}"))?;
        // Elinde eski kaydı tutan bir istek artık başlatamaz.
        data.state = installing("Siliniyor", 0.0);
        servers.remove(&id);
        self.shelf(&id).remove_if_empty();
        self.publish(Event::Deleted { server: id });
        tokio::task::spawn_blocking(move || {
            if let Err(e) = fs::remove_dir_all(&trash) {
                eprintln!("{} silinemedi, sonra denenecek: {e}", trash.display());
            }
        });
        Ok(Reply::Done)
    }

    /// `release`: kurulacak yapı zaten seçildiyse.
    pub(crate) fn begin_install(
        &self,
        instance: &Arc<Instance>,
        data: &mut Data,
        release: Option<Release>,
    ) {
        let (cancel, cancelled) = oneshot::channel();
        data.cancel = Some(cancel);
        instance.set(data, installing("Hazırlanıyor", 0.0));
        tokio::spawn(self.clone().install(instance.clone(), release, cancelled));
    }

    async fn install(
        self,
        instance: Arc<Instance>,
        release: Option<Release>,
        cancelled: oneshot::Receiver<()>,
    ) {
        let result = tokio::select! {
            result = self.try_install(&instance, release) => Some(result),
            Ok(()) = cancelled => None,
        };
        let mut data = instance.lock();
        data.cancel = None;
        let state = match result {
            Some(Ok(())) => instance.resting(),
            Some(Err(reason)) => State::Failed { reason },
            // Güncelleme bırakıldı, eski sürüm yerinde duruyor.
            None if data.record.installed.is_some() => instance.resting(),
            None => State::Failed {
                reason: "Kurulum iptal edildi. Başlatınca yeniden denenir.".into(),
            },
        };
        instance.set(&mut data, state);
    }

    async fn try_install(&self, instance: &Arc<Instance>, chosen: Option<Release>) -> Result<()> {
        let web = &self.0.web;
        let mut shown = (String::new(), 0.0);
        let mut report = |step: &str, done: f32| {
            // Her parçada değil, yüzde değiştikçe haber ver.
            if shown.0 != step || done - shown.1 >= 0.01 {
                shown = (step.to_owned(), done);
                instance.set(&mut instance.lock(), installing(step, done));
            }
        };
        if instance.game == Game::Rust {
            return self.install_rust(instance, &mut report).await;
        }
        report("Sürüm aranıyor", 0.0);
        let record = instance.lock().record.clone();
        let before = record.installed.as_ref();
        let release = match (chosen, before) {
            (Some(release), _) => release,
            // Dosyaları eksilmiş sunucu: sürümü sessizce değiştirmeden aynısı kurulur.
            (None, Some(old)) => {
                let loader = old.loader.as_deref();
                web.exact(record.software, &old.version, old.build, loader)
                    .await?
            }
            (None, None) => {
                web.release(record.software, record.wanted.as_deref())
                    .await?
            }
        };
        let minecraft = release.minecraft.clone();
        let major = web.java_for(&minecraft).await?;
        if !release.stable {
            let label = software::label(release.software);
            let build = match &release.loader {
                Some(loader) => loader.clone(),
                None => release.build.to_string(),
            };
            instance.say(
                LineKind::Warn,
                format!(
                    "{label} {minecraft} için kararlı yapı yok, deneme yapısı {build} kuruluyor."
                ),
            );
        }
        let java = self
            .ensure_java(major, |part| report("Java indiriliyor", 0.05 + part * 0.35))
            .await?;
        let folder = &instance.folder;
        let loader = release.loader.as_deref();
        let ready = software::launch(folder, release.software, loader).is_ok();
        let same = before.is_some_and(|i| release.is(&i.version, i.build, i.loader.as_deref()));
        if !same || !ready {
            // Dosyalar en son değişir: güncelleme yarıda kalırsa eski sürüm çalışır.
            web.install(&release, folder, &java, |step, part| {
                report(step, 0.4 + part * 0.57);
            })
            .await?;
        }
        report("Ayarlar yazılıyor", 0.98);
        let moved = before.is_some_and(|i| i.version != minecraft);
        {
            let mut data = instance.lock();
            // `installed` kaybolursa onarım eski sürümü kurup yeni dünyayı bozmasın.
            data.record.wanted = Some(minecraft.clone());
            data.record.installed = Some(Installed {
                version: minecraft,
                build: release.build,
                java: major,
                loader: release.loader,
            });
            write_properties(folder, &data.record, true)?;
            instance.read_invite_only(&mut data);
            instance.save(&data.record)?;
        }
        self.dress(instance);
        if moved {
            let (service, instance) = (self.clone(), instance.clone());
            tokio::spawn(async move { service.report_misfits(&instance).await });
        }
        Ok(())
    }

    pub(crate) async fn ensure_java(
        &self,
        major: u32,
        progress: impl FnMut(f32),
    ) -> Result<PathBuf> {
        let config = &self.0.config;
        let _one = self.0.java.lock().await;
        if let Some(java) = java::find(&config.home, major, config.system_java).await {
            return Ok(java);
        }
        java::install(&self.0.web, &config.home, major, progress).await?;
        java::find(&config.home, major, false).await.ok_or_else(|| {
            let apple = cfg!(all(target_os = "macos", target_arch = "aarch64"));
            let hint = if apple && matches!(major, 8 | 16) {
                " Bu eski sürüm Rosetta ister. Terminal'de: softwareupdate --install-rosetta"
            } else {
                ""
            };
            format!("İndirilen Java {major} çalışmıyor.{hint}")
        })
    }

    fn accept_eula(&self, id: &ServerId) -> Result<Reply> {
        let instance = self.instance(id)?;
        let mut data = instance.lock();
        not_restoring(&data)?;
        if data.state != State::NeedsEula {
            return Err("Bu sunucu şu an EULA onayı beklemiyor.".into());
        }
        files::write_atomic(&instance.folder.join("eula.txt"), b"eula=true\n")?;
        instance.set(&mut data, State::Stopped);
        Ok(Reply::Done)
    }

    pub(crate) fn start(&self, instance: &Arc<Instance>) -> Result<Reply> {
        self.not_closing()?;
        // Kendi kilidinden önce: iki sunucu birbirini beklemesin.
        let replacing = instance.game == Game::Rust && self.game_files_busy(&instance.id);
        let mut data = instance.lock();
        match data.state {
            State::Stopped | State::Crashed { .. } | State::Failed { .. } | State::NeedsEula => {}
            State::Installing { .. } => return Err("Kurulum sürüyor.".into()),
            State::Stopping => return Err("Sunucu kapanıyor.".into()),
            State::Starting { .. } | State::Running { .. } => {
                return Err("Sunucu zaten açık.".into());
            }
        }
        not_busy(&data)?;
        let ready = data.record.installed.as_ref().is_some_and(|i| {
            let software = data.record.software;
            match instance.game {
                Game::Minecraft => {
                    software::launch(&instance.folder, software, i.loader.as_deref()).is_ok()
                }
                Game::Rust => steam::installed(self.home()).is_some(),
            }
        });
        if !ready {
            // Yarım kalan kurulum baştan yapılır.
            self.begin_install(instance, &mut data, None);
            return Ok(Reply::Done);
        }
        if replacing {
            return Err(
                "Rust'ın ortak dosyaları kuruluyor ya da güncelleniyor. Bitmesini bekleyin.".into(),
            );
        }
        if instance.game == Game::Minecraft && !instance.eula_accepted() {
            if data.state != State::NeedsEula {
                instance.set(&mut data, State::NeedsEula);
            }
            return Err("Önce Minecraft EULA'sını onaylamanız gerekiyor.".into());
        }
        let (send, receive) = mpsc::channel(64);
        data.input = Some(send);
        data.restart = false;
        instance.set(&mut data, State::Starting { step: None });
        tokio::spawn(self.clone().run(instance.clone(), receive));
        Ok(Reply::Done)
    }

    async fn run(self, instance: Arc<Instance>, mut input: mpsc::Receiver<Input>) {
        let launched = match instance.game {
            Game::Minecraft => {
                mcstaff::settle(&instance);
                self.launch(&instance).await
            }
            Game::Rust => {
                let state = self.run_rust(&instance, &mut input).await;
                return self.settle_run(&instance, state).await;
            }
        };
        let state = match launched {
            Ok(child) => {
                let (service, started) = (self.clone(), instance.clone());
                tokio::spawn(async move { service.publish_plugins(&started).await });
                let (service, started) = (self.clone(), instance.clone());
                let settled = tokio::spawn(async move {
                    while !matches!(started.lock().state, State::Running { .. }) {
                        tokio::time::sleep(Duration::from_millis(200)).await;
                    }
                    started.agent_cleared();
                    service.settle_world(started).await;
                });
                instance.remember(child.id());
                let stop_after = self.0.config.stop_after;
                let state = process::supervise(&instance, child, &mut input, stop_after).await;
                settled.abort();
                instance.forget();
                // Açılamadan kapandıysa bir kez de canlı bağlantısız dene.
                let crashed = matches!(state, State::Crashed { .. });
                if crashed {
                    // Hemen kapanan oyunun aracısı bağlanmış ama henüz karşılanmamış olabilir.
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
                if crashed && instance.agent_blamed() {
                    instance.say(
                        LineKind::Warn,
                        "Sunucu açılamadı, canlı harita bağlantısı olmadan yeniden deneniyor."
                            .into(),
                    );
                    instance.lock().restart = true;
                }
                state
            }
            Err(reason) => State::Crashed { reason },
        };
        self.settle_run(&instance, state).await;
    }

    /// Süreç bitti: sonucu duyurur, istendiyse yeniden başlatır.
    async fn settle_run(&self, instance: &Arc<Instance>, state: State) {
        // Oyun dosyaları bıraktı: bekleyen eklenti değişiklikleri şimdi uygulanır.
        let settled = instance.clone();
        let _ = tokio::task::spawn_blocking(move || settle_changes(&settled)).await;
        instance.stop_measuring();
        instance.agent.end();
        let again = {
            let mut data = instance.lock();
            data.input = None;
            data.loaded = None;
            data.tps = None;
            instance.read_invite_only(&mut data);
            instance.read_seed(&mut data);
            instance.set(&mut data, state);
            std::mem::take(&mut data.restart)
        };
        self.publish_plugins(instance).await;
        // Kapanış yedeği yarıda bıraktırdı; iş birazdan biter.
        let mut waits = 0;
        while again && instance.lock().busy.is_some() && waits < 600 {
            waits += 1;
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        if again && let Err(e) = self.start(instance) {
            instance.say(LineKind::Error, format!("Yeniden başlatılamadı: {e}"));
        }
    }

    async fn launch(&self, instance: &Arc<Instance>) -> Result<tokio::process::Child> {
        let (record, orphan) = {
            let mut data = instance.lock();
            (data.record.clone(), data.orphan.take())
        };
        if let Some(orphan) = orphan.filter(|o| o.alive()) {
            instance.say(LineKind::Warn, "Önceki süreç kapatılıyor.".into());
            self.close_orphan(instance, orphan).await;
        }
        let installed = record.installed.as_ref().ok_or("Sunucu kurulu değil.")?;
        let java = self.ensure_java(installed.java, |_| {}).await?;
        let start = software::launch(
            &instance.folder,
            record.software,
            installed.loader.as_deref(),
        )?;
        TcpListener::bind((Ipv4Addr::UNSPECIFIED, record.port)).map_err(|_| {
            format!(
                "{} portu başka bir program tarafından kullanılıyor.",
                record.port
            )
        })?;
        write_properties(&instance.folder, &record, false)?;
        // Açılamazsa sunucu yine açılır, işler konsoldan yürür.
        let access = manage::prepare(&instance.folder, Some(&installed.version));
        if let Err(e) = &access {
            eprintln!("{}: yönetim protokolü açılamadı: {e}", instance.id.0);
        }
        instance.manager.renew(access.unwrap_or_default());
        let listed = instance.clone();
        let loaded = tokio::task::spawn_blocking(move || {
            settle_changes(&listed);
            listed.plugins.loaded()
        });
        instance.lock().loaded = Some(loaded.await.unwrap_or_default());
        if leftover::is_new(&instance.folder) {
            instance.set_seed(None);
        }
        let mut args = self
            .log_guard(instance, record.software, &installed.version)
            .await?;
        let own = start.iter().filter(|arg| arg.starts_with("@user_")).count();
        let live = instance.attach_agent(
            &self.0.config.home,
            record.software,
            &installed.version,
            self.maps(),
        );
        args.extend(live.await);
        args.extend(extra::parts(&record.extra));
        args.splice(0..0, start[..own].iter().cloned());
        args.extend_from_slice(&start[own..]);
        let no_gui = oldest::no_gui(Some(&installed.version));
        process::spawn(&java, &instance.folder, record.memory_mb, &args, no_gui)
    }

    /// Log4Shell önlemi; bir kez iner. Onsuz sunucu açılmaz: sohbetten ele geçirilebilir.
    async fn log_guard(
        &self,
        instance: &Instance,
        software: Software,
        version: &str,
    ) -> Result<Vec<String>> {
        let mut args = Vec::new();
        if oldest::needs_log_flag(version) {
            args.push("-Dlog4j2.formatMsgNoLookups=true".to_owned());
        }
        let source = &self.web().sources().mojang_files;
        let name =
            match oldest::log_config(software, version, source) {
                None => return Ok(args),
                Some(LogConfig::Own(text)) => {
                    let name = "slice-log4j2.xml".to_owned();
                    files::write_atomic(&instance.folder.join(&name), text.as_bytes())?;
                    name
                }
                Some(LogConfig::Mojang(file)) => {
                    let path = instance.folder.join(&file.name);
                    if !file.is_at(&path) {
                        self.web().download(&file, &path, |_| {}).await.map_err(|e| {
                        format!("Bu eski sürümün güvenlik ayarı indirilemedi, sunucu açılmadı. {e}")
                    })?;
                    }
                    file.name
                }
            };
        args.push(format!("-Dlog4j.configurationFile={name}"));
        Ok(args)
    }

    pub(crate) fn stop(&self, instance: &Arc<Instance>, restart: bool) -> Result<Reply> {
        let mut data = instance.lock();
        match data.state {
            State::Starting { .. } | State::Running { .. } => {
                let sent = data.input.as_ref().map(|input| input.try_send(Input::Stop));
                if !matches!(sent, Some(Ok(()))) {
                    return Err("Sunucuya ulaşılamadı, yeniden deneyin.".into());
                }
                data.restart = restart;
                instance.set(&mut data, State::Stopping);
                Ok(Reply::Done)
            }
            State::Stopping => {
                data.restart = restart;
                Ok(Reply::Done)
            }
            State::Installing { .. } => Err("Kurulum sürüyor.".into()),
            _ => {
                let Some(orphan) = data.orphan.take().filter(|o| o.alive()) else {
                    return Err("Sunucu zaten kapalı.".into());
                };
                instance.set(&mut data, State::Stopping);
                let instance = instance.clone();
                let service = self.clone();
                tokio::spawn(async move {
                    service.close_orphan(&instance, orphan).await;
                    let again = {
                        let mut data = instance.lock();
                        instance.set(&mut data, instance.resting());
                        std::mem::take(&mut data.restart)
                    };
                    if again {
                        let _ = service.start(&instance);
                    }
                });
                Ok(Reply::Done)
            }
        }
    }

    fn restart(&self, instance: &Arc<Instance>) -> Result<Reply> {
        let open = matches!(
            instance.lock().state,
            State::Starting { .. } | State::Running { .. } | State::Stopping
        );
        if open {
            self.stop(instance, true)
        } else {
            self.start(instance)
        }
    }

    pub(crate) fn console(&self, id: &ServerId, line: &str) -> Result<Reply> {
        let line = console::command(line)?;
        let old = oldest::no_flush(self.instance(id)?.version().as_deref());
        if old && line.split_whitespace().eq(["save-all", "flush"]) {
            // Paper 1.8.8 bununla sonsuz döngüye girip diski günlükle doldurur.
            return Err("Bu eski sürümde `save-all flush` sunucuyu kilitleyebilir. \
                        Yalnızca `save-all` yazın."
                .into());
        }
        self.input(id)?
            .try_send(Input::Console(line))
            .map_err(|_| "Sunucu komutları okumuyor.")?;
        Ok(Reply::Done)
    }

    pub(crate) fn input(&self, id: &ServerId) -> Result<mpsc::Sender<Input>> {
        let instance = self.instance(id)?;
        let input = instance.lock().input.clone();
        input.ok_or_else(|| "Sunucu kapalı.".into())
    }

    pub(crate) async fn inventory(&self, id: &ServerId, player: String) -> Result<Vec<Item>> {
        if !console::valid_name(&player) {
            return Err("Oyuncu adı geçersiz.".into());
        }
        self.instance(id)?.pick(&player);
        let (reply, items) = oneshot::channel();
        self.input(id)?
            .try_send(Input::Inventory { player, reply })
            .map_err(|_| "Sunucu komutları okumuyor.")?;
        match tokio::time::timeout(Duration::from_secs(10), items).await {
            Ok(Ok(Some(items))) => Ok(items),
            Ok(Ok(None)) => Err("Envanter okunamadı.".into()),
            Ok(Err(_)) => Err("Oyuncu oyunda değil.".into()),
            Err(_) => Err("Sunucu yanıt vermedi.".into()),
        }
    }

    /// Yeni sürüm yerine geçmek istiyor. `Err`: açık ya da işi süren sunucular; `stop` ise onlar da
    /// kapatılır. Kapanışı `retired`'ı bekleyen yapar.
    pub fn retire(&self, stop: bool) -> Result<(), Vec<String>> {
        let before = self.0.closing.swap(true, Ordering::SeqCst);
        let mut open = Vec::new();
        for instance in self.all() {
            let data = instance.lock();
            let resting = !matches!(
                data.state,
                State::Installing { .. }
                    | State::Starting { .. }
                    | State::Running { .. }
                    | State::Stopping
            );
            if !resting || data.busy.is_some() {
                open.push(data.record.name.clone());
            }
        }
        if !stop && !open.is_empty() {
            self.0.closing.store(before, Ordering::SeqCst);
            return Err(open);
        }
        let service = self.clone();
        tokio::spawn(async move {
            // Yanıt gitmeden süreç bitmesin.
            tokio::time::sleep(Duration::from_millis(300)).await;
            service.0.retired.notify_one();
        });
        Ok(())
    }

    /// `retire` kabul edilince döner.
    pub async fn retired(&self) {
        self.0.retired.notified().await;
    }

    /// Bütün sunucuları düzgünce kapatır ve bekler.
    pub async fn shutdown(&self) {
        self.0.closing.store(true, Ordering::SeqCst);
        loop {
            let mut open = false;
            for instance in self.all() {
                let state = {
                    let data = instance.lock();
                    // Yarım yedek silinir; yer değiştiren geri dönüş ise tamamlanır.
                    if let Some(busy) = &data.busy {
                        open = true;
                        busy.cancel();
                    }
                    data.state.clone()
                };
                match state {
                    State::Starting { .. } | State::Running { .. } => {
                        open = true;
                        let _ = self.stop(&instance, false);
                    }
                    State::Stopping => {
                        open = true;
                        instance.lock().restart = false;
                    }
                    _ => {}
                }
            }
            if !open {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        self.close_gates().await;
    }
}

impl Data {
    fn new(record: Record, state: State) -> Self {
        Self {
            record,
            state,
            lines: VecDeque::new(),
            players: Vec::new(),
            input: None,
            orphan: None,
            busy: None,
            backup_tried: None,
            loaded: None,
            refresh: false,
            reopen: false,
            wiping: Wiping::default(),
            outdated: None,
            steam: None,
            opened: None,
            companion: None,
            count: Default::default(),
            gauge: Default::default(),
            invite_only: false,
            tps: None,
            restart: false,
            cancel: None,
        }
    }
}

fn load(
    id: ServerId,
    folder: PathBuf,
    mut record: Record,
    events: broadcast::Sender<Event>,
    config: &Config,
) -> Instance {
    record.renew_old_plan();
    let installed = record.installed.is_some();
    let orphan = fs::read(folder.join(RUNNING))
        .ok()
        .and_then(|text| serde_json::from_slice::<Running>(&text).ok())
        .filter(|running| running.alive());
    let instance = Instance {
        id,
        game: record.game,
        plugins: Plugins::new(
            folder.clone(),
            software::addons(record.software),
            config.plugin_locked,
        ),
        shown_plugins: Mutex::default(),
        offers: Mutex::default(),
        troubles: Mutex::default(),
        modules: Default::default(),
        hands: Default::default(),
        harms: Harms::default(),
        rules: Rules::default(),
        deeds: Deeds::default(),
        people: Default::default(),
        filing: Default::default(),
        manager: Manager::default(),
        agent: Agent::default(),
        folder,
        data: Mutex::new(Data::new(record, State::Stopped)),
        events,
        map_seen: AtomicU64::new(0),
        near_seen: AtomicU64::new(0),
    };
    let saving_off = orphan.is_some() && instance.folder.join(SAVING_OFF).exists();
    if orphan.is_none() {
        instance.mark_saving_off(false);
        settle_changes(&instance);
        if let Err(e) = wipe::finish(&instance) {
            eprintln!("{}: {e}", instance.id.0);
        }
        // Yarıda kesilmiş kurulum.
        let _ = fs::remove_dir_all(instance.folder.join(software::BENCH));
    }
    let state = if saving_off {
        State::Crashed {
            reason: "Servis yedek alırken kapanmıştı. Sunucu arkada açık ama dünyayı artık \
                     kendiliğinden kaydetmiyor; hemen yeniden başlatın."
                .into(),
        }
    } else if orphan.is_some() {
        State::Crashed {
            reason: "Servis beklenmedik şekilde kapanmıştı, sunucu arkada hâlâ açık. \
                     Başlatınca eski süreç önce kapatılır."
                .into(),
        }
    } else if installed {
        instance.resting()
    } else {
        State::Failed {
            reason: "Kurulum yarıda kaldı. Başlatınca yeniden denenir.".into(),
        }
    };
    {
        let mut data = instance.lock();
        data.state = state;
        data.orphan = orphan;
        instance.read_invite_only(&mut data);
        instance.read_seed(&mut data);
    }
    instance
}

/// Bekleyen eklenti ve ayar değişikliklerini uygular; sunucu kapalıyken çağrılır.
fn settle_changes(instance: &Instance) {
    if let Err(e) = instance.rules.settle(&instance.folder) {
        instance.say(LineKind::Warn, format!("Oyun ayarı yazılamadı: {e}"));
    }
    if let Err(e) = instance.plugins.settle() {
        instance.say(
            LineKind::Warn,
            software::wording(
                instance.lock().record.software,
                format!("Eklenti değişikliği uygulanamadı: {e}"),
            ),
        );
    }
}

pub fn not_restoring(data: &Data) -> Result<()> {
    match &data.busy {
        Some(busy) if busy.is_restoring() => Err("Yedeğe dönülüyor. Bitmesini bekleyin.".into()),
        _ => Ok(()),
    }
}

pub fn must_be_closed(data: &Data, action: &str) -> Result<()> {
    not_busy(data)?;
    match data.state {
        State::Installing { .. } => Err("Kurulum sürüyor. Önce iptal edin.".into()),
        State::Starting { .. } | State::Running { .. } | State::Stopping => {
            Err(format!("{action} için önce sunucuyu durdurun."))
        }
        _ if data.orphan.is_some_and(Running::alive) => {
            Err(format!("{action} için önce sunucuyu durdurun."))
        }
        _ => Ok(()),
    }
}

fn may_delete(data: &Data, name: &str) -> Result<()> {
    if name != data.record.name {
        return Err("Yazılan ad sunucunun adıyla aynı değil.".into());
    }
    must_be_closed(data, "Silmek")
}

fn checked_name(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 60 || name.chars().any(char::is_control) {
        return Err("Sunucu adı 1 ile 60 karakter arasında olmalı.".into());
    }
    Ok(name.into())
}

fn check_limits(port: u16, slots: u32, memory_mb: Option<u32>) -> Result<()> {
    if port < 1024 {
        return Err("Port 1024 ile 65535 arasında olmalı.".into());
    }
    if !(1..=10_000).contains(&slots) {
        return Err("Oyuncu sayısı 1 ile 10000 arasında olmalı.".into());
    }
    let Some(memory_mb) = memory_mb else {
        return Ok(());
    };
    if memory_mb < 512 {
        return Err("Bellek en az 512 MB olmalı.".into());
    }
    let total = sysinfo::System::new().map_or(0, |mut system| {
        system.refresh_memory();
        system.total_memory() / (1024 * 1024)
    });
    if total > 0 && u64::from(memory_mb) > total {
        return Err(format!("Bu bilgisayarda toplam {total} MB bellek var."));
    }
    Ok(())
}

pub fn check_port(
    servers: &BTreeMap<ServerId, Arc<Instance>>,
    own: &ServerId,
    port: u16,
) -> Result<()> {
    for (_, other) in servers.iter().filter(|(id, _)| *id != own) {
        let record = &other.lock().record;
        if record.port == port {
            return Err(format!("{port} portunu \"{}\" kullanıyor.", record.name));
        }
    }
    Ok(())
}

fn installing(step: &str, done: f32) -> State {
    State::Installing {
        step: step.into(),
        done: done.clamp(0.0, 1.0),
    }
}

/// Port ve oyuncu sayısı bizden, gerisi kullanıcının dosyasından.
fn write_properties(folder: &Path, record: &Record, first: bool) -> Result<()> {
    let path = folder.join("server.properties");
    let old = files::read_or_empty(&path)?;
    let mut values = vec![
        ("server-port", record.port.to_string()),
        ("max-players", record.slots.to_string()),
    ];
    if first && old.is_empty() {
        values.push(("motd", record.name.clone()));
    }
    files::write_atomic(&path, files::set_properties(&old, &values).as_bytes())
}

/// "Köy SMP" → `koy-smp`; doluysa `koy-smp-2`.
fn free_id(name: &str, taken: impl Fn(&ServerId) -> bool) -> Result<ServerId> {
    let mut slug = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        let c = match c {
            'ç' => 'c',
            'ğ' => 'g',
            'ı' => 'i',
            'ö' => 'o',
            'ş' => 's',
            'ü' => 'u',
            '\u{307}' => continue, // "İ" küçülünce kalan nokta
            c if c.is_ascii_alphanumeric() => c,
            _ => '-',
        };
        if c != '-' || !(slug.is_empty() || slug.ends_with('-')) {
            slug.push(c);
        }
        if slug.len() == 32 {
            break;
        }
    }
    let slug = slug.trim_end_matches('-');
    // Windows bu adlarda klasör açamaz.
    let device = matches!(slug, "con" | "prn" | "aux" | "nul")
        || slug.len() == 4 && (slug.starts_with("com") || slug.starts_with("lpt"));
    let slug = match slug {
        "" => "sunucu".to_owned(),
        slug if device => format!("sunucu-{slug}"),
        slug => slug.to_owned(),
    };
    (1..1000)
        .map(|n| match n {
            1 => slug.clone(),
            n => format!("{slug}-{n}"),
        })
        .filter_map(|text| ServerId::parse(&text))
        .find(|id| !taken(id))
        .ok_or_else(|| "Bu ad için boş klasör bulunamadı.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_safe_and_unique() {
        let id = |name: &str| free_id(name, |_| false).unwrap().0;
        assert_eq!(id("Köy SMP"), "koy-smp");
        assert_eq!(id("İĞNE ../../etc"), "igne-etc");
        assert_eq!(id("日本"), "sunucu");
        assert_eq!(id("CON"), "sunucu-con");
        assert_eq!(id("--a--"), "a");
        assert!(id(&"uzun ad ".repeat(20)).len() <= 40);
        let second = free_id("Köy", |id| id.0 == "koy").unwrap();
        assert_eq!(second.0, "koy-2");
    }

    #[test]
    fn a_slow_first_look_does_not_delay_the_next() {
        let gap = |near, ms| look_gap(near, Duration::from_millis(ms)).as_millis();
        assert_eq!((gap(true, 0), gap(true, 100)), (900, 900));
        assert_eq!(gap(true, 400), 2000);
        assert_eq!((gap(true, 11_000), gap(false, 11_000)), (2900, 2900));
    }
}
