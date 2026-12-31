//! Servisle bağlantı. Ağ işleri kendi iş parçacıklarında döner, arayüz hiç beklemez.

use std::{
    env, fs,
    io::{ErrorKind, Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpStream},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, Sender, TryRecvError, channel},
    },
    thread,
    time::{Duration, Instant},
};

use gpui::SharedString;
use image::{RgbaImage, imageops};
use slice_proto::{
    Ask, PROTOCOL, ServerId, Tile, ToClient, ToService, World, icons::Icons, solid::Piece,
};
use tungstenite::{Message, WebSocket};

use crate::{
    art::{Picture, crisp, picture},
    harms::Shot,
    tiles::CLOSE,
};

/// Bulanık kopya için küçültülmüş karonun kenarı.
pub const SMALL: u32 = 32;

pub struct Drawn {
    pub picture: Picture,
    pub small: RgbaImage,
}

pub struct TileAsk {
    pub server: ServerId,
    pub world: World,
    pub tile: Tile,
    pub layer: Layer,
}

/// Haritanın üst üste duran katmanları.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    /// Dünyanın kendisi.
    Real,
    /// Tohumdan hesaplanan, en altta.
    Seed,
    /// Rust'ta inşaat yapılamayan yerler, en üstte.
    Ban,
}

/// Resim indiren iş parçacıklarının işi.
enum Want {
    Tile(TileAsk),
    Shot(ServerId, String),
    /// Rust sunucusunun logosu (`true`) ya da kapak resmi.
    LookPicture(ServerId, bool),
    Icon(String),
    Item(ServerId, SharedString),
    /// Sunucunun bütün eşya simgeleri.
    Icons(ServerId),
    Face(SharedString),
    /// Oyuncunun 3B gövdesi için bütün görünümü.
    Skin(SharedString),
    Harm(ServerId, Shot),
    /// Son alan: 128 blokluk kaba, uzak parça mı?
    Solid(ServerId, World, (i32, i32), bool),
    /// Rust: 3B zemine serilecek karo.
    Drape(ServerId, (i32, i32)),
    Atlas(ServerId),
    /// Haritaya yakından bakılıyor.
    Look(ServerId),
}

/// 64×64 görünüm; `true`: kollar ince.
pub type Skin = (Arc<RgbaImage>, bool);

pub enum News {
    Online,
    /// Eski sürümün servisi çalışıyor ve sunucusu açık.
    OldVersion,
    Offline(String),
    Message(Box<ToClient>),
    /// `Ok(None)`: karo yok. `Err`: alınamadı, sonra yeniden istenmeli.
    Tile(TileAsk, Result<Option<Drawn>, ()>),
    /// Yedeğin resmi.
    Shot(ServerId, String, Option<Picture>),
    LookPicture(ServerId, bool, Option<Picture>),
    /// Eklentinin simgesi.
    Icon(String, Option<Picture>),
    /// Eşyanın simgesi.
    Item(ServerId, SharedString, Option<Picture>),
    /// Bütün simgeler. `Ok(None)`: bu sunucunun simgesi yok. `Err`: hazırlanıyor.
    Icons(ServerId, Result<Option<Icons>, ()>),
    /// Oyuncunun kendi yüzü. `None`: hesabı yok ya da şu an alınamadı.
    Face(SharedString, Option<Picture>),
    /// Görünüm ve kolların ince olup olmadığı. `None`: yüzdeki gibi.
    Skin(SharedString, Option<Skin>),
    /// Zararın resmi.
    Harm(ServerId, Shot, Option<Picture>),
    /// 3B parça. `Ok(None)`: orada dünya yok.
    Solid(ServerId, World, (i32, i32), bool, Result<Option<Piece>, ()>),
    /// `Ok(None)`: orada karo yok.
    Drape(ServerId, (i32, i32), Result<Option<RgbaImage>, ()>),
    Atlas(ServerId, Option<RgbaImage>),
}

pub struct Link {
    asks: Sender<ToService>,
    wants: Sender<Want>,
    /// Simgelerin kendi kuyruğu: haritanın karoları ve 3B parçaları onları bekletmesin.
    small: Sender<Want>,
    pub news: Receiver<News>,
    last: u64,
    takeover: Arc<AtomicBool>,
    looked: Option<(ServerId, Instant)>,
}

#[derive(Clone)]
struct Door {
    port: u16,
    token: String,
    /// Bizimle aynı paketten mi? `false`: eski ya da başka bir sürüm çalışıyor.
    ours: bool,
    /// Konuştuğu dil bizimkiyle aynı mı?
    fluent: bool,
}

