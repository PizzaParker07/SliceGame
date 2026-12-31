//! Rust sunucusunun açılması, izlenmesi ve kapanması. Sayılar ve satırlar docs/rust.md'de.

use std::{
    collections::{HashMap, VecDeque},
    ffi::OsString,
    net::{Ipv4Addr, TcpListener, UdpSocket},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use slice_proto::{Event, Line, LineKind, State};
use tokio::{
    process::Command,
    sync::{mpsc, oneshot},
};

use crate::{
    Result,
    carbon::Launch,
    carbonwork, console, extra, facepunch,
    files::now_ms,
    flood::Skipped,
    process::{self, Input, Meter, Running},
    rcon::{self, Access, Link, Message, News},
    rustdeath, rustlive,
    rustmaps::data_folder,
    rustmapsource,
    rustplus::{self, Told},
    rustreport, rustset,
    rustthings::Things,
    rusttrack::{Tracker, What},
    service::{Config, Instance, Record, Service},
    steam,
    wine::Wine,
    wipe, wipeplan,
};

/// Oyunun verisi `server/<IDENTITY>/` altındadır.
pub const IDENTITY: &str = "dunya";
/// Bilinmeyen komuta hiç yanıt gelmez.
const NO_REPLY: Duration = Duration::from_secs(5);
/// Bu kadar yanıt satırından sonrası konsola konmaz; bütün varlıkların dökümü on binlerce satır.
const LONGEST: usize = 500;

struct Ports {
    game: u16,
    /// Steam'in sunucu listesi buradan sorar. Oyun portuyla aynı olamıyor.
    query: u16,
    rcon: u16,
}

impl Ports {
    fn choose(game: u16, taken: &[u16]) -> Result<Self> {
        UdpSocket::bind((Ipv4Addr::UNSPECIFIED, game)).map_err(|_| {
            format!("{game} portu (UDP) başka bir program tarafından kullanılıyor.")
        })?;
        let query = (game.saturating_add(1)..=game.saturating_add(100))
            .filter(|port| *port != game && !taken.contains(port))
            .find(|port| UdpSocket::bind((Ipv4Addr::UNSPECIFIED, *port)).is_ok())
            .ok_or("Sunucu listesi için boş port bulunamadı.")?;
        let rcon = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .and_then(|bound| bound.local_addr())
            .map_err(|e| format!("Boş port bulunamadı: {e}"))?;
        Ok(Self {
            game,
            query,
            rcon: rcon.port(),
        })
    }
}

/// Oyun bütün komut satırını kendisi böler ve `"` işaretini ayraç sayar: adın içindeki tırnak
/// başka ayarları değiştirebiliyor (gerçek sunucuda denendi).
pub fn quiet_name(name: &str) -> String {
    let name = name.replace('"', "'");
    let name = name
        .trim_start_matches(['+', '-', ' '])
        .trim_end_matches('\\');
    if name.is_empty() { "Rust" } else { name }.to_owned()
}

/// Sunucunun açılacağı klasör ve oyuna verinin yerini söyleyen kimlik.
///
/// Carbon'un Windows'taki kancası (`winhttp.dll`) oyunun yanında durur ve Carbon kapalıyken de
/// çalışma dizinini oyunun klasörüne çevirir; sunucular tek dünyayı paylaşır. Bu yüzden Windows
/// sunucusu hep orada açılır, verisinin yeri `server/` klasörüne göre söylenir. Oxide'ın kopyasında
/// (`own`) kanca yoktur; Oxide de eklentilerini çalışma dizininde arar.
fn place(folder: &Path, game: &Path, own: bool) -> Result<(PathBuf, String)> {
    if own || !steam::is_windows_game(game) {
        return Ok((folder.to_owned(), IDENTITY.into()));
    }
    let inside = (game.parent())
        .and_then(|home| folder.strip_prefix(home).ok())
        .and_then(Path::to_str)
        .ok_or("Sunucunun klasörü veri klasörünün dışında.")?
        .replace('\\', "/");
    Ok((game.to_owned(), format!("../../{inside}/server/{IDENTITY}")))
}

/// Oyuncusuz sunucunun açılırken tuttuğu bellek (MB); haritanın alanıyla artar. Ölçümler
/// docs/rust.md'de.
fn memory_for(size: u32) -> u64 {
    2250 + u64::from(size).pow(2) / 5000
}

fn arguments(
    record: &Record,
    ports: &Ports,
    password: &str,
    identity: String,
    local: bool,
    map: Option<String>,
) -> Vec<OsString> {
    let mut args: Vec<OsString> = ["-batchmode", "-nographics", "-logfile", "-"]
        .map(Into::into)
        .into();
    let mut set = |name: &str, value: String| {
        args.push(format!("+{name}").into());
        args.push(value.into());
    };
    if local {
        set("server.ip", "127.0.0.1".into());
    }
    set("server.port", ports.game.to_string());
    set("server.queryport", ports.query.to_string());
    set("rcon.ip", "127.0.0.1".into());
    set("rcon.port", ports.rcon.to_string());
    set("rcon.password", password.into());
    set("rcon.web", "1".into());
    match rustplus::wanted(record).filter(|_| !local) {
        Some(port) => {
            set("app.listenip", "0.0.0.0".into());
            set("app.port", port.to_string());
        }
        // "Hiç açma" demenin tek yolu; `-1` 1 numaralı portu açıyor.
        None => set("app.port", "1-".into()),
    }
    set("server.identity", identity);
    set("server.hostname", quiet_name(&record.name));
    set("server.maxplayers", record.slots.to_string());
    let extra = extra::names(&record.extra);
    if cfg!(target_os = "macos") && !extra.iter().any(|name| name == "fps.limit") {
        // Deneme sunucusu boşta dururken işlemciyi yormasın. Yalnız açılışta verilir, konsoldan
        // değiştirilirse sunucu açık kaldıkça öyle kalır.
        set("fps.limit", "30".into());
    }
    if let Some(url) = map {
        set("server.levelurl", url);
    } else {
        if let Some(seed) = &record.seed {
            set("server.seed", seed.clone());
        }
        if let Some(size) = record.world_size {
            set("server.worldsize", size.to_string());
        }
    }
    for (name, value) in rustset::values(&record.rust) {
        // Boş: kullanıcı sildi, oyunun varsayılanı kalsın.
        if !value.is_empty() {
            set(name, value);
        }
    }
    if let Some((at, every)) = wipeplan::next_world(record) {
        // Oyuncular oyunun kendi sayacında ve sunucu listesinde görsün.
        set(
            "wipetimer.wipeunixtimestampoverride",
            (at / 1000).to_string(),
        );
        if let Some(tag) = wipeplan::tag(every) {
            set("server.tags", tag.into());
        }
    }
    // Açık kalırsa haritayı Facepunch'a yüklemeye çalışır ve açılış dakikalarca durabilir.
    set("server.autouploadmap", "false".into());
    set("server.autouploadmapimages", "false".into());
    set("server.printreportstoconsole", "true".into());
    args.extend(extra::parts(&record.extra).into_iter().map(Into::into));
    args
}

/// `wine`: Mac'te Windows sunucusunu açan program.
fn spawn(
    place: &Path,
    game: &Path,
    args: &[OsString],
    carbon: Launch,
    wine: Option<&Wine>,
    door: Option<OsString>,
) -> Result<tokio::process::Child> {
    let program = steam::program(game);
    let (mut command, extra) = match wine {
        Some(wine) => {
            // Carbon'un argümanlarındaki yollar da Wine'ın gördüğü gibi olmalı.
            let seen = |arg: OsString| match Path::new(&arg).is_absolute() {
                true => wine.path(Path::new(&arg)),
                false => Ok(arg),
            };
            let extra: Result<Vec<_>> = carbon.args.into_iter().map(seen).collect();
            (wine.open(&program)?, extra?)
        }
        None => (Command::new(program), carbon.args),
    };
    command
        .args(args)
        .args(extra)
        .envs(carbon.env)
        .envs(door.map(|door| (rustlive::DOOR, door)))
        .current_dir(place)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(target_os = "linux")]
    if wine.is_none() {
        // Oyunun kendi `runds.sh` dosyasındaki gibi.
        let plugins = game.join("RustDedicated_Data/Plugins");
        let mut paths = vec![game.to_owned(), plugins.clone(), plugins.join("x86_64")];
        if let Some(old) = std::env::var_os("LD_LIBRARY_PATH").filter(|old| !old.is_empty()) {
            paths.extend(std::env::split_paths(&old));
        }
        let paths = std::env::join_paths(paths)
            .map_err(|_| "Veri klasörünün yolunda `:` olamaz.".to_owned())?;
        command.env("LD_LIBRARY_PATH", paths);
    }
    process::detach(&mut command);
    command
        .spawn()
        .map_err(|e| format!("Sunucu başlatılamadı: {e}"))
}

