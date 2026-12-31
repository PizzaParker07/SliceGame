//! Sahte indirme kaynakları ve sahte sunucuyla uçtan uca.

#[path = "../../slice-mcmap/tests/synth/mod.rs"]
mod synth;

mod modem;

use std::{
    fs,
    io::Write,
    net::{Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use axum::{Router, body::Bytes, extract::Request, http::StatusCode, response::IntoResponse};
use futures_util::{SinkExt, StreamExt};
use sha2::{Digest, Sha256};
use slice_proto::*;
use slice_service::{Config, Service, api, files, install::Sources};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async,
    tungstenite::{Error, Message, client::IntoClientRequest},
};

const TOKEN: &str = "dogru-anahtar";
const JAR: &[u8] = b"sahte paper jar";

struct Home(PathBuf);

impl Home {
    fn new() -> Self {
        let name = format!("slice-service-test-{}", files::random_hex(8).unwrap());
        let dir = std::env::temp_dir().join(name);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn fake_java() -> PathBuf {
    let name = format!("examples/fake_paper{}", std::env::consts::EXE_SUFFIX);
    // `cargo test` örnekleri de derler ve derleme klasörünün altına koyar.
    std::env::current_exe()
        .unwrap()
        .ancestors()
        .map(|dir| dir.join(&name))
        .find(|path| path.is_file())
        .expect("önce: cargo build -p slice-service --examples")
}

/// Sahte `java` içeren, Adoptium'unki gibi bir arşiv.
fn java_archive() -> (String, Vec<u8>) {
    let java = fs::read(fake_java()).unwrap();
    if cfg!(windows) {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file("jdk-25-jre/bin/java.exe", options).unwrap();
        zip.write_all(&java).unwrap();
        ("jre.zip".into(), zip.finish().unwrap().into_inner())
    } else {
        let gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        let mut tar = tar::Builder::new(gzip);
        let mut header = tar::Header::new_gnu();
        header.set_size(java.len() as u64);
        header.set_mode(0o755);
        let place = if cfg!(target_os = "macos") {
            "jdk-25-jre/Contents/Home/bin/java"
        } else {
            "jdk-25-jre/bin/java"
        };
        tar.append_data(&mut header, place, java.as_slice())
            .unwrap();
        let bytes = tar.into_inner().unwrap().finish().unwrap();
        ("jre.tar.gz".into(), bytes)
    }
}

fn sha(bytes: &[u8]) -> String {
    files::hex(&Sha256::digest(bytes))
}

async fn serve(router: Router) -> SocketAddr {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await });
    address
}

/// Adında bu geçen indirme hiç bitmez.
const STUCK: &str = "takilan-indirme";

/// Tek renkli uydurma blok: dokusu, modeli ve durumu.
fn vanilla_block(name: &str, color: [u8; 4]) -> [(String, Vec<u8>); 3] {
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(16, 16, image::Rgba(color))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let faces = ["up", "down", "north", "south", "east", "west"];
    let faces = faces.map(|face| format!(r##""{face}": {{"texture": "#a"}}"##));
    let model = format!(
        r#"{{"textures": {{"a": "minecraft:block/{name}"}}, "elements": [
            {{"from": [0, 0, 0], "to": [16, 16, 16], "faces": {{{}}}}}]}}"#,
        faces.join(",")
    );
    let state = format!(r#"{{"variants": {{"": {{"model": "minecraft:block/{name}"}}}}}}"#);
    let root = "assets/minecraft";
    [
        (
            format!("{root}/textures/block/{name}.png"),
            png.into_inner(),
        ),
        (format!("{root}/models/block/{name}.json"), model.into()),
        (format!("{root}/blockstates/{name}.json"), state.into()),
    ]
}

/// Kendi uydurduğumuz oyun dosyası; içinde Mojang'dan hiçbir şey yok.
fn client_jar() -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    // Mor taş: kendi renklerimizle karışmaz.
    let stone = vanilla_block("stone", [200, 0, 200, 255]);
    let png = stone[0].1.clone();
    let others = [
        "assets/minecraft/textures/block/lava.png.mcmeta",
        "assets/minecraft/textures/colormap/grass.png",
        "assets/minecraft/textures/item/apple.png",
        "assets/minecraft/textures/block/../../../../../kacak.png",
        "net/minecraft/Main.class",
        "assets/minecraft/items/apple.json",
    ];
    let others = others.map(|name| (name.to_owned(), png.clone()));
    let words = br#"{"item.minecraft.apple": "Apple", "block.minecraft.stone": "Stone"}"#;
    let words = (
        "assets/minecraft/lang/en_us.json".to_owned(),
        words.to_vec(),
    );
    for (name, body) in stone.into_iter().chain(others).chain([words]) {
        zip.start_file(name, options).unwrap();
        zip.write_all(&body).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

const TURKISH: &str = r#"{"item.minecraft.apple": "Elma"}"#;

/// `corrupt` açıkken jar'ın içeriği özetiyle tutmaz, `newer` açıkken 10. yapı da vardır.
async fn upstream(corrupt: Arc<AtomicBool>, newer: Arc<AtomicBool>) -> Sources {
    let (java_name, java) = java_archive();
    let java = Bytes::from(java);
    let client = Bytes::from(client_jar());
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let root = format!("http://{}", listener.local_addr().unwrap());
    let base = root.clone();
    let router = Router::new().fallback(move |request: Request| {
        let stable = request.uri().query() == Some("channel=STABLE");
        let broken = corrupt.load(Ordering::SeqCst);
        // Kurucunun içeriği sahte Java'ya ne yapacağını söyler.
        let installers = [
            ("fabric-installer/2.0.1", "fabric".to_owned()),
            (
                "forge/26.3-66.1.13",
                "net/minecraftforge/forge 26.3-66.1.13".into(),
            ),
            (
                "forge/26.2-65.0.1",
                "net/minecraftforge/forge 26.2-65.0.1".into(),
            ),
            ("forge/26.1-62.0.1", "cokecek x".into()),
            (
                "neoforge/26.3.0.119",
                "net/neoforged/neoforge 26.3.0.119".into(),
            ),
            ("neoforge/26.1.0.1-beta", "eksik x".into()),
        ];
        let path = request.uri().path();
        if let Some((_, text)) = installers.iter().find(|(name, _)| path.contains(name)) {
            let reply = match path.rsplit('.').next() {
                // Forge'un eski yapılarında yalnız SHA-1 vardır.
                Some("sha256") if path.contains("26.2") => StatusCode::NOT_FOUND.into_response(),
                Some("sha256") => sha(text.as_bytes()).into_response(),
                Some("sha1") => files::hex(&sha1::Sha1::digest(text)).into_response(),
                _ if broken => "bozuk".into_response(),
                _ => text.clone().into_response(),
            };
            return std::future::ready(reply);
        }
        let build = |id: u32, channel: &str| {
            serde_json::json!({"id": id, "channel": channel, "downloads": {"server:default": {
                "name": "paper.jar", "url": format!("{base}/jar"), "size": JAR.len(),
                "checksums": {"sha256": sha(JAR)}}}})
        };
        let json = match request.uri().path() {
            "/projects/paper" => serde_json::json!({"versions": {
                "1.21": ["1.21.11", "1.21"], "1.8": ["1.8.8"], "26.4": ["26.4.1", "26.4-rc-1"], "26.3": ["26.3"]}}),
            "/projects/paper/versions/26.4.1/builds"
            | "/projects/paper/versions/1.21.11/builds"
                if stable =>
            {
                serde_json::json!([])
            }
            "/projects/paper/versions/26.4.1/builds" => serde_json::json!([build(94, "BETA")]),
            "/projects/paper/versions/1.8.8/builds" => serde_json::json!([build(445, "STABLE")]),
            "/projects/paper/versions/26.3/builds/7" => build(7, "STABLE"),
            "/projects/paper/versions/26.3/builds/8" => build(8, "STABLE"),
            "/fabric/v2/versions/game" => serde_json::json!([
                {"version": "26.4-rc-1", "stable": false}, {"version": "26.3", "stable": true},
                {"version": "1.15", "stable": true}]),
            "/fabric/v2/versions/loader" => serde_json::json!([
                {"version": "0.21.0", "stable": false}, {"version": "0.20.1", "stable": true}]),
            "/fabric/v2/versions/installer" => serde_json::json!([
                {"version": "2.0.1", "stable": true}]),
            "/promos.json" => serde_json::json!({"promos": {"26.3-latest": "66.1.14",
                "26.3-recommended": "66.1.13", "26.2-latest": "65.0.1", "26.1-latest": "62.0.1",
                "1.7.10-latest": "1"}}),
            "/neo/net/neoforged/neoforge/maven-metadata.xml" => {
                let xml = "<version>26.3.0.20</version><version>26.3.0.119</version>\
                           <version>26.3.0.120-beta</version><version>26.1.0.1-beta</version>";
                return std::future::ready(xml.into_response());
            }
            "/neo/net/neoforged/forge/maven-metadata.xml" => {
                let xml = "<version>1.20.1-47.1.79</version><version>1.20.1-47.1.106</version>";
                return std::future::ready(xml.into_response());
            }
            "/projects/paper/versions/26.3/builds" if newer.load(Ordering::SeqCst) => {
                serde_json::json!([build(8, "STABLE"), build(10, "STABLE")])
            }
            "/projects/paper/versions/26.3/builds" => {
                serde_json::json!([build(9, "ALPHA"), build(7, "STABLE"), build(8, "STABLE")])
            }
            "/mc/game/version_manifest_v2.json" => {
                let releases =
                    ["26.3", "26.2", "26.1", "1.21", "1.12.2", "1.8.8", "1.4.7", "1.2.4"].map(|id| {
                        serde_json::json!({"id": id, "type": "release",
                        "url": format!("{base}/26.3.json")})
                    });
                serde_json::json!({"versions": releases})
            }
            "/minecraft/profile/lookup/name/notch" => serde_json::json!({
                "id": "069a79f444e94726a5befca90e38aaf5", "name": "Notch"}),
            path if path.starts_with("/session/minecraft/profile/") => {
                assert!(
                    path.ends_with("/069a79f444e94726a5befca90e38aaf5"),
                    "{path}"
                );
                // {"textures":{"SKIN":{"url":"http://baska.yer/texture/0123456789abcdef0123"}}}
                let value = "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHA6Ly9iYXNrYS55ZXIv\
                             dGV4dHVyZS8wMTIzNDU2Nzg5YWJjZGVmMDEyMyJ9fX0=";
                serde_json::json!({"properties": [{"name": "textures", "value": value}]})
            }
            "/texture/0123456789abcdef0123" => {
                let mut png = std::io::Cursor::new(Vec::new());
                image::RgbaImage::from_pixel(64, 64, image::Rgba([1, 2, 3, 255]))
                    .write_to(&mut png, image::ImageFormat::Png)
                    .unwrap();
                return std::future::ready(png.into_inner().into_response());
            }
            "/cevirler.json" => {
                let hash = files::hex(&sha1::Sha1::digest(TURKISH));
                serde_json::json!({"objects": {"minecraft/lang/tr_tr.json": {"hash": hash}}})
            }
            path if path.ends_with(&files::hex(&sha1::Sha1::digest(TURKISH))) => {
                return std::future::ready(TURKISH.into_response());
            }
            "/26.3.json" => serde_json::json!({"javaVersion": {"majorVersion": 25},
                "assetIndex": {"url": format!("{base}/cevirler.json")},
                "downloads": {"server": {"url": format!("{base}/jar"), "size": JAR.len(),
                    "sha1": files::hex(&sha1::Sha1::digest(JAR))},
                    "client": {"url": format!("{base}/client.jar"), "size": client.len(),
                    "sha1": files::hex(&sha1::Sha1::digest(&client))}}}),
            "/assets/latest/25/hotspot" => serde_json::json!([{"binary": {"package": {
                "name": java_name, "link": format!("{base}/java"),
                "checksum": sha(&java), "size": java.len()}}}]),
            "/projects/paper/versions/1.21/builds" => {
                let mut stuck = build(1, "STABLE");
                stuck["downloads"]["server:default"]["url"] = format!("{base}/{STUCK}").into();
                serde_json::json!([stuck])
            }
            "/jar" => {
                let jar = if corrupt.load(Ordering::SeqCst) {
                    &b"bozuk paper jar"[..]
                } else {
                    JAR
                };
                let response = jar.into_response();
                return std::future::ready(response);
            }
            "/client.jar" if broken => return std::future::ready("bozuk".into_response()),
            "/client.jar" => return std::future::ready(client.clone().into_response()),
            "/java" => return std::future::ready(java.clone().into_response()),
            path if path.contains(STUCK) => {
                // Başı gelir, gerisi gelmez.
                let start = futures_util::stream::once(async { Ok::<_, Error>(JAR[..4].to_vec()) });
                let body = start.chain(futures_util::stream::pending());
                let response = axum::body::Body::from_stream(body).into_response();
                return std::future::ready(response);
            }
            _ => return std::future::ready(StatusCode::NOT_FOUND.into_response()),
        };
        std::future::ready(json.to_string().into_response())
    });
    tokio::spawn(async move { axum::serve(listener, router).await });
    Sources {
        paper: root.clone(),
        mojang: root.clone(),
        mojang_files: root.clone(),
        mojang_assets: root.clone(),
        adoptium: root.clone(),
        // Eklenti testleri kendi sahte Modrinth'ini kurar; ötekiler ağa çıkmasın.
        profiles: root.clone(),
        fabric: format!("{root}/fabric"),
        fabric_files: format!("{root}/fabric-maven"),
        forge: format!("{root}/forge"),
        forge_promotions: format!("{root}/promos.json"),
        neoforge: format!("{root}/neo"),
        modrinth: "http://127.0.0.1:9".into(),
        modrinth_files: "http://127.0.0.1:9".into(),
        items: "http://127.0.0.1:9".into(),
        rust_items: "http://127.0.0.1:9".into(),
        sessions: root.clone(),
        skins: root.clone(),
        steam_site: root.clone(),
        steam: "http://127.0.0.1:9".into(),
        wine: "http://127.0.0.1:9".into(),
        carbon_builds: root.clone(),
        carbon_release: root.clone(),
        carbon_files: root.clone(),
        oxide_release: root.clone(),
        oxide_files: root.clone(),
    }
}

fn config(home: &Path, sources: Sources) -> Config {
    Config {
        sources,
        system_java: false,
        stop_after: Duration::from_secs(2),
        ..Config::new(home.to_owned())
    }
}

struct Client {
    socket: WebSocketStream<MaybeTlsStream<TcpStream>>,
    id: u64,
    events: Vec<Event>,
    /// Zaman aşımında nedeni görmek için.
    last: String,
}

impl Client {
    async fn open(address: SocketAddr) -> Self {
        let (socket, _) = connect_async(format!("ws://{address}/v1")).await.unwrap();
        Self {
            socket,
            id: 0,
            events: Vec::new(),
            last: String::new(),
        }
    }

    async fn hello(address: SocketAddr) -> Self {
        let mut client = Self::open(address).await;
        let hello = Ask::Hello {
            protocol: PROTOCOL,
            token: TOKEN.into(),
        };
        assert_eq!(client.ask(hello).await, Ok(Reply::Done));
        client
    }

    async fn next(&mut self) -> Option<ToClient> {
        let wait = tokio::time::timeout(Duration::from_secs(20), self.socket.next());
        let Ok(message) = wait.await else {
            panic!("yanıt gelmedi, son gelen: {}", self.last);
        };
        match message {
            Some(Ok(Message::Text(text))) => {
                self.last = text.to_string();
                Some(serde_json::from_str(&text).unwrap())
            }
            _ => None,
        }
    }

    async fn ask(&mut self, ask: Ask) -> Result<Reply, String> {
        self.id += 1;
        let text = serde_json::to_string(&ToService { id: self.id, ask }).unwrap();
        self.socket.send(Message::text(text)).await.unwrap();
        loop {
            match self.next().await.expect("bağlantı kapandı") {
                ToClient::Reply { id, reply } if id == self.id => return Ok(reply),
                ToClient::Failed { id, message } if id == self.id => return Err(message),
                ToClient::Event { event } => self.events.push(event),
                other => panic!("beklenmeyen: {other:?}"),
            }
        }
    }

    /// Daha önce gelenler dahil, koşula uyan ilk haber. Öncekiler atılır.
    async fn event<T>(&mut self, mut pick: impl FnMut(&Event) -> Option<T>) -> T {
        loop {
            while !self.events.is_empty() {
                if let Some(found) = pick(&self.events.remove(0)) {
                    return found;
                }
            }
            match self.next().await.expect("bağlantı kapandı") {
                ToClient::Event { event } => self.events.push(event),
                other => panic!("beklenmeyen: {other:?}"),
            }
        }
    }

    /// İstenen duruma kadar geçilen durumlar.
    async fn states(&mut self, until: impl Fn(&State) -> bool) -> Vec<State> {
        let mut seen = Vec::new();
        self.event(|event| {
            let Event::Server { server } = event else {
                return None;
            };
            seen.push(server.state.clone());
            until(&server.state).then_some(())
        })
        .await;
        seen
    }

    async fn console(&mut self, server: &ServerId, line: &str) {
        let ask = Ask::Console {
            server: server.clone(),
            line: line.into(),
        };
        assert_eq!(self.ask(ask).await, Ok(Reply::Done));
    }
}

struct World1 {
    home: Home,
    corrupt: Arc<AtomicBool>,
    newer: Arc<AtomicBool>,
    service: Service,
    address: SocketAddr,
    client: Client,
}

async fn world() -> World1 {
    world_with(|_| {}).await
}

async fn world_with(change: impl FnOnce(&mut Config)) -> World1 {
    let home = Home::new();
    let corrupt = Arc::new(AtomicBool::new(false));
    let newer = Arc::new(AtomicBool::new(false));
    let sources = upstream(corrupt.clone(), newer.clone()).await;
    let mut config = config(&home.0, sources);
    change(&mut config);
    let service = Service::open(config).unwrap();
    tokio::spawn(service.clone().keep_maps_fresh());
    let address = serve(api::router(service.clone(), TOKEN.into(), service.maps())).await;
    let client = Client::hello(address).await;
    World1 {
        home,
        corrupt,
        newer,
        service,
        address,
        client,
    }
}

/// İşletim sisteminin giden bağlantılara verdiği aralığın (32768+) altından: yoksa sunucu
/// açılana kadar başka bir testin bağlantısı aynı portu alabiliyor.
fn free_port() -> u16 {
    static NEXT: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(0);
    // Aynı anda koşan başka test süreçleri başka yerden başlasın.
    let start = (std::process::id() % 200) as u16 * 50;
    loop {
        let port = 20_000 + (start + NEXT.fetch_add(1, Ordering::SeqCst)) % 10_000;
        if std::net::TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)).is_ok() {
            return port;
        }
    }
}

fn new_server() -> NewServer {
    NewServer {
        name: "Köy SMP".into(),
        game: Game::Minecraft,
        software: Software::Paper,
        version: None,
        port: free_port(),
        slots: 12,
        memory_mb: 512,
        invite_only: true,
        seed: None,
        world_size: None,
        only_here: false,
    }
}

/// Kurar ve sahte sunucu için EULA adımını geçer. Dünyası var sayılır; yoksa ilk açılışta
/// doğuş çevresi üretilir ve komutları sayan testler karışır.
async fn installed(w: &mut World1) -> ServerId {
    let id = installed_new(&mut w.client).await;
    let world = w.home.0.join("servers").join(&id.0).join("world");
    fs::create_dir_all(&world).unwrap();
    fs::write(world.join("level.dat"), "").unwrap();
    id
}

async fn installed_new(client: &mut Client) -> ServerId {
    let created = client
        .ask(Ask::Create {
            server: new_server(),
        })
        .await;
    let Ok(Reply::Created { server }) = created else {
        panic!("{created:?}")
    };
    client.states(|s| *s == State::NeedsEula).await;
    let id = server.id;
    let accept = Ask::AcceptEula { server: id.clone() };
    assert_eq!(client.ask(accept).await, Ok(Reply::Done));
    client.states(|s| *s == State::Stopped).await;
    id
}

async fn start(client: &mut Client, id: &ServerId) {
    let ask = Ask::Start { server: id.clone() };
    assert_eq!(client.ask(ask).await, Ok(Reply::Done));
    let seen = client.states(|s| matches!(s, State::Running { .. })).await;
    // Önceki isteğin haberi yanıtından sonra gelmiş olabilir.
    assert!(seen.contains(&State::Starting { step: None }), "{seen:?}");
}

#[tokio::test]
async fn install_start_play_and_stop() {
    let mut w = world().await;
    let c = &mut w.client;
    let created = c
        .ask(Ask::Create {
            server: new_server(),
        })
        .await;
    let Ok(Reply::Created { server }) = created else {
        panic!("{created:?}")
    };
    let id = server.id;
    assert_eq!(id.0, "koy-smp");
    assert!(matches!(server.state, State::Installing { .. }));
    let seen = c.states(|s| !matches!(s, State::Installing { .. })).await;
    assert_eq!(seen.last(), Some(&State::NeedsEula));
    assert!(seen.len() > 3, "{seen:?}");

    let folder = w.home.0.join("servers/koy-smp");
    assert!(
        !folder.join("eula.txt").exists(),
        "EULA kendiliğinden yazıldı"
    );
    let refused = c.ask(Ask::Start { server: id.clone() }).await;
    assert!(refused.unwrap_err().contains("EULA"));
    let accept = Ask::AcceptEula { server: id.clone() };
    assert_eq!(c.ask(accept).await, Ok(Reply::Done));
    assert_eq!(
        fs::read_to_string(folder.join("eula.txt")).unwrap(),
        "eula=true\n"
    );

    let Ok(Reply::Servers { servers }) = c.ask(Ask::Servers).await else {
        panic!()
    };
    // 26.4.1 yalnızca BETA olduğundan kararlı 26.3 kurulmalı.
    assert_eq!(servers[0].version, "Paper 26.3");
    let properties = fs::read_to_string(folder.join("server.properties")).unwrap();
    assert!(properties.contains("max-players=12\n"), "{properties}");
    c.events.clear();

    start(c, &id).await;
    c.console(&id, "gir").await;
    let chat = c
        .event(|e| match e {
            Event::Line { line, .. } if line.kind == LineKind::Chat => Some(line.clone()),
            _ => None,
        })
        .await;
    assert_eq!(
        (chat.who.as_deref(), chat.text.as_str()),
        (Some("Ali"), "selam köy")
    );

    let ali = c
        .event(|e| match e {
            Event::Players { players, .. } => players.iter().find(|p| p.food.is_some()).cloned(),
            _ => None,
        })
        .await;
    assert_eq!(
        ali.uuid.as_deref(),
        Some("069a79f4-44e9-4726-a5be-fca90e38aaf5")
    );
    assert_eq!(
        (ali.health, ali.food, ali.level),
        (Some(20.0), Some(18), Some(3))
    );
    assert_eq!(ali.mode, Some(GameMode::Survival));
    assert_eq!(ali.position.unwrap().world, World::Overworld);

    // Sık sorulan alanlar tam dökümü beklemeden yenilenir.
    let moved = c
        .event(|e| match e {
            Event::Players { players, .. } => {
                players.iter().find(|p| p.health == Some(12.0)).cloned()
            }
            _ => None,
        })
        .await;
    assert_eq!(moved.position.unwrap().x, 10.5);
    let stats = c
        .event(|e| match e {
            Event::Stats { stats, .. } if stats.tps.is_some() => Some(*stats),
            _ => None,
        })
        .await;
    assert_eq!(stats.tps, Some(20.0));
    assert!(stats.memory_mb < 512 && (0.0..=100.0).contains(&stats.cpu));

    let inventory = |player: &str| Ask::Inventory {
        server: id.clone(),
        player: player.into(),
    };
    let Ok(Reply::Inventory { items }) = c.ask(inventory("Ali")).await else {
        panic!()
    };
    assert_eq!(
        (items[0].id.as_str(), items[0].count),
        ("minecraft:bread", 5)
    );
    assert!(c.ask(inventory("Veli")).await.is_err());
    assert!(
        c.ask(inventory("Ali\nstop"))
            .await
            .unwrap_err()
            .contains("geçersiz")
    );

    let history = Ask::History {
        server: id.clone(),
        limit: 1000,
    };
    let texts = |reply| match reply {
        Ok(Reply::History { lines }) => lines.into_iter().map(|l| l.text).collect::<Vec<_>>(),
        other => panic!("{other:?}"),
    };
    let lines = texts(c.ask(history.clone()).await);
    assert!(lines.iter().any(|l| l == "gir"));
    let ours =
        |l: &String| l.contains("entity data") || l.starts_with("TPS from") || l.starts_with("Sav");
    assert!(!lines.iter().any(ours), "{lines:?}");

    // Kullanıcının kendi sorusu görünür.
    tokio::time::sleep(Duration::from_millis(300)).await;
    c.console(&id, "/data get entity Ali Pos").await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let lines = texts(c.ask(history).await);
    assert_eq!(lines.iter().filter(|l| ours(l)).count(), 1, "{lines:?}");

    let bad = Ask::Console {
        server: id.clone(),
        line: "say a\nstop".into(),
    };
    assert!(c.ask(bad).await.is_err());

    c.events.clear();
    let restart = Ask::Restart { server: id.clone() };
    assert_eq!(c.ask(restart).await, Ok(Reply::Done));
    let seen = c.states(|s| matches!(s, State::Running { .. })).await;
    assert_eq!(
        seen[..3],
        [
            State::Stopping,
            State::Stopped,
            State::Starting { step: None }
        ]
    );

    let stop = Ask::Stop { server: id.clone() };
    assert_eq!(c.ask(stop.clone()).await, Ok(Reply::Done));
    let seen = c.states(|s| *s == State::Stopped).await;
    assert_eq!(seen, [State::Stopping, State::Stopped]);
    assert!(c.ask(stop).await.is_err());
    assert_eq!(
        c.ask(Ask::Players { server: id }).await,
        Ok(Reply::Players { players: vec![] })
    );
}