impl Link {
    pub fn open() -> Self {
        let (asks, asked) = channel();
        let (wants, wanted) = channel::<Want>();
        let (small, few) = channel::<Want>();
        let (tell, news) = channel();
        let door = Arc::new(Mutex::new(None::<Door>));
        let (wanted, few) = (Arc::new(Mutex::new(wanted)), Arc::new(Mutex::new(few)));
        let takeover = Arc::new(AtomicBool::new(false));
        let old = takeover.clone();
        for queue in [&wanted, &wanted, &wanted, &few, &few] {
            let (door, wanted, tell) = (door.clone(), queue.clone(), tell.clone());
            thread::spawn(move || {
                loop {
                    let next = wanted.lock().map(|w| w.recv());
                    let Ok(Ok(want)) = next else { return };
                    let door = door.lock().ok().and_then(|d| d.clone()).ok_or(());
                    let news = match want {
                        Want::Tile(ask) => {
                            let got = door.and_then(|door| tile(&door, &ask));
                            News::Tile(ask, got)
                        }
                        Want::Item(server, name) => {
                            let path = format!("/v1/servers/{}/items/{name}.png", server.0);
                            let got = door.and_then(|door| fetch(&door, &path));
                            News::Item(server, name, got.ok().flatten().map(picture))
                        }
                        Want::Icons(server) => {
                            let got = door.and_then(|door| {
                                let path = format!("/v1/servers/{}/icons.bin", server.0);
                                let bytes = download(&door, &path)?;
                                bytes.map(|b| Icons::read(b).ok_or(())).transpose()
                            });
                            News::Icons(server, got)
                        }
                        Want::Face(name) => {
                            let path = format!("/v1/faces/{name}.png");
                            let got = door.and_then(|door| fetch(&door, &path));
                            // 8×8 piksel; büyürken keskin kalsın.
                            let sharp = |small: RgbaImage| crisp(&small, 16);
                            News::Face(name, got.ok().flatten().map(sharp))
                        }
                        Want::Skin(name) => {
                            let got = door.and_then(|door| skin(&door, &name));
                            News::Skin(name, got.ok().flatten())
                        }
                        Want::Harm(server, shot) => {
                            let step = shot.1.map_or("now".into(), |s| s.to_string());
                            let path =
                                format!("/v1/servers/{}/harms/{}/{step}.png", server.0, shot.0);
                            let got = door.and_then(|door| fetch(&door, &path));
                            News::Harm(server, shot, got.ok().flatten().map(picture))
                        }
                        Want::Solid(server, world, at, far) => {
                            let got = door.and_then(|door| {
                                let (name, (x, z)) = (world_name(world), at);
                                let path = format!(
                                    "/v1/servers/{}/worlds/{name}/{}/{x}/{z}.bin",
                                    server.0,
                                    if far { "far" } else { "solid" }
                                );
                                let bytes = download(&door, &path)?;
                                bytes.map(|b| Piece::read(&b).ok_or(())).transpose()
                            });
                            News::Solid(server, world, at, far, got)
                        }
                        Want::Drape(server, at) => {
                            let got = door.and_then(|door| {
                                let path = format!(
                                    "/v1/servers/{}/worlds/overworld/ground/{}/{}.png",
                                    server.0, at.0, at.1
                                );
                                fetch(&door, &path)
                            });
                            News::Drape(server, at, got)
                        }
                        Want::Atlas(server) => {
                            let path = format!("/v1/servers/{}/atlas.png", server.0);
                            let got = door.and_then(|door| fetch(&door, &path));
                            News::Atlas(server, got.ok().flatten())
                        }
                        Want::Look(server) => {
                            if let Ok(door) = door {
                                // Yanıtı boştur; eski servis bu yolu bilmez.
                                let _ = download(&door, &format!("/v1/servers/{}/look", server.0));
                            }
                            continue;
                        }
                        Want::Icon(project) => {
                            let path = format!("/v1/plugins/{project}.png");
                            let got = door.and_then(|door| fetch(&door, &path));
                            News::Icon(project, got.ok().flatten().map(picture))
                        }
                        Want::LookPicture(server, logo) => {
                            let file = if logo { "logo" } else { "banner" };
                            let path = format!("/v1/servers/{}/{file}.png", server.0);
                            let got = door.and_then(|door| fetch(&door, &path));
                            News::LookPicture(server, logo, got.ok().flatten().map(picture))
                        }
                        Want::Shot(server, backup) => {
                            let path = format!("/v1/servers/{}/backups/{backup}.png", server.0);
                            let got = door.and_then(|door| fetch(&door, &path));
                            News::Shot(server, backup, got.ok().flatten().map(picture))
                        }
                    };
                    if tell.send(news).is_err() {
                        return;
                    }
                }
            });
        }
        thread::spawn(move || {
            let mut launched = None;
            loop {
                let end = talk(&asked, &tell, &door, &mut launched, &old);
                let Err(why) = end else { return };
                if tell.send(News::Offline(why)).is_err() {
                    return;
                }
                thread::sleep(Duration::from_secs(1));
            }
        });
        Self {
            asks,
            wants,
            small,
            news,
            last: 0,
            takeover,
            looked: None,
        }
    }