impl Service {
    pub(crate) async fn run_rust(
        &self,
        instance: &Arc<Instance>,
        input: &mut mpsc::Receiver<Input>,
    ) -> State {
        let (child, access) = match self.launch_rust(instance).await {
            Ok(launched) => launched,
            Err(reason) => return State::Crashed { reason },
        };
        let after = tokio::spawn(self.clone().after_rust_opens(instance.clone()));
        let end = supervise(instance, child, input, &access, self.config()).await;
        instance.agent.end();
        after.abort();
        instance.show_companion(None);
        instance.forget();
        self.rest_wine().await;
        if end.spoiled {
            steam::mark_spoiled(self.home());
        }
        end.state
    }

    async fn launch_rust(
        &self,
        instance: &Arc<Instance>,
    ) -> Result<(tokio::process::Child, Access)> {
        let orphan = instance.lock().orphan.take();
        if let Some(orphan) = orphan.filter(|orphan| orphan.alive()) {
            instance.say(LineKind::Warn, "Önceki süreç kapatılıyor.".into());
            self.close_orphan(instance, orphan).await;
        }
        // Yarıda kalmış sıfırlama; yarısı silinmiş dünyayla açılmasın.
        wipe::finish(instance)?;
        let record = instance.lock().record.clone();
        let game = steam::game_folder(self.home());
        steam::installed(self.home()).ok_or("Sunucu kurulu değil.")?;
        facepunch::link(instance.folder(), &game)?;
        let carbon = carbonwork::prepare(instance.folder(), &game)?;
        instance.forget_troubles();
        let (ports, access) = {
            // Birlikte açılan iki sunucu aynı portu seçmesin; oyun portlarını açılışın sonunda alıyor.
            static CHOOSING: Mutex<()> = Mutex::new(());
            let _one = CHOOSING.lock().unwrap_or_else(PoisonError::into_inner);
            let mut taken = Vec::new();
            for other in self.all().iter().filter(|other| other.id != instance.id) {
                taken.push(other.lock().record.port);
                taken.extend(Access::read(other.folder()).map(|access| access.query));
            }
            let ports = Ports::choose(record.port, &taken)?;
            let access = Access::renew(instance.folder(), ports.rcon, ports.query)?;
            (ports, access)
        };
        let (place, mut identity) = place(instance.folder(), &game, carbon.game.is_some())?;
        if record.map.is_some() && place != game {
            // Oyun haritayı programının yanına indirir; Oxide'da o, sunucunun kendi kopyasıdır.
            let program = carbon.game.as_ref().unwrap_or(&game);
            identity = rustmapsource::identity(&instance.id, instance.folder(), program)?;
        }
        let only_here = rustset::only_here(&record);
        let opened = rustset::Opened::of(&record);
        instance.show_companion(None);
        let before = instance.lock().opened.replace(opened.clone());
        if before.is_some_and(|before| before != opened) {
            // Bekleyen değişiklik bu açılışla geçerli oldu.
            rustset::tell(instance);
        }
        let local = only_here || self.config().local_only;
        let wine = self.wine();
        let map = (record.map.as_ref())
            .map(|map| rustmapsource::address(map, instance.folder(), wine.as_ref()))
            .transpose()?;
        let plus = opened.plus.filter(|_| !local);
        if let Some(port) = plus {
            TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)).map_err(|_| {
                format!("{port} portu (TCP, Rust+) başka bir program tarafından kullanılıyor.")
            })?;
        }
        let args = arguments(&record, &ports, &access.password, identity, local, map);
        let (game_port, query) = (ports.game, ports.query);
        let text = if only_here {
            format!(
                "Yalnız bu bilgisayardan girilebilir. Oyunda F1'e basıp şunu yazın: \
                 connect localhost:{game_port}"
            )
        } else {
            format!(
                "Oyuncular {game_port} (UDP) portundan girer. Sunucu listesinde görünmek için \
                 {query} (UDP) de açık olmalı."
            )
        };
        instance.say(LineKind::Info, text);
        if plus.is_none() {
            let text = "Rust+ telefon uygulaması kapalı. Oyuna etkisi yok, Ayarlar'dan açılır.";
            instance.say(LineKind::Info, text.into());
        }
        self.warn_about_memory(instance, record.world_size);
        let _one = self.0.wine.lock().await;
        if let Some(wine) = &wine {
            // Kurulumda hazırlandı; silinmiş ya da eskimişse burada tamamlanır.
            let mut show = |step: &str, _: f32| instance.show_step(step);
            wine.prepare(self.web(), &mut show).await?;
        }
        instance.show_step("Oyun dosyaları yükleniyor");
        // Oyun `HarmonyMods`'u programının yanında arar; Oxide'da o, sunucunun kendi kopyasıdır.
        let program = carbon.game.clone().unwrap_or(game);
        let door = instance.attach_rust(&program, wine.as_ref()).await;
        let child = spawn(&place, &program, &args, carbon, wine.as_ref(), door)?;
        // Kilit bırakılmadan: kapanan başka sunucu Wine'ı bunun altından kapatmasın.
        instance.remember(child.id());
        Ok((child, access))
    }

    /// Son Rust sunucusu da kapandıysa Wine'ın arkada kalan süreçlerini kapatır.
    async fn rest_wine(&self) {
        let Some(wine) = self.wine() else { return };
        let _one = self.0.wine.lock().await;
        let open = |instance: &Arc<Instance>| {
            let data = instance.lock();
            instance.game == slice_proto::Game::Rust
                && (instance.is_remembered() || data.orphan.is_some_and(Running::alive))
        };
        if !self.all().iter().any(open) {
            wine.rest().await;
        }
    }

    /// Sınır koymaz: takas alanıyla da açılabilir, ama yavaşlığın nedeni bilinsin.
    fn warn_about_memory(&self, instance: &Instance, size: Option<u32>) {
        let free = sysinfo::System::new().ok().map(|mut system| {
            system.refresh_memory();
            system.available_memory() >> 20
        });
        let Some(size) = size else { return };
        let needed = memory_for(size);
        if let Some(free) = free.filter(|free| *free > 0 && *free < needed) {
            let text = format!(
                "Boş bellek az: {free} MB. Rust sunucusu {size} metrelik haritada oyuncusuz yaklaşık \
                 {needed} MB tutar; yavaş açılabilir ya da kapanabilir."
            );
            instance.say(LineKind::Warn, text);
        }
    }

    /// Servis çökünce arkada kalan süreç. Rust, SIGTERM gelince dünyayı kaydetmeden çıkar; önce
    /// konsolundan `quit` denir.
    pub(crate) async fn close_orphan(&self, instance: &Instance, orphan: Running) {
        let patience = self.config().stop_after;
        if instance.game == slice_proto::Game::Rust {
            let end = Instant::now() + patience;
            rcon::quit(instance.folder(), patience / 2).await;
            while orphan.alive() && Instant::now() < end {
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
            if orphan.alive() {
                instance.say(LineKind::Warn, LOST.into());
            }
            orphan.close(Duration::from_secs(5).min(patience)).await;
            instance.forget();
            return self.rest_wine().await;
        }
        orphan.close(patience).await;
    }
}