/// Bir çekirdeği dolduran süreç, payına düşen yüzdeyi göstermeli.
#[tokio::test]
async fn cpu_is_measured_under_load() {
    let mut w = world().await;
    let id = installed(&mut w).await;
    let c = &mut w.client;
    start(c, &id).await;
    c.console(&id, "yuk").await;
    let one_core = 100.0 / std::thread::available_parallelism().unwrap().get() as f32;
    let mut seen = Vec::new();
    for _ in 0..3 {
        let read = c.event(|e| match e {
            Event::Stats { stats, .. } => Some(stats.cpu),
            _ => None,
        });
        seen.push(read.await);
    }
    // Makine başka testlerle doluyken payı düşebilir.
    let best = seen.iter().copied().fold(0.0, f32::max);
    assert!(
        (one_core * 0.3..=one_core * 1.3).contains(&best),
        "{seen:?} / {one_core}"
    );
    let _ = c.ask(Ask::Stop { server: id }).await;
    c.states(|s| *s == State::Stopped).await;
}

#[tokio::test]
async fn crashes_hangs_and_plain_exits_are_told_apart() {
    let mut w = world().await;
    let id = installed(&mut w).await;
    let c = &mut w.client;
    let folder = w.home.0.join("servers").join(&id.0);

    start(c, &id).await;
    c.console(&id, "cok").await;
    let seen = c.states(|s| !matches!(s, State::Running { .. })).await;
    let Some(State::Crashed { reason }) = seen.last() else {
        panic!("{seen:?}")
    };
    assert!(
        reason.contains("kod 1") && reason.contains("bozuldu"),
        "{reason}"
    );

    // Konsoldan `stop` yazmak çökme değildir.
    start(c, &id).await;
    c.console(&id, "stop").await;
    let seen = c.states(|s| !matches!(s, State::Running { .. })).await;
    assert_eq!(seen, [State::Stopped]);

    fs::write(folder.join("sahte.txt"), "port").unwrap();
    let ask = Ask::Start { server: id.clone() };
    assert_eq!(c.ask(ask).await, Ok(Reply::Done));
    let seen = c.states(|s| !matches!(s, State::Starting { .. })).await;
    assert!(
        matches!(seen.last(), Some(State::Crashed { reason }) if reason.contains("Port")),
        "{seen:?}"
    );

    fs::write(folder.join("sahte.txt"), "takil").unwrap();
    start(c, &id).await;
    let stop = Ask::Stop { server: id.clone() };
    assert_eq!(c.ask(stop).await, Ok(Reply::Done));
    let warned = |e: &Event| match e {
        Event::Line { line, .. } => line.text.contains("zorla").then_some(()),
        _ => None,
    };
    c.event(warned).await;
    assert_eq!(c.states(|s| *s == State::Stopped).await, [State::Stopped]);
}

#[tokio::test]
async fn a_corrupt_download_is_deleted_and_can_be_retried() {
    let mut w = world().await;
    let c = &mut w.client;
    w.corrupt.store(true, Ordering::SeqCst);
    let create = Ask::Create {
        server: new_server(),
    };
    let Ok(Reply::Created { server }) = c.ask(create).await else {
        panic!()
    };
    let seen = c.states(|s| !matches!(s, State::Installing { .. })).await;
    assert!(
        matches!(seen.last(), Some(State::Failed { reason }) if reason.contains("bozuk indi")),
        "{seen:?}"
    );
    let folder = w.home.0.join("servers").join(&server.id.0);
    assert_eq!(names(&folder), ["server.properties", "slice.json"]);

    w.corrupt.store(false, Ordering::SeqCst);
    let again = Ask::Start { server: server.id };
    assert_eq!(c.ask(again).await, Ok(Reply::Done));
    c.states(|s| *s == State::NeedsEula).await;
}

fn names(folder: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(folder)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[tokio::test]
async fn an_install_can_be_cancelled() {
    let mut w = world().await;
    let c = &mut w.client;
    let mut server = new_server();
    server.version = Some("1.21".into());
    let Ok(Reply::Created { server }) = c.ask(Ask::Create { server }).await else {
        panic!()
    };
    let id = server.id;
    let folder = w.home.0.join("servers").join(&id.0);
    c.states(|s| matches!(s, State::Installing { step, .. } if step == "Paper indiriliyor"))
        .await;
    assert_eq!(
        names(&folder),
        ["server.properties", "slice-kurulum", "slice.json"]
    );
    let delete = Ask::Delete {
        server: id.clone(),
        name: "Köy SMP".into(),
    };
    assert!(c.ask(delete).await.unwrap_err().contains("iptal"));
    let cancel = Ask::CancelInstall { server: id };
    assert_eq!(c.ask(cancel.clone()).await, Ok(Reply::Done));
    let seen = c.states(|s| !matches!(s, State::Installing { .. })).await;
    assert!(
        matches!(seen.last(), Some(State::Failed { reason }) if reason.contains("iptal")),
        "{seen:?}"
    );
    assert_eq!(names(&folder), ["server.properties", "slice.json"]);
    assert!(c.ask(cancel).await.is_err());
}

#[tokio::test]
async fn settings_updates_and_deleting() {
    let mut w = world().await;
    let id = installed(&mut w).await;
    let c = &mut w.client;
    let folder = w.home.0.join("servers").join(&id.0);
    let other = Ask::Create {
        server: new_server(),
    };
    let Ok(Reply::Created { server: other }) = c.ask(other).await else {
        panic!()
    };
    c.states(|s| *s == State::NeedsEula).await;

    let configure = |change: Change| Ask::Configure {
        server: id.clone(),
        change,
    };
    for bad in [
        Change {
            port: Some(other.port),
            ..Change::default()
        },
        Change {
            port: Some(80),
            ..Change::default()
        },
        Change {
            memory_mb: Some(1),
            ..Change::default()
        },
        Change {
            name: Some(" ".into()),
            ..Change::default()
        },
    ] {
        assert!(c.ask(configure(bad)).await.is_err());
    }
    // Çalışırken değişen ayar bir sonraki açılışta dosyaya yazılır.
    start(c, &id).await;
    let change = Change {
        name: Some("Yeni Köy".into()),
        slots: Some(33),
        ..Change::default()
    };
    assert_eq!(c.ask(configure(change)).await, Ok(Reply::Done));
    let server = c
        .event(|e| match e {
            Event::Server { server } => Some(server.clone()),
            _ => None,
        })
        .await;
    assert_eq!((server.name.as_str(), server.slots), ("Yeni Köy", 33));
    assert!(matches!(server.state, State::Running { .. }));
    let properties = || fs::read_to_string(folder.join("server.properties")).unwrap();
    assert!(properties().contains("max-players=12\n"));

    let update = Ask::Update {
        server: id.clone(),
        version: None,
    };
    let delete = |name: &str| Ask::Delete {
        server: id.clone(),
        name: name.into(),
    };
    assert!(
        c.ask(update.clone())
            .await
            .unwrap_err()
            .contains("durdurun")
    );
    assert!(
        c.ask(delete("Yeni Köy"))
            .await
            .unwrap_err()
            .contains("durdurun")
    );
    let restart = Ask::Restart { server: id.clone() };
    assert_eq!(c.ask(restart).await, Ok(Reply::Done));
    // Yeniden başlamadan önceki haberler sayılmaz.
    c.states(|s| !matches!(s, State::Running { .. })).await;
    c.states(|s| matches!(s, State::Running { .. })).await;
    assert!(properties().contains("max-players=33\n"));
    let stop = Ask::Stop { server: id.clone() };
    assert_eq!(c.ask(stop).await, Ok(Reply::Done));
    c.states(|s| *s == State::Stopped).await;

    // Eski bir yapıdan güncelleme; dünya ve EULA yerinde kalır.
    let record = folder.join("slice.json");
    let old = fs::read_to_string(&record).unwrap();
    assert!(old.contains("\"build\": 8"), "{old}");
    fs::remove_file(folder.join("server.jar")).unwrap();
    assert_eq!(c.ask(update).await, Ok(Reply::Done));
    let seen = c.states(|s| !matches!(s, State::Installing { .. })).await;
    assert_eq!(seen.last(), Some(&State::Stopped));
    assert_eq!(fs::read(folder.join("server.jar")).unwrap(), JAR);

    assert!(c.ask(delete("Köy SMP")).await.unwrap_err().contains("ad"));
    assert!(folder.exists());
    #[cfg(unix)]
    let outside = {
        let outside = w.home.0.join("disarida");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("onemli"), "x").unwrap();
        std::os::unix::fs::symlink(&outside, folder.join("world_nether")).unwrap();
        outside
    };
    assert_eq!(c.ask(delete("Yeni Köy")).await, Ok(Reply::Done));
    let gone = c
        .event(|e| match e {
            Event::Deleted { server } => Some(server.clone()),
            _ => None,
        })
        .await;
    assert_eq!(gone, id);
    assert!(!folder.exists());
    #[cfg(unix)]
    assert!(
        outside.join("onemli").exists(),
        "bağın gösterdiği yer silindi"
    );
    let Ok(Reply::Servers { servers }) = c.ask(Ask::Servers).await else {
        panic!()
    };
    assert_eq!(
        servers.iter().map(|s| &s.id).collect::<Vec<_>>(),
        [&other.id]
    );
}

/// Sunucu klasörünün kendisi bağ ise silme reddedilir.
#[cfg(unix)]
#[tokio::test]
async fn a_linked_folder_is_not_deleted() {
    let mut w = world().await;
    let id = installed(&mut w).await;
    let folder = w.home.0.join("servers").join(&id.0);
    let real = w.home.0.join("baska-disk");
    fs::rename(&folder, &real).unwrap();
    std::os::unix::fs::symlink(&real, &folder).unwrap();
    let delete = Ask::Delete {
        server: id,
        name: "Köy SMP".into(),
    };
    assert!(w.client.ask(delete).await.unwrap_err().contains("bağlı"));
    assert!(real.join("server.jar").exists());
}

#[tokio::test]
async fn servers_survive_a_service_restart() {
    let mut w = world().await;
    let id = installed(&mut w).await;
    start(&mut w.client, &id).await;

    // İlk servis bırakmadan ikincisi açılırsa süreç "arkada açık" görünür.
    let sources = upstream(w.corrupt.clone(), w.newer.clone()).await;
    let second = Service::open(config(&w.home.0, sources.clone())).unwrap();
    let state = &second.servers()[0].state;
    assert!(
        matches!(state, State::Crashed { reason } if reason.contains("hâlâ açık")),
        "{state:?}"
    );

    w.service.shutdown().await;
    let third = Service::open(config(&w.home.0, sources)).unwrap();
    let servers = third.servers();
    assert_eq!((servers[0].name.as_str(), &servers[0].id), ("Köy SMP", &id));
    assert_eq!(servers[0].version, "Paper 26.3");
    assert_eq!(servers[0].state, State::Stopped);
}