    /// Yanıtta geri gelecek numarayı döner.
    pub fn ask(&mut self, ask: Ask) -> u64 {
        self.last += 1;
        let _ = self.asks.send(ToService { id: self.last, ask });
        self.last
    }

    pub fn tile(&self, ask: TileAsk) {
        let _ = self.wants.send(Want::Tile(ask));
    }

    pub fn item(&self, server: ServerId, name: SharedString) {
        let _ = self.small.send(Want::Item(server, name));
    }

    pub fn icons(&self, server: ServerId) {
        let _ = self.small.send(Want::Icons(server));
    }

    pub fn harm(&self, server: ServerId, shot: Shot) {
        let _ = self.wants.send(Want::Harm(server, shot));
    }

    pub fn face(&self, name: SharedString) {
        let _ = self.small.send(Want::Face(name));
    }

    pub fn skin(&self, name: SharedString) {
        let _ = self.wants.send(Want::Skin(name));
    }

    pub fn look_picture(&self, server: ServerId, logo: bool) {
        let _ = self.wants.send(Want::LookPicture(server, logo));
    }

    pub fn icon(&self, project: String) {
        let _ = self.wants.send(Want::Icon(project));
    }

    /// Eski sürümün sunucularını kapatıp yerine geçer. Yalnızca kullanıcı isteyince.
    pub fn take_over(&self) {
        self.takeover.store(true, Ordering::SeqCst);
    }

    pub fn solid(&self, server: ServerId, world: World, at: (i32, i32), far: bool) {
        let _ = self.wants.send(Want::Solid(server, world, at, far));
    }

    pub fn drape(&self, server: ServerId, at: (i32, i32)) {
        let _ = self.wants.send(Want::Drape(server, at));
    }

    /// Haritaya yakından bakıldıkça çağrılır; servise 15 saniyede bir söyler. O da dünyayı daha
    /// sık yazdırıp dosyalara daha sık bakar.
    pub fn look(&mut self, server: &ServerId) {
        const EVERY: Duration = Duration::from_secs(15);
        let told = self.looked.as_ref();
        if told.is_none_or(|(of, at)| of != server || at.elapsed() >= EVERY) {
            self.looked = Some((server.clone(), Instant::now()));
            let _ = self.wants.send(Want::Look(server.clone()));
        }
    }

    pub fn atlas(&self, server: ServerId) {
        let _ = self.wants.send(Want::Atlas(server));
    }

    pub fn shot(&self, server: ServerId, backup: String) {
        let _ = self.wants.send(Want::Shot(server, backup));
    }
}

/// Servisteki `files::home` ile aynı yer.
pub fn home() -> Option<PathBuf> {
    if let Some(home) = env::var_os("SLICEGAME_HOME").filter(|h| !h.is_empty()) {
        return Some(home.into());
    }
    if cfg!(windows) {
        return Some(PathBuf::from(env::var_os("LOCALAPPDATA")?).join("SliceGame"));
    }
    let place = if cfg!(target_os = "macos") {
        "Library/Application Support/SliceGame"
    } else {
        ".local/share/slicegame"
    };
    Some(PathBuf::from(env::var_os("HOME")?).join(place))
}

/// Arayüzün küçük tercihleri.
fn taste() -> Option<PathBuf> {
    Some(home()?.join("arayuz.json"))
}

pub fn quiet() -> bool {
    let text = taste().and_then(|p| fs::read(p).ok()).unwrap_or_default();
    let taste = serde_json::from_slice::<serde_json::Value>(&text);
    taste.is_ok_and(|t| t.get("sessiz").and_then(|q| q.as_bool()) == Some(true))
}