const LOST: &str = "Sunucu kaydedip kapanmadı, zorla kapatılıyor. Son kayıttan sonrası \
                    kaybolmuş olabilir.";

struct End {
    state: State,
    /// Oyun dosyaları eksik: sonraki başlatmada onarılsın.
    spoiled: bool,
}

/// Kapanışın adımları.
enum Closing {
    /// `server.save` yazılacak ya da yazıldı.
    Saving {
        asked: bool,
    },
    Quitting,
}

struct Watch<'a> {
    instance: &'a Arc<Instance>,
    link: Option<Link>,
    /// Bağlantı kurulu: konsol satırları oradan, hata düzeyiyle gelir.
    linked: bool,
    /// Motor açıldı. Öncesindeki yüzlerce satır ayrıntıdır; açılamazsa sonuncular gösterilir.
    booted: bool,
    early: VecDeque<String>,
    ready: bool,
    /// Steam bağlantısı bu ana kadar kurulmazsa kurulamadı sayılır.
    steam_until: Option<Instant>,
    /// Ayarlar açılıştan sonra konsoldan da verildi; bazısı komut satırından alınmıyor.
    applied: bool,
    /// Kendi isteğiyle kapanıyor.
    left: bool,
    /// Kullanıcı konsoldan kapattı. Windows sürümü kapanışı ayrı satırla söylemiyor.
    asked: Option<Instant>,
    last: String,
    next: i64,
    /// Kullanıcının yanıtı beklenen komutları.
    typed: HashMap<i64, Typed>,
    /// Servisin yanıtını beklediği komutlar.
    asks: HashMap<i64, (Instant, oneshot::Sender<String>)>,
    /// Dünyanın yazılmasını bekleyenler.
    saves: Vec<oneshot::Sender<()>>,
    things: Things,
    tracker: Tracker,
    closing: Option<Closing>,
    /// Sunucunun kendi söylediği, kendiliğinden kapanmadığı ölümcül hata.
    fatal: Option<String>,
    spoiled: bool,
    errors: VecDeque<String>,
}

