//! Sahte indirme kaynakları ve sahte sunucuyla uçtan uca.

#[path = "../../slice-mcmap/tests/synth/mod.rs"]
mod synth;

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
        tar.append_data(&mut header, "jdk-25-jre/bin/java", java.as_slice())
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

/// `corrupt` açıkken jar'ın içeriği özetiyle tutmaz.
async fn upstream(corrupt: Arc<AtomicBool>) -> Sources {
    let (java_name, java) = java_archive();
    let java = Bytes::from(java);
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let root = format!("http://{}", listener.local_addr().unwrap());
    let base = root.clone();
    let router = Router::new().fallback(move |request: Request| {
        let build = |id: u32, channel: &str| {
            serde_json::json!({"id": id, "channel": channel, "downloads": {"server:default": {
                "name": "paper.jar", "url": format!("{base}/jar"), "size": JAR.len(),
                "checksums": {"sha256": sha(JAR)}}}})
        };
        let json = match request.uri().path() {
            "/projects/paper" => serde_json::json!({"versions": {
                "1.21": ["1.21.11", "1.21"], "26.4": ["26.4.1", "26.4-rc-1"], "26.3": ["26.3"]}}),
            "/projects/paper/versions/26.4.1/builds" => serde_json::json!([build(94, "BETA")]),
            "/projects/paper/versions/26.3/builds" => {
                serde_json::json!([build(9, "ALPHA"), build(7, "STABLE"), build(8, "STABLE")])
            }
            "/mc/game/version_manifest_v2.json" => serde_json::json!({"versions": [
                {"id": "26.3", "url": format!("{base}/26.3.json")},
                {"id": "1.21", "url": format!("{base}/26.3.json")}]}),
            "/26.3.json" => serde_json::json!({"javaVersion": {"majorVersion": 25}}),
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
        adoptium: root,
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
}

impl Client {
    async fn open(address: SocketAddr) -> Self {
        let (socket, _) = connect_async(format!("ws://{address}/v1")).await.unwrap();
        Self {
            socket,
            id: 0,
            events: Vec::new(),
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
        match wait.await.expect("yanıt gelmedi") {
            Some(Ok(Message::Text(text))) => Some(serde_json::from_str(&text).unwrap()),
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
    service: Service,
    address: SocketAddr,
    client: Client,
}

async fn world() -> World1 {
    let home = Home::new();
    let corrupt = Arc::new(AtomicBool::new(false));
    let sources = upstream(corrupt.clone()).await;
    let service = Service::open(config(&home.0, sources)).unwrap();
    tokio::spawn(service.clone().keep_maps_fresh());
    let address = serve(api::router(service.clone(), TOKEN.into(), service.maps())).await;
    let client = Client::hello(address).await;
    World1 {
        home,
        corrupt,
        service,
        address,
        client,
    }
}

fn free_port() -> u16 {
    let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    listener.local_addr().unwrap().port()
}

fn new_server() -> NewServer {
    NewServer {
        name: "Köy SMP".into(),
        game: Game::Minecraft,
        version: None,
        port: free_port(),
        slots: 12,
        memory_mb: 512,
    }
}

/// Kurar ve sahte sunucu için EULA adımını geçer.
async fn installed(client: &mut Client) -> ServerId {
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
    assert_eq!(seen[0], State::Starting);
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
        [State::Stopping, State::Stopped, State::Starting]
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
    let c = &mut w.client;
    let id = installed(c).await;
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
    let c = &mut w.client;
    let id = installed(c).await;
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
    let seen = c.states(|s| *s != State::Starting).await;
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
    let left: Vec<_> = fs::read_dir(folder)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(left, ["slice.json"]);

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
    assert_eq!(names(&folder), ["server.indiriliyor", "slice.json"]);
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
    assert_eq!(names(&folder), ["slice.json"]);
    assert!(c.ask(cancel).await.is_err());
}

#[tokio::test]
async fn settings_updates_and_deleting() {
    let mut w = world().await;
    let c = &mut w.client;
    let id = installed(c).await;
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

    let update = Ask::Update { server: id.clone() };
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
        std::os::unix::fs::symlink(&outside, folder.join("world")).unwrap();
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
    let id = installed(&mut w.client).await;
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
    let id = installed(&mut w.client).await;
    start(&mut w.client, &id).await;

    // İlk servis bırakmadan ikincisi açılırsa süreç "arkada açık" görünür.
    let sources = upstream(w.corrupt.clone()).await;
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
    let c = &mut w.client;
    let id = installed(c).await;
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