pub fn keep_quiet(quiet: bool) {
    if let Some(path) = taste() {
        // Yazılamazsa tercih yalnızca bu açılışta geçerli olur.
        let _ = fs::write(path, serde_json::json!({ "sessiz": quiet }).to_string());
    }
}

fn knock() -> Option<(TcpStream, Door)> {
    let home = home()?;
    let about = fs::read(home.join("service.json")).ok()?;
    let about: serde_json::Value = serde_json::from_slice(&about).ok()?;
    let port = u16::try_from(about.get("port")?.as_u64()?).ok()?;
    let token = fs::read_to_string(home.join("token"))
        .ok()?
        .trim()
        .to_owned();
    let text = |key| about.get(key).and_then(|v| v.as_str());
    let door = Door {
        port,
        token,
        ours: text("version") == Some(env!("CARGO_PKG_VERSION")),
        fluent: about.get("protocol").and_then(|v| v.as_u64()) == Some(u64::from(PROTOCOL)),
    };
    Some((dial(&door).ok()?, door))
}

fn dial(door: &Door) -> std::io::Result<TcpStream> {
    let at = SocketAddr::from((Ipv4Addr::LOCALHOST, door.port));
    TcpStream::connect_timeout(&at, Duration::from_secs(1))
}

/// Servis uygulamanın yanında durur ve uygulama kapanınca çalışmaya devam eder.
fn launch(with: &[&str]) -> Result<Child, String> {
    let name = if cfg!(windows) {
        "slice-service.exe"
    } else {
        "slice-service"
    };
    let path = env::current_exe()
        .map_err(|e| e.to_string())?
        .with_file_name(name);
    if !path.is_file() {
        return Err(format!("{name} uygulamanın yanında bulunamadı"));
    }
    let mut command = Command::new(path);
    command
        .args(with)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP
        command.creation_flags(0x0800_0000 | 0x0000_0200);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let child = command.spawn();
    child.map_err(|e| format!("Servis başlatılamadı: {e}"))
}

/// Servis bizden önce kapanırsa ölü süreç kalmasın.
fn let_go(mut child: Child) {
    thread::spawn(move || child.wait());
}

enum Swap {
    Done(TcpStream, Door),
    /// Eski sürümün açık sunucusu var; kullanıcı istemeden dokunulmaz.
    Busy,
}

/// Çalışan eski servisin yerine yanımızdakini geçirir. `stop`: açık sunucuları da kapatır.
fn swap(stop: bool) -> Result<Swap, String> {
    let with: &[&str] = if stop {
        &["--replace", "--stop-servers"]
    } else {
        &["--replace"]
    };
    let mut child = launch(with)?;
    loop {
        thread::sleep(Duration::from_millis(250));
        if let Some((stream, door)) = knock()
            && door.ours
        {
            let_go(child);
            return Ok(Swap::Done(stream, door));
        }
        // Yeni servis, eskisinin sunucularını kapatırken dakikalarca bekleyebilir.
        if let Some(end) = child.try_wait().map_err(|e| e.to_string())? {
            return match end.code() {
                Some(3) => Ok(Swap::Busy),
                Some(4) => Err("Daha yeni bir SliceGame çalışıyor. Bu kopyayı güncelle.".into()),
                _ => Err(
                    "Eski sürümün yerine geçilemedi. Bilgisayarı yeniden başlatmak çözer.".into(),
                ),
            };
        }
    }
}

fn connect(launched: &mut Option<Instant>) -> Result<(TcpStream, Door), String> {
    if let Some(found) = knock() {
        return Ok(found);
    }
    if launched.is_none_or(|at| at.elapsed() > Duration::from_secs(20)) {
        let_go(launch(&[])?);
        *launched = Some(Instant::now());
    }
    for _ in 0..50 {
        thread::sleep(Duration::from_millis(100));
        if let Some(found) = knock() {
            return Ok(found);
        }
    }
    Err("Servis yanıt vermiyor".into())
}