struct Typed {
    command: String,
    at: Instant,
    answered: bool,
    lines: usize,
}

const CHAT_ID: i64 = -1;
const SAVE_ID: i64 = 1;
const THINGS_ID: i64 = 3;
/// Yanıtına bakılmayanlar.
const SET_ID: i64 = 4;
const QUIT_ID: i64 = 2;
/// Düzenli sorular; her türden aynı anda tek soru olduğu için numaraları sabittir.
const ROUTINE: [(i64, What); 6] = [
    (10, What::Players),
    (11, What::Status),
    (12, What::Where),
    (13, What::Info),
    (14, What::Direct),
    (15, What::Monuments),
];
/// Ötekiler buradan başlar.
const FIRST: i64 = 1000;

async fn supervise(
    instance: &Arc<Instance>,
    mut child: tokio::process::Child,
    input: &mut mpsc::Receiver<Input>,
    access: &Access,
    config: &Config,
) -> End {
    let pid = child.id();
    let (send_line, mut lines) = mpsc::channel(1024);
    let skipped = Arc::new(Skipped::default());
    if let Some(out) = child.stdout.take() {
        tokio::spawn(process::read_lines(
            out,
            false,
            send_line.clone(),
            skipped.clone(),
        ));
    }
    if let Some(err) = child.stderr.take() {
        tokio::spawn(process::read_lines(
            err,
            true,
            send_line.clone(),
            skipped.clone(),
        ));
    }
    drop(send_line);
    let stop_after = config.stop_after;
    instance.show_steam(None);
    let mut watch = Watch {
        instance,
        link: None,
        linked: false,
        booted: false,
        early: VecDeque::new(),
        ready: false,
        steam_until: None,
        applied: false,
        left: false,
        asked: None,
        last: String::new(),
        next: FIRST,
        typed: HashMap::new(),
        asks: HashMap::new(),
        saves: Vec::new(),
        things: Things::default(),
        tracker: Tracker::default(),
        closing: None,
        fatal: None,
        spoiled: false,
        errors: VecDeque::new(),
    };
    let mut meter = pid.and_then(Meter::new);
    let mut tick = tokio::time::interval(Duration::from_millis(500));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut deadline: Option<Instant> = None;
    let mut killed = false;
    let mut warned: Option<Instant> = None;

    let status = loop {
        tokio::select! {
            status = child.wait() => break status,
            Some((raw, _)) = lines.recv() => {
                watch.line(&raw);
                if watch.link.is_none() && raw.contains("WebSocket RCON Started") {
                    watch.link = Some(Link::open(access));
                }
                if watch.fatal.is_some() && !killed {
                    killed = true;
                    let _ = child.start_kill();
                }
            }
            Some(news) = heard(&mut watch.link) => watch.news(news),
            Some(message) = input.recv() => match message {
                Input::Console(line) => watch.typed(line),
                Input::Ask { command, reply } => watch.pass(&command, reply),
                Input::Save { reply, .. } => watch.save(reply),
                Input::Things { reply } => {
                    watch.things.want(reply, Instant::now());
                    watch.look_around();
                }
                Input::Stop if deadline.is_none() => {
                    deadline = Some(Instant::now() + stop_after);
                    if watch.ready {
                        watch.closing = Some(Closing::Saving { asked: false });
                        watch.close();
                    } else if !pid.and_then(Running::of).is_some_and(Running::ask_to_end) {
                        // Açılırken komut dinlemez; kaydedilecek yeni bir şey de yoktur.
                        let _ = child.start_kill();
                    }
                }
                // Ötekiler Minecraft'ın; istekler buraya gelmeden geri çevrilir.
                _ => {}
            },
            _ = tick.tick() => {
                if warned.is_none_or(|at| at.elapsed() > process::FLOOD_NEWS)
                    && let Some((count, line)) = skipped.take()
                {
                    warned = Some(Instant::now());
                    let text = format!("Sunucu çok hızlı satır yazıyor, {count} satır atlandı. Örnek: {line}");
                    instance.say(LineKind::Warn, text);
                }
                watch.tick();
                if watch.ready && watch.steam_until.is_none() {
                    watch.steam_until = Some(Instant::now() + config.steam_after);
                }
                watch.wait_for_steam();
                watch.close();
                watch.routine();
                if let Some(meter) = &mut meter && let Some(mut stats) = meter.read(None) {
                    stats.fps = watch.tracker.fps;
                    instance.measured(stats);
                }
                if let Some(end) = deadline && !killed {
                    let left = end.saturating_duration_since(Instant::now());
                    // Kayıt bitmediyse bile son çeyrekte `quit` denir; o da kaydeder.
                    if left < stop_after / 4 && matches!(watch.closing, Some(Closing::Saving { .. })) {
                        watch.quit();
                    }
                    if left.is_zero() {
                        killed = true;
                        instance.say(LineKind::Warn, LOST.into());
                        let _ = child.start_kill();
                    }
                }
            }
        }
    };
    let _ = tokio::time::timeout(Duration::from_secs(2), async {
        while let Some((raw, _)) = lines.recv().await {
            watch.line(&raw);
        }
    })
    .await;
    instance.set_players(Vec::new());
    let status = status.ok();
    if deadline.is_none() {
        for line in std::mem::take(&mut watch.early) {
            instance.say(LineKind::Info, line);
        }
    }
    let state = if deadline.is_some() {
        State::Stopped
    } else if let Some(reason) = watch.fatal {
        State::Crashed { reason }
    } else if watch.left() || watch.ready && status.is_some_and(|status| status.success()) {
        // Konsoldan `quit` ya da `restart` yazılmış. Oyun kaydettikten sonra kendini SIGKILL ile
        // kapatıyor, çıkış koduna bakılmaz.
        State::Stopped
    } else {
        let mut reason = process::describe(status);
        if let Some(line) = watch.errors.back() {
            reason = format!("{reason} Son hata: {line}");
        }
        State::Crashed { reason }
    };
    End {
        state,
        spoiled: watch.spoiled,
    }
}

