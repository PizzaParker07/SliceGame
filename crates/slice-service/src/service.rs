//! Sunucuların listesi, durumları ve arayüzden gelen isteklerin karşılığı.

use std::{
    collections::{BTreeMap, VecDeque},
    fs,
    net::{Ipv4Addr, TcpListener},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError, RwLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use serde::{Deserialize, Serialize};
use slice_proto::{
    Ask, Event, Game, Item, Line, LineKind, NewServer, Player, Reply, Server, ServerId, State,
};
use tokio::sync::{broadcast, mpsc, oneshot};

use crate::{
    Result, console,
    files::{self, now_ms},
    install::{Sources, Web},
    java,
    process::{self, Input, Running},
};

pub const JAR: &str = "server.jar";
const RECORD: &str = "slice.json";
const RUNNING: &str = "slice-calisan.json";
const HISTORY: usize = 2000;

pub struct Config {
    pub home: PathBuf,
    pub sources: Sources,
    /// Bilgisayarda kurulu Java da kullanılabilir.
    pub system_java: bool,
    /// `stop` komutundan sonra zorla kapatmadan önce beklenen süre.
    pub stop_after: Duration,
}

impl Config {
    pub fn new(home: PathBuf) -> Self {
        Self {
            home,
            sources: Sources::default(),
            system_java: true,
            stop_after: Duration::from_secs(90),
        }
    }
}

/// `servers/<id>/slice.json`
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Record {
    name: String,
    game: Game,
    /// Kullanıcının istediği sürüm; `None` en yeni kararlı.
    wanted: Option<String>,
    port: u16,
    slots: u32,
    memory_mb: u32,
    /// Kurulum bitince dolar.
    installed: Option<Installed>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Installed {
    version: String,
    build: u32,
    java: u32,
}

struct Data {
    record: Record,
    state: State,
    lines: VecDeque<Line>,
    players: Vec<Player>,
    /// Açılırken ya da çalışırken dolu.
    input: Option<mpsc::Sender<Input>>,
    /// Önceki servisten açık kalan süreç.
    orphan: Option<Running>,
    restart: bool,
}

pub struct Instance {
    pub id: ServerId,
    folder: PathBuf,
    data: Mutex<Data>,
    events: broadcast::Sender<Event>,
}

impl Instance {
    fn lock(&self) -> MutexGuard<'_, Data> {
        self.data.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn view(&self, data: &Data) -> Server {
        let record = &data.record;
        let version = (record.installed.as_ref().map(|i| &i.version)).or(record.wanted.as_ref());
        Server {
            id: self.id.clone(),
            name: record.name.clone(),
            game: record.game,
            version: version.map_or("Paper".into(), |v| format!("Paper {v}")),
            port: record.port,
            slots: record.slots,
            memory_mb: record.memory_mb,
            state: data.state.clone(),
        }
    }

    fn server(&self) -> Server {
        self.view(&self.lock())
    }

    /// Kilit altında yayınlar: olaylar durumların gerçek sırasıyla gider.
    fn set(&self, data: &mut Data, state: State) {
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
        if data.state == State::Starting {
            self.set(&mut data, State::Running { since_ms: now_ms() });
        }
    }

    fn eula_accepted(&self) -> bool {
        fs::read_to_string(self.folder.join("eula.txt")).is_ok_and(|text| {
            text.lines()
                .filter_map(|line| line.split_once('='))
                .any(|(k, v)| k.trim() == "eula" && v.trim().eq_ignore_ascii_case("true"))
        })
    }

    fn save(&self, record: &Record) -> Result<()> {
        let text = serde_json::to_vec_pretty(record).map_err(|e| e.to_string())?;
        files::write_atomic(&self.folder.join(RECORD), &text)
    }

    fn resting(&self) -> State {
        if self.eula_accepted() {
            State::Stopped
        } else {
            State::NeedsEula
        }
    }
}

struct Inner {
    config: Config,
    web: Web,
    servers: RwLock<BTreeMap<ServerId, Arc<Instance>>>,
    events: broadcast::Sender<Event>,
    /// Aynı Java iki kez indirilmesin.
    java: tokio::sync::Mutex<()>,
    closing: AtomicBool,
}

#[derive(Clone)]
pub struct Service(Arc<Inner>);

impl Service {
    /// Kayıtlı sunucuları yükler. Hiçbirini kendiliğinden başlatmaz.
    pub fn open(config: Config) -> Result<Self> {
        let root = config.home.join("servers");
        fs::create_dir_all(&root).map_err(|e| format!("{} açılamadı: {e}", root.display()))?;
        let (events, _) = broadcast::channel(4096);
        let mut servers = BTreeMap::new();
        let entries = fs::read_dir(&root).map_err(|e| format!("Sunucular okunamadı: {e}"))?;
        for entry in entries.flatten() {
            let Some(id) = entry.file_name().to_str().and_then(ServerId::parse) else {
                continue;
            };
            let folder = entry.path();
            let Ok(text) = fs::read(folder.join(RECORD)) else {
                continue;
            };
            match serde_json::from_slice(&text) {
                Ok(record) => {
                    let instance = load(id.clone(), folder, record, events.clone());
                    servers.insert(id, Arc::new(instance));
                }
                Err(e) => eprintln!("{} kaydı okunamadı, atlandı: {e}", id.0),
            }
        }
        Ok(Self(Arc::new(Inner {
            web: Web::new(config.sources.clone())?,
            config,
            servers: RwLock::new(servers),
            events,
            java: tokio::sync::Mutex::new(()),
            closing: AtomicBool::new(false),
        })))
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
                let data = instance.lock();
                [
                    Event::Server {
                        server: instance.view(&data),
                    },
                    Event::Players {
                        server: instance.id.clone(),
                        players: data.players.clone(),
                    },
                ]
            })
            .collect()
    }

    /// Sunucunun klasörü; yalnızca bilinen kimlik için.
    pub fn folder(&self, id: &ServerId) -> Option<PathBuf> {
        self.instance(id).ok().map(|i| i.folder.clone())
    }

    fn all(&self) -> Vec<Arc<Instance>> {
        let servers = self
            .0
            .servers
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        servers.values().cloned().collect()
    }

    fn instance(&self, id: &ServerId) -> Result<Arc<Instance>> {
        let servers = self
            .0
            .servers
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        (servers.get(id).cloned()).ok_or_else(|| "Böyle bir sunucu yok.".into())
    }

    pub async fn answer(&self, ask: Ask) -> Result<Reply> {
        match ask {
            Ask::Hello { .. } => Err("Zaten bağlısınız.".into()),
            Ask::Servers => Ok(Reply::Servers {
                servers: self.servers(),
            }),
            Ask::Create { server } => Ok(Reply::Created {
                server: self.create(server)?,
            }),
            Ask::AcceptEula { server } => self.accept_eula(&server),
            Ask::Start { server } => self.start(&self.instance(&server)?),
            Ask::Stop { server } => self.stop(&self.instance(&server)?, false),
            Ask::Restart { server } => self.restart(&self.instance(&server)?),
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

    fn create(&self, new: NewServer) -> Result<Server> {
        let name = new.name.trim();
        if new.game != Game::Minecraft {
            return Err("Şimdilik yalnızca Minecraft kurulabiliyor.".into());
        }
        if name.is_empty() || name.chars().count() > 60 || name.chars().any(char::is_control) {
            return Err("Sunucu adı 1 ile 60 karakter arasında olmalı.".into());
        }
        if new.port < 1024 {
            return Err("Port 1024 ile 65535 arasında olmalı.".into());
        }
        if !(1..=10_000).contains(&new.slots) {
            return Err("Oyuncu sayısı 1 ile 10000 arasında olmalı.".into());
        }
        let total = sysinfo::System::new().map_or(0, |mut system| {
            system.refresh_memory();
            system.total_memory() / (1024 * 1024)
        });
        if new.memory_mb < 512 {
            return Err("Bellek en az 512 MB olmalı.".into());
        }
        if total > 0 && u64::from(new.memory_mb) > total {
            return Err(format!("Bu bilgisayarda toplam {total} MB bellek var."));
        }

        let mut servers = self
            .0
            .servers
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(other) = servers.values().find(|i| i.lock().record.port == new.port) {
            let other = other.lock().record.name.clone();
            return Err(format!("{} portunu \"{other}\" kullanıyor.", new.port));
        }
        let root = self.0.config.home.join("servers");
        let id = free_id(name, |id| {
            servers.contains_key(id) || root.join(&id.0).exists()
        })?;
        let folder = root.join(&id.0);
        fs::create_dir(&folder).map_err(|e| format!("Sunucu klasörü açılamadı: {e}"))?;
        let record = Record {
            name: name.into(),
            game: new.game,
            wanted: new.version.filter(|v| !v.trim().is_empty()),
            port: new.port,
            slots: new.slots,
            memory_mb: new.memory_mb,
            installed: None,
        };
        let instance = Arc::new(Instance {
            id: id.clone(),
            folder,
            data: Mutex::new(Data::new(record.clone(), installing("Hazırlanıyor", 0.0))),
            events: self.0.events.clone(),
        });
        instance.save(&record)?;
        servers.insert(id, instance.clone());
        drop(servers);
        let server = instance.server();
        self.publish(Event::Server {
            server: server.clone(),
        });
        tokio::spawn(self.clone().install(instance));
        Ok(server)
    }

    async fn install(self, instance: Arc<Instance>) {
        let result = self.try_install(&instance).await;
        let mut data = instance.lock();
        let state = match result {
            Ok(()) => instance.resting(),
            Err(e) => State::Crashed {
                reason: format!("Kurulamadı: {e}"),
            },
        };
        instance.set(&mut data, state);
    }

    async fn try_install(&self, instance: &Instance) -> Result<()> {
        let web = &self.0.web;
        let mut shown = (String::new(), 0.0);
        let mut report = |step: &str, done: f32| {
            // Her parçada değil, yüzde değiştikçe haber ver.
            if shown.0 != step || done - shown.1 >= 0.01 {
                shown = (step.to_owned(), done);
                instance.set(&mut instance.lock(), installing(step, done));
            }
        };
        report("Paper sürümü aranıyor", 0.0);
        let wanted = instance.lock().record.wanted.clone();
        let paper = web.paper(wanted.as_deref()).await?;
        let major = web.java_for(&paper.version).await?;
        if !paper.stable {
            instance.say(
                LineKind::Warn,
                format!(
                    "Paper {} için kararlı yapı yok, deneme yapısı {} kuruluyor.",
                    paper.version, paper.build
                ),
            );
        }
        web.download(&paper.jar, &instance.folder.join(JAR), |part| {
            report("Paper indiriliyor", 0.05 + part * 0.45);
        })
        .await?;
        self.ensure_java(major, |part| report("Java indiriliyor", 0.5 + part * 0.45))
            .await?;
        report("Ayarlar yazılıyor", 0.98);
        let record = {
            let mut data = instance.lock();
            data.record.installed = Some(Installed {
                version: paper.version,
                build: paper.build,
                java: major,
            });
            data.record.clone()
        };
        write_properties(&instance.folder, &record, true)?;
        instance.save(&record)
    }

    async fn ensure_java(&self, major: u32, progress: impl FnMut(f32)) -> Result<PathBuf> {
        let config = &self.0.config;
        let _one = self.0.java.lock().await;
        if let Some(java) = java::find(&config.home, major, config.system_java).await {
            return Ok(java);
        }
        java::install(&self.0.web, &config.home, major, progress).await?;
        java::find(&config.home, major, false)
            .await
            .ok_or_else(|| format!("İndirilen Java {major} çalışmıyor."))
    }

    fn accept_eula(&self, id: &ServerId) -> Result<Reply> {
        let instance = self.instance(id)?;
        let mut data = instance.lock();
        if data.state != State::NeedsEula {
            return Err("Bu sunucu şu an EULA onayı beklemiyor.".into());
        }
        files::write_atomic(&instance.folder.join("eula.txt"), b"eula=true\n")?;
        instance.set(&mut data, State::Stopped);
        Ok(Reply::Done)
    }

    fn start(&self, instance: &Arc<Instance>) -> Result<Reply> {
        if self.0.closing.load(Ordering::SeqCst) {
            return Err("Servis kapanıyor.".into());
        }
        let mut data = instance.lock();
        match data.state {
            State::Stopped | State::Crashed { .. } | State::NeedsEula => {}
            State::Installing { .. } => return Err("Kurulum sürüyor.".into()),
            State::Stopping => return Err("Sunucu kapanıyor.".into()),
            State::Starting | State::Running { .. } => return Err("Sunucu zaten açık.".into()),
        }
        if data.record.installed.is_none() || !instance.folder.join(JAR).is_file() {
            // Yarım kalan kurulum baştan yapılır.
            instance.set(&mut data, installing("Hazırlanıyor", 0.0));
            tokio::spawn(self.clone().install(instance.clone()));
            return Ok(Reply::Done);
        }
        if !instance.eula_accepted() {
            if data.state != State::NeedsEula {
                instance.set(&mut data, State::NeedsEula);
            }
            return Err("Önce Minecraft EULA'sını onaylamanız gerekiyor.".into());
        }
        let (send, receive) = mpsc::channel(64);
        data.input = Some(send);
        data.restart = false;
        instance.set(&mut data, State::Starting);
        tokio::spawn(self.clone().run(instance.clone(), receive));
        Ok(Reply::Done)
    }

    async fn run(self, instance: Arc<Instance>, mut input: mpsc::Receiver<Input>) {
        let state = match self.launch(&instance).await {
            Ok(child) => {
                let marker = instance.folder.join(RUNNING);
                if let Some(running) = child.id().and_then(Running::of)
                    && let Ok(text) = serde_json::to_vec(&running)
                    && let Err(e) = files::write_atomic(&marker, &text)
                {
                    eprintln!("{e}");
                }
                let stop_after = self.0.config.stop_after;
                let state = process::supervise(&instance, child, &mut input, stop_after).await;
                let _ = fs::remove_file(marker);
                state
            }
            Err(reason) => State::Crashed { reason },
        };
        let again = {
            let mut data = instance.lock();
            data.input = None;
            instance.set(&mut data, state);
            std::mem::take(&mut data.restart)
        };
        if again && let Err(e) = self.start(&instance) {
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
            orphan.close(self.0.config.stop_after).await;
        }
        let major = record.installed.as_ref().map(|i| i.java);
        let major = major.ok_or("Sunucu kurulu değil.")?;
        let java = self.ensure_java(major, |_| {}).await?;
        TcpListener::bind((Ipv4Addr::UNSPECIFIED, record.port)).map_err(|_| {
            format!(
                "{} portu başka bir program tarafından kullanılıyor.",
                record.port
            )
        })?;
        write_properties(&instance.folder, &record, false)?;
        process::spawn(&java, &instance.folder, record.memory_mb)
    }

    fn stop(&self, instance: &Arc<Instance>, restart: bool) -> Result<Reply> {
        let mut data = instance.lock();
        match data.state {
            State::Starting | State::Running { .. } => {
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
                let (instance, patience) = (instance.clone(), self.0.config.stop_after);
                let service = self.clone();
                tokio::spawn(async move {
                    orphan.close(patience).await;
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
            State::Starting | State::Running { .. } | State::Stopping
        );
        if open {
            self.stop(instance, true)
        } else {
            self.start(instance)
        }
    }

    fn console(&self, id: &ServerId, line: &str) -> Result<Reply> {
        let line = console::command(line)?;
        self.input(id)?
            .try_send(Input::Console(line))
            .map_err(|_| "Sunucu komutları okumuyor.")?;
        Ok(Reply::Done)
    }

    fn input(&self, id: &ServerId) -> Result<mpsc::Sender<Input>> {
        let instance = self.instance(id)?;
        let input = instance.lock().input.clone();
        input.ok_or_else(|| "Sunucu kapalı.".into())
    }

    async fn inventory(&self, id: &ServerId, player: String) -> Result<Vec<Item>> {
        if !console::valid_name(&player) {
            return Err("Oyuncu adı geçersiz.".into());
        }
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

    /// Bütün sunucuları düzgünce kapatır ve bekler.
    pub async fn shutdown(&self) {
        self.0.closing.store(true, Ordering::SeqCst);
        loop {
            let mut open = false;
            for instance in self.all() {
                let state = instance.lock().state.clone();
                match state {
                    State::Starting | State::Running { .. } => {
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
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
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
            restart: false,
        }
    }
}

fn load(
    id: ServerId,
    folder: PathBuf,
    record: Record,
    events: broadcast::Sender<Event>,
) -> Instance {
    let installed = record.installed.is_some();
    let orphan = fs::read(folder.join(RUNNING))
        .ok()
        .and_then(|text| serde_json::from_slice::<Running>(&text).ok())
        .filter(|running| running.alive());
    let instance = Instance {
        id,
        folder,
        data: Mutex::new(Data::new(record, State::Stopped)),
        events,
    };
    let state = if orphan.is_some() {
        State::Crashed {
            reason: "Servis beklenmedik şekilde kapanmıştı, sunucu arkada hâlâ açık. \
                     Başlatınca eski süreç önce kapatılır."
                .into(),
        }
    } else if installed {
        instance.resting()
    } else {
        State::Crashed {
            reason: "Kurulum yarıda kaldı. Başlatınca yeniden denenir.".into(),
        }
    };
    {
        let mut data = instance.lock();
        data.state = state;
        data.orphan = orphan;
    }
    instance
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
    let old = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("server.properties okunamadı: {e}")),
    };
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
}