/// Bağlantı kopana kadar konuşur. `Ok`: arayüz kapandı.
fn talk(
    asked: &Receiver<ToService>,
    tell: &Sender<News>,
    door: &Mutex<Option<Door>>,
    launched: &mut Option<Instant>,
    takeover: &AtomicBool,
) -> Result<(), String> {
    let (mut stream, mut found) = connect(launched)?;
    if !found.ours {
        let stop = takeover.swap(false, Ordering::SeqCst);
        match swap(stop) {
            Ok(Swap::Done(new, door)) => (stream, found) = (new, door),
            // Aynı dili konuşuyorsa sunucular kapanana kadar eskisiyle devam edilir.
            _ if found.fluent => {}
            Ok(Swap::Busy) => {
                let _ = tell.send(News::OldVersion);
                while !takeover.load(Ordering::SeqCst) {
                    thread::sleep(Duration::from_millis(200));
                    // Kullanıcı sunucusunu başka yoldan kapatmış olabilir.
                    if knock().is_none() {
                        break;
                    }
                }
                return Err("Eski sürüm kapatılıyor".into());
            }
            Err(why) => return Err(why),
        }
    }
    let lost = |e: &dyn std::fmt::Display| format!("Servisle bağlantı koptu: {e}");
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let url = format!("ws://127.0.0.1:{}/v1", found.port);
    let (mut socket, _) = tungstenite::client(url, stream).map_err(|e| lost(&e))?;
    let hello = Ask::Hello {
        protocol: PROTOCOL,
        token: found.token.clone(),
    };
    send(&mut socket, &ToService { id: 0, ask: hello }).map_err(|e| lost(&e))?;
    match socket.read().map_err(|e| lost(&e))? {
        Message::Text(text) => match serde_json::from_str(&text) {
            Ok(ToClient::Reply { .. }) => {}
            Ok(ToClient::Failed { message, .. }) => return Err(message),
            _ => return Err("Servis beklenmedik bir yanıt verdi".into()),
        },
        _ => return Err("Servis bağlantıyı kabul etmedi".into()),
    }
    let _ = socket
        .get_ref()
        .set_read_timeout(Some(Duration::from_millis(25)));
    if let Ok(mut door) = door.lock() {
        *door = Some(found);
    }
    // Kopukken biriken istekler eskidi; arayüz her şeyi yeniden soracak.
    while asked.try_recv().is_ok() {}
    if tell.send(News::Online).is_err() {
        return Ok(());
    }
    loop {
        loop {
            match asked.try_recv() {
                Ok(ask) => send(&mut socket, &ask).map_err(|e| lost(&e))?,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return Ok(()),
            }
        }
        match socket.read() {
            Ok(Message::Text(text)) => {
                // Tanımadığımız haber yeni bir servisten gelmiş olabilir; atlanır.
                if let Ok(message) = serde_json::from_str(&text)
                    && tell.send(News::Message(Box::new(message))).is_err()
                {
                    return Ok(());
                }
            }
            Ok(_) => {}
            Err(tungstenite::Error::Io(e))
                if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(e) => return Err(lost(&e)),
        }
    }
}

fn send(socket: &mut WebSocket<TcpStream>, ask: &ToService) -> Result<(), String> {
    let text = serde_json::to_string(ask).map_err(|e| e.to_string())?;
    socket.send(Message::text(text)).map_err(|e| e.to_string())
}

fn world_name(world: World) -> &'static str {
    match world {
        World::Overworld => "overworld",
        World::Nether => "nether",
        World::End => "end",
    }
}

fn tile(door: &Door, ask: &TileAsk) -> Result<Option<Drawn>, ()> {
    let Tile { zoom, x, z } = ask.tile;
    let (server, world) = (&ask.server.0, world_name(ask.world));
    let place = match ask.layer {
        Layer::Seed => format!("seed/{zoom}"),
        Layer::Ban => format!("nobuild/{zoom}"),
        Layer::Real if zoom == CLOSE => "close".into(),
        Layer::Real => format!("tiles/{zoom}"),
    };
    let path = format!("/v1/servers/{server}/worlds/{world}/{place}/{x}/{z}.png");
    Ok(fetch(door, &path)?.map(|full| drawn(full, zoom)))
}

fn fetch(door: &Door, path: &str) -> Result<Option<RgbaImage>, ()> {
    let Some(png) = download(door, path)? else {
        return Ok(None);
    };
    let image = image::load_from_memory_with_format(&png, image::ImageFormat::Png);
    Ok(Some(image.map_err(drop)?.into_rgba8()))
}

fn skin(door: &Door, name: &str) -> Result<Option<Skin>, ()> {
    let answer = answer(door, &format!("/v1/skins/{name}.png"))?;
    let Some(png) = body(&answer)? else {
        return Ok(None);
    };
    let image = image::load_from_memory_with_format(png, image::ImageFormat::Png);
    let image = image.map_err(drop)?.into_rgba8();
    Ok(Some((Arc::new(image), says(&answer, "x-slim: 1"))))
}