async fn heard(link: &mut Option<Link>) -> Option<News> {
    match link {
        Some(link) => link.news.recv().await,
        None => std::future::pending().await,
    }
}

/// Bu satırdan sonra ne yapılıyor? Oyun `[6.2s] Terrain Erosion` satırını o iş bitince yazar.
fn step_after(line: &str) -> Option<&'static str> {
    const STEPS: [(&str, &str); 8] = [
        ("Loading custom map", "Harita indiriliyor"),
        ("Generating procedural map", "Harita hazırlanıyor"),
        ("Terrain Erosion", "Önemli yerler kuruluyor"),
        ("Underwater Labs", "Kayalar yerleştiriliyor"),
        ("Processing World", "Dünya kuruluyor"),
        ("Cleaning Up", "Canlılar ve eşyalar yerleştiriliyor"),
        ("Spawning World", "Kayıtlı dünya yükleniyor"),
        ("SteamServer Initialized", "Steam'e bağlanılıyor"),
    ];
    let line = match line
        .strip_prefix('[')
        .and_then(|rest| rest.split_once("s] "))
    {
        Some((_, name)) => name,
        None => line,
    };
    (STEPS.iter())
        .find(|(name, _)| line.starts_with(name))
        .map(|(_, step)| *step)
}

/// Sunucunun yazıp da kendiliğinden kapanmadığı hatalar.
fn fatal(line: &str) -> Option<(String, bool)> {
    if let Some(rest) = line.strip_prefix("Couldn't create server on port ") {
        let port = rest.split(' ').next().unwrap_or("");
        return Some((
            format!("{port} portu (UDP) açılamadı, başka bir program kullanıyor olabilir."),
            false,
        ));
    }
    // Oyun bunun ardından yalnızca `NullReferenceException` yazıp kapanıyor.
    if let Some(rest) = line.strip_prefix("Couldn't initialize Steam Server (InitGameServer(") {
        let port = rest.split(',').nth(2).unwrap_or("");
        return Some((
            format!(
                "Steam başlatılamadı. {port} portunu (UDP) başka bir program kullanıyor olabilir."
            ),
            false,
        ));
    }
    // Hazır harita. Oyun bunlardan sonra boş dünyayla açılmaya çalışıp asılı kalabiliyor.
    if let Some(rest) = line.strip_prefix("Couldn't Download Level: ") {
        let why = rest
            .rsplit_once('(')
            .map_or(rest, |(_, why)| why.trim_end_matches(')'));
        return Some((
            format!("Harita indirilemedi ({why}). Adresin hâlâ açıldığını denetleyin."),
            false,
        ));
    }
    if line.starts_with("World File Outdated: ") {
        let text = "Bu harita oyunun şimdiki sürümüyle açılmıyor. Haritayı yapandan yeni sürümünü \
                    alın ya da Ayarlar'dan başka bir harita seçin.";
        return Some((text.to_owned(), false));
    }
    if line.starts_with("Could not find file ") && line.ends_with(".map\"") {
        return Some(("Oyun haritanın dosyasını bulamadı.".to_owned(), false));
    }
    // Oyunun Mono'su Intel kodunu işlemcinin adres sınırına sığdıramadı. Rosetta'da görülmüş.
    if line.contains("Assertion at ") && line.contains("x86-codegen.h") {
        let text = "Oyunun içindeki Mono çöktü (x86-codegen.h). Bu hata Intel programlarını \
                    çeviren bilgisayarlarda (Rosetta) görülüyor; ayarlarınızdan ya da \
                    eklentilerinizden değil.";
        return Some((text.to_owned(), false));
    }
    line.starts_with("Couldn't load root AssetBundle").then(|| {
        let text = "Oyun dosyaları eksik ya da bozuk. Başlatınca önce onarılır.";
        (text.to_owned(), true)
    })
}