#[tokio::test]
async fn bad_requests_are_explained() {
    let mut w = world().await;
    let c = &mut w.client;
    let changes: [fn(&mut NewServer); 6] = [
        |s| s.game = Game::Rust,
        |s| s.name = "a\nb".into(),
        |s| s.port = 80,
        |s| s.slots = 0,
        |s| s.memory_mb = 1,
        |s| s.memory_mb = u32::MAX,
    ];
    for change in changes {
        let mut server = new_server();
        change(&mut server);
        assert!(c.ask(Ask::Create { server }).await.is_err());
    }
    let ghost = Ask::Start {
        server: ServerId("../x".into()),
    };
    assert!(c.ask(ghost).await.is_err());
    c.socket
        .send(Message::text(r#"{"id":9,"ask":"yok"}"#))
        .await
        .unwrap();
    assert!(matches!(
        c.next().await,
        Some(ToClient::Failed { id: 9, .. })
    ));
}

#[tokio::test]
async fn strangers_are_turned_away() {
    let w = world().await;
    for (protocol, token, reason) in [
        (PROTOCOL, "yanlis-anahtar", "Anahtar"),
        (PROTOCOL + 1, TOKEN, "sürümü"),
    ] {
        let mut c = Client::open(w.address).await;
        let hello = Ask::Hello {
            protocol,
            token: token.into(),
        };
        assert!(c.ask(hello).await.unwrap_err().contains(reason));
        assert_eq!(c.next().await, None, "bağlantı kapanmalı");
    }
    let mut c = Client::open(w.address).await;
    assert!(c.ask(Ask::Servers).await.is_err());
    assert_eq!(c.next().await, None);

    for (name, value) in [
        ("origin", "https://ornek.com"),
        ("origin", "null"),
        ("sec-fetch-site", "cross-site"),
        ("host", "ornek.com:1"),
    ] {
        let mut request = format!("ws://{}/v1", w.address)
            .into_client_request()
            .unwrap();
        request.headers_mut().insert(name, value.parse().unwrap());
        match connect_async(request).await {
            Err(Error::Http(response)) => assert_eq!(response.status(), 403),
            other => panic!("{name}: {other:?}"),
        }
    }
}

#[tokio::test]
async fn the_map_opens_when_the_world_appears() {
    let mut w = world().await;
    let id = installed(&mut w).await;
    let c = &mut w.client;
    let folder = w.home.0.join("servers").join(&id.0);
    let base = format!("http://{}/v1/servers/{}/worlds", w.address, id.0);
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let get = async |path: &str, token: &str| {
        let request = client.get(format!("{base}/{path}"));
        let request = request.header("authorization", format!("Bearer {token}"));
        request.send().await.unwrap()
    };
    let near = "overworld/tiles/0/0/0.png";
    let bare = client.get(format!("{base}/{near}")).send().await.unwrap();
    assert_eq!(bare.status(), 401);
    assert_eq!(get(near, "yanlis-anahtar").await.status(), 401);
    assert_eq!(get(near, TOKEN).await.status(), 404);
    let solid = "overworld/solid/-1/0.bin";
    assert_eq!(get(solid, "yanlis-anahtar").await.status(), 401);
    assert_eq!(get(solid, TOKEN).await.status(), 404);
    // Doku, dünya yokken de vardır.
    let atlas = "../atlas.png";
    assert_eq!(get(atlas, "yanlis-anahtar").await.status(), 401);
    let response = get(atlas, TOKEN).await;
    assert_eq!(response.headers()["content-type"], "image/png");
    assert!(response.bytes().await.unwrap().starts_with(b"\x89PNG"));

    let ask = Ask::Map {
        server: id.clone(),
        world: World::Overworld,
    };
    let area = async |c: &mut Client| match c.ask(ask.clone()).await {
        Ok(Reply::Map { map }) => {
            assert_eq!(map.max_zoom, 8);
            map.area
        }
        other => panic!("{other:?}"),
    };
    assert_eq!(area(c).await, None);

    start(c, &id).await;
    let region = folder.join("world/dimensions/minecraft/overworld/region");
    let mut land = synth::Synth::new();
    land.starts
        .push(((1, 1), "minecraft:village_plains", [100, 200, 110, 210]));
    for (x, z) in (-32..32).flat_map(|x| (-32..32).map(move |z| (x, z))) {
        land.column(x, z, -64, 63, "minecraft:stone");
        land.set(x, 64, z, "minecraft:grass_block");
    }
    land.write(&region, synth::Format::New);
    let tiles = c
        .event(|e| match e {
            Event::Tiles { world, tiles, .. } if *world == World::Overworld => Some(tiles.clone()),
            _ => None,
        })
        .await;
    assert!(tiles.iter().any(|t| t.zoom == 0) && tiles.iter().any(|t| t.zoom == 8));
    let [x0, z0, x1, z1] = area(c).await.unwrap();
    assert!(x0 < x1 && z0 < z1 && [x0, z0, x1, z1].iter().all(|n| n % 128 == 0));

    let tile = tiles.iter().find(|t| t.zoom == 8).unwrap();
    let far = format!("overworld/tiles/8/{}/{}.png", tile.x, tile.z);
    let response = get(&far, TOKEN).await;
    assert_eq!(response.headers()["content-type"], "image/png");
    assert!(response.bytes().await.unwrap().starts_with(b"\x89PNG"));
    assert!(folder.join("slice-harita/overworld/8").is_dir());
    assert_eq!(
        get("overworld/tiles/0/9999/0.png", TOKEN).await.status(),
        404
    );
    assert_eq!(get("nether/tiles/0/0/0.png", TOKEN).await.status(), 404);

    // 3B: dünya yeniden yazılınca parça da yenilenir.
    let piece = async || {
        let response = get(solid, TOKEN).await;
        assert_eq!(
            response.headers()["content-type"],
            "application/octet-stream"
        );
        slice_proto::solid::Piece::read(&response.bytes().await.unwrap()).unwrap()
    };
    let before = piece().await;
    assert!(!before.solid.is_empty());
    assert_eq!(piece().await, before);
    assert_eq!(get("overworld/solid/99/0.bin", TOKEN).await.status(), 404);
    assert_eq!(get("overworld/solid/0/0.png", TOKEN).await.status(), 404);
    let told = async |c: &mut Client| {
        c.event(|e| match e {
            Event::Tiles { tiles, .. } => {
                let ours = |t: &&Tile| (t.zoom, t.x, t.z) == (0, -1, 0);
                tiles.iter().find(ours).map(|_| tiles.len())
            }
            _ => None,
        })
        .await
    };
    c.events.clear();
    for (x, z) in (-12..-7).flat_map(|x| (8..13).map(move |z| (x, z))) {
        land.set(x, 70, z, "stone");
    }
    land.save(-1, 0);
    land.write(&region, synth::Format::New);
    told(c).await;
    let roofed = piece().await;
    assert_ne!(roofed, before);
    // Çatının altındaki değişiklik kuşbakışı görünmez, yine de duyurulur.
    c.events.clear();
    land.set(-10, 65, 10, "gold_block");
    land.save(-1, 0);
    land.write(&region, synth::Format::New);
    assert_eq!(told(c).await, 1, "yalnızca o karo");
    assert_ne!(piece().await, roofed);

    let ask = Ask::Places {
        server: id.clone(),
        world: World::Overworld,
        area: [100, 200, 106, 206],
    };
    let village = Place {
        kind: "minecraft:village_plains".into(),
        x: 105,
        z: 205,
        guess: false,
        name: None,
    };
    let places = vec![village];
    assert_eq!(c.ask(ask).await, Ok(Reply::Places { places }));
    let ask = Ask::Places {
        server: id.clone(),
        world: World::Overworld,
        area: [106, 0, 9999, 9999],
    };
    let places = Vec::new();
    assert_eq!(c.ask(ask).await, Ok(Reply::Places { places }));

    // Hazırlık sürerken silmek klasörü geride bırakmamalı.
    let stop = Ask::Stop { server: id.clone() };
    assert_eq!(c.ask(stop).await, Ok(Reply::Done));
    c.states(|s| *s == State::Stopped).await;
    area(c).await.unwrap();
    let delete = Ask::Delete {
        server: id,
        name: "Köy SMP".into(),
    };
    assert_eq!(c.ask(delete).await, Ok(Reply::Done));
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!folder.exists());
}

/// 3B'ye bakılırken kırılan blok: oyunun belleğinden diske, haberden yeni parçaya.
#[tokio::test]
async fn a_hidden_change_shows_within_seconds_while_someone_looks() {
    let mut w = world().await;
    let id = installed(&mut w).await;
    let c = &mut w.client;
    let folder = w.home.0.join("servers").join(&id.0);
    let mut land = synth::Synth::new();
    for (x, z) in (-32..32).flat_map(|x| (-32..32).map(move |z| (x, z))) {
        land.column(x, z, 0, 40, "netherrack");
        // Yarıklı tavan: altındaki değişiklik kuşbakışı görünmez, 3B'de görünür.
        if x.rem_euclid(4) != 0 {
            land.column(x, z, 60, 64, "netherrack");
        }
    }
    let region = folder.join("world/dimensions/minecraft/the_nether/region");
    land.write(&region, synth::Format::New);
    start(c, &id).await;
    c.console(&id, "gir").await;

    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let base = format!("http://{}/v1/servers/{}", w.address, id.0);
    let get = async |path: &str| {
        let request = http.get(format!("{base}/{path}"));
        let request = request.header("authorization", format!("Bearer {TOKEN}"));
        request.send().await.unwrap()
    };
    let bare = http.get(format!("{base}/look")).send().await.unwrap();
    assert_eq!(bare.status(), 401);
    let solid = async || {
        let answer = get("worlds/nether/solid/0/0.bin").await;
        answer.bytes().await.unwrap()
    };
    assert_eq!(get("look").await.status(), 204);
    let before = solid().await;
    let commands = || fs::read_to_string(folder.join("komutlar.txt")).unwrap_or_default();
    let saves = || commands().lines().filter(|l| *l == "save-all").count();

    // Birkaç kez: bir kaydın hemen ardına denk gelen değişiklik de beklemesin.
    let mut last = before;
    for (round, block) in ["oak_log", "air", "gold_block"].into_iter().enumerate() {
        tokio::time::sleep(Duration::from_millis(700 * round as u64)).await;
        land.set(10, 42, 10, block);
        land.save(0, 0);
        let waiting = folder.join("hazirlanan");
        land.write(&waiting, synth::Format::New);
        c.events.clear();
        fs::rename(&waiting, folder.join("bekleyen")).unwrap();
        let start = std::time::Instant::now();
        let found = |e: &Event| {
            let Event::Tiles { world, tiles, .. } = e else {
                return None;
            };
            let ours = |t: &Tile| (t.zoom, t.x, t.z) == (0, 0, 0);
            (*world == World::Nether && tiles.iter().any(ours)).then_some(())
        };
        // Kuyrukta önceki turdan haber kalmış olabilir.
        let now = loop {
            c.event(found).await;
            let now = solid().await;
            assert!(
                start.elapsed() < Duration::from_secs(20),
                "{block} hiç görünmedi"
            );
            if now != last {
                break now;
            }
        };
        println!("{block}: {:.1?}", start.elapsed());
        assert!(
            start.elapsed() < Duration::from_secs(8),
            "{:?}",
            start.elapsed()
        );
        last = now;
        let _ = fs::remove_dir(folder.join("bekleyen"));
    }

    // Yetkili çevrimiçiyken sohbeti doldurulmaz.
    fs::write(folder.join("ops.json"), r#"[{"name":"ali","level":4}]"#).unwrap();
    tokio::time::sleep(Duration::from_millis(600)).await;
    let before = saves();
    tokio::time::sleep(Duration::from_secs(6)).await;
    assert_eq!(saves(), before);
    // Oyuna konsolu gösterme denmişse sakıncası yok.
    let properties = folder.join("server.properties");
    let text = fs::read_to_string(&properties).unwrap_or_default();
    fs::write(&properties, text + "\nbroadcast-console-to-ops=false\n").unwrap();
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert!(saves() > before);
}

/// Oyunun içinden gelen değişiklik: diske hiç yazılmadan, haberden yeni parçaya.
#[tokio::test]
async fn live_blocks_reach_the_screen_at_once() {
    let mut w = world().await;
    let id = installed(&mut w).await;
    let folder = w.home.0.join("servers").join(&id.0);
    let mut land = synth::Synth::new();
    for (x, z) in (-32..64).flat_map(|x| (-32..64).map(move |z| (x, z))) {
        land.column(x, z, 0, 40, "netherrack");
    }
    let region = folder.join("world/dimensions/minecraft/the_nether/region");
    land.write(&region, synth::Format::New);
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let base = format!("http://{}/v1/servers/{}/worlds/nether", w.address, id.0);
    let get = async |path: &str| {
        let request = http.get(format!("{base}/{path}"));
        let request = request.header("authorization", format!("Bearer {TOKEN}"));
        request.send().await.unwrap().bytes().await.unwrap()
    };
    let mut last = get("solid/0/0.bin").await;
    let mut times = Vec::new();
    for round in 0..12 {
        // Patlama: tek seferde binlerce blok.
        let block = (round % 2 == 1).then(|| "minecraft:netherrack".to_owned());
        let changes = (0..4096).map(|i| slice_mcmap::BlockChange {
            x: 8 + i % 16,
            y: 24 + i / 256,
            z: 8 + i / 16 % 16,
            block: block.clone(),
        });
        let changes = changes.collect();
        w.client.events.clear();
        let start = std::time::Instant::now();
        let (maps, id, folder) = (w.service.maps(), id.clone(), folder.clone());
        let put = move || maps.live_blocks(&id, &folder, World::Nether, changes);
        tokio::task::spawn_blocking(put).await.unwrap();
        let ours = |e: &Event| match e {
            Event::Tiles { world, tiles, .. } => {
                let piece = |t: &Tile| (t.zoom, t.x, t.z) == (255, 0, 0);
                (*world == World::Nether && tiles.iter().any(piece)).then_some(())
            }
            _ => None,
        };
        w.client.event(ours).await;
        let heard = start.elapsed();
        let now = get("solid/0/0.bin").await;
        times.push((start.elapsed(), heard));
        assert_ne!(now, last, "{round}");
        last = now;
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    times.sort();
    println!(
        "ortanca {:.1?} (haber {:.1?}), en kötü {:.1?}",
        times[6].0, times[6].1, times[11].0
    );
    assert!(times[6].0 < Duration::from_millis(300), "{times:?}");
}

/// Yönetim protokolü varken sık kayıt oradan istenir; yetkili çevrimiçiyken de konsola yazılmaz.
#[tokio::test]
async fn looking_closely_saves_through_the_quiet_door() {
    use tokio_tungstenite::tungstenite::Message as Frame;
    let mut w = world().await;
    let id = installed(&mut w).await;
    let folder = w.home.0.join("servers").join(&id.0);
    fs::write(folder.join("ops.json"), r#"[{"name":"Ali","level":4}]"#).unwrap();
    let c = &mut w.client;
    start(c, &id).await;
    c.console(&id, "gir").await;
    let properties = fs::read_to_string(folder.join("server.properties")).unwrap();
    let mut lines = properties.lines();
    let port = lines.find_map(|line| line.strip_prefix("management-server-port="));
    let port: u16 = port.unwrap().parse().unwrap();
    let door = tokio::net::TcpListener::bind(("127.0.0.1", port))
        .await
        .unwrap();
    let on = Arc::new(AtomicBool::new(true));
    let count = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let (open, saved) = (on.clone(), count.clone());
    tokio::spawn(async move {
        let (stream, _) = door.accept().await.unwrap();
        let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
        while let Some(Ok(message)) = socket.next().await {
            let Ok(text) = message.to_text() else { return };
            let asked: serde_json::Value = serde_json::from_str(text).unwrap();
            let result = match asked["method"].as_str().unwrap() {
                "minecraft:serversettings/autosave" => open.load(Ordering::SeqCst),
                "minecraft:server/save" => {
                    assert_eq!(asked["params"]["flush"], false);
                    saved.fetch_add(1, Ordering::SeqCst);
                    true
                }
                other => panic!("{other}"),
            };
            let reply = serde_json::json!({"jsonrpc": "2.0", "id": asked["id"], "result": result});
            socket.send(Frame::text(reply.to_string())).await.unwrap();
        }
    });
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let look = http.get(format!("http://{}/v1/servers/{}/look", w.address, id.0));
    let look = look.header("authorization", format!("Bearer {TOKEN}"));
    let log = || fs::read_to_string(folder.join("komutlar.txt")).unwrap_or_default();
    // Bakılmadan sorulmaz.
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(count.load(Ordering::SeqCst), 0);
    let typed = log().matches("save-all").count();
    look.send().await.unwrap();
    tokio::time::sleep(Duration::from_secs(10)).await;
    let done = count.load(Ordering::SeqCst);
    assert!((4..=11).contains(&done), "{done}");
    // Kayıt kapalı: ne oradan ne konsoldan.
    on.store(false, Ordering::SeqCst);
    tokio::time::sleep(Duration::from_secs(6)).await;
    assert!(count.load(Ordering::SeqCst) <= done + 1);
    assert_eq!(log().matches("save-all").count(), typed);
}

// ---- Yedekler ----

impl Client {
    /// Süren yedekleme işi bitene kadar bekler.
    async fn work(&mut self) -> Result<(), String> {
        self.event(|e| match e {
            Event::BackupWork {
                work: None, error, ..
            } => Some(error.clone().map_or(Ok(()), Err)),
            _ => None,
        })
        .await
    }

    async fn step(&mut self, wanted: &str) {
        self.event(|e| match e {
            Event::BackupWork { work: Some(w), .. } if w.step == wanted => Some(()),
            _ => None,
        })
        .await;
    }

    async fn done(&mut self, ask: Ask) {
        assert_eq!(self.ask(ask).await, Ok(Reply::Done));
    }

    async fn backups(&mut self, server: &ServerId) -> Vec<Backup> {
        let ask = Ask::Backups {
            server: server.clone(),
        };
        match self.ask(ask).await {
            Ok(Reply::Backups { backups, .. }) => backups,
            other => panic!("{other:?}"),
        }
    }

    async fn stop(&mut self, server: &ServerId) {
        self.events.clear();
        self.done(Ask::Stop {
            server: server.clone(),
        })
        .await;
        self.states(|s| *s == State::Stopped).await;
    }
}

fn back_up(server: &ServerId) -> Ask {
    Ask::BackUp {
        server: server.clone(),
    }
}

fn restore(server: &ServerId, backup: &str) -> Ask {
    Ask::Restore {
        server: server.clone(),
        backup: backup.into(),
    }
}

/// Sahte sunucunun aldığı kayıt komutları.
fn saves(folder: &Path) -> Vec<String> {
    let text = fs::read_to_string(folder.join("komutlar.txt")).unwrap_or_default();
    let ours = |l: &&str| l.starts_with("save-") || *l == "stop";
    text.lines().filter(ours).map(str::to_owned).collect()
}

fn small_world(folder: &Path) {
    let mut land = synth::Synth::new();
    for (x, z) in (-32..32).flat_map(|x| (-32..32).map(move |z| (x, z))) {
        land.set(x, 64, z, "minecraft:grass_block");
    }
    let region = folder.join("world/dimensions/minecraft/overworld/region");
    land.write(&region, synth::Format::New);
}

/// Kopyası bir süre alan seyrek dosya; yer kaplamaz.
fn slow_world(folder: &Path) {
    fs::create_dir_all(folder.join("world")).unwrap();
    let file = fs::File::create(folder.join("world/buyuk.mca")).unwrap();
    file.set_len(600 * 1024 * 1024).unwrap();
}

fn reasons(backups: &[Backup]) -> Vec<BackupReason> {
    backups.iter().map(|b| b.reason).collect()
}

#[tokio::test]
async fn an_open_server_is_backed_up_and_restored() {
    let mut w = world().await;
    let id = installed(&mut w).await;
    let c = &mut w.client;
    let folder = w.home.0.join("servers").join(&id.0);
    start(c, &id).await;
    small_world(&folder);
    fs::write(folder.join("world/not.txt"), "eski").unwrap();
    c.console(&id, "gir").await;
    let placed = |e: &Event| match e {
        Event::Players { players, .. } => players.iter().find(|p| p.position.is_some()).map(|_| ()),
        _ => None,
    };
    c.event(placed).await;

    c.done(back_up(&id)).await;
    c.work().await.unwrap();
    assert_eq!(saves(&folder), ["save-off", "save-all flush", "save-on"]);
    assert!(!folder.join("slice-kayit-kapali").exists());
    let backups = c.backups(&id).await;
    let [backup] = backups.as_slice() else {
        panic!("{backups:?}")
    };
    assert_eq!((backup.reason, backup.players), (BackupReason::Manual, 1));
    assert_eq!(backup.version, "Paper 26.3");
    let history = Ask::History {
        server: id.clone(),
        limit: 1000,
    };
    let Ok(Reply::History { lines }) = c.ask(history).await else {
        panic!()
    };
    let noise = |l: &Line| l.text.contains("saving") || l.text.starts_with("Sav");
    assert!(!lines.iter().any(noise), "{lines:?}");

    // Resim
    let base = format!("http://{}/v1/servers/{}/backups", w.address, id.0);
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let url = format!("{base}/{}.png", backup.id);
    assert_eq!(client.get(&url).send().await.unwrap().status(), 401);
    let get = async |url: &str| client.get(url).bearer_auth(TOKEN).send().await.unwrap();
    assert_eq!(get(&format!("{base}/baska.png")).await.status(), 404);
    assert_eq!(get(&format!("{base}/..%2Fplan.png")).await.status(), 404);
    let png = get(&url).await.bytes().await.unwrap();
    let size: Vec<_> = [16, 20]
        .map(|at| u32::from_be_bytes(png[at..at + 4].try_into().unwrap()))
        .into();
    assert_eq!(size, [1536, 1024]);

    // Geri dönüş
    assert!(c.ask(restore(&id, &backup.id)).await.is_err());
    c.stop(&id).await;
    for bad in ["", "../x", "yok"] {
        assert!(c.ask(restore(&id, bad)).await.is_err(), "{bad}");
    }
    fs::write(folder.join("world/not.txt"), "yeni").unwrap();
    fs::write(folder.join("world/sonradan.txt"), "x").unwrap();
    fs::create_dir_all(folder.join("logs")).unwrap();
    fs::write(folder.join("logs/latest.log"), "x").unwrap();
    c.events.clear();
    c.done(restore(&id, &backup.id)).await;
    c.work().await.unwrap();
    let text = |name: &str| fs::read_to_string(folder.join(name)).unwrap();
    assert_eq!(text("world/not.txt"), "eski");
    assert!(!folder.join("world/sonradan.txt").exists());
    assert_eq!(text("eula.txt"), "eula=true\n");
    assert!(folder.join("logs/latest.log").exists());
    assert_eq!(names(&w.home.0.join("servers")), [id.0.as_str()]);
    let backups = c.backups(&id).await;
    assert_eq!(
        reasons(&backups),
        [BackupReason::Manual, BackupReason::BeforeRestore]
    );

    // Geri dönüşün de geri dönüşü var, sunucu da açılıyor.
    c.done(restore(&id, &backups[1].id)).await;
    c.work().await.unwrap();
    assert_eq!(text("world/not.txt"), "yeni");
    c.events.clear();
    start(c, &id).await;
    c.stop(&id).await;
}

#[tokio::test]
async fn a_broken_or_foreign_backup_changes_nothing() {
    let mut w = world().await;
    let id = installed(&mut w).await;
    let c = &mut w.client;
    let folder = w.home.0.join("servers").join(&id.0);
    small_world(&folder);
    let record = folder.join("slice.json");
    let mine = fs::read_to_string(&record).unwrap();
    let mut made = Vec::new();
    // 7. yapı indirilebilir, 6. yapı kaynakta yok.
    for build in ["8", "7", "6"] {
        let text = mine.replace("\"build\": 8", &format!("\"build\": {build}"));
        fs::write(&record, text).unwrap();
        c.done(back_up(&id)).await;
        c.work().await.unwrap();
        made = c.backups(&id).await;
    }
    fs::write(&record, &mine).unwrap();
    fs::write(folder.join("simdiki"), "x").unwrap();

    let zip = w
        .home
        .0
        .join("backups")
        .join(&id.0)
        .join(format!("{}.zip", made[0].id));
    let mut bytes = fs::read(&zip).unwrap();
    let middle = bytes.len() / 3;
    bytes[middle] ^= 0xff;
    fs::write(&zip, bytes).unwrap();
    c.done(restore(&id, &made[0].id)).await;
    let error = c.work().await.unwrap_err();
    assert!(error.contains("bozuk"), "{error}");

    c.done(restore(&id, &made[2].id)).await;
    let error = c.work().await.unwrap_err();
    assert!(error.contains("indirilemedi"), "{error}");
    assert!(folder.join("simdiki").exists());
    assert_eq!(c.backups(&id).await.len(), 3, "boşuna yedek alındı");
    assert_eq!(names(&w.home.0.join("servers")), [id.0.as_str()]);

    c.done(restore(&id, &made[1].id)).await;
    c.work().await.unwrap();
    assert!(!folder.join("simdiki").exists());
    assert!(
        fs::read_to_string(&record)
            .unwrap()
            .contains("\"build\": 7")
    );
    assert_eq!(fs::read(folder.join("server.jar")).unwrap(), JAR);
}

#[tokio::test]
async fn stopping_mid_copy_turns_saving_on_and_leaves_no_half_backup() {
    let mut w = world().await;
    let id = installed(&mut w).await;
    let c = &mut w.client;
    let folder = w.home.0.join("servers").join(&id.0);
    slow_world(&folder);
    start(c, &id).await;
    c.done(back_up(&id)).await;
    c.step("Kopyalanıyor").await;
    assert!(folder.join("slice-kayit-kapali").exists());
    assert!(c.ask(back_up(&id)).await.unwrap_err().contains("sürüyor"));
    // Yeniden başlatma yedeğin bırakılmasını bekler, sonra açar.
    c.done(Ask::Restart { server: id.clone() }).await;
    assert!(c.work().await.unwrap_err().contains("kapandı"));
    let running = |e: &Event| match e {
        Event::Server { server } => matches!(server.state, State::Running { .. }).then_some(()),
        _ => None,
    };
    c.event(running).await;
    assert_eq!(
        saves(&folder),
        ["save-off", "save-all flush", "save-on", "stop"]
    );
    let shelf = w.home.0.join("backups").join(&id.0);
    assert_eq!(names(&shelf), [""; 0]);

    // Kullanıcının kapattığı kayıt kapalı kalır.
    fs::remove_file(folder.join("world/buyuk.mca")).unwrap();
    c.console(&id, "save-off").await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    c.done(back_up(&id)).await;
    c.work().await.unwrap();
    assert_eq!(saves(&folder).last().unwrap(), "save-all flush");

    // Servis kapanırken yarım yedek kalmaz.
    slow_world(&folder);
    c.done(back_up(&id)).await;
    c.step("Kopyalanıyor").await;
    w.service.shutdown().await;
    assert_eq!(w.service.shelf(&id).list().len(), 1);
    assert_eq!(names(&shelf).len(), 2, "zip ve bilgisi");
}

#[tokio::test]
async fn one_job_at_a_time() {
    let mut w = world().await;
    let id = installed(&mut w).await;
    let c = &mut w.client;
    c.done(back_up(&id)).await;
    c.work().await.unwrap();
    let first = c.backups(&id).await.remove(0);
    slow_world(&w.home.0.join("servers").join(&id.0));
    c.done(back_up(&id)).await;
    c.step("Kopyalanıyor").await;
    let server = id.clone();
    for ask in [
        Ask::Start { server: id.clone() },
        Ask::Update {
            server: id.clone(),
            version: None,
        },
        Ask::Delete {
            server: id.clone(),
            name: "Köy SMP".into(),
        },
        Ask::DeleteBackup {
            server,
            backup: first.id.clone(),
        },
        restore(&id, &first.id),
        back_up(&id),
    ] {
        let error = c.ask(ask.clone()).await.unwrap_err();
        assert!(error.contains("sürüyor"), "{ask:?}: {error}");
    }
    c.work().await.unwrap();
    c.done(Ask::DeleteBackup {
        server: id.clone(),
        backup: first.id,
    })
    .await;
    assert_eq!(c.backups(&id).await.len(), 1);
}

#[tokio::test]
async fn a_full_disk_stops_backups_and_updates() {
    let mut w = world_with(|config| config.free_space = |_| Some(1024)).await;
    let id = installed(&mut w).await;
    let c = &mut w.client;
    let folder = w.home.0.join("servers").join(&id.0);
    start(c, &id).await;
    c.done(back_up(&id)).await;
    let error = c.work().await.unwrap_err();
    assert!(error.contains("yeterli yer yok"), "{error}");
    assert_eq!(saves(&folder), [""; 0], "yer yokken oyuna dokunuldu");
    c.stop(&id).await;

    w.newer.store(true, Ordering::SeqCst);
    c.done(Ask::Update {
        server: id.clone(),
        version: None,
    })
    .await;
    let error = c.work().await.unwrap_err();
    assert!(error.starts_with("Güncellenmedi"), "{error}");
    let record = fs::read_to_string(folder.join("slice.json")).unwrap();
    assert!(record.contains("\"build\": 8"), "{record}");
}

#[tokio::test]
async fn updating_backs_up_first() {
    let mut w = world().await;
    let id = installed(&mut w).await;
    let c = &mut w.client;
    w.newer.store(true, Ordering::SeqCst);
    c.done(Ask::Update {
        server: id.clone(),
        version: None,
    })
    .await;
    c.work().await.unwrap();
    let seen = c.states(|s| !matches!(s, State::Installing { .. })).await;
    assert_eq!(seen.last(), Some(&State::Stopped));
    let record = w.home.0.join("servers").join(&id.0).join("slice.json");
    assert!(
        fs::read_to_string(record)
            .unwrap()
            .contains("\"build\": 10")
    );
    assert_eq!(reasons(&c.backups(&id).await), [BackupReason::BeforeUpdate]);

    // Silinen sunucunun yedekleri durur, kimliği yenisine verilmez.
    c.done(Ask::Delete {
        server: id.clone(),
        name: "Köy SMP".into(),
    })
    .await;
    assert_eq!(w.service.shelf(&id).list().len(), 1);
    let create = Ask::Create {
        server: new_server(),
    };
    let Ok(Reply::Created { server }) = c.ask(create).await else {
        panic!()
    };
    assert_eq!(server.id.0, "koy-smp-2");
}

#[tokio::test]
async fn the_plan_backs_up_only_when_someone_played() {
    const HOUR: u64 = 3_600_000;
    let mut w = world().await;
    let id = installed(&mut w).await;
    let c = &mut w.client;
    let plan = |every_hours, keep| Ask::PlanBackups {
        server: id.clone(),
        plan: BackupPlan { every_hours, keep },
    };
    assert!(c.ask(plan(Some(0), 2)).await.is_err());
    assert!(c.ask(plan(Some(1), 0)).await.is_err());
    c.done(plan(Some(6), 2)).await;
    let shelf = w.service.shelf(&id);
    let now = files::now_ms();

    w.service.back_up_due(now + HOUR).await;
    assert_eq!(shelf.list().len(), 0, "kapalı sunucu");
    start(c, &id).await;
    w.service.back_up_due(now + HOUR).await;
    assert_eq!(shelf.list().len(), 0, "kimse oynamadı");
    c.done(back_up(&id)).await;
    c.work().await.unwrap();

    c.console(&id, "gir").await;
    c.event(|e| matches!(e, Event::Players { players, .. } if !players.is_empty()).then_some(()))
        .await;
    w.service.back_up_due(now + HOUR).await;
    assert_eq!(shelf.list().len(), 1, "zamanı gelmedi");
    // Bilgisayar günlerce uyumuş olsa da tek yedek.
    w.service.back_up_due(now + 100 * HOUR).await;
    assert_eq!(shelf.list().len(), 2);
    w.service.back_up_due(files::now_ms() + HOUR).await;
    assert_eq!(shelf.list().len(), 2);
    for _ in 0..2 {
        w.service.back_up_due(files::now_ms() + 7 * HOUR).await;
    }
    // Üç zamanlıdan ikisi kalır, elle alınana dokunulmaz.
    let kept = reasons(&shelf.list());
    let two = [
        BackupReason::Manual,
        BackupReason::Scheduled,
        BackupReason::Scheduled,
    ];
    assert_eq!(kept, two);

    c.done(plan(None, 2)).await;
    w.service.back_up_due(files::now_ms() + 7 * HOUR).await;
    assert_eq!(shelf.list().len(), 3);
}

/// Servis yedeğin ortasında çöktüyse yenisi kaydın kapalı kaldığını söyler.
#[tokio::test]
async fn a_crash_during_a_backup_is_reported() {
    let mut w = world().await;
    let id = installed(&mut w).await;
    let c = &mut w.client;
    slow_world(&w.home.0.join("servers").join(&id.0));
    start(c, &id).await;
    c.done(back_up(&id)).await;
    c.step("Kopyalanıyor").await;
    let sources = upstream(w.corrupt.clone(), w.newer.clone()).await;
    let second = Service::open(config(&w.home.0, sources)).unwrap();
    let state = &second.servers()[0].state;
    assert!(
        matches!(state, State::Crashed { reason } if reason.contains("kaydetmiyor")),
        "{state:?}"
    );
    w.service.shutdown().await;
}

// ---- Eklentiler ----

#[derive(Default)]
struct Shop {
    /// Kapalıysa her isteğe 503.
    offline: AtomicBool,
    /// Sıradaki isteğe 429.
    limited: AtomicBool,
    /// "ana" projesinin 2.0'ı yayımlandı mı?
    second: AtomicBool,
    /// Gelen adresler ve gövdeler.
    asked: std::sync::Mutex<Vec<String>>,
}

fn plugin_jar(name: &str, version: &str) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    zip.start_file("plugin.yml", options).unwrap();
    write!(zip, "name: {name}\nversion: {version}\nmain: a.B\n").unwrap();
    zip.finish().unwrap().into_inner()
}

fn mod_jar(name: &str, version: &str) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    zip.start_file("fabric.mod.json", options).unwrap();
    write!(
        zip,
        r#"{{"id":"{name}","name":"{name}","version":"{version}"}}"#
    )
    .unwrap();
    zip.finish().unwrap().into_inner()
}

fn sha512(bytes: &[u8]) -> String {
    files::hex(&sha2::Sha512::digest(bytes))
}

/// (proje, sürüm, tür, tarih, dosya adı, gerektirdikleri)
type Release = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static [&'static str],
);

const RELEASES: [Release; 12] = [
    ("modapi", "1.0", "release", "2026-01-01", "Api.jar", &[]),
    (
        "modana",
        "1.0",
        "release",
        "2026-01-01",
        "Mod.jar",
        &["modapi"],
    ),
    (
        "Lu3KuzdV",
        "25.0",
        "release",
        "2026-01-01",
        "CoreProtect-25.0.jar",
        &[],
    ),
    (
        "ana",
        "1.0",
        "release",
        "2026-01-01",
        "Ana-1.0.jar",
        &["bir"],
    ),
    (
        "ana",
        "2.0",
        "release",
        "2026-02-01",
        "Ana-2.0.jar",
        &["bir"],
    ),
    ("ana", "3.0", "beta", "2026-03-01", "Ana-3.0.jar", &["bir"]),
    // Döngü: bir → iki → ana
    ("bir", "1.0", "beta", "2026-01-01", "Bir-1.0.jar", &["iki"]),
    (
        "iki",
        "1.0",
        "alpha",
        "2026-01-01",
        "Iki-1.0.jar",
        &["ana", "bir"],
    ),
    ("kotuad", "1.0", "release", "2026-01-01", "../kotu.jar", &[]),
    ("kotuozet", "1.0", "release", "2026-01-01", "Ozet.jar", &[]),
    ("baskayer", "1.0", "release", "2026-01-01", "Yer.jar", &[]),
    (
        "eklentidegil",
        "1.0",
        "release",
        "2026-01-01",
        "Degil.jar",
        &[],
    ),
];

fn release_file(project: &str, version: &str) -> Vec<u8> {
    match project {
        "eklentidegil" => b"duz dosya".to_vec(),
        _ if project.starts_with("mod") => mod_jar(project, version),
        _ => plugin_jar(project, version),
    }
}

impl Shop {
    fn answer(&self, base: &str, uri: &str, body: &str) -> axum::response::Response {
        self.asked.lock().unwrap().push(format!("{uri} {body}"));
        if self.offline.load(Ordering::SeqCst) {
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
        if self.limited.swap(false, Ordering::SeqCst) {
            return (StatusCode::TOO_MANY_REQUESTS, [("retry-after", "2")]).into_response();
        }
        let project = |id: &str| {
            serde_json::json!({"id": id, "slug": id, "title": format!("Adı {id}"), "downloads": 7,
                "client_side": if id == "modapi" { "required" } else { "optional" },
                "server_side": if id == "modistemci" { "unsupported" } else { "required" },
                "icon_url": (id == "ana").then(|| format!("{base}/simge"))})
        };
        let version = |r: &Release| {
            let file = release_file(r.0, r.1);
            let host = if r.0 == "baskayer" {
                "http://ornek.com"
            } else {
                base
            };
            let hash = if r.0 == "kotuozet" {
                sha512(b"baska")
            } else {
                sha512(&file)
            };
            let needs = r.5.iter().map(|p| {
                serde_json::json!({"project_id": p, "version_id": null, "file_name": null,
                    "dependency_type": "required"})
            });
            serde_json::json!({"id": format!("{}-{}", r.0, r.1.replace('.', "")),
                "project_id": r.0, "version_number": r.1, "version_type": r.2,
                "date_published": r.3, "loaders": [if r.0.starts_with("mod") { "fabric" } else { "paper" }], "game_versions": ["26.3"],
                "dependencies": needs.collect::<Vec<_>>(),
                "files": [{"url": format!("{host}/dosya/{}/{}", r.0, r.1), "filename": r.4,
                    "primary": true, "size": file.len(), "hashes": {"sha512": hash}}]})
        };
        let second = self.second.load(Ordering::SeqCst);
        let shown = RELEASES.iter().filter(|r| second || r.1 != "2.0");
        let path = uri.split('?').next().unwrap();
        let parts: Vec<_> = path.trim_start_matches('/').split('/').collect();
        let json = match parts.as_slice() {
            ["search"] => serde_json::json!({"total_hits": 41, "hits": [
                {"project_id": "ana", "title": "Adı ana", "description": "a", "author": "ali",
                 "downloads": 7, "icon_url": format!("{base}/simge")}]}),
            ["project", "yok"] => return StatusCode::NOT_FOUND.into_response(),
            ["project", id] => project(id),
            ["projects"] => ["ana", "bir", "iki", "modana", "modapi"]
                .map(project)
                .as_slice()
                .into(),
            ["project", id, "version"] => shown.filter(|r| r.0 == *id).map(version).collect(),
            ["version_files"] => {
                let found = RELEASES
                    .iter()
                    .map(|r| (sha512(&release_file(r.0, r.1)), version(r)));
                found.filter(|(hash, _)| body.contains(hash)).collect()
            }
            ["version_files", "update"] => {
                let mut latest =
                    shown.filter(|r| r.0 == "ana" && body.contains(&format!("[\"{}\"]", r.2)));
                let Some(latest) = latest.next_back() else {
                    return "{}".into_response();
                };
                let mine = RELEASES.iter().filter(|r| r.0 == "ana");
                let mine = mine.map(|r| sha512(&release_file(r.0, r.1)));
                let mine = mine.filter(|hash| body.contains(hash));
                mine.map(|hash| (hash, version(latest))).collect()
            }
            ["dosya", project, number] => return release_file(project, number).into_response(),
            ["images-v2", "versions.json"] => {
                serde_json::json!({"versions": ["26.2", "1.21.1"], "base": "1.21.1"})
            }
            ["images-v2", "1.21.1", "bozuk.png"] => return "<html>".into_response(),
            ["simge"] | ["images-v2", "1.21.1", "bread.png"] => {
                let mut png = std::io::Cursor::new(Vec::new());
                image::RgbImage::new(300, 300)
                    .write_to(&mut png, image::ImageFormat::Png)
                    .unwrap();
                return png.into_inner().into_response();
            }
            _ => return StatusCode::NOT_FOUND.into_response(),
        };
        json.to_string().into_response()
    }
}

async fn world_with_shop(change: impl FnOnce(&mut Config)) -> (World1, Arc<Shop>) {
    let shop = Arc::new(Shop::default());
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (behind, root) = (shop.clone(), base.clone());
    let router = Router::new().fallback(move |request: Request| {
        let (behind, root) = (behind.clone(), root.clone());
        async move {
            let uri = request.uri().to_string();
            let body = axum::body::to_bytes(request.into_body(), 1 << 20)
                .await
                .unwrap();
            behind.answer(&root, &uri, std::str::from_utf8(&body).unwrap())
        }
    });
    tokio::spawn(async move { axum::serve(listener, router).await });
    let world = world_with(|config| {
        config.sources.modrinth = base.clone();
        config.sources.modrinth_files = base.clone();
        config.sources.items = base;
        change(config);
    });
    (world.await, shop)
}

impl Client {
    async fn plugins(&mut self, server: &ServerId) -> Vec<Plugin> {
        let ask = Ask::Plugins {
            server: server.clone(),
        };
        match self.ask(ask).await {
            Ok(Reply::Plugins { plugins, .. }) => plugins,
            other => panic!("{other:?}"),
        }
    }

    async fn offer(&mut self, server: &ServerId, project: &str) -> Result<PluginOffer, String> {
        let ask = Ask::PluginOffer {
            server: server.clone(),
            project: project.into(),
        };
        match self.ask(ask).await? {
            Reply::PluginOffer { offer } => Ok(offer),
            other => panic!("{other:?}"),
        }
    }

    async fn plugin_work(&mut self) -> Result<(), String> {
        self.event(|e| match e {
            Event::PluginWork {
                work: None, error, ..
            } => Some(error.clone().map_or(Ok(()), Err)),
            _ => None,
        })
        .await
    }

    async fn install(&mut self, server: &ServerId, project: &str) -> Result<(), String> {
        let offer = self.offer(server, project).await?;
        self.events.clear();
        self.done(Ask::InstallPlugin {
            server: server.clone(),
            project: offer.project,
            release: offer.release,
        })
        .await;
        self.plugin_work().await
    }
}

#[tokio::test]
async fn plugins_are_found_installed_updated_and_deleted() {
    let (mut w, shop) = world_with_shop(|_| {}).await;
    let id = installed(&mut w).await;
    let c = &mut w.client;
    let folder = w.home.0.join("servers").join(&id.0);
    let jars = || names(&folder.join("plugins"));

    let find = |text: &str| Ask::FindPlugins {
        server: id.clone(),
        text: text.into(),
        skip: 20,
    };
    let Ok(Reply::FoundPlugins { found, total }) = c.ask(find("köy & evi")).await else {
        panic!()
    };
    assert_eq!(
        (found[0].author.as_str(), found[0].installed, total),
        ("ali", false, 41)
    );
    let asked = shop.asked.lock().unwrap().last().unwrap().clone();
    for part in [
        "offset=20",
        "limit=20",
        "versions%3A26.3",
        "categories%3Abukkit",
        "%26+evi",
    ] {
        assert!(asked.contains(part), "{part}: {asked}");
    }

    // Öneri görülmeden kurulmaz.
    let install = Ask::InstallPlugin {
        server: id.clone(),
        project: "ana".into(),
        release: "ana-10".into(),
    };
    assert!(c.ask(install).await.unwrap_err().contains("yeniden açın"));
    let offer = c.offer(&id, "ana").await.unwrap();
    // 3.0 daha yeni ama beta; döngüdeki her proje bir kez.
    assert_eq!(
        (offer.version.as_str(), offer.channel),
        ("1.0", Channel::Release)
    );
    assert_eq!(offer.needs, ["Adı bir", "Adı iki"]);
    assert_eq!(
        (offer.author.as_str(), offer.page.as_str()),
        ("ali", "https://modrinth.com/plugin/ana")
    );

    start(c, &id).await;
    c.install(&id, "ana").await.unwrap();
    assert_eq!(jars(), ["Ana-1.0.jar", "Bir-1.0.jar", "Iki-1.0.jar"]);
    assert!(!folder.join("slice-eklenti").exists());
    assert!(
        c.backups(&id).await.is_empty(),
        "yeni kurulum yedek istemez"
    );
    let list = c.plugins(&id).await;
    assert_eq!(
        list.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
        ["ana", "bir", "iki"]
    );
    assert!(list.iter().all(|p| p.on && p.waits && p.project.is_some()));
    let Ok(Reply::FoundPlugins { found, .. }) = c.ask(find("")).await else {
        panic!()
    };
    assert!(found[0].installed);
    assert_eq!(c.offer(&id, "bir").await.unwrap().needs, [""; 0]);

    // Yeniden başlayınca beklemez.
    c.events.clear();
    c.done(Ask::Restart { server: id.clone() }).await;
    c.states(|s| matches!(s, State::Running { .. })).await;
    assert!(c.plugins(&id).await.iter().all(|p| !p.waits));

    let switch = |file: &str, on| Ask::SwitchPlugin {
        server: id.clone(),
        file: file.into(),
        on,
    };
    c.done(switch("Bir-1.0.jar", false)).await;
    assert_eq!(jars(), ["Ana-1.0.jar", "Bir-1.0.jar.kapali", "Iki-1.0.jar"]);
    for bad in ["../server.jar", "yok.jar", "Bir-1.0.jar.kapali"] {
        assert!(c.ask(switch(bad, false)).await.is_err(), "{bad}");
    }

    // Güncelleme: önce yedek, sonra tek sürüm.
    let update = |file: &str| Ask::UpdatePlugin {
        server: id.clone(),
        file: file.into(),
    };
    c.events.clear();
    c.done(update("Ana-1.0.jar")).await;
    assert!(c.plugin_work().await.unwrap_err().contains("güncel"));
    shop.second.store(true, Ordering::SeqCst);
    c.done(update("Ana-1.0.jar")).await;
    c.plugin_work().await.unwrap();
    assert_eq!(jars(), ["Ana-2.0.jar", "Bir-1.0.jar.kapali", "Iki-1.0.jar"]);
    fs::create_dir(folder.join("plugins/ana")).unwrap();
    c.done(Ask::DeletePlugin {
        server: id.clone(),
        file: "Ana-2.0.jar".into(),
    })
    .await;
    c.plugin_work().await.unwrap();
    assert_eq!(jars(), ["Bir-1.0.jar.kapali", "Iki-1.0.jar", "ana"]);
    let two = [BackupReason::BeforeUpdate, BackupReason::BeforeUpdate];
    assert_eq!(reasons(&c.backups(&id).await), two);

    // Hiçbir istekte sunucunun adı, kimliği ya da oyuncu yok.
    let asked = shop.asked.lock().unwrap().join("\n");
    assert!(
        !asked.contains("koy-smp") && !asked.contains("SMP"),
        "{asked}"
    );
}

#[tokio::test]
async fn dangerous_downloads_are_refused() {
    let (mut w, _shop) = world_with_shop(|_| {}).await;
    let id = installed(&mut w).await;
    let c = &mut w.client;
    let folder = w.home.0.join("servers").join(&id.0);
    for (project, reason) in [
        ("kotuad", "dosya adı"),
        ("baskayer", "Modrinth dışından"),
        ("kotuozet", "bozuk indi"),
        ("eklentidegil", "eklentisi değil"),
        ("yok", "404"),
        ("../search", "kimliği geçersiz"),
    ] {
        let error = c.install(&id, project).await.unwrap_err();
        assert!(error.contains(reason), "{project}: {error}");
        assert!(!folder.join("kotu.jar").exists());
        let left = fs::read_dir(folder.join("plugins"))
            .into_iter()
            .flatten()
            .count();
        assert_eq!(left, 0, "{project}");
        let drafts = fs::read_dir(folder.join("slice-eklenti"))
            .into_iter()
            .flatten()
            .count();
        assert_eq!(drafts, 0, "{project}");
    }

    // Aynı adı taşıyan, elle konmuş dosya ezilmez.
    fs::create_dir_all(folder.join("plugins")).unwrap();
    fs::write(folder.join("plugins/Iki-1.0.jar"), "benim").unwrap();
    let error = c.install(&id, "ana").await.unwrap_err();
    assert!(error.contains("zaten var"), "{error}");
    assert_eq!(names(&folder.join("plugins")), ["Iki-1.0.jar"]);
}

#[tokio::test]
async fn the_list_works_without_a_network() {
    let (mut w, shop) = world_with_shop(|_| {}).await;
    let id = installed(&mut w).await;
    let c = &mut w.client;
    let plugins = w.home.0.join("servers").join(&id.0).join("plugins");
    fs::create_dir_all(&plugins).unwrap();
    fs::write(plugins.join("Eski.jar"), plugin_jar("ana", "1.0")).unwrap();
    fs::write(plugins.join("Bozuk-3.jar"), "x").unwrap();
    shop.offline.store(true, Ordering::SeqCst);
    let list = c.plugins(&id).await;
    let brief: Vec<_> = list
        .iter()
        .map(|p| (p.name.as_str(), p.version.as_str(), p.project.is_some()))
        .collect();
    assert_eq!(brief, [("ana", "1.0", false), ("Bozuk", "3", false)]);
    assert!(c.offer(&id, "ana").await.unwrap_err().contains("503"));

    // Ağ gelince proje ve yeni sürüm kendiliğinden öğrenilir.
    shop.offline.store(false, Ordering::SeqCst);
    shop.second.store(true, Ordering::SeqCst);
    c.events.clear();
    c.plugins(&id).await;
    let known = c
        .event(|e| match e {
            Event::Plugins { plugins, .. } => plugins.iter().find(|p| p.newer.is_some()).cloned(),
            _ => None,
        })
        .await;
    assert_eq!(
        (known.project.as_deref(), known.newer.as_deref()),
        (Some("ana"), Some("2.0"))
    );

    // Tanınan dosya diske yazılır: servis yeniden açılınca ağ olmadan da bilinir.
    shop.offline.store(true, Ordering::SeqCst);
    let sources = upstream(w.corrupt.clone(), w.newer.clone()).await;
    let second = Service::open(config(&w.home.0, sources)).unwrap();
    let Ok(Reply::Plugins { plugins, .. }) =
        second.answer(Ask::Plugins { server: id.clone() }).await
    else {
        panic!()
    };
    assert_eq!(plugins[0].project.as_deref(), Some("ana"));

    // İstek sınırı: süre dolana kadar hiç sorulmaz.
    shop.offline.store(false, Ordering::SeqCst);
    shop.limited.store(true, Ordering::SeqCst);
    assert!(c.offer(&id, "ana").await.unwrap_err().contains("saniye"));
    let before = shop.asked.lock().unwrap().len();
    assert!(c.offer(&id, "ana").await.unwrap_err().contains("saniye"));
    assert_eq!(shop.asked.lock().unwrap().len(), before);
    tokio::time::sleep(Duration::from_millis(2100)).await;
    c.offer(&id, "ana").await.unwrap();
}

#[tokio::test]
async fn locked_plugins_change_when_the_server_closes() {
    // Windows gibi: yüklü dosya, süreç açıkken taşınamaz.
    static OPEN: AtomicBool = AtomicBool::new(false);
    let locked = |path: &Path| OPEN.load(Ordering::SeqCst) && path.ends_with("plugins/Ana-1.0.jar");
    let (mut w, shop) = world_with_shop(|config| config.plugin_locked = locked).await;
    let id = installed(&mut w).await;
    let c = &mut w.client;
    let folder = w.home.0.join("servers").join(&id.0);
    c.install(&id, "ana").await.unwrap();
    c.events.clear();
    start(c, &id).await;
    OPEN.store(true, Ordering::SeqCst);
    shop.second.store(true, Ordering::SeqCst);
    let update = Ask::UpdatePlugin {
        server: id.clone(),
        file: "Ana-1.0.jar".into(),
    };
    c.done(update.clone()).await;
    c.plugin_work().await.unwrap();
    let list = c.plugins(&id).await;
    assert_eq!(
        (list[0].file.as_str(), list[0].version.as_str()),
        ("Ana-1.0.jar", "2.0")
    );
    assert!(list[0].waits && !list[1].waits);
    c.done(update).await;
    assert!(c.plugin_work().await.unwrap_err().contains("bekliyor"));
    assert!(folder.join("plugins/Ana-1.0.jar").exists());

    OPEN.store(false, Ordering::SeqCst);
    c.stop(&id).await;
    assert_eq!(
        names(&folder.join("plugins")),
        ["Ana-2.0.jar", "Bir-1.0.jar", "Iki-1.0.jar"]
    );
    assert!(!folder.join("slice-eklenti").exists());
}

#[tokio::test]
async fn plugins_and_backups_do_not_overlap_and_backups_can_be_cancelled() {
    let (mut w, _shop) = world_with_shop(|_| {}).await;
    let id = installed(&mut w).await;
    let c = &mut w.client;
    let folder = w.home.0.join("servers").join(&id.0);
    c.install(&id, "ana").await.unwrap();
    slow_world(&folder);
    let cancel = Ask::CancelBackup { server: id.clone() };
    assert!(c.ask(cancel.clone()).await.is_err());

    c.done(back_up(&id)).await;
    c.step("Kopyalanıyor").await;
    let switch = Ask::SwitchPlugin {
        server: id.clone(),
        file: "Ana-1.0.jar".into(),
        on: false,
    };
    assert!(
        c.ask(switch)
            .await
            .unwrap_err()
            .contains("Yedekleme sürüyor")
    );
    c.done(cancel.clone()).await;
    assert!(c.work().await.unwrap_err().contains("ptal edildi"));
    assert_eq!(names(&w.home.0.join("backups").join(&id.0)), [""; 0]);

    c.done(Ask::DeletePlugin {
        server: id.clone(),
        file: "Ana-1.0.jar".into(),
    })
    .await;
    for ask in [back_up(&id), Ask::Start { server: id.clone() }] {
        assert!(
            c.ask(ask)
                .await
                .unwrap_err()
                .contains("Eklenti değişikliği")
        );
    }
    assert!(c.ask(cancel).await.is_err());
    c.plugin_work().await.unwrap();
    assert_eq!(
        names(&folder.join("plugins")),
        ["Bir-1.0.jar", "Iki-1.0.jar"]
    );
}

#[tokio::test]
async fn icons_are_small_and_cached() {
    let (w, shop) = world_with_shop(|_| {}).await;
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let url = |name: &str| format!("http://{}/v1/plugins/{name}", w.address);
    assert_eq!(
        client.get(url("ana.png")).send().await.unwrap().status(),
        401
    );
    let get = async |name: &str| {
        client
            .get(url(name))
            .bearer_auth(TOKEN)
            .send()
            .await
            .unwrap()
    };
    for missing in ["bir.png", "yok.png", "ana", "..%2Fana.png"] {
        assert_eq!(get(missing).await.status(), 404, "{missing}");
    }
    let png = get("ana.png").await.bytes().await.unwrap();
    assert_eq!(image::load_from_memory(&png).unwrap().width(), 128);
    shop.offline.store(true, Ordering::SeqCst);
    assert_eq!(get("ana.png").await.status(), 200);
}

// ---- İzin listesi ----

#[tokio::test]
async fn only_the_invited_may_enter() {
    let mut w = world().await;
    let id = installed(&mut w).await;
    let c = &mut w.client;
    let folder = w.home.0.join("servers").join(&id.0);
    let properties = || fs::read_to_string(folder.join("server.properties")).unwrap();
    assert!(properties().contains("white-list=true\n"));
    assert!(w.service.servers()[0].invite_only);

    let allow = |name: &str, on| Ask::Allow {
        server: id.clone(),
        name: name.into(),
        on,
    };
    let allowed = Ask::Allowed { server: id.clone() };
    let names = |names: &[&str]| {
        Ok(Reply::Allowed {
            names: names.iter().map(|n| n.to_string()).collect(),
        })
    };
    assert_eq!(c.ask(allowed.clone()).await, names(&[]));
    for bad in ["", "a b", "Ali\nstop", "@a"] {
        assert!(c.ask(allow(bad, true)).await.is_err(), "{bad:?}");
    }
    // Kapalıyken kimlik Mojang'dan gelir, ad doğru yazımıyla kaydedilir.
    assert!(c.ask(allow("yok", true)).await.unwrap_err().contains("yok"));
    c.done(allow("notch", true)).await;
    assert_eq!(c.ask(allowed.clone()).await, names(&["Notch"]));
    let list = fs::read_to_string(folder.join("whitelist.json")).unwrap();
    assert!(list.contains("069a79f4-44e9-4726-a5be-fca90e38aaf5"));
    c.done(allow("NOTCH", false)).await;
    assert_eq!(c.ask(allowed.clone()).await, names(&[]));

    let open_door = |on| Ask::Configure {
        server: id.clone(),
        change: Change {
            invite_only: Some(on),
            ..Change::default()
        },
    };
    c.done(open_door(false)).await;
    assert!(properties().contains("white-list=false\n"));
    c.done(open_door(true)).await;
    c.events.clear();

    start(c, &id).await;
    assert!(properties().contains("white-list=true\n"));
    c.console(&id, "kapi").await;
    c.console(&id, "kapi").await;
    let knocked = |e: &Event| match e {
        Event::Knock { name, .. } => Some(name.clone()),
        _ => None,
    };
    assert_eq!(c.event(knocked).await, "Baran");
    c.done(allow("Ali", true)).await;
    let listed = |e: &Event| match e {
        Event::Allowed { names, .. } => Some(names.clone()),
        _ => None,
    };
    assert_eq!(c.event(listed).await, ["Ali"]);
    assert!(c.ask(allow("yok", true)).await.unwrap_err().contains("yok"));
    c.done(allow("Ali", false)).await;
    assert_eq!(c.event(listed).await, [""; 0]);
    c.done(open_door(false)).await;
    let opened = |e: &Event| match e {
        Event::Server { server } => (!server.invite_only).then_some(()),
        _ => None,
    };
    c.event(opened).await;
    assert!(!c.events.iter().any(|e| knocked(e).is_some()));

    let history = Ask::History {
        server: id.clone(),
        limit: 1000,
    };
    let Ok(Reply::History { lines }) = c.ask(history).await else {
        panic!()
    };
    // Kapıdan dönen konsolda görünür, bizim komutların yanıtı görünmez.
    let count = |text: &str| lines.iter().filter(|l| l.text.contains(text)).count();
    assert_eq!(
        (
            count("not whitelisted"),
            count("the whitelist"),
            count("turned")
        ),
        (2, 0, 0)
    );
}

// ---- Zararlar ve simgeler ----

/// CoreProtect 25.0'ın SQLite düzeninde: Ali'nin evi, Yaman'ın yıktığı üç blok ve aldığı elmas.
const RECORDS: &str = "
    PRAGMA journal_mode = WAL;
    CREATE TABLE co_user (id INTEGER PRIMARY KEY ASC, time INTEGER, user TEXT, uuid TEXT);
    CREATE TABLE co_world (id INTEGER, world TEXT);
    CREATE TABLE co_material_map (id INTEGER, material TEXT);
    CREATE TABLE co_blockdata_map (id INTEGER, data TEXT);
    CREATE TABLE co_block (time INTEGER, user INTEGER, wid INTEGER, x INTEGER, y INTEGER,
        z INTEGER, type INTEGER, data INTEGER, meta BLOB, blockdata BLOB, action INTEGER,
        rolled_back INTEGER);
    CREATE INDEX block_index ON co_block (wid, x, z, time);
    CREATE TABLE co_container (time INTEGER, user INTEGER, wid INTEGER, x INTEGER, y INTEGER,
        z INTEGER, type INTEGER, data INTEGER, amount INTEGER, metadata BLOB, action INTEGER,
        rolled_back INTEGER);
    INSERT INTO co_user VALUES (1, 0, 'Ali', ''), (2, 0, 'Yaman', '');
    INSERT INTO co_world VALUES (1, 'world');
    INSERT INTO co_material_map VALUES (1, 'minecraft:red_wool'), (2, 'minecraft:chest'),
        (3, 'minecraft:diamond');
    WITH now(t) AS (SELECT unixepoch()), n(x) AS (VALUES (0), (1), (2))
        INSERT INTO co_block SELECT t - 900, 1, 1, x, 64, 0, 1, 0, NULL, NULL, 1, 0 FROM now, n;
    INSERT INTO co_block VALUES (unixepoch() - 900, 1, 1, 4, 64, 0, 2, 0, NULL, NULL, 1, 0);
    WITH now(t) AS (SELECT unixepoch()), n(x) AS (VALUES (0), (1), (2))
        INSERT INTO co_block SELECT t - 60 + x, 2, 1, x, 64, 0, 1, 0, NULL, NULL, 0, 0 FROM now, n;
    INSERT INTO co_container VALUES (unixepoch() - 50, 2, 1, 4, 64, 0, 3, 0, 4, NULL, 0, 0);";

impl Client {
    async fn harms(&mut self, server: &ServerId) -> (Recorder, Vec<Harm>) {
        let ask = Ask::Harms {
            server: server.clone(),
        };
        match self.ask(ask).await {
            Ok(Reply::Harms { recorder, harms }) => (recorder, harms),
            other => panic!("{other:?}"),
        }
    }

    async fn harm_work(&mut self) -> Result<(), String> {
        self.event(|e| match e {
            Event::HarmWork {
                work: None, error, ..
            } => Some(error.clone().map_or(Ok(()), Err)),
            _ => None,
        })
        .await
    }
}

#[tokio::test]
async fn harm_is_shown_undone_and_redone() {
    let mut w = world().await;
    let id = installed(&mut w).await;
    let c = &mut w.client;
    let folder = w.home.0.join("servers").join(&id.0);
    assert_eq!(c.harms(&id).await, (Recorder::Missing, vec![]));
    let plugin = folder.join("plugins/CoreProtect");
    fs::create_dir_all(&plugin).unwrap();
    fs::write(
        folder.join("plugins/cp.jar"),
        plugin_jar("CoreProtect", "25.0"),
    )
    .unwrap();
    assert_eq!(c.harms(&id).await.0, Recorder::Waits);
    fs::write(plugin.join("config.yml"), "database-type: sqlite\n").unwrap();
    fs::write(plugin.join("database.db"), "bozuk ".repeat(500)).unwrap();
    let (broken, _) = c.harms(&id).await;
    assert!(
        matches!(&broken, Recorder::Broken { reason } if reason.contains("bozuk")),
        "{broken:?}"
    );
    fs::remove_file(plugin.join("database.db")).unwrap();
    let db = rusqlite::Connection::open(plugin.join("database.db")).unwrap();
    db.execute_batch(RECORDS).unwrap();

    let (recorder, harms) = c.harms(&id).await;
    assert_eq!((recorder, harms.len()), (Recorder::Ready, 1));
    let harm = harms[0].clone();
    assert_eq!(
        (harm.victim.as_str(), harm.broken, harm.steps),
        ("Ali", 3, 3)
    );
    let undo = |items_only| Ask::UndoHarm {
        server: id.clone(),
        harm: harm.id.clone(),
        items_only,
    };
    let redo = Ask::RedoHarm {
        server: id.clone(),
        harm: harm.id.clone(),
    };
    assert!(
        c.ask(undo(false))
            .await
            .unwrap_err()
            .contains("açık olmalı")
    );

    small_world(&folder);
    c.events.clear();
    start(c, &id).await;

    // Resimler: ilk karede ev var, sonda yok.
    let base = format!("http://{}/v1/servers/{}/harms/{}", w.address, id.0, harm.id);
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let get = async |name: &str| {
        let request = client.get(format!("{base}/{name}")).bearer_auth(TOKEN);
        request.send().await.unwrap()
    };
    let bare = client.get(format!("{base}/0.png")).send().await.unwrap();
    assert_eq!(bare.status(), 401);
    for missing in ["4.png", "-1.png", "x.png", "0"] {
        assert_eq!(get(missing).await.status(), 404, "{missing}");
    }
    let mut frames = Vec::new();
    for name in ["0.png", "3.png", "now.png"] {
        let png = get(name).await.bytes().await.unwrap();
        frames.push(image::load_from_memory(&png).unwrap().into_rgb8());
    }
    let [x0, z0, x1, _] = harm.view;
    assert_eq!(frames[0].width(), 1536);
    let scale = 1536 / (x1 - x0);
    let pixel = |frame: &image::RgbImage| {
        *frame.get_pixel(
            ((1 - x0) * scale + scale / 2) as u32,
            (-z0 * scale + scale / 2) as u32,
        )
    };
    assert!(pixel(&frames[0])[0] > pixel(&frames[0])[1], "kırmızı yün");
    assert_ne!(pixel(&frames[0]), pixel(&frames[1]));
    // Kareler bir kez, `now` ise her zaman taze kayıt ister.
    assert_eq!(saves(&folder), ["save-all", "save-all"]);

    let ghost = Ask::UndoHarm {
        server: id.clone(),
        harm: "yok".into(),
        items_only: false,
    };
    c.done(ghost).await;
    assert!(c.harm_work().await.unwrap_err().contains("artık"));
    c.done(redo.clone()).await;
    assert!(c.harm_work().await.unwrap_err().contains("geri alınmamış"));

    c.done(undo(true)).await;
    assert!(
        c.ask(back_up(&id))
            .await
            .unwrap_err()
            .contains("Geri alma sürüyor")
    );
    c.harm_work().await.unwrap();
    assert_eq!(c.harms(&id).await.1[0].state, HarmState::ItemsBack);
    c.done(undo(false)).await;
    let news = c
        .event(|e| match e {
            Event::Harms { harms, .. } => Some(harms[0].state),
            _ => None,
        })
        .await;
    assert_eq!(news, HarmState::Undone);
    c.harm_work().await.unwrap();
    c.done(redo).await;
    c.harm_work().await.unwrap();
    assert_eq!(c.harms(&id).await.1[0].state, HarmState::Open);
    let log = fs::read_to_string(folder.join("komutlar.txt")).unwrap();
    let commands: Vec<_> = log.lines().filter(|l| l.starts_with("co ")).collect();
    assert_eq!(commands.len(), 3, "{commands:?}");
    assert!(commands[0].starts_with("co rollback u:Yaman t:"));
    assert!(
        commands[0].ends_with(" c:2,64,0 r:2x1x1 a:container"),
        "{}",
        commands[0]
    );

    // Reddedilen ve yarıda kesilen geri alma.
    for (mode, reason) in [("tanimiyor", "tanımadı"), ("yarida", "belli değil")] {
        c.stop(&id).await;
        fs::write(folder.join("sahte.txt"), mode).unwrap();
        c.events.clear();
        start(c, &id).await;
        c.done(undo(false)).await;
        let error = c.harm_work().await.unwrap_err();
        assert!(error.contains(reason), "{mode}: {error}");
        if mode == "tanimiyor" {
            continue;
        }
        assert_eq!(c.harms(&id).await.1[0].state, HarmState::Open);
    }
}

#[tokio::test]
async fn the_recorder_is_installed_with_readable_records() {
    let (mut w, _shop) = world_with_shop(|_| {}).await;
    let id = installed(&mut w).await;
    let c = &mut w.client;
    let folder = w.home.0.join("servers").join(&id.0).join("plugins");
    c.install(&id, "Lu3KuzdV").await.unwrap();
    let config = fs::read_to_string(folder.join("CoreProtect/config.yml")).unwrap();
    assert_eq!(config, "database-type: sqlite\n");
    assert_eq!(c.harms(&id).await.0, Recorder::Waits);
}

#[tokio::test]
async fn item_icons_are_fetched_once() {
    let (w, shop) = world_with_shop(|_| {}).await;
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let url = |name: &str| format!("http://{}/v1/items/{name}", w.address);
    assert_eq!(
        client.get(url("bread.png")).send().await.unwrap().status(),
        401
    );
    let get = async |name: &str| {
        client
            .get(url(name))
            .bearer_auth(TOKEN)
            .send()
            .await
            .unwrap()
            .status()
    };
    // 26.2'de yok, tabanda var.
    assert_eq!(get("bread.png").await, 200);
    for missing in [
        "yok.png",
        "bozuk.png",
        "Bread.png",
        "..%2Ftoken.png",
        "bread",
    ] {
        assert_eq!(get(missing).await, 404, "{missing}");
    }
    let before = shop.asked.lock().unwrap().len();
    assert_eq!(get("bread.png").await, 200);
    assert_eq!(get("yok.png").await, 404);
    assert_eq!(shop.asked.lock().unwrap().len(), before);
}

// ---- Oyun ayarları ----

impl Client {
    async fn settings(&mut self, server: &ServerId) -> (GameSettings, bool) {
        let ask = Ask::GameSettings {
            server: server.clone(),
        };
        match self.ask(ask).await {
            Ok(Reply::GameSettings { settings, restart }) => (settings, restart),
            other => panic!("{other:?}"),
        }
    }
}

#[tokio::test]
async fn game_settings_are_read_and_changed() {
    let mut w = world().await;
    let id = installed(&mut w).await;
    let c = &mut w.client;
    let folder = w.home.0.join("servers").join(&id.0);
    let set = |change: GameSettings| Ask::SetGame {
        server: id.clone(),
        change,
    };
    let none = GameSettings::default();
    let properties = || fs::read_to_string(folder.join("server.properties")).unwrap();

    // Hiç açılmamış sunucuda bilinmeyen uydurulmaz.
    assert_eq!(c.settings(&id).await, (none, false));
    let far = GameSettings {
        view_distance: Some(12),
        difficulty: Some(Difficulty::Normal),
        ..none
    };
    c.done(set(far)).await;
    assert!(properties().contains("view-distance=12\n"));
    assert_eq!(c.settings(&id).await, (far, false));
    let keep = GameSettings {
        keep_inventory: Some(true),
        ..none
    };
    assert!(c.ask(set(keep)).await.unwrap_err().contains("açıp"));

    start(c, &id).await;
    let (seen, restart) = c.settings(&id).await;
    assert_eq!(
        (seen.keep_inventory, seen.pvp, seen.fire_spreads),
        (Some(false), Some(true), Some(true))
    );
    assert_eq!(
        (seen.growth, seen.sleepers, seen.monsters),
        (Some(3), Some(100), Some(true))
    );
    assert_eq!(
        (seen.difficulty, seen.view_distance, restart),
        (Some(Difficulty::Easy), Some(12), false)
    );

    let change = GameSettings {
        keep_inventory: Some(true),
        fire_spreads: Some(false),
        difficulty: Some(Difficulty::Hard),
        ..none
    };
    c.done(set(change)).await;
    let (seen, restart) = c.settings(&id).await;
    // Sahte sunucu zorluğu hep Easy bildirir; kurallar gerçekten değişmiştir.
    assert_eq!(
        (seen.keep_inventory, seen.fire_spreads, restart),
        (Some(true), Some(false), false)
    );
    let fire = GameSettings {
        fire_spreads: Some(true),
        ..none
    };
    c.done(set(fire)).await;
    let log = fs::read_to_string(folder.join("komutlar.txt")).unwrap();
    assert!(log.contains("fire_spread_radius_around_player 0\n"));
    assert!(
        log.contains("fire_spread_radius_around_player 64\n"),
        "önceki uzaklık geri gelir"
    );

    // Dosyadaki ayar yeniden başlatmayı bekler; çalışan oyunun dosyasına dokunulmaz.
    let near = GameSettings {
        view_distance: Some(6),
        mode: Some(GameMode::Creative),
        ..none
    };
    c.done(set(near)).await;
    let (seen, restart) = c.settings(&id).await;
    assert_eq!(
        (seen.view_distance, seen.mode, restart),
        (Some(6), Some(GameMode::Creative), true)
    );
    assert!(properties().contains("view-distance=12\n"));

    // Konsolda kullanıcının değişikliği görünür, bizim sorularımız görünmez.
    let history = Ask::History {
        server: id.clone(),
        limit: 1000,
    };
    let Ok(Reply::History { lines }) = c.ask(history).await else {
        panic!()
    };
    let count = |text: &str| lines.iter().filter(|l| l.text.contains(text)).count();
    assert_eq!(
        (count("currently set"), count("keep_inventory is now set")),
        (0, 1)
    );
    assert_eq!(
        (
            count("gamerule keep_inventory true"),
            count("difficulty is")
        ),
        (1, 0)
    );

    // Oyundan değiştirilen kural da duyurulur.
    c.events.clear();
    c.console(&id, "gamerule fall_damage false").await;
    c.event(|e| match e {
        Event::GameSettings { settings, .. } => (settings.fall_damage == Some(false)).then_some(()),
        _ => None,
    })
    .await;

    // Bilinen ayarlar beklemeden gelir, tazesi ardından duyurulur.
    c.events.clear();
    assert_eq!(c.settings(&id).await.0.fall_damage, Some(false));
    c.event(|e| matches!(e, Event::GameSettings { .. }).then_some(()))
        .await;

    c.stop(&id).await;
    assert!(
        properties().contains("view-distance=6\n") && properties().contains("gamemode=creative\n")
    );
    let (seen, restart) = c.settings(&id).await;
    assert_eq!(
        (seen.view_distance, seen.fall_damage, restart),
        (Some(6), Some(false), false)
    );
    let bad = GameSettings {
        view_distance: Some(64),
        ..none
    };
    assert!(c.ask(set(bad)).await.is_err());
}

#[tokio::test]
async fn older_versions_use_older_names() {
    let mut w = world().await;
    let id = installed(&mut w).await;
    let c = &mut w.client;
    let folder = w.home.0.join("servers").join(&id.0);
    fs::write(folder.join("eski.txt"), "").unwrap();
    let properties = folder.join("server.properties");
    let text = fs::read_to_string(&properties).unwrap() + "pvp=true\n";
    fs::write(&properties, text).unwrap();
    start(c, &id).await;
    let (seen, _) = c.settings(&id).await;
    assert_eq!(
        (seen.keep_inventory, seen.pvp, seen.monsters),
        (Some(false), Some(true), None)
    );
    let set = |change: GameSettings| Ask::SetGame {
        server: id.clone(),
        change,
    };
    let peace = GameSettings {
        pvp: Some(false),
        fire_spreads: Some(false),
        ..GameSettings::default()
    };
    c.done(set(peace)).await;
    let (seen, restart) = c.settings(&id).await;
    assert_eq!(
        (seen.pvp, seen.fire_spreads, restart),
        (Some(false), Some(false), true)
    );
    let log = fs::read_to_string(folder.join("komutlar.txt")).unwrap();
    assert!(log.contains("gamerule doFireTick false\n"));
    let absent = GameSettings {
        weather_changes: Some(false),
        ..GameSettings::default()
    };
    assert!(
        c.ask(set(absent))
            .await
            .unwrap_err()
            .contains("bu ayar yok")
    );
    c.stop(&id).await;
    assert!(
        fs::read_to_string(&properties)
            .unwrap()
            .contains("pvp=false\n")
    );
}

// ---- Türler ----

/// EULA adımına kadar kurar.
async fn create(
    client: &mut Client,
    software: Software,
    version: Option<&str>,
) -> (ServerId, State) {
    let server = NewServer {
        name: "Tür".into(),
        software,
        version: version.map(Into::into),
        ..new_server()
    };
    let Ok(Reply::Created { server }) = client.ask(Ask::Create { server }).await else {
        panic!()
    };
    let seen = client
        .states(|s| !matches!(s, State::Installing { .. }))
        .await;
    (server.id, seen.last().unwrap().clone())
}

async fn accept(client: &mut Client, id: &ServerId) {
    client.done(Ask::AcceptEula { server: id.clone() }).await;
    client.states(|s| *s == State::Stopped).await;
}

#[tokio::test]
async fn every_kind_installs_and_runs() {
    let mut w = world().await;
    let c = &mut w.client;
    for (software, label) in [
        (Software::Vanilla, "Vanilla 26.3"),
        (Software::Fabric, "Fabric 26.3"),
        (Software::Forge, "Forge 26.3"),
        (Software::NeoForge, "NeoForge 26.3"),
    ] {
        let (id, state) = create(c, software, None).await;
        assert_eq!(state, State::NeedsEula, "{label}");
        let server = w
            .service
            .servers()
            .into_iter()
            .find(|s| s.id == id)
            .unwrap();
        assert_eq!(
            (server.version.as_str(), server.minecraft.as_str()),
            (label, "26.3")
        );
        assert_eq!(server.software, software);
        let folder = w.home.0.join("servers").join(&id.0);
        assert!(!folder.join("slice-kurulum").exists() && !folder.join("kurucu.jar").exists());
        accept(c, &id).await;
        c.events.clear();
        start(c, &id).await;
        c.console(&id, "gir").await;
        let chat = c.event(|e| match e {
            Event::Line { line, .. } if line.kind == LineKind::Chat => line.who.clone(),
            _ => None,
        });
        assert_eq!(chat.await, "Ali", "{label}");
        let tps = c.event(|e| match e {
            Event::Stats { stats, .. } => stats.tps,
            _ => None,
        });
        assert_eq!(tps.await, 20.0, "{label}");
        assert_eq!(c.harms(&id).await.0, Recorder::Unsupported);
        let plugins = c.ask(Ask::Plugins { server: id.clone() }).await;
        match software {
            Software::Vanilla => assert!(plugins.unwrap_err().contains("Vanilla")),
            _ => assert!(plugins.is_ok()),
        }
        c.stop(&id).await;

        // Yedek türü korur ve geri dönüş dosyaları eksiltmez.
        c.done(back_up(&id)).await;
        c.work().await.unwrap();
        let backup = c.backups(&id).await.remove(0);
        assert_eq!(backup.version, label);
        c.done(restore(&id, &backup.id)).await;
        c.work().await.unwrap();
        c.events.clear();
        start(c, &id).await;
        c.stop(&id).await;
    }
}

#[tokio::test]
async fn versions_come_from_each_source() {
    let mut w = world().await;
    let c = &mut w.client;
    for (software, wanted) in [
        (
            Software::Paper,
            vec![
                ("26.4.1", false),
                ("26.3", true),
                ("1.21.11", false),
                ("1.21", true),
                ("1.8.8", true),
            ],
        ),
        (
            Software::Vanilla,
            vec![
                ("26.3", true),
                ("26.2", true),
                ("26.1", true),
                ("1.21", true),
                ("1.12.2", true),
                ("1.8.8", true),
                ("1.4.7", true),
            ],
        ),
        (Software::Fabric, vec![("26.3", true), ("1.15", true)]),
        (
            Software::Forge,
            vec![
                ("26.3", true),
                ("26.2", false),
                ("26.1", false),
                ("1.7.10", false),
            ],
        ),
        (
            Software::NeoForge,
            vec![("26.3", true), ("26.1", false), ("1.20.1", true)],
        ),
    ] {
        let Ok(Reply::Versions { versions }) = c.ask(Ask::Versions { software }).await else {
            panic!("{software:?}")
        };
        let found: Vec<_> = versions.iter().map(|v| (v.id.as_str(), v.stable)).collect();
        assert_eq!(found, wanted, "{software:?}");
    }
}

#[tokio::test]
async fn failing_installers_are_explained() {
    let mut w = world().await;
    let c = &mut w.client;
    let reason = |state: State| match state {
        State::Failed { reason } => reason,
        other => panic!("{other:?}"),
    };
    let (_, state) = create(c, Software::Forge, Some("26.1")).await;
    assert!(reason(state).contains("disk hatası"));
    let (id, state) = create(c, Software::NeoForge, Some("26.1")).await;
    assert!(reason(state).contains("eksik"));
    let left = names(&w.home.0.join("servers").join(&id.0));
    assert_eq!(left, ["server.properties", "slice.json"]);
    let (_, state) = create(c, Software::Forge, Some("1.5.2")).await;
    assert!(reason(state).contains("sürümü yok"));
    w.corrupt.store(true, Ordering::SeqCst);
    for software in [
        Software::Vanilla,
        Software::Fabric,
        Software::Forge,
        Software::NeoForge,
    ] {
        let (_, state) = create(c, software, None).await;
        assert!(reason(state).contains("bozuk indi"), "{software:?}");
    }
}

#[tokio::test]
async fn versions_only_move_forward() {
    let mut w = world().await;
    let c = &mut w.client;
    let (id, _) = create(c, Software::Forge, Some("26.2")).await;
    accept(c, &id).await;
    let folder = w.home.0.join("servers").join(&id.0);
    fs::write(folder.join("user_jvm_args.txt"), "-XX:+UseZGC").unwrap();
    let old = folder.join("libraries/net/minecraftforge/forge/26.2-65.0.1");
    assert!(old.exists());
    let update = |version: &str| Ask::Update {
        server: id.clone(),
        version: Some(version.into()),
    };
    assert!(c.ask(update("26.1")).await.unwrap_err().contains("eski"));
    assert!(c.ask(update("26.x")).await.is_err());
    c.done(update("26.3")).await;
    c.work().await.unwrap();
    let seen = c.states(|s| !matches!(s, State::Installing { .. })).await;
    assert_eq!(seen.last(), Some(&State::Stopped));
    assert_eq!(w.service.servers()[0].version, "Forge 26.3");
    assert!(!old.exists(), "eski kütüphaneler kaldı");
    let record = fs::read_to_string(folder.join("slice.json")).unwrap();
    assert!(record.contains("\"wanted\": \"26.3\""), "{record}");
    let args = fs::read_to_string(folder.join("user_jvm_args.txt")).unwrap();
    assert_eq!(args, "-XX:+UseZGC", "kullanıcının Java ayarı korunur");
    c.events.clear();
    start(c, &id).await;
    c.stop(&id).await;

    // Yedek eski sürüme döner.
    let backup = c.backups(&id).await.remove(0);
    assert_eq!(
        (backup.reason, backup.version.as_str()),
        (BackupReason::BeforeUpdate, "Forge 26.2")
    );
    c.done(restore(&id, &backup.id)).await;
    c.work().await.unwrap();
    assert!(old.exists());
    assert_eq!(w.service.servers()[0].minecraft, "26.2");
    c.events.clear();
    start(c, &id).await;
    c.stop(&id).await;
}

#[tokio::test]
async fn mods_go_to_their_own_folder() {
    let (mut w, shop) = world_with_shop(|_| {}).await;
    let c = &mut w.client;
    let (id, _) = create(c, Software::Fabric, None).await;
    let folder = w.home.0.join("servers").join(&id.0);
    let find = Ask::FindPlugins {
        server: id.clone(),
        text: "a".into(),
        skip: 0,
    };
    assert!(c.ask(find).await.is_ok());
    let asked = shop.asked.lock().unwrap().join("\n");
    for part in [
        "project_type%3Amod",
        "categories%3Afabric",
        "server_side%3Aoptional",
    ] {
        assert!(asked.contains(part), "{part}: {asked}");
    }
    assert!(
        c.offer(&id, "modistemci")
            .await
            .unwrap_err()
            .contains("sunucuda çalışmaz")
    );
    assert!(
        c.offer(&id, "ana")
            .await
            .unwrap_err()
            .contains("sürümü yok"),
        "Paper eklentisi"
    );
    let offer = c.offer(&id, "modana").await.unwrap();
    assert_eq!(
        (offer.needs, offer.players_too),
        (vec!["Adı modapi".into()], vec!["Adı modapi".into()])
    );
    c.install(&id, "modana").await.unwrap();
    assert_eq!(names(&folder.join("mods")), ["Api.jar", "Mod.jar"]);
    let ghost = Ask::SwitchPlugin {
        server: id.clone(),
        file: "yok.jar".into(),
        on: false,
    };
    assert_eq!(c.ask(ghost).await, Err("Böyle bir mod yok.".into()));
    c.done(Ask::UpdatePlugin {
        server: id.clone(),
        file: "Mod.jar".into(),
    })
    .await;
    assert_eq!(c.plugin_work().await, Err("Mod zaten güncel.".into()));
    assert!(!folder.join("plugins").exists());
    let list = c.plugins(&id).await;
    assert!(
        list.iter()
            .all(|p| p.project.is_some() && p.version == "1.0")
    );
}

/// Sürüm değişince uymayan mod silinmez, konsolda söylenir.
#[tokio::test]
async fn mods_that_do_not_fit_are_reported() {
    let (mut w, _shop) = world_with_shop(|_| {}).await;
    let c = &mut w.client;
    let (id, _) = create(c, Software::Forge, Some("26.2")).await;
    let mods = w.home.0.join("servers").join(&id.0).join("mods");
    fs::create_dir_all(&mods).unwrap();
    fs::write(mods.join("elle.jar"), mod_jar("Elle", "1")).unwrap();
    c.done(Ask::Update {
        server: id,
        version: Some("26.3".into()),
    })
    .await;
    let said = |e: &Event| match e {
        Event::Line { line, .. } => line.text.contains("bulunamayan mod: Elle").then_some(()),
        _ => None,
    };
    c.event(said).await;
    assert!(mods.join("elle.jar").exists());
}

/// Tür alanı olmayan eski kayıt Paper'dır.
#[tokio::test]
async fn old_records_are_paper() {
    let mut w = world().await;
    let id = installed(&mut w).await;
    let record = w.home.0.join("servers").join(&id.0).join("slice.json");
    let text = fs::read_to_string(&record).unwrap();
    let old = text.replace("  \"software\": \"paper\",\n", "");
    let old: serde_json::Value = serde_json::from_str(&old).unwrap();
    assert!(old.get("software").is_none());
    fs::write(&record, old.to_string()).unwrap();
    let sources = upstream(w.corrupt.clone(), w.newer.clone()).await;
    let again = Service::open(config(&w.home.0, sources)).unwrap();
    let server = &again.servers()[0];
    assert_eq!(
        (server.software, server.version.as_str()),
        (Software::Paper, "Paper 26.3")
    );
}

#[tokio::test]
async fn the_seed_is_asked_for_and_learned() {
    let mut w = world().await;
    let c = &mut w.client;
    let bad = NewServer {
        seed: Some("a\nb".into()),
        ..new_server()
    };
    assert!(c.ask(Ask::Create { server: bad }).await.is_err());
    let server = NewServer {
        seed: Some(" köy evi ".into()),
        ..new_server()
    };
    let Ok(Reply::Created { server }) = c.ask(Ask::Create { server }).await else {
        panic!()
    };
    assert_eq!(server.seed, None, "dünya daha yok");
    c.states(|s| *s == State::NeedsEula).await;
    let id = server.id;
    let folder = w.home.0.join("servers").join(&id.0);
    let properties = fs::read_to_string(folder.join("server.properties")).unwrap();
    assert!(
        properties.contains("level-seed=k\\u00f6y evi\n"),
        "{properties}"
    );
    accept(c, &id).await;
    let seed = "-4172144997902289642";
    c.done(Ask::Start { server: id.clone() }).await;
    c.event(|e| match e {
        Event::Server { server } => (server.seed.as_deref() == Some(seed)).then_some(()),
        _ => None,
    })
    .await;
    c.stop(&id).await;
    let sources = upstream(w.corrupt.clone(), w.newer.clone()).await;
    let again = Service::open(config(&w.home.0, sources)).unwrap();
    assert_eq!(again.servers()[0].seed.as_deref(), Some(seed));
}

#[tokio::test]
async fn textures_come_only_when_asked_for() {
    let mut w = world().await;
    let id = installed(&mut w).await;
    let c = &mut w.client;
    let shelf = w.home.0.join("dokular");
    let get = Ask::GetTextures { server: id.clone() };
    let now = async |c: &mut Client| {
        let ask = Ask::Textures { server: id.clone() };
        match c.ask(ask).await {
            Ok(Reply::Textures { textures }) => textures,
            other => panic!("{other:?}"),
        }
    };
    let end = async |c: &mut Client| {
        c.event(|e| match e {
            Event::Textures {
                textures: Textures::Loading { .. },
                ..
            } => None,
            Event::Textures { textures, .. } => Some(textures.clone()),
            _ => None,
        })
        .await
    };
    assert_eq!(now(c).await, Textures::Missing);
    assert!(!shelf.exists(), "istenmeden inmez");

    w.corrupt.store(true, Ordering::SeqCst);
    c.done(get.clone()).await;
    let Textures::Failed { reason } = end(c).await else {
        panic!()
    };
    assert!(reason.contains("bozuk"), "{reason}");
    assert_eq!(now(c).await, Textures::Failed { reason });
    assert_eq!(fs::read_dir(&shelf).unwrap().count(), 0, "iz kalmaz");

    w.corrupt.store(false, Ordering::SeqCst);
    c.done(get.clone()).await;
    assert_eq!(end(c).await, Textures::Ready);
    assert_eq!(now(c).await, Textures::Ready);
    let mut found = Vec::new();
    let mut left = vec![shelf.clone()];
    while let Some(dir) = left.pop() {
        for entry in fs::read_dir(dir).unwrap().flatten() {
            if entry.path().is_dir() {
                left.push(entry.path());
            } else {
                let path = entry.path();
                let path = path.strip_prefix(&shelf).unwrap().to_str().unwrap();
                found.push(path.replace('\\', "/"));
            }
        }
    }
    found.sort();
    let wanted = [
        "26.3/assets/minecraft/blockstates/stone.json",
        "26.3/assets/minecraft/models/block/stone.json",
        "26.3/assets/minecraft/textures/block/lava.png.mcmeta",
        "26.3/assets/minecraft/textures/block/stone.png",
        "26.3/assets/minecraft/textures/colormap/grass.png",
    ];
    assert_eq!(found, wanted);
    assert!(!w.home.0.join("kacak.png").exists());

    // İnmişse yeniden inmez.
    w.corrupt.store(true, Ordering::SeqCst);
    c.done(get).await;
    assert_eq!(end(c).await, Textures::Ready);

    // Yarım kalan iş sonraki açılışta silinir, hazır olan bilinir.
    fs::create_dir(shelf.join(".yarim")).unwrap();
    let sources = upstream(w.corrupt.clone(), w.newer.clone()).await;
    let again = Service::open(config(&w.home.0, sources)).unwrap();
    assert!(!shelf.join(".yarim").exists());
    let ask = Ask::Textures { server: id };
    let ready = Reply::Textures {
        textures: Textures::Ready,
    };
    assert_eq!(again.answer(ask).await, Ok(ready));
}

#[tokio::test]
async fn the_map_wears_the_textures() {
    let mut w = world().await;
    let id = installed(&mut w).await;
    let c = &mut w.client;
    let folder = w.home.0.join("servers").join(&id.0);
    let mut land = synth::Synth::new();
    for (x, z) in (0..32).flat_map(|x| (0..32).map(move |z| (x, z))) {
        land.column(x, z, -64, 63, "stone");
    }
    land.set(20, 63, 20, "dis_tasi");
    let region = folder.join("world/dimensions/minecraft/overworld/region");
    land.write(&region, synth::Format::New);
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let base = format!("http://{}/v1/servers/{}", w.address, id.0);
    let get = async |path: &str| {
        let request = client.get(format!("{base}/{path}"));
        let request = request.header("authorization", format!("Bearer {TOKEN}"));
        let response = request.send().await.unwrap();
        assert_eq!(response.status(), 200, "{path}");
        response.bytes().await.unwrap()
    };
    let paths = [
        "worlds/overworld/tiles/0/0/0.png",
        "worlds/overworld/solid/0/0.bin",
        "worlds/overworld/far/0/0.bin",
        "atlas.png",
    ];
    let near = client.get(format!("{base}/worlds/overworld/close/0/0.png"));
    let near = near.header("authorization", format!("Bearer {TOKEN}"));
    let status = async || near.try_clone().unwrap().send().await.unwrap().status();
    assert_eq!(status().await, 404, "dokusuz yakın karo yok");
    let mut plain = Vec::new();
    for path in paths {
        plain.push(get(path).await);
    }
    c.events.clear();
    c.done(Ask::GetTextures { server: id.clone() }).await;
    let mut tiles = false;
    c.event(|e| match e {
        Event::Tiles { tiles: some, .. } => {
            tiles |= some.iter().any(|t| (t.zoom, t.x, t.z) == (0, 0, 0));
            None
        }
        Event::Textures {
            textures: Textures::Ready,
            ..
        } => Some(()),
        _ => None,
    })
    .await;
    assert!(tiles, "karolar haber verildi");
    for (path, plain) in paths.iter().zip(&plain) {
        assert_ne!(get(path).await, *plain, "{path}");
    }
    let atlas = image::load_from_memory(&get("atlas.png").await).unwrap();
    let purple = image::Rgba([200, 0, 200, 255]);
    assert!(atlas.to_rgba8().pixels().any(|p| *p == purple));

    assert_eq!(status().await, 200);
    let bare = format!("{base}/worlds/overworld/close/0/0.png");
    assert_eq!(client.get(bare).send().await.unwrap().status(), 401);

    // Sonradan eklenen modun blokları da dokulanır.
    let mut before = Vec::new();
    for path in paths {
        before.push(get(path).await);
    }
    let mut jar = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    for (name, body) in vanilla_block("dis_tasi", [0, 200, 200, 255]) {
        jar.start_file(name, options).unwrap();
        jar.write_all(&body).unwrap();
    }
    fs::create_dir(folder.join("mods")).unwrap();
    let jar = jar.finish().unwrap().into_inner();
    fs::write(folder.join("mods/tas.jar"), jar).unwrap();
    c.events.clear();
    let ask = Ask::Map {
        server: id.clone(),
        world: World::Overworld,
    };
    c.ask(ask).await.unwrap();
    c.event(|e| {
        let ready = Textures::Ready;
        matches!(e, Event::Textures { textures, .. } if *textures == ready).then_some(())
    })
    .await;
    for (path, before) in paths.iter().zip(&before) {
        assert_ne!(get(path).await, *before, "{path}");
    }

    // Servis yeniden açılınca da dokulu.
    let sources = upstream(w.corrupt.clone(), w.newer.clone()).await;
    let again = Service::open(config(&w.home.0, sources)).unwrap();
    again.maps().unpack_mods(&id, &folder);
    let png = slice_service::TileSource::atlas(&*again.maps(), &id, &folder).unwrap();
    assert_eq!(png, get("atlas.png").await);
}

// ---- Eski servisin yerine geçme ----

/// Gerçek `slice-service` programı; düşünce kapanır.
struct Program(std::process::Child, PathBuf);

impl Program {
    fn open(home: &Path, args: &[&str]) -> Self {
        let child = std::process::Command::new(env!("CARGO_BIN_EXE_slice-service"))
            .args(args)
            .env("SLICEGAME_HOME", home)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        Self(child, home.join("service.json"))
    }

    fn about(&self) -> Option<serde_json::Value> {
        let about: serde_json::Value = serde_json::from_slice(&fs::read(&self.1).ok()?).ok()?;
        (about["pid"] == self.0.id()).then_some(about)
    }

    async fn ready(&self) -> SocketAddr {
        for _ in 0..100 {
            if let Some(about) = self.about() {
                let port = about["port"].as_u64().unwrap() as u16;
                return SocketAddr::from((Ipv4Addr::LOCALHOST, port));
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("servis açılmadı")
    }

    /// Başka bir sürümmüş gibi.
    fn age(&self, version: &str) {
        let mut about = self.about().unwrap();
        about["version"] = version.into();
        fs::write(&self.1, about.to_string()).unwrap();
    }

    async fn code(&mut self) -> Option<i32> {
        for _ in 0..200 {
            if let Some(status) = self.0.try_wait().unwrap() {
                return status.code();
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("servis kapanmadı")
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[tokio::test]
async fn a_new_service_takes_over_from_an_old_one() {
    let home = Home::new();
    fs::create_dir_all(&home.0).unwrap();
    let mut old = Program::open(&home.0, &[]);
    old.ready().await;
    assert_eq!(Program::open(&home.0, &[]).code().await, Some(1));
    let same = Program::open(&home.0, &["--replace"]).code().await;
    assert_eq!(same, Some(1), "aynı sürümün yerine geçilmez");
    old.age("999.0.0");
    let newer = Program::open(&home.0, &["--replace"]).code().await;
    assert_eq!(newer, Some(4));
    assert_eq!(Program::open(&home.0, &["--baska"]).code().await, Some(1));
    assert!(old.0.try_wait().unwrap().is_none(), "eskisine dokunulmadı");

    old.age("0.0.0");
    let mut new = Program::open(&home.0, &["--replace"]);
    assert_eq!(old.code().await, Some(0));
    let address = new.ready().await;
    let token = fs::read_to_string(home.0.join("token")).unwrap();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let ask = client.post(format!("http://{address}/v1/retire"));
    let answer = ask.bearer_auth(token.trim()).send().await.unwrap();
    assert_eq!(answer.status(), 200, "yenisi çalışıyor");
    assert_eq!(new.code().await, Some(0));
}

#[tokio::test]
async fn open_servers_hold_the_old_service_back() {
    let mut w = world().await;
    let id = installed(&mut w).await;
    let c = &mut w.client;
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let url = format!("http://{}/v1/retire", w.address);
    let bare = client.post(&url).send().await.unwrap();
    assert_eq!(bare.status(), 401);
    start(c, &id).await;
    let ask = client.post(&url).bearer_auth(TOKEN);
    let answer = ask.send().await.unwrap();
    assert_eq!(answer.status(), 409);
    assert_eq!(answer.json::<Vec<String>>().await.unwrap(), ["Köy SMP"]);
    // Reddedince her şey sürer.
    c.stop(&id).await;
    c.events.clear();
    start(c, &id).await;
    let ask = client.post(format!("{url}?stop=true")).bearer_auth(TOKEN);
    assert_eq!(ask.send().await.unwrap().status(), 200);
    let end = w.service.retired();
    tokio::time::timeout(Duration::from_secs(5), end)
        .await
        .unwrap();
    w.service.shutdown().await;
    assert_eq!(w.service.servers()[0].state, State::Stopped);
}

/// `/v1/retire`'ı bilmeyen ilk sürüm gibi davranan servis; açık sunucusu varsa kapatılmaz.
#[tokio::test]
async fn the_first_versions_are_asked_in_their_own_words() {
    let home = Home::new();
    fs::create_dir_all(&home.0).unwrap();
    let lock = fs::File::create(home.0.join("service.lock")).unwrap();
    lock.try_lock().unwrap();
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let about = serde_json::json!({"port": listener.local_addr().unwrap().port(),
        "protocol": 2, "pid": std::process::id()});
    fs::write(home.0.join("service.json"), about.to_string()).unwrap();
    fs::write(home.0.join("token"), "eski-anahtar\n").unwrap();
    let talk = |upgrade: axum::extract::ws::WebSocketUpgrade| async {
        upgrade.on_upgrade(|mut socket| async move {
            use axum::extract::ws::Message;
            while let Some(Ok(Message::Text(text))) = socket.recv().await {
                let ask: serde_json::Value = serde_json::from_str(&text).unwrap();
                let reply = match ask["ask"].as_str().unwrap() {
                    "hello" => {
                        assert_eq!(
                            (&ask["protocol"], &ask["token"]),
                            (&2.into(), &"eski-anahtar".into())
                        );
                        serde_json::json!({"reply": "done"})
                    }
                    "servers" => serde_json::json!({"reply": "servers", "servers": [
                        {"id": "a", "name": "Kapalı", "state": "stopped"},
                        {"id": "b", "name": "Açık", "state": "running", "since_ms": 1}]}),
                    other => panic!("{other}"),
                };
                let news = r#"{"kind": "event", "event": {"event": "bilinmeyen"}}"#;
                let answer = serde_json::json!({"kind": "reply", "id": ask["id"], "reply": reply});
                for text in [news.to_owned(), answer.to_string()] {
                    socket.send(Message::Text(text.into())).await.unwrap();
                }
            }
        })
    };
    let router = Router::new().route("/v1", axum::routing::get(talk));
    tokio::spawn(async move { axum::serve(listener, router).await });
    let refused = slice_service::replace::lock(&home.0, Some(false)).await;
    let open = slice_service::replace::Refusal::Open(vec!["Açık".into()]);
    assert_eq!(refused.unwrap_err(), open);
}

#[tokio::test]
async fn players_have_their_real_faces() {
    let mut w = world().await;
    let id = installed(&mut w).await;
    let folder = w.home.0.join("servers").join(&id.0);
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let base = format!("http://{}/v1/faces", w.address);
    let get = async |file: &str| {
        let ask = client.get(format!("{base}/{file}")).bearer_auth(TOKEN);
        ask.send().await.unwrap()
    };
    let bare = client.get(format!("{base}/notch.png")).send().await;
    assert_eq!(bare.unwrap().status(), 401);
    let face = get("notch.png").await;
    assert_eq!(face.status(), 200);
    let face = image::load_from_memory(&face.bytes().await.unwrap()).unwrap();
    assert_eq!((face.width(), face.height()), (8, 8));
    let kept = w.home.0.join("yuzler/069a79f444e94726a5befca90e38aaf5.png");
    assert!(kept.is_file());
    for none in ["yok_boyle.png", "a-b.png", "Notch.jpg", "..%2Ftoken.png"] {
        assert_eq!(get(none).await.status(), 404, "{none}");
        assert_eq!(get(&format!("../skins/{none}")).await.status(), 404);
    }
    // Bütün görünüm de aynı indirmeden gelir, aynı anahtarı ister.
    let skins = format!("http://{}/v1/skins/notch.png", w.address);
    let bare = client.get(&skins).send().await.unwrap();
    assert_eq!(bare.status(), 401);
    let skin = client.get(&skins).bearer_auth(TOKEN).send().await.unwrap();
    assert_eq!(
        (skin.status().as_u16(), &skin.headers()["x-slim"]),
        (200, &"0".parse().unwrap())
    );
    let skin = image::load_from_memory(&skin.bytes().await.unwrap()).unwrap();
    assert_eq!((skin.width(), skin.height()), (64, 64));
    assert!(kept.with_extension("genis.png").is_file());
    // Çevrimdışı kipte ad bir hesap değildir.
    let properties = folder.join("server.properties");
    let text = fs::read_to_string(&properties).unwrap();
    fs::write(&properties, format!("{text}\nonline-mode=false\n")).unwrap();
    assert_eq!(get("notch.png").await.status(), 404);
    // Oyundaki oyuncunun kimliği konsoldan bilinir, adı sorulmaz.
    let c = &mut w.client;
    start(c, &id).await;
    c.console(&id, "gir").await;
    c.event(|e| match e {
        Event::Players { players, .. } => players.iter().any(|p| p.uuid.is_some()).then_some(()),
        _ => None,
    })
    .await;
    assert_eq!(get("Ali.png").await.status(), 200);
}

/// 0.1'in zorla yüklediği chunk'lar bırakılır, kullanıcınınkiler durur.
#[tokio::test]
async fn chunks_forced_by_an_older_version_are_released() {
    let mut w = world().await;
    let id = installed(&mut w).await;
    let c = &mut w.client;
    let folder = w.home.0.join("servers").join(&id.0);
    let journal = folder.join("slice-uretim.json");
    let text = r#"{"first": true, "forced": [{"world": "overworld", "keep": [[1, 1]],
        "cells": [{"low": [0, 0], "high": [1, 1]}, {"low": [5, 5], "high": [5, 5]}]}]}"#;
    fs::write(&journal, text).unwrap();
    fs::write(
        folder.join("forceload.txt"),
        "0 0\n0 1\n1 0\n1 1\n5 5\n9 9\n",
    )
    .unwrap();
    fs::write(folder.join("birakma.txt"), "").unwrap();
    let log = || fs::read_to_string(folder.join("komutlar.txt")).unwrap_or_default();
    start(c, &id).await;
    for _ in 0..40 {
        if log().matches("forceload remove").count() == 3 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    c.stop(&id).await;
    assert!(journal.exists(), "oyun kabul etmedi, sonra yeniden denenir");

    fs::remove_file(folder.join("birakma.txt")).unwrap();
    c.events.clear();
    start(c, &id).await;
    for _ in 0..40 {
        if !journal.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(!journal.exists());
    let left = fs::read_to_string(folder.join("forceload.txt")).unwrap();
    assert_eq!(left, "1 1\n9 9\n");
    assert!(!log().contains("forceload add"), "artık üretilmez");
}

/// 1.4.7: günlük hata çıkışında, yanıtlar başka, oyuncunun verisi sorulamaz.
#[tokio::test]
async fn very_old_versions_speak_their_own_language() {
    let mut w = world().await;
    let c = &mut w.client;
    let server = NewServer {
        software: Software::Vanilla,
        version: Some("1.4.7".into()),
        ..new_server()
    };
    let Ok(Reply::Created { server }) = c.ask(Ask::Create { server }).await else {
        panic!()
    };
    let id = server.id;
    c.states(|s| *s == State::NeedsEula).await;
    let start_early = Ask::Start { server: id.clone() };
    assert!(
        c.ask(start_early).await.is_err(),
        "bu sürüm EULA'yı kendisi sormaz"
    );
    let folder = w.home.0.join("servers").join(&id.0);
    fs::write(folder.join("cok-eski.txt"), "").unwrap();
    fs::write(folder.join("eski.txt"), "").unwrap();
    fs::write(folder.join("white-list.txt"), "veli\n").unwrap();
    accept(c, &id).await;
    start(c, &id).await;
    assert!(!folder.join("log4j2_17-111.xml").exists());
    let ask = Ask::Allowed { server: id.clone() };
    let names = vec!["veli".to_owned()];
    assert!(matches!(c.ask(ask).await, Ok(Reply::Allowed { names: found, .. }) if found == names));
    c.console(&id, "gir").await;
    let players = c
        .event(|e| match e {
            Event::Players { players, .. } => (!players.is_empty()).then(|| players.clone()),
            _ => None,
        })
        .await;
    assert_eq!((players[0].position, players[0].health), (None, None));
    let ask = Ask::Inventory {
        server: id.clone(),
        player: "Ali".into(),
    };
    assert!(c.ask(ask).await.is_err());
    c.events.clear();
    c.done(back_up(&id)).await;
    c.work().await.unwrap();
    let backup = c.backups(&id).await.remove(0);
    let file = w.home.0.join(format!("backups/{}/{}.zip", id.0, backup.id));
    let zip = zip::ZipArchive::new(fs::File::open(file).unwrap()).unwrap();
    let mut names = zip.file_names();
    assert!(
        names.any(|n| n.ends_with("r.0.0.mca")),
        "geç yazılan bölge de yedekte"
    );
    let set = |change| Ask::SetGame {
        server: id.clone(),
        change,
    };
    c.done(set(GameSettings {
        keep_inventory: Some(true),
        difficulty: Some(Difficulty::Hard),
        ..GameSettings::default()
    }))
    .await;
    let ask = Ask::GameSettings { server: id.clone() };
    let Ok(Reply::GameSettings { settings, .. }) = c.ask(ask).await else {
        panic!()
    };
    let now = (
        settings.keep_inventory,
        settings.difficulty,
        settings.growth,
    );
    assert_eq!(now, (Some(true), Some(Difficulty::Hard), None));
    let growth = GameSettings {
        growth: Some(5),
        ..GameSettings::default()
    };
    let error = c.ask(set(growth)).await.unwrap_err();
    assert!(error.contains("bu ayar yok"), "{error}");
    c.stop(&id).await;
    // Tanınmayan bir komut yazılsaydı sahte sunucu çökerdi.
    let log = fs::read_to_string(folder.join("komutlar.txt")).unwrap();
    assert!(log.contains("save-off\nsave-all\n"), "{log}");
    assert!(!log.contains("tick query"), "olmayan komut sorulmaz");

    // Kuralları kodda: tohum haritası hazırlıksız açılır.
    let ask = Ask::Map {
        server: id.clone(),
        world: World::Overworld,
    };
    let Ok(Reply::Map { map }) = c.ask(ask).await else {
        panic!()
    };
    assert!(map.seeded);
    assert!(!w.home.0.join("kurallar").exists());

    // 1.2.5'te zorluk ve tohum komutu da yoktur.
    fs::write(folder.join("1.2.5.txt"), "").unwrap();
    let properties = folder.join("server.properties");
    c.events.clear();
    start(c, &id).await;
    let peace = GameSettings {
        difficulty: Some(Difficulty::Peaceful),
        ..GameSettings::default()
    };
    c.done(set(peace)).await;
    let ask = Ask::GameSettings { server: id.clone() };
    let Ok(Reply::GameSettings {
        settings, restart, ..
    }) = c.ask(ask).await
    else {
        panic!()
    };
    assert_eq!(
        (settings.difficulty, restart),
        (Some(Difficulty::Peaceful), true)
    );
    c.stop(&id).await;
    c.events.clear();
    start(c, &id).await;
    let text = fs::read_to_string(&properties).unwrap();
    assert!(text.contains("difficulty=0"), "{text}");
}

/// `tick query`'nin "tanımıyorum" yanıtı, ayar sorusunun yanıtı sanılmamalı.
#[tokio::test]
async fn an_unknown_command_does_not_shift_the_answers() {
    let mut w = world().await;
    let c = &mut w.client;
    let (id, _) = create(c, Software::Vanilla, Some("26.3")).await;
    let folder = w.home.0.join("servers").join(&id.0);
    fs::write(folder.join("tick-yok.txt"), "").unwrap();
    accept(c, &id).await;
    start(c, &id).await;
    // Servis TPS'i açılıştan kısa süre sonra sorar; bu sırada ayarlar okunur.
    for _ in 0..15 {
        let ask = Ask::GameSettings { server: id.clone() };
        let Ok(Reply::GameSettings { settings, .. }) = c.ask(ask).await else {
            panic!()
        };
        assert_eq!(settings.keep_inventory, Some(false));
        assert!(settings.difficulty.is_some());
        tokio::time::sleep(Duration::from_millis(70)).await;
    }
    let log = fs::read_to_string(folder.join("komutlar.txt")).unwrap();
    assert_eq!(log.matches("tick query").count(), 1, "bir kez sorulur");
}

/// Log4Shell ayarı inmeden sunucu açılmaz.
#[tokio::test]
async fn vulnerable_versions_do_not_start_unprotected() {
    let mut w = world().await;
    let c = &mut w.client;
    let server = NewServer {
        software: Software::Vanilla,
        version: Some("1.12.2".into()),
        ..new_server()
    };
    let Ok(Reply::Created { server }) = c.ask(Ask::Create { server }).await else {
        panic!()
    };
    c.states(|s| *s == State::NeedsEula).await;
    accept(c, &server.id).await;
    c.done(Ask::Start { server: server.id }).await;
    let reason = c
        .event(|e| match e {
            Event::Server { server } => match &server.state {
                State::Crashed { reason } => Some(reason.clone()),
                _ => None,
            },
            _ => None,
        })
        .await;
    assert!(reason.contains("güvenlik ayarı"), "{reason}");
}

/// Tohum haritası sunucu kapalıyken de çizilir. Kurallar bizim uydurmamızdır.
#[tokio::test]
async fn unexplored_land_is_drawn_from_the_seed() {
    let mut w = world().await;
    let c = &mut w.client;
    let server = NewServer {
        seed: Some("köy".into()),
        ..new_server()
    };
    let Ok(Reply::Created { server }) = c.ask(Ask::Create { server }).await else {
        panic!()
    };
    let id = server.id;
    c.states(|s| *s == State::NeedsEula).await;
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let base = format!("http://{}/v1/servers/{}/worlds", w.address, id.0);
    let get = async |path: &str, token: &str| {
        let ask = client.get(format!("{base}/{path}")).bearer_auth(token);
        ask.send().await.unwrap()
    };
    let near = "overworld/seed/0/0/0.png";
    let seeded = async |c: &mut Client, world| {
        let server = id.clone();
        match c.ask(Ask::Map { server, world }).await {
            Ok(Reply::Map { map }) => map.seeded,
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(get(near, "yanlis").await.status(), 401);
    assert_eq!(get(near, TOKEN).await.status(), 404);
    // Sahte oyun dosyasından kural çıkmaz; iz bırakmaz ve üst üste denenmez.
    assert!(!seeded(c, World::Overworld).await);
    tokio::time::sleep(Duration::from_millis(800)).await;
    let shelf = w.home.0.join("kurallar");
    assert_eq!(names(&shelf), [""; 0]);
    assert!(!seeded(c, World::Overworld).await);

    let rules = shelf.join("26.3");
    let reports = rules.join("reports/biome_parameters/minecraft");
    fs::create_dir_all(&reports).unwrap();
    let span = serde_json::json!([-2.0, 2.0]);
    let list = serde_json::json!({"biomes": [{"biome": "minecraft:plains", "parameters": {
        "temperature": span, "humidity": span, "continentalness": span, "erosion": span,
        "depth": span, "weirdness": span, "offset": 0.0}}]});
    fs::write(reports.join("overworld.json"), list.to_string()).unwrap();
    let ground = serde_json::json!({"type": "minecraft:y_clamped_gradient",
        "from_y": -64, "to_y": 320, "from_value": 1.0, "to_value": -1.0});
    let settings = serde_json::json!({
        "sea_level": 63,
        "noise": {"min_y": -64, "height": 384, "size_horizontal": 1, "size_vertical": 2},
        "noise_router": {"temperature": 0.0, "vegetation": 0.0, "continents": 0.0,
            "erosion": 0.0, "depth": ground, "ridges": 0.0, "final_density": ground}});
    let mut zip = zip::ZipWriter::new(fs::File::create(rules.join("kurallar.jar")).unwrap());
    let options = zip::write::SimpleFileOptions::default();
    let name = "data/minecraft/worldgen/noise_settings/overworld.json";
    zip.start_file(name, options).unwrap();
    zip.write_all(settings.to_string().as_bytes()).unwrap();
    let villages = r#"{"structures": [{"structure": "minecraft:village_plains", "weight": 1}],
        "placement": {"type": "minecraft:random_spread", "spacing": 34, "separation": 8,
        "salt": 10387312}}"#;
    let village = r#"{"type": "minecraft:jigsaw", "biomes": "minecraft:plains",
        "step": "surface_structures", "spawn_overrides": {}}"#;
    for (name, body) in [
        ("structure_set/villages", villages),
        ("structure/village_plains", village),
    ] {
        let name = format!("data/minecraft/worldgen/{name}.json");
        zip.start_file(name, options).unwrap();
        zip.write_all(body.as_bytes()).unwrap();
    }
    zip.finish().unwrap();

    assert!(seeded(c, World::Overworld).await);
    let tile = get(near, TOKEN).await;
    assert_eq!(tile.status(), 200);
    let tile = tile.bytes().await.unwrap();
    let image = image::load_from_memory(&tile).unwrap().into_rgba8();
    assert_eq!(image.dimensions(), (512, 512));
    let [r, g, b, a] = image.get_pixel(100, 100).0;
    assert!(g > r && g > b && a == 255, "ova yeşildir");
    let mut kept = 0;
    for entry in fs::read_dir(w.home.0.join("tohum")).unwrap().flatten() {
        kept += usize::from(entry.path().join("0/0.0.png").is_file());
    }
    assert_eq!(kept, 1);
    for none in [
        "overworld/seed/9/0/0.png",
        "overworld/seed/0/0/0.jpg",
        "nether/seed/0/0/0.png",
    ] {
        assert_eq!(get(none, TOKEN).await.status(), 404, "{none}");
    }
    let places = async |c: &mut Client, area| {
        let ask = Ask::Places {
            server: id.clone(),
            world: World::Overworld,
            area,
        };
        match c.ask(ask).await {
            Ok(Reply::Places { places }) => places,
            other => panic!("{other:?}"),
        }
    };
    let area = [-2000, -2000, 2000, 2000];
    // 3B: dünya klasörü daha yok, parçalar yine de var.
    let piece = async |path: &str| {
        let answer = get(path, TOKEN).await;
        assert_eq!(answer.status(), 200, "{path}");
        slice_proto::solid::Piece::read(&answer.bytes().await.unwrap()).unwrap()
    };
    for path in ["overworld/solid/0/0.bin", "overworld/far/0/0.bin"] {
        assert!(!piece(path).await.solid.is_empty(), "{path}");
    }
    assert_eq!(get("nether/solid/0/0.bin", TOKEN).await.status(), 404);
    let guessed = places(c, area).await;
    assert!(
        guessed.len() > 10 && guessed.iter().all(|p| p.guess),
        "{guessed:?}"
    );
    assert_eq!(places(c, [-9000, 0, 9000, 100]).await, [], "çok geniş alan");
    // Gezilip gerçekten bulunan köy, hesaplananın yerine geçer.
    let first = guessed[0].clone();
    let (cx, cz) = (first.x.div_euclid(16), first.z.div_euclid(16));
    let (x, z) = (cx * 16, cz * 16);
    let mut land = synth::Synth::new();
    land.set(x, 64, z, "stone");
    land.starts
        .push(((cx, cz), "minecraft:village_plains", [x, z, x + 10, z + 10]));
    let folder = w.home.0.join("servers").join(&id.0);
    let region = folder.join("world/dimensions/minecraft/overworld/region");
    land.write(&region, synth::Format::New);
    let found = places(c, area).await;
    assert_eq!(found.len(), guessed.len());
    let real: Vec<_> = found.iter().filter(|p| !p.guess).collect();
    assert!(real.len() == 1 && real[0].x == x + 5, "{real:?}");
    assert!(!found.contains(&first));
    // Kayıtlı chunk'ın çevresi tahminle dolar.
    let (px, pz) = (x.div_euclid(32), z.div_euclid(32));
    let mixed = piece(&format!("overworld/solid/{px}/{pz}.bin")).await;
    assert!(!mixed.solid.is_empty());
    assert!(!piece("overworld/solid/0/0.bin").await.solid.is_empty());
    // Düz dünya tohumdan hesaplanmaz.
    let properties = w
        .home
        .0
        .join("servers")
        .join(&id.0)
        .join("server.properties");
    let text = fs::read_to_string(&properties).unwrap();
    fs::write(&properties, format!("{text}level-type=minecraft\\:flat\n")).unwrap();
    assert!(!seeded(c, World::Overworld).await);
}

/// Paper 1.8.8'e `flush` gitmez: gerçeği sonsuz döngüye girip diski doldurdu.
#[tokio::test]
async fn old_servers_are_never_asked_to_flush() {
    let mut w = world().await;
    let c = &mut w.client;
    let (id, _) = create(c, Software::Paper, Some("1.8.8")).await;
    let folder = w.home.0.join("servers").join(&id.0);
    fs::write(folder.join("eski.txt"), "").unwrap();
    accept(c, &id).await;
    start(c, &id).await;
    c.done(back_up(&id)).await;
    c.work().await.unwrap();
    let typed = Ask::Console {
        server: id.clone(),
        line: "/save-all  flush".into(),
    };
    assert!(c.ask(typed).await.unwrap_err().contains("kilitleyebilir"));
    c.stop(&id).await;
    let log = fs::read_to_string(folder.join("komutlar.txt")).unwrap();
    assert!(
        log.contains("save-all\n") && !log.contains("flush"),
        "{log}"
    );
}

/// Satır selinde servis yanıt vermeye devam eder, bellek dolmaz, kullanıcı tek uyarı görür.
#[tokio::test]
async fn a_flood_of_lines_is_counted_not_carried() {
    let mut w = world().await;
    let id = installed(&mut w).await;
    let c = &mut w.client;
    start(c, &id).await;
    c.console(&id, "sel").await;
    let warning = c
        .event(|e| match e {
            Event::Line { line, .. } if line.kind == LineKind::Warn => Some(line.text.clone()),
            _ => None,
        })
        .await;
    assert!(
        warning.contains("gösterilmedi") && warning.contains("All chunks"),
        "{warning}"
    );
    tokio::time::sleep(Duration::from_secs(2)).await;
    let asked = std::time::Instant::now();
    let history = Ask::History {
        server: id.clone(),
        limit: 2000,
    };
    let Ok(Reply::History { lines }) = c.ask(history).await else {
        panic!()
    };
    assert!(asked.elapsed() < Duration::from_secs(1));
    let flood = lines
        .iter()
        .filter(|l| l.text.contains("All chunks") && l.kind == LineKind::Info);
    let flood = flood.count();
    assert!((1..=60).contains(&flood), "{flood}");
}

#[tokio::test]
async fn a_mod_is_added_from_a_file() {
    let (mut w, _shop) = world_with_shop(|_| {}).await;
    let c = &mut w.client;
    let (id, _) = create(c, Software::Fabric, None).await;
    let mods = w.home.0.join("servers").join(&id.0).join("mods");
    let away = w.home.0.join("indirilenler");
    fs::create_dir_all(&away).unwrap();
    let read = |path: &Path| Ask::ReadPlugin {
        server: id.clone(),
        path: path.into(),
        inside: None,
    };
    let add = |path: &Path, sha256: &str| Ask::AddPlugin {
        server: id.clone(),
        path: path.into(),
        inside: None,
        sha256: sha256.into(),
    };

    let wrong = away.join("eklenti.jar");
    fs::write(&wrong, plugin_jar("Eklenti", "1")).unwrap();
    let told = c.ask(read(&wrong)).await.unwrap_err();
    assert!(
        told.contains("Paper için") && told.contains("Fabric"),
        "{told}"
    );
    let broken = away.join("bozuk.jar");
    fs::write(&broken, "yarım").unwrap();
    assert!(c.ask(read(&broken)).await.unwrap_err().contains("bozuk"));

    let first = away.join("Benim-1.jar");
    fs::write(&first, mod_jar("Benim", "1")).unwrap();
    let Ok(Reply::PluginFile {
        plugin,
        replaces,
        sha256,
        ..
    }) = c.ask(read(&first)).await
    else {
        panic!()
    };
    assert_eq!(
        (plugin.name.as_str(), plugin.version.as_str()),
        ("Benim", "1")
    );
    assert_eq!(replaces, None);
    // Okumak eklemez.
    assert!(!mods.join("Benim-1.jar").exists());
    c.events.clear();
    c.done(add(&first, &sha256)).await;
    c.plugin_work().await.unwrap();
    assert_eq!(names(&mods), ["Benim-1.jar"]);

    // Yeni sürüm, adı değişse de eskisinin yerine geçer; önce yedek alınır.
    let second = away.join("Benim-2 (1).jar");
    fs::write(&second, mod_jar("Benim", "2")).unwrap();
    let Ok(Reply::PluginFile {
        plugin,
        replaces,
        sha256: new,
        ..
    }) = c.ask(read(&second)).await
    else {
        panic!()
    };
    assert_eq!(
        (plugin.file.as_str(), replaces.as_deref()),
        ("Benim-2.jar", Some("1"))
    );
    c.events.clear();
    c.done(add(&second, &sha256)).await;
    assert!(c.plugin_work().await.unwrap_err().contains("değişti"));
    assert_eq!(names(&mods), ["Benim-1.jar"]);
    c.events.clear();
    c.done(add(&second, &new)).await;
    c.plugin_work().await.unwrap();
    assert_eq!(names(&mods), ["Benim-2.jar"]);
    assert_eq!(c.backups(&id).await[0].reason, BackupReason::BeforeUpdate);
}

/// Koyar, taşır, değiştirir; her seferinde envanter taze okunur.
#[tokio::test]
async fn items_go_to_chosen_places() {
    let mut w = world().await;
    let id = installed(&mut w).await;
    let c = &mut w.client;
    let stack = |id: &str, count| Stack {
        id: format!("minecraft:{id}"),
        count,
    };
    let put = |slot, item: Option<Stack>, was: Option<Stack>| Ask::PutItem {
        server: id.clone(),
        player: "Ali".into(),
        slot,
        item,
        was,
    };
    let shift = |from, to| Ask::MoveItem {
        server: id.clone(),
        player: "Ali".into(),
        from,
        to,
    };
    assert!(c.ask(put(3, Some(stack("dirt", 5)), None)).await.is_err());
    start(c, &id).await;
    c.console(&id, "gir").await;
    c.event(|e| match e {
        Event::Players { players, .. } => (!players.is_empty()).then_some(()),
        _ => None,
    })
    .await;
    let now = async |c: &mut Client| {
        let ask = Ask::Inventory {
            server: id.clone(),
            player: "Ali".into(),
        };
        let Ok(Reply::Inventory { mut items }) = c.ask(ask).await else {
            panic!("envanter gelmedi")
        };
        items.sort_by_key(|item| item.slot);
        let short = |item: Item| (item.slot, item.id.replace("minecraft:", ""), item.count);
        items.into_iter().map(short).collect::<Vec<_>>()
    };
    let row = |slot: i32, id: &str, count: u32| (slot, id.to_owned(), count);
    assert_eq!(now(c).await, [row(0, "bread", 5)]);

    c.done(put(20, Some(stack("dirt", 64)), None)).await;
    assert_eq!(now(c).await, [row(0, "bread", 5), row(20, "dirt", 64)]);
    c.done(shift(0, 103)).await;
    assert_eq!(now(c).await, [row(20, "dirt", 64), row(103, "bread", 5)]);
    c.done(shift(103, 20)).await;
    assert_eq!(now(c).await, [row(20, "bread", 5), row(103, "dirt", 64)]);

    // Arayüzün gördüğü eskimişse, eşya uymuyorsa ya da istek bozuksa dokunulmaz.
    let stale = c.ask(put(20, None, Some(stack("bread", 4)))).await;
    assert!(stale.unwrap_err().contains("az önce değiştirdi"));
    let refused = c.ask(put(100, Some(stack("dirt", 1)), None)).await;
    assert!(refused.unwrap_err().contains("koymadı"));
    assert!(c.ask(shift(20, 100)).await.is_err());
    assert!(c.ask(shift(5, 6)).await.is_err());
    for (slot, item) in [
        (36, stack("dirt", 1)),
        (5, stack("dirt", 65)),
        (5, stack("dirt", 0)),
        (5, stack("saddle", 2)),
        (5, stack("dirt\nstop", 1)),
    ] {
        assert!(
            c.ask(put(slot, Some(item.clone()), None)).await.is_err(),
            "{item:?}"
        );
    }
    assert_eq!(now(c).await, [row(20, "bread", 5), row(103, "dirt", 64)]);
    c.done(put(20, None, Some(stack("bread", 5)))).await;
    assert_eq!(now(c).await, [row(103, "dirt", 64)]);

    // Yalnızca konan eşya geçmişe yazılır.
    let Ok(Reply::Deeds { deeds }) = c.ask(Ask::Deeds { server: id.clone() }).await else {
        panic!()
    };
    let told: Vec<_> = deeds.iter().map(|d| (d.kind, d.note.as_deref())).collect();
    assert_eq!(told, [(DeedKind::Give, Some("64 minecraft:dirt"))]);
}

#[tokio::test]
async fn items_are_listed_and_given() {
    let mut w = world().await;
    let id = installed(&mut w).await;
    let c = &mut w.client;
    let list = Ask::Items { server: id.clone() };
    w.corrupt.store(true, Ordering::SeqCst);
    assert!(c.ask(list.clone()).await.is_err());
    w.corrupt.store(false, Ordering::SeqCst);
    let Ok(Reply::Items { items }) = c.ask(list.clone()).await else {
        panic!("eşyalar gelmedi")
    };
    let apple = ItemKind {
        id: "minecraft:apple".into(),
        name: "Elma".into(),
        alias: Some("Apple".into()),
        stack: 64,
    };
    assert_eq!(items, [apple]);
    // İkinci kez ağ gerekmez.
    w.corrupt.store(true, Ordering::SeqCst);
    assert_eq!(c.ask(list).await, Ok(Reply::Items { items }));

    let give = |player: &str, item: &str, count| Ask::Give {
        server: id.clone(),
        player: player.into(),
        item: item.into(),
        count,
    };
    assert!(c.ask(give("Ali", "minecraft:apple", 1)).await.is_err());
    w.corrupt.store(false, Ordering::SeqCst);
    start(c, &id).await;
    let away = c.ask(give("Ali", "minecraft:apple", 1)).await;
    assert!(away.unwrap_err().contains("oyunda değil"));
    c.console(&id, "gir").await;
    c.event(|e| match e {
        Event::Players { players, .. } => (!players.is_empty()).then_some(()),
        _ => None,
    })
    .await;
    c.done(give("ali", "minecraft:apple", 100)).await;
    let unknown = c.ask(give("Ali", "dis:yok", 1)).await.unwrap_err();
    assert!(unknown.contains("böyle bir eşya yok"), "{unknown}");
    for (item, count) in [
        ("minecraft:apple\nstop", 1),
        ("minecraft:apple[a=b]", 1),
        ("apple", 1),
        ("minecraft:apple", 0),
        ("minecraft:apple", 6401),
    ] {
        assert!(c.ask(give("Ali", item, count)).await.is_err(), "{item}");
    }
    let folder = w.home.0.join("servers").join(&id.0);
    let typed = fs::read_to_string(folder.join("komutlar.txt")).unwrap();
    let typed: Vec<&str> = typed.lines().filter(|l| l.contains("give")).collect();
    assert_eq!(
        typed,
        [
            "minecraft:give Ali minecraft:apple 100",
            "minecraft:give Ali dis:yok 1"
        ]
    );
    let Ok(Reply::Deeds { deeds }) = c.ask(Ask::Deeds { server: id.clone() }).await else {
        panic!()
    };
    let told: Vec<_> = deeds.iter().map(|d| (d.kind, d.note.as_deref())).collect();
    assert_eq!(told, [(DeedKind::Give, Some("100 minecraft:apple"))]);

    // Modun simgesi kendi jar'ından gelir.
    let mut jar = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    let png = vanilla_block("stone", [0, 200, 200, 255])[0].1.clone();
    let model =
        br#"{"parent": "minecraft:item/generated", "textures": {"layer0": "dis:item/dis"}}"#;
    for (name, body) in [
        ("assets/dis/models/item/dis.json", &model[..]),
        ("assets/dis/textures/item/dis.png", &png),
    ] {
        jar.start_file(name, options).unwrap();
        jar.write_all(body).unwrap();
    }
    fs::create_dir(folder.join("mods")).unwrap();
    let jar = jar.finish().unwrap().into_inner();
    fs::write(folder.join("mods/dis.jar"), jar).unwrap();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let icon = async |name: &str| {
        let url = format!("http://{}/v1/items/{name}.png", w.address);
        let got = client.get(url).bearer_auth(TOKEN).send().await.unwrap();
        (got.status().as_u16(), got.bytes().await.unwrap())
    };
    let (status, png) = icon("dis:dis").await;
    assert_eq!(status, 200);
    let picture = image::load_from_memory(&png).unwrap().to_rgba8();
    assert_eq!(picture.get_pixel(5, 5).0, [0, 200, 200, 255]);
    assert_eq!(icon("dis:yok").await.0, 404);

    // Bütün simgeler tek pakette; ilk istekte hazırlanır, sonra hazır durur.
    let url = format!("http://{}/v1/servers/{}/icons.bin", w.address, id.0);
    let bare = client.get(&url).send().await.unwrap();
    assert_eq!(bare.status(), 401);
    let mut pack = None;
    for _ in 0..50 {
        let got = client.get(&url).bearer_auth(TOKEN).send().await.unwrap();
        if got.status() == 200 {
            pack = slice_proto::icons::Icons::read(got.bytes().await.unwrap().to_vec());
            break;
        }
        assert_eq!(got.status(), 503);
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let pack = pack.expect("paket gelmedi");
    let (width, height, pixels) = pack.get("apple").unwrap();
    assert_eq!(pixels.len() as u32, width * height * 4);
    assert_eq!(pixels[..4], [200, 0, 200, 255]);
    let url = format!("http://{}/v1/servers/yok/icons.bin", w.address);
    let none = client.get(url).bearer_auth(TOKEN).send().await.unwrap();
    assert_eq!(none.status(), 404);
    assert_eq!(icon("dis:..%2F..%2Fa").await.0, 404);
}

/// Oyunda ve konsoldan yapılan işlemler geçmişe yazılır, servis kapanınca da durur.
#[tokio::test]
async fn deeds_are_remembered() {
    let mut w = world().await;
    let id = installed(&mut w).await;
    let c = &mut w.client;
    start(c, &id).await;
    c.console(&id, "gir").await;
    for line in [
        "[Veli: Kicked Ali: küfür]",
        "Banned Ali: Banned by an operator",
        "[Ali: Set own game mode to Creative Mode]",
    ] {
        c.console(&id, &format!("yaz {line}")).await;
    }
    c.event(|e| match e {
        Event::Players { players, .. } => {
            let mode = players.first().and_then(|p| p.mode);
            (mode == Some(GameMode::Creative)).then_some(())
        }
        _ => None,
    })
    .await;
    let ask = Ask::Deeds { server: id.clone() };
    let Ok(Reply::Deeds { deeds }) = c.ask(ask.clone()).await else {
        panic!()
    };
    let found: Vec<_> = deeds.iter().map(|d| (d.kind, d.by.as_deref())).collect();
    assert_eq!(
        found,
        [(DeedKind::Kick, Some("Veli")), (DeedKind::Ban, None)]
    );
    assert_eq!(deeds[0].note.as_deref(), Some("küfür"));
    let sources = upstream(w.corrupt.clone(), w.newer.clone()).await;
    let again = Service::open(config(&w.home.0, sources)).unwrap();
    assert_eq!(again.answer(ask).await, Ok(Reply::Deeds { deeds }));
}

#[tokio::test]
async fn players_see_the_restart_coming() {
    let mut w = world().await;
    let id = installed(&mut w).await;
    start(&mut w.client, &id).await;
    let folder = w.home.0.join("servers").join(&id.0);
    let log = || fs::read_to_string(folder.join("komutlar.txt")).unwrap_or_default();
    let plan = RestartPlan {
        days: Vec::new(),
        times: vec![(4, 0)],
        warn: vec![5],
        message: "\"Ara\" @a {dakika}".into(),
    };
    let set = Ask::PlanRestarts {
        server: id.clone(),
        plan: Some(plan),
    };
    assert_eq!(w.client.ask(set).await, Ok(Reply::Done));
    let at = w.service.servers()[0].restart_at_ms.unwrap();
    // Kimse yokken oyuna yazılmaz: `@a` hata yazdırırdı.
    w.service.restarts_due(at - 300_000);
    w.client.console(&id, "gir").await;
    let joined = |event: &Event| match event {
        Event::Players { players, .. } => (!players.is_empty()).then_some(()),
        _ => None,
    };
    w.client.event(joined).await;
    assert!(!log().contains("tellraw"));

    for left in [10_000, 9_000, 8_000] {
        w.service.restarts_due(at - left);
    }
    let shown = async |w: &mut World1, wanted: &str| {
        w.client
            .event(|event| match event {
                Event::Line { line, .. } => {
                    assert!(!line.text.contains("title"), "{line:?}");
                    line.text.contains(wanted).then_some(())
                }
                _ => None,
            })
            .await;
    };
    shown(&mut w, "Duyuru: \"Ara\" @a 10 saniye").await;
    w.client.console(&id, "son").await;
    shown(&mut w, "komut: son").await;
    let said = log();
    // Alanların sırası derlemeye göre değişir (serde_json `preserve_order`); anlamına bakılır.
    let told = |command: &str| -> Vec<serde_json::Value> {
        said.lines()
            .filter_map(|line| line.strip_prefix(command))
            .map(|text| serde_json::from_str(text).unwrap())
            .collect()
    };
    let gold = |text: &str| serde_json::json!({ "color": "gold", "text": text });
    assert_eq!(told("tellraw @a "), [gold("\"Ara\" @a 10 saniye")]);
    assert_eq!(told("title @a title "), ["10", "9", "8"].map(gold));

    w.service.restarts_due(at);
    w.client.states(|s| *s == State::Stopped).await;
    w.client
        .states(|s| matches!(s, State::Running { .. }))
        .await;
}

/// Yetki, yasak ve atma: açıkken oyunun komutuyla, kapalıyken dosyayla.
#[tokio::test]
async fn staff_and_bans_work_open_and_closed() {
    let mut w = world().await;
    let id = installed(&mut w).await;
    let folder = w.home.0.join("servers").join(&id.0);
    let c = &mut w.client;
    let set = |player: &str, role| Ask::SetStaff {
        server: id.clone(),
        player: player.into(),
        name: None,
        role,
    };
    let ban = |player: &str, reason: &str| Ask::Ban {
        server: id.clone(),
        player: player.into(),
        reason: Some(reason.into()),
    };
    let unban = |player: &str| Ask::Unban {
        server: id.clone(),
        player: player.into(),
    };
    let level = || {
        let text = fs::read_to_string(folder.join("ops.json")).unwrap_or_default();
        let ops: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
        ops[0]["level"].as_u64()
    };
    let (owner, moderator) = (Some(Role::Owner), Some(Role::Moderator));

    // Kapalı.
    assert_eq!(c.ask(set("notch", moderator)).await, Ok(Reply::Done));
    assert_eq!(level(), Some(3));
    assert_eq!(c.ask(set("notch", None)).await, Ok(Reply::Done));
    assert!(c.ask(set("a b", owner)).await.is_err());
    assert_eq!(c.ask(ban("notch", "hile")).await, Ok(Reply::Done));
    let bans = Ask::Bans { server: id.clone() };
    let Ok(Reply::Bans { bans: found }) = c.ask(bans.clone()).await else {
        panic!()
    };
    assert_eq!(found[0].reason.as_deref(), Some("hile"));
    assert_eq!(c.ask(unban("notch")).await, Ok(Reply::Done));
    assert!(c.ask(unban("notch")).await.is_err());

    // Açık.
    start(c, &id).await;
    c.console(&id, "gir").await;
    assert_eq!(c.ask(set("notch", owner)).await, Ok(Reply::Done));
    assert_eq!(level(), Some(4));
    // Bu seviye açıkken verilemez: eskisi hemen alınır, yenisi sıradaki açılışı bekler.
    assert_eq!(c.ask(set("notch", moderator)).await, Ok(Reply::Done));
    assert_eq!(level(), None);
    let list = Ask::Staff { server: id.clone() };
    let Ok(Reply::Staff { staff }) = c.ask(list.clone()).await else {
        panic!()
    };
    assert_eq!((staff.len(), staff[0].role), (1, Role::Moderator));
    assert!(staff[0].waits);

    assert_eq!(c.ask(ban("notch", "kötü söz")).await, Ok(Reply::Done));
    assert!(c.ask(ban("notch", "")).await.is_err());
    assert_eq!(c.ask(unban("notch")).await, Ok(Reply::Done));
    let kick = |player: &str| Ask::Kick {
        server: id.clone(),
        player: player.into(),
        reason: None,
    };
    assert_eq!(c.ask(kick("Ali")).await, Ok(Reply::Done));
    let gone = c.ask(kick("Veli")).await.unwrap_err();
    assert_eq!(gone, "Oyuncu oyunda değil.");

    let Ok(Reply::Deeds { deeds }) = c.ask(Ask::Deeds { server: id.clone() }).await else {
        panic!()
    };
    let kinds: Vec<_> = deeds.iter().map(|deed| (deed.kind, deed.role)).collect();
    use DeedKind::*;
    assert_eq!(
        kinds,
        [
            (Promote, moderator),
            (Demote, None),
            (Ban, None),
            (Unban, None),
            (Promote, owner),
            (Demote, None),
            (Ban, None),
            (Unban, None),
            (Kick, None),
        ]
    );

    let stop = Ask::Stop { server: id.clone() };
    assert_eq!(c.ask(stop).await, Ok(Reply::Done));
    c.states(|s| *s == State::Stopped).await;
    start(c, &id).await;
    assert_eq!(level(), Some(3));

    // Yönetim protokolü varsa seviye açıkken de verilir.
    assert_eq!(c.ask(set("notch", None)).await, Ok(Reply::Done));
    let properties = fs::read_to_string(folder.join("server.properties")).unwrap();
    let read = |key: &str| {
        let line = properties.lines().find_map(|line| line.strip_prefix(key));
        line.unwrap().trim_start_matches('=').to_owned()
    };
    assert_eq!(read("management-server-tls-enabled"), "false");
    let bearer = format!("Bearer {}", read("management-server-secret"));
    let port: u16 = read("management-server-port").parse().unwrap();
    let door = tokio::net::TcpListener::bind(("127.0.0.1", port))
        .await
        .unwrap();
    let ops = folder.join("ops.json");
    tokio::spawn(async move {
        use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
        let (stream, _) = door.accept().await.unwrap();
        #[allow(clippy::result_large_err)]
        let check = |request: &Request, response: Response| -> Result<Response, ErrorResponse> {
            assert_eq!(request.headers()["Authorization"], bearer.as_str());
            Ok(response)
        };
        let accepted = tokio_tungstenite::accept_hdr_async(stream, check).await;
        let mut socket = accepted.unwrap();
        while let Some(Ok(message)) = socket.next().await {
            let Ok(text) = message.to_text() else { return };
            let asked: serde_json::Value = serde_json::from_str(text).unwrap();
            assert_eq!(asked["method"], "minecraft:operators/add");
            let one = &asked["params"]["add"][0];
            let (name, level) = (&one["player"]["name"], &one["permissionLevel"]);
            let list = serde_json::json!([{"uuid": "1", "name": name, "level": level}]);
            fs::write(&ops, list.to_string()).unwrap();
            let reply = serde_json::json!({"jsonrpc": "2.0", "id": asked["id"], "result": []});
            let sent = tokio_tungstenite::tungstenite::Message::text(reply.to_string());
            socket.send(sent).await.unwrap();
        }
    });
    assert_eq!(c.ask(set("notch", moderator)).await, Ok(Reply::Done));
    assert_eq!(level(), Some(3));
}

impl Client {
    async fn gate(&mut self, wanted: impl Fn(&Gate) -> bool) -> Reach {
        self.event(|event| match event {
            Event::Reach { reach, .. } if wanted(&reach.gate) => Some(reach.clone()),
            _ => None,
        })
        .await
    }
}

/// Modemdeki kapı: yalnız istenince, yalnız sunucu açıkken, süreli.
#[tokio::test]
async fn the_gate_opens_and_closes_with_the_server() {
    let router = modem::Modem::new("88.230.1.2").await;
    // Başka adresi gösteren yanıta gidilmez.
    let pages = vec!["http://127.0.0.9:1/tuzak.xml".into(), router.page.clone()];
    let net = modem::network(pages).await;
    let mut w = world_with(|config| config.net = net).await;
    tokio::spawn(w.service.clone().keep_gates());
    let id = installed(&mut w).await;
    let c = &mut w.client;
    let look = |ask_router| Ask::Reach {
        server: id.clone(),
        ask_router,
    };
    let Ok(Reply::Reach { reach }) = c.ask(look(false)).await else {
        panic!()
    };
    assert_eq!(reach.gate, Gate::Shut);
    assert_eq!(reach.home.as_deref(), Some("127.0.0.1"));
    assert_eq!(reach.internet, None);
    start(c, &id).await;
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert!(router.rules().is_empty(), "istenmeden kapı açılmaz");
    let Ok(Reply::Reach { reach }) = c.ask(look(true)).await else {
        panic!()
    };
    assert_eq!(reach.internet.as_deref(), Some("88.230.1.2"));
    assert_eq!((reach.gate, router.rules().len()), (Gate::Shut, 0));

    let gate = |on| Ask::OpenGate {
        server: id.clone(),
        on,
    };
    assert_eq!(c.ask(gate(true)).await, Ok(Reply::Done));
    let reach = c.gate(|gate| *gate == Gate::Open).await;
    let rules = router.rules();
    assert_eq!(rules.len(), 1);
    assert_eq!((rules[0].port, rules[0].kind.as_str()), (reach.port, "TCP"));
    assert_eq!(
        (rules[0].client.as_str(), rules[0].lease),
        ("127.0.0.1", 3600)
    );

    // Modem yeniden başladı, kuralları unuttu.
    router.change(|mind| mind.rules.clear());
    let end = std::time::Instant::now() + Duration::from_secs(10);
    while router.rules().is_empty() {
        assert!(std::time::Instant::now() < end, "kapı yeniden açılmadı");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    // Süresi dolmadan boşuna yenilenmez.
    let adds = router.mind.lock().unwrap().adds;
    tokio::time::sleep(Duration::from_millis(900)).await;
    assert_eq!(router.mind.lock().unwrap().adds, adds);

    // Yanıt vermez olur, sonra döner.
    router.change(|mind| mind.off = true);
    c.gate(|gate| *gate == Gate::NoAnswer).await;
    router.change(|mind| mind.off = false);
    c.gate(|gate| *gate == Gate::Open).await;

    let stop = Ask::Stop { server: id.clone() };
    assert_eq!(c.ask(stop).await, Ok(Reply::Done));
    c.gate(|gate| *gate == Gate::Waiting).await;
    let end = std::time::Instant::now() + Duration::from_secs(10);
    while !router.rules().is_empty() {
        assert!(std::time::Instant::now() < end, "kapı kapanmadı");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    // İstek kalıcıdır; servis kapanırken kapı da kapanır.
    start(c, &id).await;
    c.gate(|gate| *gate == Gate::Open).await;
    assert_eq!(router.rules().len(), 1);
    w.service.shutdown().await;
    assert!(router.rules().is_empty());
}

/// Kapının açılamadığı durumlar ve başkasının kuralı.
#[tokio::test]
async fn other_peoples_rules_are_left_alone() {
    let router = modem::Modem::new("100.70.1.2").await;
    let second = modem::Modem::new("10.0.0.7").await;
    let net = modem::network(vec![second.page.clone(), router.page.clone()]).await;
    let mut w = world_with(|config| config.net = net).await;
    tokio::spawn(w.service.clone().keep_gates());
    let id = installed(&mut w).await;
    let c = &mut w.client;
    let gate = |on| Ask::OpenGate {
        server: id.clone(),
        on,
    };
    assert_eq!(c.ask(gate(true)).await, Ok(Reply::Done));
    let port = c.gate(|gate| *gate == Gate::Waiting).await.port;
    start(c, &id).await;
    let reach = c.gate(|gate| *gate == Gate::Shared).await;
    assert_eq!(reach.internet, None);

    // Port evdeki başka bir SliceGame'de.
    let theirs = modem::Rule {
        port,
        kind: "TCP".into(),
        client: "192.168.1.50".into(),
        label: "SliceGame 11223344".into(),
        lease: 3600,
    };
    router.change(|mind| {
        mind.outside = "88.230.1.2".into();
        mind.rules.push(theirs.clone());
    });
    second.change(|mind| mind.off = true);
    c.gate(|gate| matches!(gate, Gate::Refused { reason } if reason.contains("başka bir cihaza")))
        .await;
    assert_eq!(c.ask(gate(false)).await, Ok(Reply::Done));
    c.gate(|gate| *gate == Gate::Shut).await;
    assert_eq!(router.rules(), std::slice::from_ref(&theirs));

    // Kullanıcının elle yazdığı kural işe yarar ama silinmez.
    let own = modem::Rule {
        client: "127.0.0.1".into(),
        label: "minecraft".into(),
        lease: 0,
        ..theirs
    };
    router.change(|mind| mind.rules = vec![own.clone()]);
    assert_eq!(c.ask(gate(true)).await, Ok(Reply::Done));
    c.gate(|gate| *gate == Gate::Open).await;
    assert_eq!(c.ask(gate(false)).await, Ok(Reply::Done));
    c.gate(|gate| *gate == Gate::Shut).await;
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert_eq!(router.rules(), [own]);

    router.change(|mind| {
        mind.rules.clear();
        mind.refuse = Some(606);
    });
    assert_eq!(c.ask(gate(true)).await, Ok(Reply::Done));
    c.gate(|gate| matches!(gate, Gate::Refused { reason } if reason.contains("606")))
        .await;
}

/// Süre kabul etmeyen modemde çöken servisin kapısını yenisi kapatır.
#[tokio::test]
async fn a_permanent_gate_is_closed_after_a_crash() {
    let router = modem::Modem::new("88.230.1.2").await;
    router.change(|mind| mind.permanent_only = true);
    let net = modem::network(vec![router.page.clone()]).await;
    let mut w = world_with(|config| config.net = net).await;
    let keeper = tokio::spawn(w.service.clone().keep_gates());
    let id = installed(&mut w).await;
    let c = &mut w.client;
    let gate = Ask::OpenGate {
        server: id.clone(),
        on: true,
    };
    assert_eq!(c.ask(gate).await, Ok(Reply::Done));
    start(c, &id).await;
    c.gate(|gate| *gate == Gate::Open).await;
    assert_eq!(router.rules()[0].lease, 0);
    keeper.abort();

    let sources = upstream(w.corrupt.clone(), w.newer.clone()).await;
    let mut config = config(&w.home.0, sources);
    config.net = net;
    let again = Service::open(config).unwrap();
    tokio::spawn(again.keep_gates());
    let end = std::time::Instant::now() + Duration::from_secs(10);
    while !router.rules().is_empty() {
        assert!(std::time::Instant::now() < end, "eski kapı açık kaldı");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Başka ağa geçince kapı yeni adresle açılır.
#[cfg(not(target_os = "macos"))]
#[tokio::test]
async fn the_gate_follows_a_new_address() {
    static MOVED: AtomicBool = AtomicBool::new(false);
    fn cards() -> Vec<slice_service::card::Card> {
        let mut cards = modem::here();
        if MOVED.load(Ordering::SeqCst) {
            cards[0].address = Ipv4Addr::new(127, 0, 0, 5);
        }
        cards
    }
    let router = modem::Modem::new("88.230.1.2").await;
    let mut net = modem::network(vec![router.page.clone()]).await;
    net.cards = cards;
    let mut w = world_with(|config| config.net = net).await;
    tokio::spawn(w.service.clone().keep_gates());
    let id = installed(&mut w).await;
    let c = &mut w.client;
    let gate = Ask::OpenGate {
        server: id.clone(),
        on: true,
    };
    assert_eq!(c.ask(gate).await, Ok(Reply::Done));
    start(c, &id).await;
    c.gate(|gate| *gate == Gate::Open).await;
    MOVED.store(true, Ordering::SeqCst);
    let reach = c
        .event(|event| match event {
            Event::Reach { reach, .. } => (reach.gate == Gate::Open
                && reach.home.as_deref() == Some("127.0.0.5"))
            .then(|| reach.clone()),
            _ => None,
        })
        .await;
    assert_eq!(reach.gate, Gate::Open);
    let rules = router.rules();
    assert_eq!((rules.len(), rules[0].client.as_str()), (1, "127.0.0.5"));
}

/// Oyunun içinden gelen haber beklemeden arayüze ulaşır, taşıma isteği oyuna gider.
#[tokio::test]
async fn the_game_itself_tells_what_happens() {
    let mut w = world().await;
    let id = installed(&mut w).await;
    let folder = w.home.0.join("servers").join(&id.0);
    fs::write(folder.join("sahte.txt"), "canli").unwrap();
    let c = &mut w.client;
    start(c, &id).await;
    let moves = c
        .event(|event| match event {
            Event::Moves { moves, .. } => Some(moves.clone()),
            _ => None,
        })
        .await;
    assert_eq!(
        (moves[0].player.as_str(), moves[0].yaw),
        ("Ali", Some(270.0))
    );
    assert_eq!(moves[0].at.world, slice_proto::World::Nether);

    let ask = |player: &str, from, to| Ask::MoveItem {
        server: id.clone(),
        player: player.into(),
        from,
        to,
    };
    assert_eq!(c.ask(ask("Ali", 0, 103)).await, Ok(Reply::Done));
    assert!(
        c.ask(ask("Veli", 0, 1))
            .await
            .unwrap_err()
            .contains("oyunda")
    );
    assert!(c.ask(ask("Ali", 0, 77)).await.is_err());
}

/// Aracı Java'yı açtırmıyorsa sunucu onsuz açılır ve bu hatırlanır; sorun başkaysa unutulur.
#[tokio::test]
async fn a_server_that_cannot_carry_the_agent_opens_without_it() {
    let mut w = world().await;
    let id = installed(&mut w).await;
    let folder = w.home.0.join("servers").join(&id.0);
    let note = folder.join("slice-canli.json");
    fs::write(folder.join("sahte.txt"), "aracisiz").unwrap();
    let c = &mut w.client;
    start(c, &id).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(fs::read_to_string(&note).unwrap().contains("true"));
    let stop = Ask::Stop { server: id.clone() };
    assert_eq!(c.ask(stop).await, Ok(Reply::Done));
    c.states(|s| *s == State::Stopped).await;

    fs::remove_file(&note).unwrap();
    fs::write(folder.join("sahte.txt"), "aracisiz hep").unwrap();
    let open = Ask::Start { server: id.clone() };
    assert_eq!(c.ask(open).await, Ok(Reply::Done));
    // İlk çöküşten sonra bir kez daha denenir, ikincisinde durur.
    for _ in 0..2 {
        c.states(|s| matches!(s, State::Crashed { .. })).await;
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    let state = w.service.servers()[0].state.clone();
    assert!(matches!(state, State::Crashed { .. }), "{state:?}");
    assert!(!note.exists());
}

/// Dosya sayfası: gizli kayıtlar görünmez, açık dünyaya dokunulmaz, silinen geri gelir.
#[tokio::test]
async fn files_are_browsed_and_changed() {
    let mut w = world().await;
    let id = installed(&mut w).await;
    let folder = w.home.0.join("servers").join(&id.0);
    fs::create_dir_all(folder.join("world/region")).unwrap();
    fs::write(folder.join("world/level.dat"), "x").unwrap();
    let server = || id.clone();
    let c = &mut w.client;
    start(c, &id).await;

    let list = Ask::Files {
        server: server(),
        folder: String::new(),
    };
    let Ok(Reply::Files { files, .. }) = c.ask(list).await else {
        panic!()
    };
    let names: Vec<_> = files.iter().map(|file| file.path.as_str()).collect();
    assert!(names.contains(&"server.properties") && names.contains(&"world"));
    assert!(
        names.iter().all(|name| !name.starts_with("slice")),
        "{names:?}"
    );
    let one = |name: &str| files.iter().find(|file| file.path == name).unwrap();
    assert!(one("world").locked.is_some() && one("server.jar").locked.is_some());
    assert!(one("server.properties").text && one("server.properties").locked.is_none());

    let read = |path: &str| Ask::ReadFile {
        server: server(),
        path: path.into(),
    };
    let Ok(Reply::File { text, stamp, .. }) = c.ask(read("server.properties")).await else {
        panic!()
    };
    assert!(c.ask(read("slice.json")).await.is_err());
    assert!(c.ask(read("../../token")).await.is_err());
    let save = |text: String, stamp: Option<String>| Ask::SaveFile {
        server: server(),
        path: "server.properties".into(),
        text,
        stamp,
    };
    let new = format!("{text}rcon.password=cok-gizli\n");
    let Ok(Reply::FileSaved { .. }) = c.ask(save(new, Some(stamp.clone()))).await else {
        panic!()
    };
    assert!(c.ask(save(text, Some(stamp))).await.is_err());
    let Ok(Reply::File { text, .. }) = c.ask(read("server.properties")).await else {
        panic!()
    };
    assert!(text.contains("rcon.password=(gizli)"), "{text}");

    // Düzenleyicinin açtığı en büyük dosya bağlantıyı koparmadan gidip gelir.
    let big = "ş\"\n".repeat(250_000);
    let new = Ask::SaveFile {
        server: server(),
        path: "buyuk.txt".into(),
        text: big.clone(),
        stamp: None,
    };
    assert!(matches!(c.ask(new).await, Ok(Reply::FileSaved { .. })));
    let Ok(Reply::File { text, .. }) = c.ask(read("buyuk.txt")).await else {
        panic!()
    };
    assert!(text == big);

    let delete = |path: &str| Ask::DeleteFile {
        server: server(),
        path: path.into(),
    };
    let why = c.ask(delete("world")).await.unwrap_err();
    assert!(why.contains("dünya"), "{why}");
    assert_eq!(c.ask(Ask::Stop { server: server() }).await, Ok(Reply::Done));
    c.states(|s| *s == State::Stopped).await;
    assert_eq!(c.ask(delete("world")).await, Ok(Reply::Done));
    assert!(!folder.join("world").exists());
    let Ok(Reply::Trash { items }) = c.ask(Ask::Trash { server: server() }).await else {
        panic!()
    };
    assert_eq!((items.len(), items[0].path.as_str()), (2, "world"));
    let back = Ask::Untrash {
        server: server(),
        item: items[0].id.clone(),
    };
    assert_eq!(
        c.ask(back).await,
        Ok(Reply::FilePlace {
            path: "world".into()
        })
    );
    assert!(folder.join("world/level.dat").is_file());
    let empty = Ask::EmptyTrash {
        server: server(),
        item: None,
    };
    assert_eq!(c.ask(empty).await, Ok(Reply::Done));
}