fn download(door: &Door, path: &str) -> Result<Option<Vec<u8>>, ()> {
    let answer = answer(door, path)?;
    Ok(body(&answer)?.map(<[u8]>::to_vec))
}

fn answer(door: &Door, path: &str) -> Result<Vec<u8>, ()> {
    let mut stream = dial(door).map_err(drop)?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(60)));
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\nConnection: close\r\n\r\n",
        door.port, door.token
    )
    .map_err(drop)?;
    let mut answer = Vec::new();
    stream
        .take(256 << 20)
        .read_to_end(&mut answer)
        .map_err(drop)?;
    Ok(answer)
}

pub fn drawn(full: RgbaImage, zoom: u8) -> Drawn {
    let small = imageops::resize(&full, SMALL, SMALL, imageops::FilterType::Triangle);
    // En yakın karoda bloklar büyür; önceden büyütmek kenarlarını keskin tutar.
    let full = if zoom == 0 {
        imageops::resize(
            &full,
            full.width() * 2,
            full.height() * 2,
            imageops::FilterType::Nearest,
        )
    } else {
        full
    };
    Drawn {
        picture: picture(full),
        small,
    }
}

/// `Ok(None)`: 404.
fn body(answer: &[u8]) -> Result<Option<&[u8]>, ()> {
    let end = answer.windows(4).position(|w| w == b"\r\n\r\n").ok_or(())?;
    let head = std::str::from_utf8(&answer[..end]).map_err(drop)?;
    match head.split_ascii_whitespace().nth(1) {
        Some("200") => Ok(Some(&answer[end + 4..])),
        Some("404") => Ok(None),
        _ => Err(()),
    }
}

/// Başlıklarda bu satır var mı?
fn says(answer: &[u8], line: &str) -> bool {
    let end = answer.windows(4).position(|w| w == b"\r\n\r\n");
    let head = end.and_then(|end| std::str::from_utf8(&answer[..end]).ok());
    head.is_some_and(|h| h.lines().any(|l| l.eq_ignore_ascii_case(line)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Açık bir servisten bütün simgeler ne kadar sürede çizime hazır oluyor?
    /// `SLICEGAME_HOME=<servisin klasörü> SLICE_SUNUCU=<kimlik> cargo test -p slice-app --release how_long -- --ignored --nocapture`
    #[test]
    #[ignore = "açık servis ister"]
    fn how_long_all_icons_take() {
        let server = env::var("SLICE_SUNUCU").unwrap();
        let (_, door) = knock().expect("servis açık değil");
        for _ in 0..3 {
            let start = Instant::now();
            let path = format!("/v1/servers/{server}/icons.bin");
            let bytes = download(&door, &path).unwrap().expect("paket yok");
            let (size, got) = (bytes.len(), start.elapsed());
            let icons = Icons::read(bytes).unwrap();
            let names: Vec<SharedString> = icons.names().map(|n| n.to_owned().into()).collect();
            let mut shelf = crate::art::Shelf::default();
            let _ = shelf.arrived(Some(icons));
            let read = start.elapsed();
            let ready = |name| matches!(shelf.icon(name), crate::art::Icon::Ready(_));
            let made = names.iter().filter(|name| ready(name)).count();
            println!(
                "{made} simge, {} MB: geldi {got:?}, okundu {read:?}, hepsi hazır {:?}",
                size >> 20,
                start.elapsed()
            );
        }
    }

    #[test]
    fn headers_are_read_apart_from_the_picture() {
        let answer = |head: &str| format!("HTTP/1.1 200 OK\r\n{head}\r\n\r\nx-slim: 1\r\n");
        assert!(says(answer("X-Slim: 1").as_bytes(), "x-slim: 1"));
        assert!(!says(answer("x-slim: 0").as_bytes(), "x-slim: 1"));
    }

    #[test]
    fn answers_are_split_by_status() {
        assert_eq!(
            body(b"HTTP/1.1 200 OK\r\na: b\r\n\r\npng"),
            Ok(Some(&b"png"[..]))
        );
        assert_eq!(body(b"HTTP/1.1 404 Not Found\r\n\r\n"), Ok(None));
        assert_eq!(body(b"HTTP/1.1 401 Unauthorized\r\n\r\n"), Err(()));
        assert_eq!(body(b"HTTP/1.1 200 OK"), Err(()));
    }
}