impl Watch<'_> {
    /// Sürecin kendi çıktısı. Bağlantı kurulunca konsola oradan gelenler konur, burası yalnızca
    /// durumu izler.
    fn line(&mut self, raw: &str) {
        let Some(line) = shown(raw).next() else {
            return;
        };
        if let Some((reason, spoiled)) = fatal(&line) {
            self.fatal = Some(reason);
            self.spoiled = spoiled;
        }
        if line.starts_with("Couldn't load ") && line.ends_with("file doesn't exist") {
            self.started_over();
        }
        if let Some(death) = rustdeath::read(&line, now_ms()) {
            self.death(death);
        }
        self.hear_steam(&line);
        self.last.clone_from(&line);
        let failed = line.contains("Exception") && !line.starts_with(' ');
        if failed {
            self.note(&line);
        }
        if !self.ready
            && let Some(step) = step_after(&line)
        {
            self.instance.show_step(step);
        }
        match line.as_str() {
            "Server startup complete" => {
                self.ready = true;
                self.instance.became_ready();
            }
            line if line.ends_with("Server Shutting Down (quit)") => self.left = true,
            line if line.starts_with("WebSocket RCON Started") => {
                self.booted = true;
                self.early.clear();
                return;
            }
            _ => {}
        }
        // Eklentilerin çoğu, bağlantı kurulmadan önce derlenir.
        if !self.linked {
            self.instance.hear_plugins(&line);
        }
        if !self.booted {
            self.early.push_back(line);
            if self.early.len() > 15 {
                self.early.pop_front();
            }
        } else if !self.linked {
            let kind = if failed {
                LineKind::Error
            } else {
                LineKind::Info
            };
            self.tell(kind, line);
        }
    }

    /// Oyunun satırını konsola koyar; Rust+'ınkileri anlaşılır hâliyle.
    fn tell(&self, kind: LineKind, line: String) {
        let port = self.instance.lock().opened.as_ref().and_then(|o| o.plus);
        match rustplus::read(&line, port) {
            Some(Told::Nothing) => {}
            Some(Told::Instead(text)) => {
                self.instance.show_companion(Some(false));
                self.instance.say(LineKind::Warn, text);
            }
            None => self.instance.say(kind, line),
        }
    }

    /// Satır hem süreçten hem konsol bağlantısından gelir; biri atlansa da öteki yeter.
    /// `Connection Failure` oyunun yeniden denemesidir, tek başına kopma sayılmaz.
    fn hear_steam(&self, line: &str) {
        if line == "SteamServer Connected" {
            self.instance.show_steam(Some(true));
        } else if line.starts_with("SteamServer Disconnected (") {
            self.instance.show_steam(Some(false));
        }
    }

    fn wait_for_steam(&self) {
        let late = self.steam_until.is_some_and(|end| Instant::now() > end);
        if late && self.instance.lock().steam.is_none() {
            self.instance.show_steam(Some(false));
        }
    }

    /// Kayıt yok, dünya baştan kuruluyor. Eskisi duruyorsa nedeni güncellemedir: kayıt biçiminin
    /// numarası değişince oyun öncekini açmıyor (2636'dan 2638'e geçerken görüldü).
    fn started_over(&self) {
        let folder = data_folder(self.instance.folder());
        let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
        let old = entries.filter(|e| e.path().extension().is_some_and(|end| end == "sav"));
        if old.count() > 0 {
            let text = "Bu dünyanın kaydı oyunun şimdiki sürümüyle açılamıyor, sunucu yeni bir \
                        dünya kuruyor. Eski dünya güncellemeden önceki yedekte duruyor.";
            self.instance.say(LineKind::Warn, text.into());
        }
    }

    fn note(&mut self, line: &str) {
        self.errors.push_back(line.to_owned());
        if self.errors.len() > 20 {
            self.errors.pop_front();
        }
    }

    fn news(&mut self, news: News) {
        match news {
            News::Open => {
                self.linked = true;
                self.close();
            }
            News::Closed => {
                self.linked = false;
                self.tracker.cut();
                self.asks.clear();
                self.saves.clear();
                self.things.cut();
                if let Some(Closing::Saving { asked }) = &mut self.closing {
                    *asked = false;
                }
            }
            News::Message(message) => self.message(message),
        }
    }

    fn message(&mut self, message: Message) {
        if message.kind == "Report" {
            return self.report(rustreport::from_message(&message.text, now_ms()));
        }
        match message.identifier {
            0 => {
                if let Some(report) = rustreport::from_line(message.text.trim_end(), now_ms()) {
                    self.report(report);
                }
                let kind = match message.kind.as_str() {
                    "Error" | "Exception" | "Assert" => LineKind::Error,
                    "Warning" => LineKind::Warn,
                    _ => LineKind::Info,
                };
                for line in shown(&message.text) {
                    self.hear_steam(&line);
                    self.instance.hear_plugins(&line);
                    self.tell(kind, line);
                }
            }
            SAVE_ID => {
                if message.text.starts_with("Saving complete") {
                    for save in self.saves.drain(..) {
                        let _ = save.send(());
                    }
                    if matches!(self.closing, Some(Closing::Saving { .. })) {
                        self.quit();
                    }
                }
            }
            CHAT_ID if message.kind == "Chat" => {
                if let Some(line) = chat(&message.text) {
                    self.instance.push(line);
                }
            }
            THINGS_ID => {
                self.things.answer(&message.text, Instant::now());
                self.look_around();
            }
            id if id >= FIRST => match self.asks.remove(&id) {
                Some((_, reply)) => {
                    let _ = reply.send(message.text);
                }
                None => self.reply(id, &message.text),
            },
            id => {
                if let Some((_, what)) = ROUTINE.iter().find(|(own, _)| *own == id) {
                    self.tracker.answer(*what, &message.text, now_ms());
                    self.publish();
                }
            }
        }
    }

    fn publish(&mut self) {
        if let Some(players) = self.tracker.take_changed() {
            self.instance.set_players(players);
        }
        if let Some(count) = self.tracker.entity_count {
            self.things.entities = count;
        }
        if let Some(places) = self.tracker.places.take()
            && let Err(e) = facepunch::keep_places(self.instance.folder(), places)
        {
            eprintln!("{}: {e}", self.instance.id.0);
        }
        if let Some(version) = self.tracker.version.clone() {
            self.instance.learn_version(&version);
        }
    }

    /// Düzenli sorular; kapanırken sorulmaz.
    fn routine(&mut self) {
        if !self.ready || !self.linked || self.closing.is_some() {
            return;
        }
        let Some(link) = &self.link else { return };
        if !std::mem::replace(&mut self.applied, true) {
            let settings = self.instance.lock().record.rust.clone();
            for (name, value) in rustset::values(&settings) {
                link.ask(SET_ID, &format!("{name} \"{value}\""));
            }
        }
        self.tracker.slow_info = self.instance.slow_pace();
        self.tracker.follow(&self.instance.agent, Instant::now());
        for what in (self.tracker).questions(Instant::now(), self.instance.watched()) {
            if let Some((id, _)) = ROUTINE.iter().find(|(_, own)| *own == what) {
                link.ask(*id, what.command());
            }
        }
        self.look_around();
    }

    /// Biri haritaya bakıyorsa sıradaki araç sorusu.
    fn look_around(&mut self) {
        if self.ready
            && self.linked
            && self.closing.is_none()
            && let Some(link) = &self.link
            && let Some(command) = self.things.question(Instant::now())
        {
            link.ask(THINGS_ID, command);
        }
    }

    /// Dünyayı yazdırır. İletilemezse `reply` düşer.
    fn save(&mut self, reply: oneshot::Sender<()>) {
        let open = self.ready && self.linked && self.closing.is_none();
        if open && (self.link.as_ref()).is_some_and(|link| link.ask(SAVE_ID, "server.save")) {
            self.saves.push(reply);
        }
    }

    /// Servisin komutu. İletilemezse `reply` düşer.
    fn pass(&mut self, command: &str, reply: oneshot::Sender<String>) {
        let id = self.next;
        self.next += 1;
        let open = self.ready && self.linked;
        if open && self.link.as_ref().is_some_and(|link| link.ask(id, command)) {
            self.asks.insert(id, (Instant::now(), reply));
        }
    }

    fn death(&self, death: slice_proto::Death) {
        if let Err(e) = rustdeath::keep(self.instance.folder(), death.clone()) {
            eprintln!("{}: {e}", self.instance.id.0);
        }
        self.instance.send(Event::Death {
            server: self.instance.id.clone(),
            death,
        });
    }

    fn report(&self, report: slice_proto::Report) {
        match rustreport::keep(self.instance.folder(), report) {
            Ok(report) => self.instance.send(Event::Report {
                server: self.instance.id.clone(),
                report,
            }),
            Err(e) => eprintln!("{}: {e}", self.instance.id.0),
        }
    }

    /// Çökmedi, istenerek kapandı.
    fn left(&self) -> bool {
        const CLOSING: Duration = Duration::from_secs(120);
        self.left
            || self.asked.is_some_and(|at| at.elapsed() < CLOSING)
            // Kapanırken yazdığı son satır; oyun içinden kapatılınca da budur.
            || self.ready && self.last == "Config Saved"
    }

    fn typed(&mut self, command: String) {
        let word = command.split(' ').next().unwrap_or("");
        if matches!(word, "quit" | "global.quit" | "restart" | "global.restart") {
            self.asked = Some(Instant::now());
        }
        self.instance.say(LineKind::Command, command.clone());
        let warn = |text: &str| self.instance.say(LineKind::Warn, text.into());
        if !self.ready {
            return warn("Sunucu açılırken komut dinlemiyor. Açılınca yeniden yazın.");
        }
        let id = self.next;
        self.next += 1;
        let sent = self.linked && self.link.as_ref().is_some_and(|l| l.ask(id, &command));
        if !sent {
            return warn("Sunucunun konsoluna ulaşılamadı, komut iletilemedi.");
        }
        self.typed.insert(
            id,
            Typed {
                command,
                at: Instant::now(),
                answered: false,
                lines: 0,
            },
        );
    }

    fn reply(&mut self, id: i64, text: &str) {
        let Some(typed) = self.typed.get_mut(&id) else {
            return;
        };
        // Geç ya da parça parça gelebilir, son iletiden sonra da biraz beklenir.
        (typed.answered, typed.at) = (true, Instant::now());
        for line in shown(text) {
            // `c.reload` gibi komutlarda eklentinin satırları konsola değil yanıta gelir.
            self.instance.hear_plugins(&line);
            typed.lines += 1;
            if typed.lines <= LONGEST {
                self.instance.say(LineKind::Info, line);
            } else if typed.lines == LONGEST + 1 {
                let text = format!("Yanıt çok uzun, ilk {LONGEST} satırı gösterildi.");
                self.instance.say(LineKind::Warn, text);
            }
        }
    }

    fn tick(&mut self) {
        let instance = self.instance;
        self.asks.retain(|_, (at, _)| at.elapsed() < NO_REPLY);
        self.typed.retain(|_, typed| {
            let waits = typed.at.elapsed() < NO_REPLY;
            if !waits && !typed.answered {
                let text = format!(
                    "\"{}\" yanıtsız kaldı. Böyle bir komut olmayabilir.",
                    typed.command
                );
                instance.say(LineKind::Warn, text);
            }
            waits
        });
    }

    /// Kapanış istendiyse ve bağlantı varsa sıradaki adımı atar.
    fn close(&mut self) {
        if self.linked
            && let Some(Closing::Saving { asked }) = &mut self.closing
            && !*asked
        {
            *asked = (self.link.as_ref()).is_some_and(|link| link.ask(SAVE_ID, "server.save"));
        }
    }

    fn quit(&mut self) {
        if let Some(link) = self.link.as_ref().filter(|_| self.linked)
            && link.ask(QUIT_ID, "quit")
        {
            self.closing = Some(Closing::Quitting);
        }
    }
}

/// Sohbet iletisi. `UserId` 0 sunucunun kendisidir (`say`); kanal 1 takım sohbetidir.
fn chat(text: &str) -> Option<Line> {
    let said: serde_json::Value = serde_json::from_str(text).ok()?;
    let words = console::clean(said["Message"].as_str()?);
    let server = said["UserId"].as_str() == Some("0");
    let who = said["Username"].as_str().filter(|_| !server);
    Some(Line {
        at_ms: now_ms(),
        kind: LineKind::Chat,
        who: who.map(console::clean),
        text: match said["Channel"].as_i64() {
            Some(1) => format!("(takım) {words}"),
            _ => words,
        },
    })
}

/// Konsola konacak satırlar.
fn shown(text: &str) -> impl Iterator<Item = String> {
    (text.lines())
        .map(|line| {
            let line = console::clean(line).replace('\t', "    ");
            line.trim_end().to_owned()
        })
        .filter(|line| !line.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_cannot_smuggle_settings() {
        for (name, clean) in [
            ("Köy", "Köy"),
            (
                "Köy \"Ağa\" +server.maxplayers 77",
                "Köy 'Ağa' +server.maxplayers 77",
            ),
            ("+rcon.ip", "rcon.ip"),
            ("son\\", "son"),
            ("--", "Rust"),
        ] {
            assert_eq!(quiet_name(name), clean);
        }
    }

    #[test]
    fn chat_is_told_apart() {
        let real = include_str!("../tests/veri-rust/kendiliginden.jsonl");
        let message: Message = serde_json::from_str(real).unwrap();
        let line = chat(&message.text).unwrap();
        assert_eq!((line.kind, line.who), (LineKind::Chat, None));
        assert_eq!(line.text, "Merhaba dünya");
        let team = r#"{"Channel":1,"Message":"gel","UserId":"76561198000000001","Username":"Ali"}"#;
        let line = chat(team).unwrap();
        assert_eq!(line.who.as_deref(), Some("Ali"));
        assert_eq!(line.text, "(takım) gel");
        assert_eq!(chat("bozuk"), None);
    }

    #[test]
    fn ports_do_not_collide() {
        let held = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).unwrap();
        let busy = held.local_addr().unwrap().port();
        assert!(Ports::choose(busy, &[]).is_err());
        let game = busy.wrapping_sub(200).max(2000);
        if let Ok(ports) = Ports::choose(game, &[game + 1]) {
            assert!(ports.query > game + 1);
        }
    }

    #[test]
    fn a_windows_server_keeps_its_own_world() {
        let home = std::env::temp_dir().join(format!("slice-yer-{}", std::process::id()));
        let (game, folder) = (home.join("rust"), home.join("servers").join("köy smp"));
        std::fs::create_dir_all(&game).unwrap();
        std::fs::write(game.join("RustDedicated.exe"), "").unwrap();
        let found = place(&folder, &game, false);
        let outside = place(Path::new("/baska/yer"), &game, false);
        std::fs::remove_dir_all(&home).unwrap();
        let identity = "../../servers/köy smp/server/dunya".to_owned();
        assert_eq!(found, Ok((game, identity)));
        assert!(outside.is_err());
    }

    #[test]
    fn memory_follows_what_was_measured() {
        for (size, seen) in [(1000, 2456), (1500, 2600), (3000, 3909), (4500, 6251)] {
            assert!(memory_for(size).abs_diff(seen) < 200, "{size}");
        }
    }

    #[test]
    fn hanging_errors_are_recognised() {
        let (text, spoiled) =
            fatal("Couldn't create server on port 28215 (Startup Error)").unwrap();
        assert!(text.contains("28215") && !spoiled);
        assert!(
            fatal("Couldn't load root AssetBundle - /x/Bundles/Bundles")
                .unwrap()
                .1
        );
        let steam = "Couldn't initialize Steam Server (InitGameServer(2130706433,28415,28416,3,\
                     \"2638\") returned false - error: InitGameServer failed)";
        assert!(fatal(steam).unwrap().0.contains("28416 portunu"));
        let mono = "* Assertion at ../mono/arch/x86/x86-codegen.h:410, condition \
                    `offset == (gint32)offset' not met";
        let (text, spoiled) = fatal(mono).unwrap();
        assert!(text.contains("Rosetta") && !spoiled);
        assert_eq!(fatal("Server startup complete"), None);
    }
}
