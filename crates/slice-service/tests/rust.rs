//! Rust oyununun sunucusu: sahte SteamCMD ve sahte sunucuyla (`examples/fake_rust.rs`).
#![cfg(not(target_os = "macos"))] // Mac'te gerçek Wine ister.

#[path = "../../slice-rustmap/tests/synth/mod.rs"]
mod synth;

mod modem;

#[path = "ortak/derleme.rs"]
mod derleme;

use std::{
    fs,
    io::Write,
    net::Ipv4Addr,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU32, Ordering},
    time::Duration,
};

use axum::{Router, body::Bytes, extract::Request, http::StatusCode, response::IntoResponse};
use slice_proto::*;
use slice_service::{
    Config, PieceRequest, Service, TileRequest, TileSource, api, files, install::Sources,
};
use tokio::{sync::broadcast, time::timeout};

struct Home(PathBuf);

impl Home {
    fn new() -> Self {
        // Boşluk ve Türkçe harf: gerçek kullanıcı klasörleri böyle.
        let name = format!("slice rust ığdır {}", files::random_hex(8).unwrap());
        let dir = std::env::temp_dir().join(name);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn order(&self, text: &str) {
        fs::write(self.0.join("sahte-steam.txt"), text).unwrap();
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        // Yarıda kalan test sahte sunucusunu açık bırakmasın.
        let kind = sysinfo::ProcessRefreshKind::nothing().with_exe(sysinfo::UpdateKind::Always);
        if let Ok(mut system) = sysinfo::System::new() {
            system.refresh_processes_specifics(sysinfo::ProcessesToUpdate::All, true, kind);
            for process in system.processes().values() {
                if process.exe().is_some_and(|exe| exe.starts_with(&self.0)) {
                    process.kill();
                }
            }
        }
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn fake() -> Vec<u8> {
    let name = format!("examples/fake_rust{}", std::env::consts::EXE_SUFFIX);
    let exe = std::env::current_exe().unwrap();
    let path = exe.ancestors().map(|dir| dir.join(&name));
    let path = path.into_iter().find(|path| path.is_file());
    fs::read(path.expect("önce: cargo build -p slice-service --examples")).unwrap()
}

/// Valve'ınki gibi bir SteamCMD paketi.
fn archive() -> Vec<u8> {
    let program = fake();
    if cfg!(windows) {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file("steamcmd.exe", options).unwrap();
        zip.write_all(&program).unwrap();
        zip.finish().unwrap().into_inner()
    } else {
        let gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        let mut tar = tar::Builder::new(gzip);
        let mut header = tar::Header::new_gnu();
        header.set_size(program.len() as u64);
        header.set_mode(0o755);
        tar.append_data(&mut header, "steamcmd.sh", program.as_slice())
            .unwrap();
        tar.into_inner().unwrap().finish().unwrap()
    }
}

/// Carbon'unki gibi bir paket.
fn carbon_package() -> Vec<u8> {
    let entries = [
        ("carbon.sh", "betik"),
        ("libdoorstop.so", "kanca"),
        ("winhttp.dll", "kanca"),
        ("carbon/managed/Carbon.Preloader.dll", "giriş"),
        ("carbon/managed/Carbon.dll", "asıl"),
    ];
    if cfg!(windows) {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, text) in entries {
            let options = zip::write::SimpleFileOptions::default();
            zip.start_file(name, options).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
        return zip.finish().unwrap().into_inner();
    }
    let gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    let mut tar = tar::Builder::new(gzip);
    for (name, text) in entries {
        let mut header = tar::Header::new_gnu();
        header.set_size(text.len() as u64);
        header.set_mode(0o644);
        tar.append_data(&mut header, name, text.as_bytes()).unwrap();
    }
    tar.into_inner().unwrap().finish().unwrap()
}

/// Oxide'ınki gibi bir paket: oyunun `code` kodlu yapısı için.
fn oxide_package(code: u8) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let mut heart = derleme::assembly(code);
    heart.extend_from_slice(b"oxide");
    for (name, bytes) in [
        ("Assembly-CSharp.dll", heart.as_slice()),
        ("Oxide.Core.dll", b"asil"),
    ] {
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file(format!("RustDedicated_Data/Managed/{name}"), options)
            .unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

async fn sources() -> Sources {
    use sha2::Digest;
    let oxide = Bytes::from(oxide_package(1));
    let archive = Bytes::from(archive());
    let carbon = Bytes::from(carbon_package());
    let digest = format!("sha256:{}", files::hex(&sha2::Sha256::digest(&carbon)));
    let router = Router::new().fallback(move |request: Request| {
        let path = request.uri().path();
        let known = path == "/steamcmd.zip" || path == "/steamcmd_linux.tar.gz";
        let host = request.headers()["host"].to_str().unwrap();
        let asset = |name: &str| {
            serde_json::json!({"name": name, "size": carbon.len(), "digest": digest,
                "browser_download_url": format!("http://{host}/carbon/paket")})
        };
        if path == "/esya/rifle.ak.webp" {
            let mut webp = std::io::Cursor::new(Vec::new());
            image::RgbaImage::from_pixel(128, 128, image::Rgba([9, 8, 7, 255]))
                .write_to(&mut webp, image::ImageFormat::WebP)
                .unwrap();
            return std::future::ready(webp.into_inner().into_response());
        }
        let carbon = match path {
            "/carbon/surumler" => {
                Some(r#"[{"name":"production_build","version":"2.0.274"}]"#.into_response())
            }
            "/carbon/yayim" => {
                let assets = [
                    asset("Carbon.Linux.Release.tar.gz"),
                    asset("Carbon.Windows.Release.zip"),
                ];
                Some(
                    serde_json::json!({ "assets": assets })
                        .to_string()
                        .into_response(),
                )
            }
            "/carbon/paket" => Some(carbon.clone().into_response()),
            "/oxide/yayim" => {
                let digest = format!("sha256:{}", files::hex(&sha2::Sha256::digest(&oxide)));
                let asset = |name: &str| {
                    serde_json::json!({"name": name, "size": oxide.len(), "digest": digest,
                        "browser_download_url": format!("http://{host}/oxide/paket")})
                };
                let assets = [asset("Oxide.Rust-linux.zip"), asset("Oxide.Rust.zip")];
                let release = serde_json::json!({"tag_name": "2.0.8159", "assets": assets});
                Some(release.to_string().into_response())
            }
            "/oxide/paket" => Some(oxide.clone().into_response()),
            _ => None,
        };
        if let Some(reply) = carbon {
            return std::future::ready(reply);
        }
        std::future::ready(if known {
            archive.clone().into_response()
        } else {
            StatusCode::NOT_FOUND.into_response()
        })
    });
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let steam = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await });
    Sources {
        rust_items: format!("{steam}/esya"),
        carbon_builds: format!("{steam}/carbon/surumler"),
        carbon_release: format!("{steam}/carbon/yayim"),
        carbon_files: format!("{steam}/carbon/"),
        oxide_release: format!("{steam}/oxide/yayim"),
        oxide_files: format!("{steam}/oxide/"),
        steam,
        ..Sources::default()
    }
}

struct Bench {
    service: Service,
    events: broadcast::Receiver<Event>,
    home: Home,
}

async fn bench(change: impl FnOnce(&mut Config)) -> Bench {
    let home = Home::new();
    let mut config = Config {
        sources: sources().await,
        stop_after: Duration::from_secs(4),
        local_only: true,
        wipe_notice: Duration::from_millis(100),
        ..Config::new(home.0.clone())
    };
    change(&mut config);
    let service = Service::open(config).unwrap();
    Bench {
        events: service.events(),
        service,
        home,
    }
}

fn free_port() -> u16 {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    // Testler aynı anda koşar; aynı portu iki kez verme.
    let start = 21_000 + std::process::id() % 5_000;
    loop {
        let port = (start + NEXT.fetch_add(3, Ordering::Relaxed)) as u16;
        if std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, port)).is_ok() {
            return port;
        }
    }
}

fn new_server(name: &str) -> NewServer {
    NewServer {
        name: name.into(),
        game: Game::Rust,
        software: Software::Facepunch,
        version: None,
        port: free_port(),
        slots: 20,
        memory_mb: 1024,
        invite_only: false,
        seed: Some("12345".into()),
        world_size: Some(1500),
        only_here: false,
    }
}

impl Bench {
    async fn create(&self, new: NewServer) -> Result<ServerId, String> {
        match self.service.answer(Ask::Create { server: new }).await? {
            Reply::Created { server } => Ok(server.id),
            other => panic!("{other:?}"),
        }
    }

    fn view(&self, id: &ServerId) -> Server {
        let servers = self.service.servers();
        servers.into_iter().find(|s| s.id == *id).unwrap()
    }

    /// Koşul tutana kadar bu sunucunun durumlarını toplar.
    async fn until(&mut self, id: &ServerId, wanted: impl Fn(&State) -> bool) -> Vec<State> {
        let mut seen = Vec::new();
        let wait = async {
            loop {
                match self.events.recv().await {
                    Ok(Event::Server { server }) if server.id == *id => {
                        seen.push(server.state.clone());
                        if wanted(&server.state) {
                            return;
                        }
                    }
                    Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(e) => panic!("{e}"),
                }
            }
        };
        let ended = timeout(Duration::from_secs(30), wait).await;
        assert!(ended.is_ok(), "gelmedi, son durumlar: {seen:?}");
        seen
    }

    /// Kurulmuş, kapalı sunucu. `order`: sahte sunucuya ne yapacağı.
    async fn installed(&mut self, name: &str, order: &str) -> ServerId {
        let id = self.create(new_server(name)).await.unwrap();
        let states = self.until(&id, settled).await;
        assert_eq!(states.last(), Some(&State::Stopped), "{states:?}");
        fs::write(self.folder(&id).join("sahte.txt"), order).unwrap();
        id
    }

    async fn start(&mut self, id: &ServerId) -> State {
        let start = Ask::Start { server: id.clone() };
        self.service.answer(start).await.unwrap();
        let ended = |s: &State| matches!(s, State::Running { .. } | State::Crashed { .. });
        let states = self.until(id, ended).await;
        states.last().unwrap().clone()
    }

    async fn stop(&mut self, id: &ServerId) -> State {
        let stop = Ask::Stop { server: id.clone() };
        self.service.answer(stop).await.unwrap();
        let ended = |s: &State| matches!(s, State::Stopped | State::Crashed { .. });
        let states = self.until(id, ended).await;
        states.last().unwrap().clone()
    }

    fn folder(&self, id: &ServerId) -> PathBuf {
        self.home.0.join("servers").join(&id.0)
    }

    fn read(&self, id: &ServerId, file: &str) -> String {
        fs::read_to_string(self.folder(id).join(file)).unwrap_or_default()
    }

    async fn type_in(&self, id: &ServerId, line: &str) {
        let ask = Ask::Console {
            server: id.clone(),
            line: line.into(),
        };
        self.service.answer(ask).await.unwrap();
    }

    async fn lines(&self, id: &ServerId) -> Vec<Line> {
        let ask = Ask::History {
            server: id.clone(),
            limit: 5000,
        };
        match self.service.answer(ask).await.unwrap() {
            Reply::History { lines } => lines,
            other => panic!("{other:?}"),
        }
    }

    /// Konsolda böyle bir satır çıkana kadar bekler.
    async fn line(&self, id: &ServerId, text: &str) -> Line {
        for _ in 0..200 {
            let lines = self.lines(id).await;
            if let Some(line) = lines.into_iter().find(|line| line.text.contains(text)) {
                return line;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("\"{text}\" gelmedi: {:#?}", self.lines(id).await);
    }

    fn installs(&self) -> usize {
        fs::read_to_string(self.home.0.join("kurulum.txt")).map_or(0, |text| text.len())
    }
}

fn settled(state: &State) -> bool {
    !matches!(state, State::Installing { .. })
}

fn alive(pid: &str) -> bool {
    let pid = sysinfo::Pid::from_u32(pid.parse().unwrap());
    let mut system = sysinfo::System::new().unwrap();
    system.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[pid]), true);
    (system.process(pid)).is_some_and(|p| p.status() != sysinfo::ProcessStatus::Zombie)
}

fn bundles(home: &Path, id: &ServerId) -> PathBuf {
    home.join("servers").join(&id.0).join("Bundles")
}

#[tokio::test]
async fn servers_share_one_copy_of_the_game() {
    let mut b = bench(|_| {}).await;
    let first = b.create(new_server("Bir")).await.unwrap();
    let states = b.until(&first, settled).await;
    assert_eq!(states.last(), Some(&State::Stopped), "{states:?}");
    let shown: Vec<f32> = (states.iter())
        .filter_map(|state| match state {
            State::Installing { step, done } if step.contains("indiriliyor") => Some(*done),
            _ => None,
        })
        .collect();
    assert!(shown.len() >= 4 && shown.is_sorted(), "{states:?}");

    let view = b.view(&first);
    assert_eq!(
        (view.version.as_str(), view.minecraft.as_str()),
        ("Rust", "")
    );
    assert_eq!(view.seed.as_deref(), Some("12345"));
    assert_eq!(view.world_size, Some(1500));
    assert!(!view.invite_only);

    let second = b.create(new_server("İki")).await.unwrap();
    b.until(&second, settled).await;
    assert_eq!(b.installs(), 1, "oyun ikinci kez indi");
    for id in [&first, &second] {
        assert!(bundles(&b.home.0, id).join("Bundles").is_file());
    }
    // Silinen sunucu ortak dosyaları götürmez.
    let delete = Ask::Delete {
        server: first.clone(),
        name: "Bir".into(),
    };
    b.service.answer(delete).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(bundles(&b.home.0, &second).join("Bundles").is_file());

    // Servis yeniden açılınca kayıt okunur.
    let again = Service::open(Config::new(b.home.0.clone())).unwrap();
    let servers = again.servers();
    assert_eq!(servers.len(), 1);
    assert_eq!(servers[0].state, State::Stopped);
    assert_eq!(
        (servers[0].game, servers[0].world_size),
        (Game::Rust, Some(1500))
    );
}

#[tokio::test]
async fn a_cancelled_install_leaves_nothing_running_and_continues_later() {
    let mut b = bench(|_| {}).await;
    b.home.order("takil");
    let id = b.create(new_server("Köy")).await.unwrap();
    b.until(
        &id,
        |s| matches!(s, State::Installing { done, .. } if *done > 0.3),
    )
    .await;
    let child = b.home.0.join("cocuk.txt");
    for _ in 0..50 {
        if fs::read_to_string(&child).is_ok_and(|text| !text.is_empty()) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let child = fs::read_to_string(child).unwrap();
    assert!(alive(&child));
    let cancel = Ask::CancelInstall { server: id.clone() };
    b.service.answer(cancel).await.unwrap();
    let states = b.until(&id, settled).await;
    let Some(State::Failed { reason }) = states.last() else {
        panic!("{states:?}");
    };
    assert!(reason.contains("iptal"), "{reason}");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!alive(&child), "SteamCMD arkada kaldı");

    b.home.order("");
    let start = Ask::Start { server: id.clone() };
    b.service.answer(start).await.unwrap();
    let states = b.until(&id, settled).await;
    assert_eq!(states.last(), Some(&State::Stopped), "{states:?}");
}

#[tokio::test]
async fn steam_errors_are_explained_and_passing_ones_retried() {
    let mut b = bench(|_| {}).await;
    b.home.order("kopuk");
    let id = b.create(new_server("Köy")).await.unwrap();
    let states = b.until(&id, settled).await;
    assert_eq!(states.last(), Some(&State::Stopped), "{states:?}");

    let mut b = bench(|config| config.free_space = |_| None).await;
    b.home.order("dolu");
    let id = b.create(new_server("Köy")).await.unwrap();
    let states = b.until(&id, settled).await;
    let Some(State::Failed { reason }) = states.last() else {
        panic!("{states:?}");
    };
    assert!(reason.contains("Disk doldu"), "{reason}");
}

#[tokio::test]
async fn a_small_disk_is_noticed_before_downloading() {
    let mut b = bench(|config| config.free_space = |_| Some(2 << 30)).await;
    let id = b.create(new_server("Köy")).await.unwrap();
    let states = b.until(&id, settled).await;
    let Some(State::Failed { reason }) = states.last() else {
        panic!("{states:?}");
    };
    assert!(reason.contains("yeterli yer yok"), "{reason}");
    assert!(!b.home.0.join("steam").exists());
}

#[tokio::test]
async fn wrong_requests_are_refused() {
    let b = bench(|_| {}).await;
    let bad = [
        NewServer {
            software: Software::Paper,
            ..new_server("a")
        },
        NewServer {
            game: Game::Minecraft,
            ..new_server("a")
        },
        NewServer {
            seed: Some("köy".into()),
            ..new_server("a")
        },
        NewServer {
            world_size: Some(500),
            ..new_server("a")
        },
    ];
    for new in bad {
        assert!(b.create(new).await.is_err());
    }
    assert!(b.service.servers().is_empty());

    let id = b.create(new_server("Köy")).await.unwrap();
    for ask in [
        Ask::PluginOffer {
            server: id.clone(),
            project: "x".into(),
        },
        Ask::AcceptEula { server: id.clone() },
    ] {
        assert!(b.service.answer(ask.clone()).await.is_err(), "{ask:?}");
    }
}

#[tokio::test]
async fn it_opens_obeys_and_saves_before_closing() {
    let mut b = bench(|_| {}).await;
    let id = b.installed("Köy \"Ağa\"", "").await;
    let start = Ask::Start { server: id.clone() };
    b.service.answer(start).await.unwrap();
    let states = b.until(&id, |s| !matches!(s, State::Starting { .. })).await;
    assert!(
        matches!(states.last(), Some(State::Running { .. })),
        "{states:?}"
    );
    let steps: Vec<String> = (states.into_iter())
        .filter_map(|state| match state {
            State::Starting { step } => step,
            _ => None,
        })
        .collect();

    let args = b.read(&id, "args.txt");
    let args: Vec<&str> = args.lines().collect();
    let value = |name: &str| {
        let at = args.iter().position(|arg| *arg == name);
        args[at.unwrap_or_else(|| panic!("{name} yok: {args:?}")) + 1]
    };
    assert_eq!(value("+server.hostname"), "Köy 'Ağa'");
    assert_eq!(value("+server.seed"), "12345");
    assert_eq!(value("+server.worldsize"), "1500");
    assert_eq!(value("+server.maxplayers"), "20");
    assert!(value("+server.identity").ends_with("dunya"));
    assert_eq!(value("+rcon.ip"), "127.0.0.1");
    // Rust+ istenmedikçe portu hiç açılmaz.
    assert_eq!(value("+app.port"), "1-");
    assert!(!args.contains(&"+app.listenip"));
    assert_eq!(value("+server.autouploadmap"), "false");
    assert_eq!(value("+server.autouploadmapimages"), "false");
    assert_eq!(value("+server.port"), b.view(&id).port.to_string());
    let password = value("+rcon.password").to_owned();
    assert_eq!(password.len(), 48);

    // Açılışın aşamaları da gelir.
    assert!(
        steps.iter().any(|s| s == "Oyun dosyaları yükleniyor"),
        "{steps:?}"
    );

    // Aşamalar ve düzeyler konsolda; motorun ayrıntısı değil.
    b.line(&id, "Loading Monument Prefabs").await;
    assert_eq!(b.line(&id, "Missing EnvSync").await.kind, LineKind::Warn);
    b.type_in(&id, "version").await;
    b.line(&id, "Protocol: 2638").await;
    b.type_in(&id, "yok.boyle").await;
    let line = b.line(&id, "yanıtsız kaldı").await;
    assert!(line.text.contains("yok.boyle"), "{line:?}");
    b.type_in(&id, "uzun").await;
    b.line(&id, "ilk 500 satırı").await;
    let lines = b.lines(&id).await;
    assert_eq!(
        lines.iter().filter(|line| line.text == "satır").count(),
        500
    );
    assert!(!lines.iter().any(|line| line.text.contains("UnityMemory")));
    assert!(!lines.iter().any(|line| line.text.contains(&password)));
    let started = lines
        .iter()
        .filter(|line| line.text.contains("startup complete"));
    assert_eq!(started.count(), 1, "satır iki yoldan da kondu");

    // Bağlantı kopsa da konsol geri gelir.
    b.type_in(&id, "kopar").await;
    tokio::time::sleep(Duration::from_millis(2500)).await;
    assert_eq!(b.stop(&id).await, State::Stopped);
    assert_eq!(b.read(&id, "kayit.txt"), "server.save\nquit\n");

    // Konsoldan `quit` de olağan kapanıştır.
    assert!(matches!(b.start(&id).await, State::Running { .. }));
    b.type_in(&id, "quit").await;
    let ended = |s: &State| matches!(s, State::Stopped | State::Crashed { .. });
    assert_eq!(b.until(&id, ended).await.last(), Some(&State::Stopped));

    // Oyun klasörü başkasınındır diye ikinci açılış da çalışır, parola aynı kalır.
    assert!(matches!(b.start(&id).await, State::Running { .. }));
    assert!(b.read(&id, "args.txt").contains(&password));
    assert_eq!(b.stop(&id).await, State::Stopped);
}

#[tokio::test]
async fn it_can_be_stopped_while_opening_or_stuck() {
    let mut b = bench(|_| {}).await;
    let id = b.installed("Köy", "yavas").await;
    let start = Ask::Start { server: id.clone() };
    b.service.answer(start).await.unwrap();
    b.until(&id, |s| matches!(s, State::Starting { .. })).await;
    b.line(&id, "Loading Monument").await;
    b.type_in(&id, "version").await;
    b.line(&id, "Açılınca yeniden yazın").await;
    let asked = std::time::Instant::now();
    assert_eq!(b.stop(&id).await, State::Stopped);
    assert!(asked.elapsed() < Duration::from_secs(3));

    fs::write(b.folder(&id).join("sahte.txt"), "kaydetmez").unwrap();
    assert!(matches!(b.start(&id).await, State::Running { .. }));
    assert_eq!(b.stop(&id).await, State::Stopped);
    b.line(&id, "zorla kapatılıyor").await;
}

#[tokio::test]
async fn failures_while_opening_are_explained() {
    let mut b = bench(|_| {}).await;
    let id = b.installed("Köy", "port-dolu").await;
    let crashed = |state: State| match state {
        State::Crashed { reason } => reason,
        other => panic!("{other:?}"),
    };
    let reason = crashed(b.start(&id).await);
    assert!(reason.contains("28215 portu"), "{reason}");

    fs::write(b.folder(&id).join("sahte.txt"), "coker").unwrap();
    let reason = crashed(b.start(&id).await);
    assert!(
        reason.contains("kod 3") && reason.contains("sahte hata"),
        "{reason}"
    );

    let held = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, b.view(&id).port)).unwrap();
    let reason = crashed(b.start(&id).await);
    assert!(reason.contains("başka bir program"), "{reason}");
    drop(held);

    // Bozuk dosyalar bir sonraki başlatmada onarılır.
    fs::write(b.folder(&id).join("sahte.txt"), "bozuk").unwrap();
    let reason = crashed(b.start(&id).await);
    assert!(reason.contains("onarılır"), "{reason}");
    assert_eq!(b.installs(), 1);
    fs::write(b.folder(&id).join("sahte.txt"), "").unwrap();
    let start = Ask::Start { server: id.clone() };
    b.service.answer(start).await.unwrap();
    b.until(&id, settled).await;
    assert_eq!(b.installs(), 2);
    assert!(matches!(b.start(&id).await, State::Running { .. }));
    assert_eq!(b.stop(&id).await, State::Stopped);
}

/// Servis çökerse sunucu yaşar; yenisi onu tanır ve kaydettirip kapatır.
#[tokio::test]
async fn a_server_left_behind_is_saved_and_closed() {
    let mut b = bench(|_| {}).await;
    let id = b.installed("Köy", "").await;
    // Çöken servisin yaptığını taklit: süreç servisten bağımsız açılır.
    let identity = format!("../../servers/{}/server/dunya", id.0);
    let mut args = vec!["+rcon.port", "28999", "+rcon.password", "0123"];
    let folder = b.folder(&id);
    // Windows sunucusu oyunun klasöründe açılır, verisinin yerini kimlikten öğrenir.
    let mut place = folder.clone();
    if cfg!(windows) {
        args.extend(["+server.identity", &identity]);
        place = b.home.0.join("rust");
    }
    let game = b.home.0.join("rust").join(if cfg!(windows) {
        "RustDedicated.exe"
    } else {
        "RustDedicated"
    });
    let mut child = std::process::Command::new(game)
        .args(args)
        .current_dir(place)
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    fs::write(
        folder.join("slice-rcon.json"),
        r#"{"port":28999,"query":1,"password":"0123"}"#,
    )
    .unwrap();
    let pid = sysinfo::Pid::from_u32(child.id());
    let mut system = sysinfo::System::new().unwrap();
    system.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[pid]), true);
    let started = system.process(pid).unwrap().start_time();
    let record = format!(r#"{{"pid":{},"started":{started}}}"#, child.id());
    fs::write(folder.join("slice-calisan.json"), record).unwrap();

    let service = Service::open(Config {
        stop_after: Duration::from_secs(4),
        local_only: true,
        ..Config::new(b.home.0.clone())
    })
    .unwrap();
    b.events = service.events();
    b.service = service;
    let State::Crashed { reason } = b.view(&id).state else {
        panic!("{:?}", b.view(&id).state);
    };
    assert!(reason.contains("arkada hâlâ açık"), "{reason}");
    assert_eq!(b.stop(&id).await, State::Stopped);
    assert_eq!(b.read(&id, "kayit.txt"), "quit\n");
    child.wait().unwrap();
    assert!(matches!(b.start(&id).await, State::Running { .. }));
    b.service.shutdown().await;
    assert_eq!(b.view(&id).state, State::Stopped);
}

impl Bench {
    async fn map(&self, id: &ServerId, world: World) -> MapInfo {
        let server = id.clone();
        match self
            .service
            .answer(Ask::Map { server, world })
            .await
            .unwrap()
        {
            Reply::Map { map } => map,
            other => panic!("{other:?}"),
        }
    }

    async fn places(&self, id: &ServerId, area: [i32; 4]) -> Vec<Place> {
        let ask = Ask::Places {
            server: id.clone(),
            world: World::Overworld,
            area,
        };
        match self.service.answer(ask).await.unwrap() {
            Reply::Places { places } => places,
            other => panic!("{other:?}"),
        }
    }

    fn tile(&self, id: &ServerId, world: World, zoom: u8, x: i32, z: i32) -> Option<Vec<u8>> {
        self.service.maps().tile(&TileRequest {
            server: id.clone(),
            folder: self.folder(id),
            world,
            zoom,
            x,
            z,
        })
    }

    async fn tiles(&mut self) -> Vec<Tile> {
        let wait = async {
            loop {
                if let Ok(Event::Tiles { world, tiles, .. }) = self.events.recv().await {
                    assert_eq!(world, World::Overworld);
                    return tiles;
                }
            }
        };
        timeout(Duration::from_secs(20), wait)
            .await
            .expect("karo haberi gelmedi")
    }
}

#[tokio::test]
async fn the_map_opens_when_the_game_writes_it_and_again_after_a_wipe() {
    let mut b = bench(|_| {}).await;
    let id = b.installed("Köy", "").await;
    let other = b.installed("Öteki", "").await;
    tokio::spawn(b.service.clone().keep_maps_fresh());
    assert_eq!(b.map(&id, World::Overworld).await.area, None);

    let folder = b.folder(&id).join("server/dunya");
    fs::create_dir_all(&folder).unwrap();
    // Yarım yazılmış dosya haritayı bozmaz.
    let whole = synth::Synth::default().file();
    let file = folder.join("proceduralmap.1024.1.291.map");
    fs::write(&file, &whole[..whole.len() / 2]).unwrap();
    assert_eq!(b.map(&id, World::Overworld).await.area, None);
    fs::write(&file, &whole).unwrap();
    let small = b.tiles().await;
    let info = b.map(&id, World::Overworld).await;
    assert_eq!(info.area, Some([-1536, -1536, 1536, 1536]));
    assert_eq!(
        small.iter().map(|tile| tile.zoom).max(),
        Some(info.max_zoom)
    );
    assert_eq!(small.iter().filter(|tile| tile.zoom == 0).count(), 24 * 24);
    assert!(
        b.tile(&id, World::Overworld, 0, 0, 0)
            .unwrap()
            .starts_with(b"\x89PNG")
    );
    assert_eq!(b.tile(&id, World::Overworld, 0, 12, 0), None);
    for world in [World::Nether, World::End] {
        assert_eq!(b.map(&id, world).await.area, None);
        assert_eq!(b.tile(&id, world, 0, 0, 0), None);
    }

    // Yakın ve uzak 3B parça, zemin ve inşaat yasağı.
    let piece = |world, far, x| PieceRequest::new(id.clone(), b.folder(&id), world, far, x, 0);
    let maps = b.service.maps();
    for far in [false, true] {
        assert!(maps.piece(&piece(World::Overworld, far, 0)).is_some());
        assert!(maps.piece(&piece(World::Nether, far, 0)).is_none());
        assert!(maps.piece(&piece(World::Overworld, far, 500)).is_none());
    }
    assert!(maps.ground(&piece(World::Overworld, true, 0)).is_some());
    assert!(maps.ground(&piece(World::Nether, true, 0)).is_none());
    assert!(info.no_build.is_some());

    // Aynıları HTTP'den, yalnız anahtarla.
    let router = api::router(b.service.clone(), "anahtar".into(), b.service.maps());
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let root = format!(
        "http://{}/v1/servers/{}/worlds",
        listener.local_addr().unwrap(),
        id.0
    );
    tokio::spawn(async move { axum::serve(listener, router).await });
    let web = reqwest::Client::new();
    let get = async |path: &str, token: &str| {
        let ask = web.get(format!("{root}/{path}")).bearer_auth(token);
        ask.send().await.unwrap().status().as_u16()
    };
    for path in [
        "overworld/tiles/0/0/0.png",
        "overworld/ground/0/0.png",
        "overworld/solid/0/0.bin",
        "overworld/far/0/0.bin",
    ] {
        assert_eq!(get(path, "anahtar").await, 200, "{path}");
        assert_eq!(get(path, "yanlis").await, 401, "{path}");
    }
    let no_build = maps.no_build(&TileRequest {
        server: id.clone(),
        folder: b.folder(&id),
        world: World::Overworld,
        zoom: info.max_zoom,
        x: 0,
        z: 0,
    });
    let path = format!("overworld/nobuild/{}/0/0.png", info.max_zoom);
    let wanted = if no_build.is_some() { 200 } else { 404 };
    assert_eq!(get(&path, "anahtar").await, wanted);
    assert_eq!(get(&path, "yanlis").await, 401);
    assert_eq!(get("nether/nobuild/0/0/0.png", "anahtar").await, 404);

    // Eşya simgesi: görüldükçe tek tek iner, küçültülüp saklanır; paket saklananları taşır.
    let base = root.trim_end_matches("/worlds").to_owned();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let ask = async |path: &str, token: &str| {
        let ask = client.get(format!("{base}/{path}")).bearer_auth(token);
        let got = ask.send().await.unwrap();
        (got.status().as_u16(), got.bytes().await.unwrap())
    };
    let (status, png) = ask("items/rifle.ak.png", "anahtar").await;
    assert_eq!(status, 200);
    let icon = image::load_from_memory(&png).unwrap().to_rgba8();
    assert_eq!(
        (icon.dimensions(), icon.get_pixel(3, 3).0),
        ((64, 64), [9, 8, 7, 255])
    );
    assert_eq!(ask("items/rifle.ak.png", "yanlis").await.0, 401);
    for missing in ["yok", "..%2F..%2Ftoken", ".gizli"] {
        let path = format!("items/{missing}.png");
        assert_eq!(ask(&path, "anahtar").await.0, 404, "{missing}");
    }
    let (status, pack) = ask("icons.bin", "anahtar").await;
    assert_eq!(status, 200);
    let pack = slice_proto::icons::Icons::read(pack.to_vec()).unwrap();
    assert_eq!(pack.rest, slice_proto::icons::Rest::Ask);
    // Testin çalıştığı bilgisayarda oyun kuruluysa paket ondandır.
    if pack.len() < 100 {
        assert_eq!(pack.get("rifle.ak").unwrap().2[..4], [9, 8, 7, 255]);
    }

    // Önemli yerler: sunucu açılınca öğrenilir, kapanınca da bilinir.
    let everywhere = [-3000, -3000, 3000, 3000];
    assert!(b.places(&id, everywhere).await.is_empty());
    assert!(matches!(b.start(&id).await, State::Running { .. }));
    for _ in 0..100 {
        if !b.places(&id, everywhere).await.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(b.stop(&id).await, State::Stopped);
    assert_eq!(b.places(&id, everywhere).await.len(), 24);
    let harbor = b.places(&id, [-320, -420, -310, -410]).await;
    assert_eq!(harbor.len(), 1);
    assert_eq!(harbor[0].name.as_deref(), Some("Harbor"));

    // Temizlik: yeni dosya, yeni boy. Eskinin artan karoları da duyurulur.
    tokio::time::sleep(Duration::from_millis(50)).await;
    let big = synth::Synth {
        size: 2048,
        side: 512,
        ..Default::default()
    };
    fs::write(folder.join("proceduralmap.2048.2.291.map"), big.file()).unwrap();
    let tiles = b.tiles().await;
    assert!(tiles.len() > small.len());
    let area = b.map(&id, World::Overworld).await.area;
    assert_eq!(area, Some([-2048, -2048, 2048, 2048]));
    assert!(b.tile(&id, World::Overworld, 0, 15, 0).is_some());
    assert!(
        b.places(&id, everywhere).await.is_empty(),
        "eski haritanın yerleri"
    );

    // Haritalar ve önbellekler sunucuya özeldir.
    assert_eq!(b.map(&other, World::Overworld).await.area, None);
    assert!(b.folder(&id).join("slice-harita").is_dir());
    assert!(!b.folder(&other).join("slice-harita").exists());
    let delete = Ask::Delete {
        server: id.clone(),
        name: "Köy".into(),
    };
    b.service.answer(delete).await.unwrap();
    assert!(!b.folder(&id).exists());
}

const ALI: &str = "76561198000000001";

impl Bench {
    async fn players(&mut self, wanted: impl Fn(&[Player]) -> bool) -> Vec<Player> {
        let mut last = Vec::new();
        let wait = async {
            loop {
                if let Ok(Event::Players { players, .. }) = self.events.recv().await {
                    last.clone_from(&players);
                    if wanted(&players) {
                        return players;
                    }
                }
            }
        };
        let found = timeout(Duration::from_secs(20), wait).await;
        found.unwrap_or_else(|_| panic!("beklenen oyuncular gelmedi: {last:?}"))
    }

    async fn bans(&self, id: &ServerId) -> Vec<Ban> {
        let ask = Ask::Bans { server: id.clone() };
        match self.service.answer(ask).await.unwrap() {
            Reply::Bans { bans } => bans,
            other => panic!("{other:?}"),
        }
    }
}

#[tokio::test]
async fn players_are_followed_and_can_be_thrown_out() {
    let mut b = bench(|_| {}).await;
    let id = b.installed("Köy", "").await;
    assert!(matches!(b.start(&id).await, State::Running { .. }));
    let list = serde_json::json!([{"SteamID": ALI, "DisplayName": "Ali Veli", "Ping": 42,
        "Address": "1.2.3.4:5", "ConnectedSeconds": 60, "Health": 87.5}]);
    fs::write(b.folder(&id).join("oyuncular.json"), list.to_string()).unwrap();
    let players = b.players(|p| p.iter().any(|p| p.position.is_some())).await;
    let ali = &players[0];
    assert_eq!(
        (ali.name.as_str(), ali.uuid.as_deref()),
        ("Ali Veli", Some(ALI))
    );
    assert_eq!((ali.health, ali.ping), (Some(87.5), Some(42)));
    let at = ali.position.unwrap();
    assert_eq!((at.x, at.z), (0.0, 300.0), "z güneye artmalı");
    assert_eq!(ali.yaw, Some(270.0), "doğuya bakıyor");
    assert_eq!(b.view(&id).version, "Rust 2638");

    // Eşya listesi oyunun kendi dosyalarından; verince geçmişe yazılır.
    let Ok(Reply::Items { items }) = b.service.answer(Ask::Items { server: id.clone() }).await
    else {
        panic!("eşyalar gelmedi");
    };
    assert_eq!(
        (items[0].id.as_str(), items[0].name.as_str(), items[0].stack),
        ("wood", "Wood", 1000)
    );
    let give = |player: &str, item: &str, count| Ask::Give {
        server: id.clone(),
        player: player.into(),
        item: item.into(),
        count,
    };
    let done = b.service.answer(give(ALI, "wood", 500)).await;
    assert_eq!(done, Ok(Reply::Done));
    for (player, item, count) in [
        (ALI, "yok", 1),
        (ALI, "wood", 6400),
        (ALI, "wood", 0),
        (ALI, "wood 1\nquit", 1),
        ("76561198000000009", "wood", 1),
    ] {
        let refused = b.service.answer(give(player, item, count)).await;
        assert!(refused.is_err(), "{player} {item} {count}");
    }
    let Ok(Reply::Deeds { deeds }) = b.service.answer(Ask::Deeds { server: id.clone() }).await
    else {
        panic!("geçmiş gelmedi");
    };
    let told: Vec<_> = deeds.iter().map(|d| (d.kind, d.note.as_deref())).collect();
    assert_eq!(told, [(DeedKind::Give, Some("500 wood"))]);

    let stats = async {
        loop {
            if let Ok(Event::Stats { stats, .. }) = b.events.recv().await
                && stats.fps.is_some()
            {
                return stats;
            }
        }
    };
    let stats = timeout(Duration::from_secs(20), stats).await.unwrap();
    assert_eq!((stats.fps, stats.tps), (Some(236.0), None));

    let things = Ask::Things { server: id.clone() };
    let Ok(Reply::Things { things: found }) = b.service.answer(things.clone()).await else {
        panic!("araçlar gelmedi");
    };
    let seen: Vec<_> = found.iter().map(|t| (t.kind.as_str(), t.x, t.z)).collect();
    assert_eq!(
        seen,
        [
            ("cargoshiptest", 900.0, -900.0),
            ("cupboard.tool.deployed", 10.0, 300.0)
        ]
    );

    b.type_in(&id, "say Merhaba dünya").await;
    for _ in 0..100 {
        if b.lines(&id)
            .await
            .iter()
            .any(|line| line.kind == LineKind::Chat)
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let lines = b.lines(&id).await;
    let said: Vec<_> = lines
        .iter()
        .filter(|line| line.kind == LineKind::Chat)
        .collect();
    assert_eq!(said.len(), 1);
    assert_eq!(
        (said[0].text.as_str(), &said[0].who),
        ("Merhaba dünya", &None)
    );
    // Düzenli sorular konsolda görünmez.
    assert!(!lines.iter().any(|line| line.text.contains("Framerate")));

    let ban = |player: &str, reason: &str| Ask::Ban {
        server: id.clone(),
        player: player.into(),
        reason: Some(reason.into()),
    };
    b.service.answer(ban(ALI, "hile\" \"quit")).await.unwrap();
    b.players(<[Player]>::is_empty).await;
    let bans = b.bans(&id).await;
    assert_eq!(bans.len(), 1);
    assert_eq!(bans[0].name.as_deref(), Some("Ali Veli"));
    assert_eq!(bans[0].reason.as_deref(), Some("hile' 'quit"));
    let again = b.service.answer(ban(ALI, "")).await.unwrap_err();
    assert!(again.contains("zaten"), "{again}");
    for bad in ["1", "76561198000000001; quit", ""] {
        assert!(b.service.answer(ban(bad, "")).await.is_err());
    }
    let kick = Ask::Kick {
        server: id.clone(),
        player: "76561198000000009".into(),
        reason: None,
    };
    let absent = b.service.answer(kick).await.unwrap_err();
    assert!(absent.contains("oyunda değil"), "{absent}");

    // Kapalıyken de liste görünür.
    assert_eq!(b.stop(&id).await, State::Stopped);
    assert_eq!(b.bans(&id).await, bans);
    let closed = b.service.answer(things).await;
    assert_eq!(closed, Ok(Reply::Things { things: Vec::new() }));
    assert!(
        b.service
            .answer(ban("76561198000000009", ""))
            .await
            .is_err()
    );
    assert!(matches!(b.start(&id).await, State::Running { .. }));
    let unban = Ask::Unban {
        server: id.clone(),
        player: ALI.into(),
    };
    b.service.answer(unban.clone()).await.unwrap();
    assert!(b.bans(&id).await.is_empty());
    assert!(b.service.answer(unban).await.is_err());
    assert_eq!(b.stop(&id).await, State::Stopped);

    // Olmayan işlem yazılmaz; yasağın içerideki atması ayrı işlem değildir.
    let deeds = b.deeds(&id).await;
    let seen: Vec<_> = deeds
        .iter()
        .map(|d| (d.kind, d.name.as_deref(), d.note.as_deref()))
        .collect();
    assert_eq!(
        seen,
        [
            (DeedKind::Give, Some("Ali Veli"), Some("500 wood")),
            (DeedKind::Ban, Some("Ali Veli"), Some("hile\" \"quit")),
            (DeedKind::Unban, Some("Ali Veli"), None)
        ]
    );
}

impl Bench {
    async fn deeds(&self, id: &ServerId) -> Vec<Deed> {
        let ask = Ask::Deeds { server: id.clone() };
        match self.service.answer(ask).await.unwrap() {
            Reply::Deeds { deeds } => deeds,
            other => panic!("{other:?}"),
        }
    }

    async fn backups(&self, id: &ServerId) -> Vec<Backup> {
        let ask = Ask::Backups { server: id.clone() };
        match self.service.answer(ask).await.unwrap() {
            Reply::Backups { backups, .. } => backups,
            other => panic!("{other:?}"),
        }
    }

    /// Yedekleme işi bitene kadar bekler; hatasını verir.
    async fn work_done(&mut self, id: &ServerId) -> Option<String> {
        let wait = async {
            loop {
                match self.events.recv().await {
                    Ok(Event::BackupWork {
                        server,
                        work: None,
                        error,
                    }) if server == *id => return error,
                    _ => {}
                }
            }
        };
        timeout(Duration::from_secs(30), wait)
            .await
            .expect("iş bitmedi")
    }
}

#[tokio::test]
async fn an_open_server_is_backed_up_and_restored() {
    let mut b = bench(|_| {}).await;
    let id = b.installed("Köy", "").await;
    assert!(matches!(b.start(&id).await, State::Running { .. }));
    let data = b.folder(&id).join("server/dunya");
    fs::create_dir_all(&data).unwrap();
    fs::write(
        data.join("proceduralmap.1024.1.291.map"),
        synth::Synth::default().file(),
    )
    .unwrap();
    // Oyunun yaptığı gibi: özel kilitli, son yazılanlar yalnız günlükte.
    let game = rusqlite::Connection::open(data.join("player.db")).unwrap();
    game.pragma_update(None, "locking_mode", "EXCLUSIVE")
        .unwrap();
    game.pragma_update(None, "journal_mode", "WAL").unwrap();
    game.execute_batch("CREATE TABLE a (b); INSERT INTO a VALUES (7);")
        .unwrap();

    b.service
        .answer(Ask::BackUp { server: id.clone() })
        .await
        .unwrap();
    assert_eq!(b.work_done(&id).await, None);
    assert_eq!(
        b.read(&id, "kayit.txt"),
        "server.save\n",
        "önce kaydedilmeli"
    );
    let backups = b.backups(&id).await;
    assert_eq!(backups.len(), 1);
    let shelf = b.home.0.join("backups").join(&id.0);
    let left: Vec<_> = fs::read_dir(&shelf)
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert_eq!(
        left.len(),
        3,
        "zip, bilgi ve resim dışında artık kaldı: {left:?}"
    );
    let zip = fs::File::open(shelf.join(format!("{}.zip", backups[0].id))).unwrap();
    let zip = zip::ZipArchive::new(zip).unwrap();
    let names: Vec<_> = zip.file_names().collect();
    assert!(names.contains(&"server/dunya/x.sav"), "{names:?}");
    for unwanted in ["Bundles", "cfg/ai", "slice-rcon", "-wal", "slice-harita"] {
        assert!(
            !names.iter().any(|name| name.contains(unwanted)),
            "{unwanted}"
        );
    }

    game.execute_batch("UPDATE a SET b = 8").unwrap();
    drop(game);
    assert_eq!(b.stop(&id).await, State::Stopped);
    fs::write(data.join("x.sav"), "bozuldu").unwrap();
    let restore = Ask::Restore {
        server: id.clone(),
        backup: backups[0].id.clone(),
    };
    b.service.answer(restore).await.unwrap();
    assert_eq!(b.work_done(&id).await, None);
    assert_eq!(fs::read_to_string(data.join("x.sav")).unwrap(), "dünya");
    let game = rusqlite::Connection::open(data.join("player.db")).unwrap();
    let value: i64 = game
        .query_row("SELECT b FROM a", [], |row| row.get(0))
        .unwrap();
    assert_eq!(value, 7);
    drop(game);
    assert!(bundles(&b.home.0, &id).join("Bundles").is_file());
    assert_eq!(b.view(&id).state, State::Stopped);
    // Öncekinin yedeği de alındı.
    assert_eq!(b.backups(&id).await.len(), 2);
    assert!(matches!(b.start(&id).await, State::Running { .. }));
    assert_eq!(b.stop(&id).await, State::Stopped);
}

#[tokio::test]
async fn updating_needs_every_server_closed_and_backed_up() {
    let mut b = bench(|_| {}).await;
    let first = b.installed("Bir", "").await;
    let second = b.installed("İki", "").await;
    for id in [&first, &second] {
        assert!(matches!(b.start(id).await, State::Running { .. }));
    }
    assert_eq!(b.stop(&first).await, State::Stopped);
    let update = Ask::Update {
        server: first.clone(),
        version: None,
    };
    let refused = b.service.answer(update.clone()).await.unwrap_err();
    assert!(refused.contains("\"İki\""), "{refused}");
    assert_eq!(b.stop(&second).await, State::Stopped);
    let chosen = Ask::Update {
        server: first.clone(),
        version: Some("2600".into()),
    };
    assert!(b.service.answer(chosen).await.is_err());

    assert_eq!(b.view(&first).outdated, None, "henüz bakılmadı");
    // Zaten güncel: ne yedek ne indirme.
    b.service.answer(update.clone()).await.unwrap();
    assert_eq!(b.work_done(&first).await, None);
    b.line(&first, "zaten güncel").await;
    assert_eq!(b.view(&second).outdated, Some(false));
    assert_eq!(b.installs(), 1);
    assert!(b.backups(&first).await.is_empty());

    fs::write(b.home.0.join("guncel.txt"), "27600000").unwrap();
    b.service.answer(update.clone()).await.unwrap();
    let start = Ask::Start {
        server: second.clone(),
    };
    assert!(
        b.service.answer(start).await.is_err(),
        "güncellenirken açıldı"
    );
    assert_eq!(b.work_done(&first).await, None);
    assert_eq!(b.view(&second).outdated, Some(true));
    let states = b.until(&first, settled).await;
    assert_eq!(states.last(), Some(&State::Stopped), "{states:?}");
    assert_eq!(b.installs(), 2);
    for id in [&first, &second] {
        let backups = b.backups(id).await;
        assert_eq!(backups.len(), 1);
        assert_eq!(backups[0].reason, BackupReason::BeforeUpdate);
        assert_eq!(b.view(id).version, "Rust", "eski sürüm yazıyor");
        assert_eq!(b.view(id).outdated, Some(false));
        // Güncelleme kaydı geçersiz kıldıysa söylenir.
        fs::write(b.folder(id).join("sahte.txt"), "eski-kayit").unwrap();
        assert!(matches!(b.start(id).await, State::Running { .. }));
        b.line(id, "yeni bir dünya kuruyor").await;
        assert_eq!(b.stop(id).await, State::Stopped);
    }
}

#[tokio::test]
async fn a_failed_backup_stops_the_update() {
    static FULL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let free = |_: &Path| {
        (!FULL.load(Ordering::SeqCst))
            .then_some(100 << 30)
            .or(Some(1))
    };
    let mut b = bench(|config| config.free_space = free).await;
    let id = b.installed("Köy", "").await;
    assert!(matches!(b.start(&id).await, State::Running { .. }));
    assert_eq!(b.stop(&id).await, State::Stopped);
    fs::write(b.home.0.join("guncel.txt"), "27600000").unwrap();
    FULL.store(true, Ordering::SeqCst);
    let update = Ask::Update {
        server: id.clone(),
        version: None,
    };
    b.service.answer(update).await.unwrap();
    let error = b.work_done(&id).await.unwrap();
    assert!(
        error.contains("Güncellenmedi") && error.contains("Köy"),
        "{error}"
    );
    assert_eq!(b.installs(), 1);
    // Eski sürüm çalışmayı sürdürür.
    assert!(matches!(b.start(&id).await, State::Running { .. }));
    assert_eq!(b.stop(&id).await, State::Stopped);
}

#[tokio::test]
async fn a_wipe_starts_a_new_world_and_keeps_the_rest() {
    let mut b = bench(|_| {}).await;
    let id = b.installed("Köy", "").await;
    assert!(matches!(b.start(&id).await, State::Running { .. }));
    let data = b.folder(&id).join("server/dunya");
    fs::create_dir_all(data.join("cfg")).unwrap();
    let files = [
        "proceduralmap.1500.12345.291.map",
        "proceduralmap.1500.12345.291.sav",
        "sv.files.291.db",
        "player.blueprints.20.db",
        "clans.291.db",
        "cfg/bans.cfg",
    ];
    let put = || files.map(|name| fs::write(data.join(name), "").unwrap());
    let there = || files.map(|name| data.join(name).exists());
    put();
    let wipe = |blueprints, seed: Option<&str>, world_size| Ask::Wipe {
        server: id.clone(),
        blueprints,
        seed: seed.map(Into::into),
        world_size,
    };
    for (seed, size) in [(Some("köy"), None), (None, Some(100))] {
        assert!(b.service.answer(wipe(true, seed, size)).await.is_err());
    }
    // Açık sunucu: duyurur, kaydedip kapatır, yeniden açar.
    b.service
        .answer(wipe(false, Some("777"), Some(2000)))
        .await
        .unwrap();
    assert!(
        b.service.answer(wipe(false, None, None)).await.is_err(),
        "iki sıfırlama birden"
    );
    assert_eq!(b.work_done(&id).await, None);
    let states = b.until(&id, |s| matches!(s, State::Running { .. })).await;
    assert!(
        states.iter().any(|s| matches!(s, State::Starting { .. })),
        "{states:?}"
    );
    assert_eq!(there(), [false, false, false, true, true, true]);
    let view = b.view(&id);
    assert_eq!(
        (view.seed.as_deref(), view.world_size),
        (Some("777"), Some(2000))
    );
    assert!(
        b.read(&id, "args.txt")
            .contains("+server.seed\n777\n+server.worldsize\n2000")
    );
    b.line(&id, "Sunucu sıfırlanıyor").await;
    let backups = b.backups(&id).await;
    assert_eq!(backups.last().unwrap().reason, BackupReason::BeforeWipe);

    // Kapalı sunucu kapalı kalır; planlar da gider, tohum rastgele seçilir.
    assert_eq!(b.stop(&id).await, State::Stopped);
    put();
    b.service.answer(wipe(true, Some(""), None)).await.unwrap();
    assert_eq!(b.work_done(&id).await, None);
    assert_eq!(there(), [false, false, false, false, true, true]);
    let view = b.view(&id);
    assert_eq!((view.state, view.world_size), (State::Stopped, Some(2000)));
    let seed = view.seed.unwrap();
    assert_ne!(seed, "777");

    // Yarıda kesilen sıfırlama servis açılınca tamamlanır.
    put();
    fs::write(
        b.folder(&id).join("slice-sifirlama.json"),
        r#"{"blueprints":true,"seed":"5","world_size":1000}"#,
    )
    .unwrap();
    let again = Service::open(Config::new(b.home.0.clone())).unwrap();
    assert_eq!(there(), [false, false, false, false, true, true]);
    assert_eq!(again.servers()[0].seed.as_deref(), Some("5"));
}

#[tokio::test]
async fn a_wipe_without_a_backup_touches_nothing() {
    static FULL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let free = |_: &Path| {
        Some(if FULL.load(Ordering::SeqCst) {
            1
        } else {
            100 << 30
        })
    };
    let mut b = bench(|config| config.free_space = free).await;
    let id = b.installed("Köy", "").await;
    assert!(matches!(b.start(&id).await, State::Running { .. }));
    let map = b
        .folder(&id)
        .join("server/dunya/proceduralmap.1500.12345.291.map");
    fs::create_dir_all(map.parent().unwrap()).unwrap();
    fs::write(&map, "").unwrap();
    FULL.store(true, Ordering::SeqCst);
    let wipe = Ask::Wipe {
        server: id.clone(),
        blueprints: true,
        seed: None,
        world_size: None,
    };
    b.service.answer(wipe).await.unwrap();
    let error = b.work_done(&id).await.unwrap();
    assert!(error.contains("Sıfırlanmadı"), "{error}");
    assert!(map.exists());
    assert!(matches!(b.view(&id).state, State::Running { .. }));
    assert_eq!(b.stop(&id).await, State::Stopped);
}

fn plan(every: WipeEvery) -> WipePlan {
    let made = |seed| MapChoice::Made {
        seed: Some(seed),
        size: 2000,
    };
    WipePlan {
        id: String::new(),
        name: "Perşembe".into(),
        about: String::new(),
        on: true,
        when: WipeWhen {
            every,
            day: 4,
            hour: 19,
            minute: 0,
            date: None,
        },
        parts: WipeParts {
            world: true,
            blueprints_every: Some(2),
            ..WipeParts::default()
        },
        maps: WipeMaps::List {
            maps: vec![made(11), made(22)],
            shuffle: false,
        },
        extra: Vec::new(),
        warn: vec![24 * 60, 60, 10],
        message: String::new(),
    }
}

impl Bench {
    async fn save_wipe(&self, id: &ServerId, plan: WipePlan) -> Result<Reply, String> {
        let server = id.clone();
        self.service.answer(Ask::SaveWipe { server, plan }).await
    }

    fn wipe_at(&self, id: &ServerId) -> u64 {
        self.view(id).wipes[0].outlook.next_ms[0]
    }

    fn data(&self, id: &ServerId, files: &[&str]) -> PathBuf {
        let data = self.folder(id).join("server/dunya");
        fs::create_dir_all(&data).unwrap();
        for file in files {
            fs::write(data.join(file), "1234").unwrap();
        }
        data
    }
}

const HOUR: u64 = 3_600_000;

#[tokio::test]
async fn a_planned_wipe_is_announced_and_done_once() {
    let mut b = bench(|_| {}).await;
    let id = b.installed("Köy", "").await;
    let mut bad = plan(WipeEvery::Weekly);
    bad.when.day = 9;
    assert!(b.save_wipe(&id, bad).await.is_err());
    assert!(b.view(&id).wipes.is_empty());
    b.save_wipe(&id, plan(WipeEvery::Weekly)).await.unwrap();
    let at = b.wipe_at(&id);
    assert!(at > files::now_ms() && at <= files::now_ms() + 8 * 24 * HOUR);
    assert!(matches!(b.start(&id).await, State::Running { .. }));
    let args = b.read(&id, "args.txt");
    let timer = format!("+wipetimer.wipeunixtimestampoverride\n{}", at / 1000);
    assert!(
        args.contains(&timer) && args.contains("+server.tags\nweekly"),
        "{args}"
    );

    b.data(&id, &[]);
    // Her eşik bir kez duyurulur.
    b.service.wipe_due(at - 30 * HOUR).await;
    for _ in 0..3 {
        b.service.wipe_due(at - 24 * HOUR).await;
        b.service.wipe_due(at - 23 * HOUR).await;
    }
    b.service.wipe_due(at - HOUR / 2).await;
    b.line(&id, "30 dakika sonra").await;
    let said = b.lines(&id).await;
    let said: Vec<_> = said
        .iter()
        .filter(|line| line.kind == LineKind::Chat)
        .collect();
    assert_eq!(said.len(), 2, "{said:?}");

    // Zamanı gelince bir kez sıfırlanır.
    for _ in 0..3 {
        b.service.wipe_due(at + 5000).await;
    }
    assert_eq!(b.work_done(&id).await, None);
    b.until(&id, |s| matches!(s, State::Running { .. })).await;
    let view = b.view(&id);
    assert_eq!(view.seed.as_deref(), Some("11"));
    assert_eq!(view.wipes[0].done, 1);
    let next = b.wipe_at(&id);
    assert!(next > at);
    assert_eq!(b.stop(&id).await, State::Stopped);

    // Eski yedeğe dönmek planı geri almaz: dönülen dünya hemen sıfırlanmasın.
    let restore = Ask::Restore {
        server: id.clone(),
        backup: b.backups(&id).await[0].id.clone(),
    };
    b.service.answer(restore).await.unwrap();
    assert_eq!(b.work_done(&id).await, None);
    assert_eq!(b.view(&id).seed.as_deref(), Some("12345"));
    assert_eq!((b.wipe_at(&id), b.view(&id).wipes[0].done), (next, 1));

    // Kapalıyken de yapılır; ikinci harita, ve bu kez öğrenilen planlar da.
    let prints = b.data(&id, &["player.blueprints.20.db"]);
    let prints = prints.join("player.blueprints.20.db");
    assert!(b.view(&id).wipes[0].outlook.blueprints);
    b.service.wipe_due(next).await;
    assert_eq!(b.work_done(&id).await, None);
    assert_eq!(b.view(&id).seed.as_deref(), Some("22"));
    assert_eq!(b.view(&id).state, State::Stopped);
    assert!(!prints.exists());

    let delete = Ask::DeleteWipe {
        server: id.clone(),
        wipe: b.view(&id).wipes[0].plan.id.clone(),
    };
    b.service.answer(delete).await.unwrap();
    assert!(b.view(&id).wipes.is_empty());
}

/// Zamanı bilgisayar kapalıyken geçen sıfırlama sonradan yapılmaz.
#[tokio::test]
async fn a_missed_or_skipped_wipe_touches_nothing() {
    let mut b = bench(|_| {}).await;
    let id = b.installed("Köy", "").await;
    let map = "proceduralmap.1500.12345.291.map";
    let map = b.data(&id, &[map]).join(map);
    b.save_wipe(&id, plan(WipeEvery::Weekly)).await.unwrap();
    let dates = b.view(&id).wipes[0].outlook.next_ms.clone();
    b.service.wipe_due(dates[0] + HOUR).await;
    b.line(&id, "Sıfırlama atlandı (Perşembe)").await;
    assert_eq!(b.wipe_at(&id), dates[1]);

    // Kullanıcı sıradakini atlar, vazgeçer, yine atlar.
    let skip = |skip| Ask::SkipWipe {
        server: id.clone(),
        wipe: b.view(&id).wipes[0].plan.id.clone(),
        skip,
    };
    b.service.answer(skip(true)).await.unwrap();
    let state = b.view(&id).wipes.remove(0);
    // Test saati ileride: atlanan, bugünden sonraki ilk tarihtir.
    assert_eq!(state.skipped_ms, Some(dates[1]));
    assert_eq!(state.outlook.next_ms[0], dates[2]);
    b.service.wipe_due(dates[1] + 1000).await;
    b.service.answer(skip(false)).await.unwrap();
    assert_eq!(b.view(&id).wipes[0].skipped_ms, None);
    assert_eq!(b.wipe_at(&id), dates[0]);

    // Kapalı plan çalışmaz.
    let mut off = b.view(&id).wipes[0].plan.clone();
    off.on = false;
    b.save_wipe(&id, off).await.unwrap();
    b.service.wipe_due(dates[0]).await;
    assert!(map.exists() && b.backups(&id).await.is_empty());
    assert_eq!(b.view(&id).seed.as_deref(), Some("12345"));
}

#[tokio::test]
async fn a_planned_wipe_without_a_backup_touches_nothing() {
    static FULL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let free = |_: &Path| {
        Some(if FULL.load(Ordering::SeqCst) {
            1
        } else {
            100 << 30
        })
    };
    let mut b = bench(|config| config.free_space = free).await;
    let id = b.installed("Köy", "").await;
    let map = "proceduralmap.1500.12345.291.map";
    let map = b.data(&id, &[map]).join(map);
    b.save_wipe(&id, plan(WipeEvery::Weekly)).await.unwrap();
    let (at, next) = {
        let dates = b.view(&id).wipes[0].outlook.next_ms.clone();
        (dates[0], dates[1])
    };
    FULL.store(true, Ordering::SeqCst);
    b.service.wipe_due(at).await;
    let error = b.work_done(&id).await.unwrap();
    assert!(error.contains("Sıfırlanmadı"), "{error}");
    // Hemen yeniden denenmez; bir saatte olmazsa atlanır.
    b.service.wipe_due(at + 60_000).await;
    b.service.wipe_due(at + 2 * HOUR).await;
    b.line(&id, "bir saat içinde yapılamadı").await;
    assert_eq!(b.wipe_at(&id), next);
    assert!(map.exists() && b.backups(&id).await.is_empty());
    assert_eq!(
        (b.view(&id).wipes[0].done, b.view(&id).seed),
        (0, Some("12345".into()))
    );
}

/// Dünyaya dokunmayan plan: ek dosyalar ve klanlar, önce sayılarak, sonra elle çalıştırılarak.
#[tokio::test]
async fn a_small_plan_removes_only_what_it_says() {
    let mut b = bench(|_| {}).await;
    let id = b.installed("Köy", "").await;
    let files = ["proceduralmap.1500.12345.291.sav", "clans.291.db"];
    let data = b.data(&id, &files);
    let kits = b.folder(&id).join("oxide/data");
    fs::create_dir_all(&kits).unwrap();
    for name in ["Kits.json", "Kits_Data.json", "Economics.json"] {
        fs::write(kits.join(name), "12345").unwrap();
    }
    let mut small = plan(WipeEvery::Monthly);
    small.parts = WipeParts {
        clans: true,
        ..WipeParts::default()
    };
    small.extra = vec!["oxide/data/Kits*.json".into(), "slice.json".into()];
    let ask = Ask::PreviewWipe {
        server: id.clone(),
        plan: small.clone(),
    };
    let Ok(Reply::WipePreview { preview }) = b.service.answer(ask).await else {
        panic!()
    };
    let seen: Vec<_> = (preview.groups.iter())
        .map(|g| (g.kind, g.count, g.bytes))
        .collect();
    assert_eq!(seen, [(WipeKind::Clans, 1, 4), (WipeKind::Extra, 2, 10)]);
    assert_eq!(preview.outlook.next_ms.len(), 3);
    assert_eq!(preview.outlook.map, None);
    // Sormak da kaydetmek de bir şey silmez.
    b.save_wipe(&id, small).await.unwrap();
    assert!(data.join("clans.291.db").exists() && kits.join("Kits.json").exists());

    let before = b.wipe_at(&id);
    let run = Ask::RunWipe {
        server: id.clone(),
        wipe: b.view(&id).wipes[0].plan.id.clone(),
    };
    b.service.answer(run).await.unwrap();
    assert_eq!(b.work_done(&id).await, None);
    assert!(data.join(files[0]).exists() && !data.join(files[1]).exists());
    let left = |name| kits.join(name).exists();
    assert!(!left("Kits.json") && !left("Kits_Data.json") && left("Economics.json"));
    assert!(b.folder(&id).join("slice.json").exists());
    let view = b.view(&id);
    assert_eq!(
        (view.seed.as_deref(), view.wipes[0].done),
        (Some("12345"), 1)
    );
    // Elle çalıştırmak sıradaki tarihi yemez.
    assert_eq!(b.wipe_at(&id), before);
    let backups = b.backups(&id).await;
    assert_eq!(backups.last().unwrap().reason, BackupReason::BeforeWipe);
}

/// 0.4'ün kaydındaki takvim servis açılınca plan olur, tarihi ve sayacı kaybolmaz.
#[tokio::test]
async fn the_old_calendar_survives_the_update() {
    let mut b = bench(|_| {}).await;
    let id = b.installed("Köy", "").await;
    let path = b.folder(&id).join("slice.json");
    let mut record: serde_json::Value = serde_json::from_str(&b.read(&id, "slice.json")).unwrap();
    let fields = record.as_object_mut().unwrap();
    fields.remove("wipe_plans");
    let at = files::now_ms() + HOUR;
    let old = serde_json::json!({"every": "weekly", "day": 4, "hour": 19, "minute": 0,
        "seed": {"seed": "list", "seeds": ["11", "22"]}, "blueprints_every": 2});
    fields.insert("wipe_plan".into(), old);
    fields.insert("wipe_at".into(), at.into());
    fields.insert("wipes".into(), 1.into());
    fs::write(&path, record.to_string()).unwrap();
    let again = Service::open(Config::new(b.home.0.clone())).unwrap();
    let state = again.servers()[0].wipes[0].clone();
    assert_eq!((state.done, state.outlook.next_ms[0]), (1, at));
    let map = MapChoice::Made {
        seed: Some(22),
        size: again.servers()[0].world_size.unwrap(),
    };
    assert_eq!(
        (state.outlook.map, state.outlook.blueprints),
        (Some(map), true)
    );
}

#[tokio::test]
async fn the_forced_wipe_waits_for_the_update() {
    let mut b = bench(|_| {}).await;
    let id = b.installed("Köy", "").await;
    let other = b.installed("Öteki", "").await;
    b.save_wipe(&id, plan(WipeEvery::Forced)).await.unwrap();
    let at = b.wipe_at(&id);
    for one in [&id, &other] {
        assert!(matches!(b.start(one).await, State::Running { .. }));
    }
    // Güncelleme henüz çıkmadı.
    b.service.wipe_due(at + 1000).await;
    assert!(matches!(b.view(&id).state, State::Running { .. }));
    assert!(b.backups(&id).await.is_empty());
    assert_eq!(b.stop(&id).await, State::Stopped);
    assert!(matches!(b.start(&id).await, State::Running { .. }));

    // Çıktı ama öteki sunucu açık: kullanıcının yerine kapatılmaz.
    fs::write(b.home.0.join("guncel.txt"), "27600000").unwrap();
    fs::write(b.home.0.join("yayim.txt"), (at / 1000).to_string()).unwrap();
    let late = at + 6 * HOUR + HOUR / 2;
    b.service.wipe_due(late).await;
    b.line(&id, "\"Öteki\"").await;
    b.service.wipe_due(late).await;
    let said = b.lines(&id).await;
    let said = said.iter().filter(|line| line.text.contains("Öteki"));
    assert_eq!(said.count(), 1, "her turda söylenmemeli");
    assert_eq!(b.installs(), 1);
    assert_eq!(b.stop(&other).await, State::Stopped);

    // Kapatır, günceller, sıfırlar, yeniden açar.
    for _ in 0..200 {
        b.service.wipe_due(late).await;
        if b.view(&id).seed.as_deref() == Some("11") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(b.installs(), 2);
    for _ in 0..100 {
        if matches!(b.view(&id).state, State::Running { .. }) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let view = b.view(&id);
    assert_eq!(view.seed.as_deref(), Some("11"));
    assert!(
        matches!(view.state, State::Running { .. }),
        "{:?}",
        view.state
    );
    assert!(view.wipes[0].outlook.next_ms[0] > at);
    let reasons: Vec<_> = b
        .backups(&id)
        .await
        .iter()
        .map(|backup| backup.reason)
        .collect();
    assert_eq!(
        reasons,
        [BackupReason::BeforeUpdate, BackupReason::BeforeWipe]
    );
    assert_eq!(
        b.view(&other).seed.as_deref(),
        Some("12345"),
        "öteki sıfırlanmamalı"
    );
    b.service.shutdown().await;
}

const PLUGIN: &str = r#"namespace Oxide.Plugins {
    [Info("Köy Meydanı", "Ayşe", "1.0.0")] [Description("Meydan kurar")]
    public class KoyMeydani : RustPlugin { } }"#;

impl Bench {
    /// Eklenti işini başlatır, bitince hatasını döndürür.
    async fn plugin_work(&mut self, ask: Ask) -> Option<String> {
        self.service.answer(ask).await.unwrap();
        let wait = async {
            loop {
                if let Ok(Event::PluginWork {
                    work: None, error, ..
                }) = self.events.recv().await
                {
                    return error;
                }
            }
        };
        timeout(Duration::from_secs(30), wait).await.unwrap()
    }

    async fn plugins(&self, id: &ServerId) -> Vec<Plugin> {
        let ask = Ask::Plugins { server: id.clone() };
        match self.service.answer(ask).await.unwrap() {
            Reply::Plugins { plugins, restart } => {
                assert!(!restart);
                plugins
            }
            other => panic!("{other:?}"),
        }
    }

    /// Carbon ve Oxide.
    async fn frameworks(&self, id: &ServerId) -> [Framework; 2] {
        let ask = Ask::Framework { server: id.clone() };
        match self.service.answer(ask).await.unwrap() {
            Reply::Framework { frameworks, .. } => frameworks.try_into().unwrap(),
            other => panic!("{other:?}"),
        }
    }

    async fn framework(&self, id: &ServerId) -> Framework {
        let [carbon, _] = self.frameworks(id).await;
        carbon
    }

    async fn read_plugin(&self, id: &ServerId, path: &Path) -> (Plugin, Option<String>, String) {
        let ask = Ask::ReadPlugin {
            server: id.clone(),
            path: path.into(),
            inside: None,
        };
        match self.service.answer(ask).await.unwrap() {
            Reply::PluginFile {
                plugin,
                replaces,
                sha256,
                ..
            } => (plugin, replaces, sha256),
            other => panic!("{other:?}"),
        }
    }

    /// Bu kadar eklentili liste kendiliğinden duyurulmalı.
    async fn told(mut events: broadcast::Receiver<Event>, count: usize) {
        let wait = async {
            loop {
                if let Ok(Event::Plugins { plugins, .. }) = events.recv().await
                    && plugins.len() == count
                {
                    return;
                }
            }
        };
        timeout(Duration::from_secs(10), wait).await.unwrap();
    }

    /// Listede bu koşul tutana kadar bekler.
    async fn plugin_until(&self, id: &ServerId, wanted: impl Fn(&Plugin) -> bool) {
        for _ in 0..200 {
            if self.plugins(id).await.iter().any(&wanted) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("{:?}", self.plugins(id).await);
    }
}

#[tokio::test]
async fn carbon_and_a_plugin_from_a_file() {
    let mut b = bench(|_| {}).await;
    let id = b.installed("Köy", "").await;
    let server = || id.clone();
    let file = b.home.0.join("indirilen (1).cs");
    fs::write(&file, PLUGIN).unwrap();

    // Carbon yokken sunucu sade açılır; açıkken Carbon kurulmaz.
    let framework = b.framework(&id).await;
    assert_eq!(
        (framework.installed, framework.latest.as_deref()),
        (None, Some("2.0.274"))
    );
    assert!(matches!(b.start(&id).await, State::Running { .. }));
    assert!(!b.read(&id, "args.txt").contains("carbon"));
    assert_eq!(b.read(&id, "kanca.txt"), "");
    let install = |version: &str| Ask::InstallFramework {
        server: server(),
        framework: FrameworkKind::Carbon,
        version: version.into(),
    };
    assert!(b.service.answer(install("2.0.274")).await.is_err());
    b.stop(&id).await;
    // Gösterilmeyen sürüm kurulmaz.
    assert!(b.plugin_work(install("9.9.9")).await.is_some());
    assert_eq!(b.plugin_work(install("2.0.274")).await, None);
    assert_eq!(b.framework(&id).await.installed.as_deref(), Some("2.0.274"));
    let settings: serde_json::Value =
        serde_json::from_str(&b.read(&id, "carbon/config.json")).unwrap();
    assert_eq!(settings["Analytics"]["Enabled"], false);
    assert_eq!(settings["SelfUpdating"]["Enabled"], false);

    // Okumak eklemek değildir. Arada değişen dosya eklenmez.
    let (plugin, replaces, sha256) = b.read_plugin(&id, &file).await;
    assert_eq!(
        (plugin.file.as_str(), plugin.name.as_str()),
        ("KoyMeydani.cs", "Köy Meydanı")
    );
    assert_eq!((plugin.authors, replaces), (vec!["Ayşe".to_owned()], None));
    assert!(b.plugins(&id).await.is_empty());
    let add = |sha256: String| Ask::AddPlugin {
        server: server(),
        path: file.clone(),
        inside: None,
        sha256,
    };
    fs::write(&file, format!("{PLUGIN} ")).unwrap();
    assert!(b.plugin_work(add(sha256)).await.is_some());
    fs::write(&file, PLUGIN).unwrap();
    let (.., sha256) = b.read_plugin(&id, &file).await;
    // Liste, iş bitti denmeden önce duyurulur.
    let events = b.service.events();
    assert_eq!(b.plugin_work(add(sha256)).await, None);
    Bench::told(events, 1).await;

    // Carbon'la açılır; açılıştaki derleme hatası listede görünür, yeniden yüklenince gider.
    fs::write(b.folder(&id).join("sahte.txt"), "derlenmez").unwrap();
    assert!(matches!(b.start(&id).await, State::Running { .. }));
    let started = b.read(&id, "args.txt") + &b.read(&id, "kanca.txt");
    assert!(started.contains("-carbon.rootdir") && started.contains("Carbon.Preloader.dll"));
    let broken = |p: &Plugin| p.trouble.as_ref().is_some_and(|t| t.contains("7. satır"));
    b.plugin_until(&id, broken).await;

    // Ayar canlı değişir ve eklenti yeniden yüklenir.
    fs::create_dir_all(b.folder(&id).join("carbon/configs")).unwrap();
    fs::write(
        b.folder(&id).join("carbon/configs/KoyMeydani.json"),
        "{\"a\": 1}",
    )
    .unwrap();
    let ask = Ask::PluginSettings {
        server: server(),
        file: "KoyMeydani.cs".into(),
    };
    let Ok(Reply::PluginSettings { text, stamp }) = b.service.answer(ask).await else {
        panic!()
    };
    let save = |text: String| Ask::SavePluginSettings {
        server: server(),
        file: "KoyMeydani.cs".into(),
        text,
        stamp: stamp.clone(),
    };
    assert!(b.service.answer(save("{".into())).await.is_err());
    b.service
        .answer(save(text.replace('1', "2")))
        .await
        .unwrap();
    b.plugin_until(&id, |p| p.trouble.is_none() && p.settings)
        .await;
    assert_eq!(b.read(&id, "yeniden.txt"), "c.reload KoyMeydani");
    b.type_in(&id, "derle").await;
    b.plugin_until(&id, broken).await;
    let switch = Ask::SwitchPlugin {
        server: server(),
        file: "KoyMeydani.cs".into(),
        on: false,
    };
    b.service.answer(switch).await.unwrap();
    assert!(
        b.folder(&id)
            .join("carbon/plugins/KoyMeydani.cs.kapali")
            .is_file()
    );
    b.stop(&id).await;

    // Kaldırınca yalnızca Carbon gider. Yedekte de o yoktur, eklenti vardır.
    let remove = Ask::RemoveFramework { server: server() };
    assert_eq!(b.plugin_work(remove).await, None);
    assert_eq!(b.framework(&id).await.installed, None);
    assert_eq!(b.plugins(&id).await.len(), 1);
    let backups = b.home.0.join("backups").join(&id.0);
    let zip = fs::read_dir(backups).unwrap().flatten().map(|e| e.path());
    let zip = zip
        .into_iter()
        .find(|p| p.extension().is_some_and(|e| e == "zip"))
        .unwrap();
    let zip = zip::ZipArchive::new(fs::File::open(zip).unwrap()).unwrap();
    let names: Vec<&str> = zip.file_names().collect();
    assert!(
        names.contains(&"carbon/plugins/KoyMeydani.cs.kapali"),
        "{names:?}"
    );
    assert!(
        !names.iter().any(|name| name.starts_with("carbon/managed")),
        "{names:?}"
    );
    assert!(matches!(b.start(&id).await, State::Running { .. }));
    assert_eq!(b.read(&id, "kanca.txt"), "");
    let delete = Ask::DeletePlugin {
        server: server(),
        file: "KoyMeydani.cs".into(),
    };
    let events = b.service.events();
    assert_eq!(b.plugin_work(delete).await, None);
    Bench::told(events, 0).await;
}

#[tokio::test]
async fn oxide_has_its_own_copy_of_the_game() {
    let mut b = bench(|_| {}).await;
    let id = b.installed("Köy", "").await;
    let plain = b.installed("Sade", "").await;
    let server = || id.clone();
    let install = |framework, version: &str| Ask::InstallFramework {
        server: server(),
        framework,
        version: version.into(),
    };
    let heart = "RustDedicated_Data/Managed/Assembly-CSharp.dll";
    let shared = b.home.0.join("rust").join(heart);
    let original = fs::read(&shared).unwrap();

    // Carbon'dan Oxide'a: eklenti, ayarı ve kapalı oluşu gelir; Carbon'un programı gider.
    let carbon = install(FrameworkKind::Carbon, "2.0.274");
    assert_eq!(b.plugin_work(carbon).await, None);
    let own = b.folder(&id);
    fs::create_dir_all(own.join("carbon/plugins")).unwrap();
    fs::create_dir_all(own.join("carbon/configs")).unwrap();
    fs::write(own.join("carbon/plugins/KoyMeydani.cs"), PLUGIN).unwrap();
    let only_carbon = PLUGIN.replace("KoyMeydani", "Karbonlu");
    let only_carbon = only_carbon.replace("RustPlugin", "CarbonPlugin");
    fs::write(own.join("carbon/plugins/Karbonlu.cs.kapali"), only_carbon).unwrap();
    fs::write(own.join("carbon/configs/KoyMeydani.json"), "{\"a\": 1}").unwrap();
    let ask = Ask::Framework { server: server() };
    let Ok(Reply::Framework {
        plugins,
        only_carbon,
        ..
    }) = b.service.answer(ask).await
    else {
        panic!()
    };
    assert_eq!((plugins, only_carbon.len()), (2, 1));
    let oxide = install(FrameworkKind::Oxide, "2.0.8159");
    assert_eq!(b.plugin_work(oxide.clone()).await, None);
    let [carbon, now] = b.frameworks(&id).await;
    assert_eq!((carbon.installed, now.waits), (None, false));
    assert_eq!(now.installed.as_deref(), Some("2.0.8159"));
    assert!(!own.join("carbon/managed").exists());
    assert_eq!(fs::read(&shared).unwrap(), original, "ortak oyun değişti");
    assert_eq!(b.plugins(&id).await.len(), 2);

    // İki sunucu yan yana: biri kendi kopyasıyla, öteki sade.
    assert!(matches!(b.start(&id).await, State::Running { .. }));
    assert!(matches!(b.start(&plain).await, State::Running { .. }));
    assert!(b.read(&id, "program.txt").contains("oxide-oyun"));
    assert!(!b.read(&plain, "program.txt").contains("oxide-oyun"));
    assert!(!b.read(&id, "args.txt").contains("carbon"));
    b.type_in(&id, "oxide.derle").await;
    let broken = |p: &Plugin| p.trouble.as_ref().is_some_and(|t| t.contains("7. satır"));
    b.plugin_until(&id, broken).await;
    let file = || "KoyMeydani.cs".to_owned();
    let said = async |b: &Bench, wanted: &str| {
        for _ in 0..100 {
            if b.read(&id, "yeniden.txt") == wanted {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("{}", b.read(&id, "yeniden.txt"));
    };
    for (on, wanted) in [
        (false, "oxide.unload KoyMeydani"),
        (true, "oxide.reload KoyMeydani"),
    ] {
        let (server, file) = (server(), file());
        let switch = Ask::SwitchPlugin { server, file, on };
        b.service.answer(switch).await.unwrap();
        said(&b, wanted).await;
    }
    // Carbon'un çarpanları burada yoktur.
    let modules = Ask::Modules { server: server() };
    assert!(b.service.answer(modules).await.is_err());
    b.stop(&id).await;
    b.stop(&plain).await;

    // Oyun güncellendi: sade sunucu açılır, Oxide'lı yenisini bekler.
    fs::write(&shared, [derleme::assembly(2), b"uzun".to_vec()].concat()).unwrap();
    let [_, now] = b.frameworks(&id).await;
    assert!(now.waits && !now.misfit);
    match b.start(&id).await {
        State::Crashed { reason } => assert!(reason.contains("Oyun güncellendi"), "{reason}"),
        other => panic!("{other:?}"),
    }
    assert!(matches!(b.start(&plain).await, State::Running { .. }));
    b.stop(&plain).await;
    let why = b.plugin_work(oxide).await.unwrap();
    assert!(why.contains("uymuyor"), "{why}");
    let [_, now] = b.frameworks(&id).await;
    assert!(now.waits && now.misfit && now.installed.is_some());

    // Kaldırınca sade açılır; eklentiler durur, yedeğe oyunun kopyası girmez.
    let remove = Ask::RemoveFramework { server: server() };
    assert_eq!(b.plugin_work(remove).await, None);
    assert!(!own.join("oxide-oyun").exists());
    assert_eq!(b.plugins(&id).await.len(), 2);
    assert!(matches!(b.start(&id).await, State::Running { .. }));
    b.stop(&id).await;
    let backups = fs::read_dir(b.home.0.join("backups").join(&id.0)).unwrap();
    let zips = backups.flatten().map(|e| e.path());
    let zips: Vec<_> = zips
        .filter(|p| p.extension().is_some_and(|e| e == "zip"))
        .collect();
    assert!(zips.len() >= 2, "geçişten ve kaldırmadan önce yedek");
    for zip in zips {
        let zip = zip::ZipArchive::new(fs::File::open(zip).unwrap()).unwrap();
        assert!(!zip.file_names().any(|name| name.starts_with("oxide-oyun")));
    }
}

#[tokio::test]
async fn multipliers_change_while_closed_and_open() {
    let mut b = bench(|_| {}).await;
    let id = b.installed("Köy", "").await;
    let ask = || Ask::Modules { server: id.clone() };
    let set = |gather, stack| Ask::SetModules {
        server: id.clone(),
        change: ModuleChange { gather, stack },
    };
    let is = |gather, stack| Reply::Modules {
        modules: Modules { gather, stack },
    };
    let file = |b: &Bench, name: &str| -> serde_json::Value {
        let path = format!("carbon/modules/{name}/config.json");
        serde_json::from_str(&b.read(&id, &path)).unwrap()
    };
    assert!(b.service.answer(ask()).await.is_err());
    assert!(b.service.answer(set(Some(2.0), None)).await.is_err());
    let install = Ask::InstallFramework {
        server: id.clone(),
        framework: FrameworkKind::Carbon,
        version: "2.0.274".into(),
    };
    assert_eq!(b.plugin_work(install).await, None);
    assert_eq!(b.service.answer(ask()).await.unwrap(), is(1.0, 1.0));

    // Biri geçersizse öteki de yazılmaz.
    let half = b.service.answer(set(Some(2.0), Some(101.0))).await;
    assert!(half.is_err());
    assert_eq!(b.service.answer(ask()).await.unwrap(), is(1.0, 1.0));
    b.service.answer(set(Some(2.0), None)).await.unwrap();
    assert_eq!(file(&b, "GatherManager")["Enabled"], true);

    assert!(matches!(b.start(&id).await, State::Running { .. }));
    let mut events = b.service.events();
    let change = set(Some(1.0), Some(2.5));
    b.service.answer(change).await.unwrap();
    let wait = async {
        loop {
            if let Ok(Event::Modules { modules, .. }) = events.recv().await {
                return modules;
            }
        }
    };
    let told = timeout(Duration::from_secs(5), wait).await.unwrap();
    assert_eq!((told.gather, told.stack), (1.0, 2.5));
    assert_eq!(file(&b, "GatherManager")["Enabled"], false);
    let stack = file(&b, "StackManager");
    assert_eq!(stack["Enabled"], true);
    assert_eq!(stack["Config"]["GlobalMultiplier"], 2.5);
    b.stop(&id).await;
    assert_eq!(b.service.answer(ask()).await.unwrap(), is(1.0, 2.5));
}

/// Ağ takılınca eklenti sayfası beklemesin.
#[tokio::test]
async fn the_framework_is_told_without_the_network() {
    // Bağlantıyı kabul eder, hiç yanıt vermez.
    let silent = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let address = format!("http://{}", silent.local_addr().unwrap());
    let mut b = bench(|c| c.sources.carbon_release = address).await;
    let id = b.installed("Köy", "").await;
    let asked = std::time::Instant::now();
    let framework = b.framework(&id).await;
    assert_eq!((framework.installed, framework.latest), (None, None));
    assert!(asked.elapsed() < Duration::from_secs(6));
}

#[tokio::test]
async fn rust_stores_are_not_searched_here() {
    let mut b = bench(|_| {}).await;
    let id = b.installed("Köy", "").await;
    let find = Ask::FindPlugins {
        server: id.clone(),
        text: "ev".into(),
        skip: 0,
    };
    assert!(b.service.answer(find).await.is_err());
    // Dosya adı klasörün dışına çıkamaz.
    let settings = Ask::PluginSettings {
        server: id,
        file: "../../slice-rcon.cs".into(),
    };
    assert!(b.service.answer(settings).await.is_err());
}

impl Bench {
    async fn settings(&self, id: &ServerId) -> RustSettings {
        let ask = Ask::RustSettings { server: id.clone() };
        match self.service.answer(ask).await.unwrap() {
            Reply::RustSettings { settings, .. } => settings,
            other => panic!("{other:?}"),
        }
    }
}

#[tokio::test]
async fn settings_are_applied_at_once_and_survive_a_restart() {
    let mut b = bench(|_| {}).await;
    let id = b.installed("Köy", "").await;
    let port = b.view(&id).port + 67;
    assert_eq!(
        b.settings(&id).await,
        RustSettings {
            only_here: Some(false),
            rust_plus: Some(false),
            rust_plus_port: Some(port),
            ..RustSettings::default()
        },
        "hiç açılmadı"
    );
    let set = |change| Ask::SetRust {
        server: id.clone(),
        change,
    };
    // Kapalıyken verilen açılışta uygulanır.
    let closed = RustSettings {
        description: Some("Hoş geldiniz\n\"kurallar\"".into()),
        day_minutes: Some(45),
        ..RustSettings::default()
    };
    b.service.answer(set(closed)).await.unwrap();
    assert!(matches!(b.start(&id).await, State::Running { .. }));
    assert!(
        b.read(&id, "args.txt")
            .contains("Hoş geldiniz\\n'kurallar'")
    );
    for _ in 0..100 {
        if b.settings(&id).await.day_minutes == Some(45) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let now = b.settings(&id).await;
    assert_eq!(now.day_minutes, Some(45));
    assert_eq!(now.description.as_deref(), Some("Hoş geldiniz\n'kurallar'"));
    // Dokunulmayanlar oyunun söylediğidir.
    assert_eq!(
        (now.pve, now.decay, now.max_team),
        (Some(false), Some(1.0), Some(8))
    );

    // Açıkken hemen; öteki ayarlar yerinde kalır.
    let open = RustSettings {
        pve: Some(true),
        decay: Some(0.5),
        website: Some("https://ornek.com".into()),
        ..RustSettings::default()
    };
    b.service.answer(set(open)).await.unwrap();
    let now = b.settings(&id).await;
    assert_eq!(
        (now.pve, now.decay, now.day_minutes),
        (Some(true), Some(0.5), Some(45))
    );
    let bad = RustSettings {
        decay: Some(-1.0),
        ..RustSettings::default()
    };
    assert!(b.service.answer(set(bad)).await.is_err());
    // Konsoldan elle değişen de görünür ama saklanmaz.
    b.type_in(&id, "server.radiation false").await;
    b.line(&id, "server.radiation: \"False\"").await;
    assert_eq!(b.settings(&id).await.radiation, Some(false));
    // Ad da hemen gider.
    let rename = Ask::Configure {
        server: id.clone(),
        change: Change {
            name: Some("Yeni \"Ad\"".into()),
            ..Change::default()
        },
    };
    b.service.answer(rename).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    b.type_in(&id, "server.hostname").await;
    b.line(&id, "server.hostname: \"Yeni 'Ad'\"").await;

    assert_eq!(b.stop(&id).await, State::Stopped);
    assert_eq!(
        b.settings(&id).await.pve,
        Some(true),
        "kapalıyken de bilinmeli"
    );
    let clear = RustSettings {
        description: Some(String::new()),
        website: Some(String::new()),
        ..RustSettings::default()
    };
    b.service.answer(set(clear)).await.unwrap();
    assert!(matches!(b.start(&id).await, State::Running { .. }));
    let args = b.read(&id, "args.txt");
    assert!(
        args.contains("+server.pve\ntrue") && args.contains("+decay.scale\n0.5"),
        "{args}"
    );
    assert!(
        !args.contains("server.url") && !args.contains("server.radiation"),
        "{args}"
    );
    let shown = b.settings(&id).await.description;
    assert_eq!(
        shown.as_deref(),
        Some(""),
        "oyunun yer tutucusu boş sayılır"
    );
    assert_eq!(b.stop(&id).await, State::Stopped);
}

#[tokio::test]
async fn staff_are_given_and_taken_open_or_closed() {
    const CAN: &str = "76561198000000002";
    let mut b = bench(|_| {}).await;
    let id = b.installed("Köy", "").await;
    let set = |player: &str, name: Option<&str>, role| Ask::SetStaff {
        server: id.clone(),
        player: player.into(),
        name: name.map(Into::into),
        role,
    };
    async fn staff(b: &Bench, id: &ServerId) -> Vec<(String, Option<String>, Role)> {
        let ask = Ask::Staff { server: id.clone() };
        let Ok(Reply::Staff { staff }) = b.service.answer(ask).await else {
            panic!("liste gelmedi");
        };
        staff
            .into_iter()
            .map(|s| (s.player, s.name, s.role))
            .collect()
    }
    for bad in ["", "123", "12345678901234567", "76561198000000001 x"] {
        assert!(
            b.service
                .answer(set(bad, None, Some(Role::Owner)))
                .await
                .is_err()
        );
    }
    // Hiç açılmamış sunucuya da verilebilir.
    b.service
        .answer(set(ALI, Some("Ali"), Some(Role::Owner)))
        .await
        .unwrap();
    let ali = (ALI.to_owned(), Some("Ali".to_owned()), Role::Owner);
    assert_eq!(staff(&b, &id).await, std::slice::from_ref(&ali));

    assert!(matches!(b.start(&id).await, State::Running { .. }));
    b.service
        .answer(set(CAN, Some("Can"), Some(Role::Moderator)))
        .await
        .unwrap();
    let can = (CAN.to_owned(), Some("Can".to_owned()), Role::Moderator);
    assert_eq!(staff(&b, &id).await, [ali.clone(), can]);
    // Rol değişir, ad kalır.
    b.service
        .answer(set(CAN, None, Some(Role::Owner)))
        .await
        .unwrap();
    let can = (CAN.to_owned(), Some("Can".to_owned()), Role::Owner);
    assert_eq!(staff(&b, &id).await, [ali.clone(), can]);
    b.service.answer(set(CAN, None, None)).await.unwrap();
    assert_eq!(staff(&b, &id).await, [ali]);
    assert_eq!(b.stop(&id).await, State::Stopped);
    b.service.answer(set(ALI, None, None)).await.unwrap();
    assert!(staff(&b, &id).await.is_empty());
    // Değişmeyen yetki işlem değildir.
    b.service.answer(set(ALI, None, None)).await.unwrap();
    let deeds = b.deeds(&id).await;
    let seen: Vec<_> = deeds
        .iter()
        .map(|d| (d.kind, d.name.as_deref().unwrap(), d.role.unwrap()))
        .collect();
    assert_eq!(
        seen,
        [
            (DeedKind::Promote, "Ali", Role::Owner),
            (DeedKind::Promote, "Can", Role::Moderator),
            (DeedKind::Promote, "Can", Role::Owner),
            (DeedKind::Demote, "Can", Role::Owner),
            (DeedKind::Demote, "Ali", Role::Owner),
        ]
    );
}

#[tokio::test]
async fn reports_are_told_and_kept() {
    let mut b = bench(|_| {}).await;
    let id = b.installed("Köy", "").await;
    assert!(matches!(b.start(&id).await, State::Running { .. }));
    assert!(
        b.read(&id, "args.txt")
            .contains("+server.printreportstoconsole\ntrue")
    );
    b.type_in(
        &id,
        "ihbar Can[76561198000000002] reported Ali[76561198000000001] - \"hile\"",
    )
    .await;
    let wait = async {
        loop {
            if let Ok(Event::Report { report, .. }) = b.events.recv().await {
                return report;
            }
        }
    };
    let report = timeout(Duration::from_secs(10), wait)
        .await
        .expect("ihbar gelmedi");
    assert_eq!(report.target.as_deref(), Some(ALI));
    assert_eq!(report.subject.as_deref(), Some("hile"));
    assert_eq!(b.stop(&id).await, State::Stopped);
    let ask = Ask::Reports { server: id.clone() };
    let reports = b.service.answer(ask).await;
    assert_eq!(
        reports,
        Ok(Reply::Reports {
            reports: vec![report]
        })
    );
}

#[tokio::test]
async fn deaths_of_players_are_told_and_kept_until_the_wipe() {
    let mut b = bench(|_| {}).await;
    let id = b.installed("Köy", "").await;
    assert!(matches!(b.start(&id).await, State::Running { .. }));
    // `ihbar` satırı günlüğe olduğu gibi yazdırır.
    let bot = "61[61] was killed by Suicide at (5.00, 60.00, -9.00)";
    let ali = format!("Ali[{ALI}] was killed by Scientist[64] at (42.00, 40.00, 40.00)");
    for line in [bot, &ali] {
        b.type_in(&id, &format!("ihbar {line}")).await;
    }
    let wait = async {
        loop {
            if let Ok(Event::Death { death, .. }) = b.events.recv().await {
                return death;
            }
        }
    };
    let death = timeout(Duration::from_secs(10), wait)
        .await
        .expect("ölüm gelmedi");
    assert_eq!((death.victim.as_str(), death.cause), (ALI, DeathCause::Npc));
    assert_eq!(death.position.unwrap().z, -40.0);
    assert_eq!(b.stop(&id).await, State::Stopped);
    let ask = Ask::Deaths { server: id.clone() };
    let kept = b.service.answer(ask.clone()).await;
    assert_eq!(
        kept,
        Ok(Reply::Deaths {
            deaths: vec![death]
        })
    );
    let wipe = Ask::Wipe {
        server: id.clone(),
        blueprints: false,
        seed: None,
        world_size: None,
    };
    b.service.answer(wipe).await.unwrap();
    assert_eq!(b.work_done(&id).await, None);
    let after = b.service.answer(ask).await;
    assert_eq!(after, Ok(Reply::Deaths { deaths: Vec::new() }));
}

/// Mac'teki yol: Windows sunucusu Wine ile. Burada Wine'ın yerine, `S:` yolunu çözüp programı açan
/// bir betik var.
#[cfg(unix)]
#[tokio::test]
async fn a_windows_server_is_opened_with_wine() {
    use std::os::unix::fs::PermissionsExt;
    let tools = Home::new();
    let write = |name: &str, text: &str| {
        let path = tools.0.join(name);
        fs::write(
            &path,
            format!("#!/bin/sh\nmkdir -p \"$WINEPREFIX\"\nprintf '%s\\n' \"{name} $*\" >> \"$WINEPREFIX/../olan.txt\"\n{text}"),
        )
        .unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    };
    let wine = write(
        "wine",
        r#"case "$1" in
wineboot) mkdir -p "$WINEPREFIX/dosdevices" && ln -s / "$WINEPREFIX/dosdevices/z:";;
reg) ;;
S:*) printf '%s' "$WINEDLLOVERRIDES" > wine-ortam.txt; shift
     exec "$WINEPREFIX/dosdevices/s:/rust/RustDedicated.exe" "$@";;
*) exit 9;;
esac"#,
    );
    write("wineserver", "");
    let mut b = bench(|config| config.rust_wine = Some(wine)).await;
    let first = b.installed("Bir", "").await;
    let second = b.installed("İki", "").await;
    assert!(b.home.0.join("rust/RustDedicated.exe").is_file());
    assert!(
        !b.home.0.join("wine/onek/dosdevices/z:").exists(),
        "bütün disk açık"
    );
    let calls = |b: &Bench| fs::read_to_string(b.home.0.join("wine/olan.txt")).unwrap();
    assert_eq!(
        calls(&b).matches("wineboot").count(),
        1,
        "önek bir kez hazırlanır"
    );

    let rests = calls(&b).matches("wineserver -k").count();
    assert!(matches!(b.start(&first).await, State::Running { .. }));
    assert!(matches!(b.start(&second).await, State::Running { .. }));
    assert!(calls(&b).contains(r"wine S:\rust\RustDedicated.exe -batchmode"));
    let seen = fs::read_to_string(b.home.0.join("rust/wine-ortam.txt")).unwrap();
    assert!(seen.contains("winhttp=n,b"));
    b.type_in(&first, "version").await;
    b.line(&first, "Protocol: 2638").await;
    b.service
        .answer(Ask::BackUp {
            server: first.clone(),
        })
        .await
        .unwrap();
    assert_eq!(b.work_done(&first).await, None);
    // Öteki sunucu açıkken Wine kapatılmaz.
    assert_eq!(b.stop(&first).await, State::Stopped);
    assert_eq!(calls(&b).matches("wineserver -k").count(), rests);
    assert!(matches!(b.view(&second).state, State::Running { .. }));
    assert_eq!(b.stop(&second).await, State::Stopped);
    assert_eq!(calls(&b).matches("wineserver -k").count(), rests + 1);
    for id in [&first, &second] {
        assert_eq!(b.read(id, "server/dunya/x.sav"), "dünya");
    }
    assert!(!b.home.0.join("rust/server").exists(), "dünya ortak");
}

/// Steam'e bağlı olmayan sunucuya oyuncu giremez; ekran bunu bilsin, erken bağırmasın.
#[tokio::test]
async fn the_connection_to_steam_is_told() {
    async fn steam(b: &Bench, id: &ServerId, wanted: Option<bool>) {
        for _ in 0..200 {
            if b.view(id).steam == wanted {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("{wanted:?} beklenirken {:?}", b.view(id).steam);
    }
    let mut b = bench(|config| config.steam_after = Duration::from_secs(2)).await;
    let first = b.installed("Bir", "").await;
    let second = b.installed("İki", "steam-yok").await;
    assert_eq!(b.view(&first).steam, None);

    assert!(matches!(b.start(&first).await, State::Running { .. }));
    steam(&b, &first, Some(true)).await;
    b.type_in(&first, "steam-kes").await;
    steam(&b, &first, Some(false)).await;
    b.type_in(&first, "steam-ver").await;
    steam(&b, &first, Some(true)).await;
    assert_eq!(b.stop(&first).await, State::Stopped);
    assert_eq!(
        b.view(&first).steam,
        None,
        "kapalı sunucunun bağlantısı yok"
    );

    assert!(matches!(b.start(&second).await, State::Running { .. }));
    b.line(&second, "Connection Failure").await;
    assert_eq!(b.view(&second).steam, None, "süre dolmadan söylendi");
    steam(&b, &second, Some(false)).await;
    // Geç de olsa bağlanırsa düzelir.
    b.type_in(&second, "steam-ver").await;
    steam(&b, &second, Some(true)).await;
    assert_eq!(b.stop(&second).await, State::Stopped);
}

/// Yalnız bu bilgisayardan girilen sunucu. Açıkken değişirse yeniden başlatınca geçerli olur.
#[tokio::test]
async fn a_server_can_be_for_this_computer_only() {
    async fn read(b: &Bench, id: &ServerId) -> (Option<bool>, bool) {
        let ask = Ask::RustSettings { server: id.clone() };
        match b.service.answer(ask).await.unwrap() {
            Reply::RustSettings { settings, restart } => (settings.only_here, restart),
            other => panic!("{other:?}"),
        }
    }
    let set = |id: &ServerId, only_here| Ask::SetRust {
        server: id.clone(),
        change: RustSettings {
            only_here: Some(only_here),
            ..RustSettings::default()
        },
    };
    let here = |b: &Bench, id: &ServerId| b.read(id, "args.txt").contains("+server.ip\n127.0.0.1");
    // Sahte sunucu port açmaz; `local_only` olmadan da dışarıya açılan bir şey yok.
    let mut b = bench(|config| config.local_only = false).await;
    let id = b.installed("Herkes", "").await;
    assert_eq!(read(&b, &id).await, (Some(false), false));
    assert!(matches!(b.start(&id).await, State::Running { .. }));
    assert!(!here(&b, &id));

    b.service.answer(set(&id, true)).await.unwrap();
    assert_eq!(read(&b, &id).await, (Some(true), true));
    b.service.answer(set(&id, false)).await.unwrap();
    assert_eq!(read(&b, &id).await, (Some(false), false), "vazgeçti");
    b.service.answer(set(&id, true)).await.unwrap();
    assert_eq!(b.stop(&id).await, State::Stopped);
    assert_eq!(read(&b, &id).await, (Some(true), false));

    let mut news = b.service.events();
    assert!(matches!(b.start(&id).await, State::Running { .. }));
    assert!(here(&b, &id));
    assert_eq!(read(&b, &id).await, (Some(true), false));
    b.line(&id, "connect localhost:").await;
    let told = std::iter::from_fn(|| news.try_recv().ok())
        .any(|event| matches!(event, Event::RustSettings { restart: false, .. }));
    assert!(told, "geçerli olduğu söylenmedi");
    assert_eq!(b.stop(&id).await, State::Stopped);

    // Kurarken de seçilir.
    let new = NewServer {
        only_here: true,
        port: 28515,
        ..new_server("Ben")
    };
    let mine = b.create(new).await.unwrap();
    b.until(&mine, settled).await;
    assert_eq!(read(&b, &mine).await, (Some(true), false));
}

fn restarts(warn: &[u32], message: &str) -> RestartPlan {
    RestartPlan {
        days: Vec::new(),
        times: vec![(4, 0), (16, 0)],
        warn: warn.into(),
        message: message.into(),
    }
}

/// Konsola düşen, içinde bu söz geçen satırlar.
async fn said(b: &Bench, id: &ServerId, word: &str) -> Vec<String> {
    let lines = b.lines(id).await.into_iter().map(|line| line.text);
    lines.filter(|text| text.contains(word)).collect()
}

#[tokio::test]
async fn a_planned_restart_is_counted_down_and_done_once() {
    const MINUTE: u64 = 60_000;
    let mut b = bench(|_| {}).await;
    let id = b.installed("Köy", "").await;
    let set = |plan| Ask::PlanRestarts {
        server: id.clone(),
        plan,
    };
    let bad = RestartPlan {
        times: Vec::new(),
        ..restarts(&[], "")
    };
    assert!(b.service.answer(set(Some(bad))).await.is_err());
    let plan = restarts(&[10, 1], "Ara: {dakika} dakika \"@a\"");
    b.service.answer(set(Some(plan.clone()))).await.unwrap();
    let at = b.view(&id).restart_at_ms.unwrap();
    assert_eq!(b.view(&id).restarts, Some(plan));

    // Kapalı sunucu açılmaz, kaçan sonradan yapılmaz.
    b.service.restarts_due(at + 1000);
    assert_eq!(b.view(&id).state, State::Stopped);
    let at = b.view(&id).restart_at_ms.unwrap();
    assert!(matches!(b.start(&id).await, State::Running { .. }));
    b.service.restarts_due(at + 5 * MINUTE);
    assert!(matches!(b.view(&id).state, State::Running { .. }));
    assert!(b.view(&id).restart_at_ms.unwrap() > at);

    let at = b.view(&id).restart_at_ms.unwrap();
    for left in [60 * MINUTE, 10 * MINUTE, 9 * MINUTE, 8 * MINUTE] {
        b.service.restarts_due(at - left);
    }
    b.line(&id, "Ara: 10 dakika '@a'").await;
    b.service.restarts_due(at - MINUTE);
    b.line(&id, "Ara: 1 dakika").await;
    b.service.restarts_due(at - 3000);
    b.line(&id, "Ara: 3 saniye").await;
    let all: Vec<_> = said(&b, &id, "Ara: ").await;
    assert_eq!(all.len(), 3, "{all:?}");

    let mut events = b.service.events();
    b.service.restarts_due(at);
    b.service.restarts_due(at + 500);
    let mut states = Vec::new();
    let again = async {
        loop {
            if let Ok(Event::Server { server }) = events.recv().await {
                states.push(server.state.clone());
                if matches!(server.state, State::Running { .. }) && states.len() > 2 {
                    return;
                }
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(20), again)
        .await
        .unwrap();
    assert!(states.contains(&State::Stopping) && states.contains(&State::Stopped));
    assert!(b.read(&id, "kayit.txt").contains("server.save"));
    let next = b.view(&id).restart_at_ms.unwrap();
    assert!(next > at);

    // Bu seferki atlanır, plan durur.
    b.service.restarts_due(next - 5 * MINUTE);
    b.line(&id, "Ara: 5 dakika").await;
    let cancel = Ask::CancelRestart { server: id.clone() };
    b.service.answer(cancel).await.unwrap();
    b.line(&id, "iptal edildi").await;
    let later = b.view(&id).restart_at_ms.unwrap();
    assert!(later > next && b.view(&id).restarts.is_some());
    b.service.restarts_due(next);
    assert!(matches!(b.view(&id).state, State::Running { .. }));

    // Sayarken kullanıcı kapatırsa o sefer biter; yeniden açınca kaldığı yerden sürmez.
    b.service.restarts_due(later - 5 * MINUTE);
    assert_eq!(b.stop(&id).await, State::Stopped);
    b.service.restarts_due(later - 4 * MINUTE);
    assert!(b.view(&id).restart_at_ms.unwrap() > later);

    b.service.answer(set(None)).await.unwrap();
    let view = b.view(&id);
    assert_eq!((view.restarts, view.restart_at_ms), (None, None));
}

#[tokio::test]
async fn a_restart_waits_for_the_backup() {
    let mut b = bench(|_| {}).await;
    let id = b.installed("Köy", "").await;
    let soon = |minutes| Ask::RestartIn {
        server: id.clone(),
        minutes,
    };
    assert!(b.service.answer(soon(5)).await.is_err(), "kapalı");
    assert!(matches!(b.start(&id).await, State::Running { .. }));
    assert!(b.service.answer(soon(0)).await.is_err());
    b.service.answer(soon(30)).await.unwrap();
    let at = b.view(&id).restart_at_ms.unwrap();
    b.service.restarts_due(at - 30 * 60_000 + 500);
    b.line(&id, "Sunucu 30 dakika sonra yeniden").await;

    fs::create_dir_all(b.folder(&id).join("server/dunya")).unwrap();
    let back_up = Ask::BackUp { server: id.clone() };
    b.service.answer(back_up).await.unwrap();
    b.service.restarts_due(at);
    b.service.restarts_due(at + 90_000);
    assert!(matches!(b.view(&id).state, State::Running { .. }));
    assert_eq!(b.view(&id).restart_at_ms, Some(at), "hâlâ bekliyor");
    b.line(&id, "süren iş bitince").await;
    assert_eq!(b.work_done(&id).await, None);
    assert_eq!(said(&b, &id, "süren iş bitince").await.len(), 1);

    // İş bitti: oyunculara yeniden süre tanınır.
    let free = at + 100_000;
    b.service.restarts_due(free);
    assert_eq!(b.view(&id).restart_at_ms, Some(free + 60_000));
    b.service.restarts_due(free + 1000);
    b.line(&id, "Sunucu 1 dakika sonra").await;
    b.service.restarts_due(free + 60_000);
    assert_eq!(b.view(&id).state, State::Stopping);
    b.until(&id, |s| *s == State::Stopped).await;
    b.until(&id, |s| matches!(s, State::Running { .. })).await;
    assert_eq!(b.view(&id).restart_at_ms, None);

    // Elle istenen de bırakılır.
    b.service.answer(soon(5)).await.unwrap();
    let cancel = || Ask::CancelRestart { server: id.clone() };
    b.service.answer(cancel()).await.unwrap();
    assert_eq!(b.view(&id).restart_at_ms, None);
    assert!(b.service.answer(cancel()).await.is_err());
    assert_eq!(b.stop(&id).await, State::Stopped);
}

#[tokio::test]
async fn measurements_are_kept_and_alarms_are_set() {
    let mut b = bench(|_| {}).await;
    let id = b.installed("Köy", "").await;
    let past = |hours| Ask::StatsPast {
        server: id.clone(),
        hours,
    };
    let points = async |b: &Bench| match b.service.answer(past(1)).await.unwrap() {
        Reply::StatsPast { points } => points,
        other => panic!("{other:?}"),
    };
    assert!(b.service.answer(past(0)).await.is_err());
    assert!(b.service.answer(past(169)).await.is_err());
    assert_eq!(points(&b).await, []);
    let set = |alarms| Ask::SetAlarms {
        server: id.clone(),
        alarms,
    };
    let alarms = Alarms {
        speed_below: Some(10.0),
        memory_above_mb: Some(9000),
        after_seconds: 5,
    };
    b.service.answer(set(alarms)).await.unwrap();
    assert_eq!(b.view(&id).alarms, alarms);
    let odd = Alarms {
        memory_above_mb: Some(0),
        ..alarms
    };
    assert!(b.service.answer(set(odd)).await.is_err());

    assert!(matches!(b.start(&id).await, State::Running { .. }));
    // Kapanınca yarım dakika da yazılır.
    let measured = async {
        loop {
            if let Ok(Event::Stats { stats, .. }) = b.events.recv().await
                && stats.fps.is_some()
            {
                return;
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(20), measured)
        .await
        .unwrap();
    assert_eq!(b.stop(&id).await, State::Stopped);
    let mut found = Vec::new();
    for _ in 0..100 {
        found = points(&b).await;
        if !found.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(found.len(), 1);
    assert!(found[0].fps.is_some() && found[0].memory_mb.is_some() && found[0].tps.is_none());
}

/// Modemde yalnız oyun ve liste portu açılır; yönetim portu hiçbir zaman.
#[tokio::test]
async fn the_gate_never_opens_the_admin_port() {
    async fn gate(b: &Bench, id: &ServerId, wanted: impl Fn(&Gate) -> bool) -> Gate {
        for _ in 0..200 {
            let ask = Ask::Reach {
                server: id.clone(),
                ask_router: false,
            };
            match b.service.answer(ask).await.unwrap() {
                Reply::Reach { reach } if wanted(&reach.gate) => return reach.gate,
                _ => tokio::time::sleep(Duration::from_millis(50)).await,
            }
        }
        panic!("kapı beklenen duruma gelmedi")
    }
    let router = modem::Modem::new("88.230.1.2").await;
    let net = modem::network(vec![router.page.clone()]).await;
    let mut b = bench(|config| config.net = net).await;
    tokio::spawn(b.service.clone().keep_gates());
    let id = b.installed("Köy", "").await;
    let open = |on| Ask::OpenGate {
        server: id.clone(),
        on,
    };
    b.service.answer(open(true)).await.unwrap();
    gate(&b, &id, |gate| *gate == Gate::Waiting).await;
    assert!(matches!(b.start(&id).await, State::Running { .. }));
    gate(&b, &id, |gate| *gate == Gate::Open).await;
    let access: serde_json::Value = serde_json::from_str(&b.read(&id, "slice-rcon.json")).unwrap();
    let port = |key: &str| access[key].as_u64().unwrap() as u16;
    let mut rules: Vec<_> = router
        .rules()
        .into_iter()
        .map(|r| (r.port, r.kind))
        .collect();
    rules.sort();
    assert_eq!(rules.len(), 2, "{rules:?}");
    assert!(rules.iter().all(|(port, kind)| kind == "UDP" && *port != 0));
    assert!(rules.iter().any(|(open, _)| *open == port("query")));
    assert!(rules.iter().all(|(open, _)| *open != port("port")));
    assert_eq!(b.stop(&id).await, State::Stopped);
    for _ in 0..200 {
        if router.rules().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(router.rules().is_empty());

    let here = Ask::SetRust {
        server: id.clone(),
        change: RustSettings {
            only_here: Some(true),
            ..RustSettings::default()
        },
    };
    b.service.answer(here).await.unwrap();
    gate(
        &b,
        &id,
        |gate| matches!(gate, Gate::Refused { reason } if reason.contains("Yalnız bu bilgisayar")),
    )
    .await;
    assert!(matches!(b.start(&id).await, State::Running { .. }));
    tokio::time::sleep(Duration::from_millis(900)).await;
    assert!(router.rules().is_empty());
}

/// Oyunun içindeki uçla: eşyalar, can, yürüyüş.
#[tokio::test]
async fn a_players_things_are_seen_and_changed() {
    let mut b = bench(|_| {}).await;
    let id = b.installed("Köy", "canli").await;
    let inventory = |player: &str| Ask::Inventory {
        server: id.clone(),
        player: player.into(),
    };
    assert!(matches!(b.start(&id).await, State::Running { .. }));
    assert!(b.home.0.join("rust/HarmonyMods/slice-canli.dll").is_file());
    let list = serde_json::json!([{"SteamID": ALI, "DisplayName": "Ali Veli", "Ping": 42,
        "ConnectedSeconds": 60, "Health": 87.5}]);
    fs::write(b.folder(&id).join("oyuncular.json"), list.to_string()).unwrap();
    let players = b.players(|p| p.iter().any(|p| p.water.is_some())).await;
    let ali = &players[0];
    assert_eq!(
        (ali.health, ali.food, ali.water),
        (Some(60.5), Some(250), Some(99))
    );
    let bag = async |player: &str| match b.service.answer(inventory(player)).await {
        Ok(Reply::Inventory { items }) => {
            let items = items.into_iter().map(|i| (i.slot, i.id, i.count));
            Ok(items.collect::<Vec<_>>())
        }
        Err(e) => Err(e),
        other => panic!("{other:?}"),
    };
    let at = |slot, id: &str, count| (slot, id.to_owned(), count);
    // Adıyla da kimliğiyle de.
    assert_eq!(bag("ali veli").await, Ok(vec![at(0, "rock", 1)]));
    assert_eq!(bag(ALI).await, Ok(vec![at(0, "rock", 1)]));
    assert!(bag("Yok").await.is_err());
    let wood = |count| {
        Some(Stack {
            id: "wood".into(),
            count,
        })
    };
    let put = |slot, item, was| Ask::PutItem {
        server: id.clone(),
        player: ALI.into(),
        slot,
        item,
        was,
    };
    b.service.answer(put(12, wood(500), None)).await.unwrap();
    let changed = b.service.answer(put(12, None, None)).await.unwrap_err();
    assert!(changed.contains("değiştirdi"), "{changed}");
    for bad in [6, 34, 108, -1] {
        assert!(b.service.answer(put(bad, wood(1), None)).await.is_err());
    }
    let odd = Some(Stack {
        id: "wood\tx".into(),
        count: 1,
    });
    assert!(b.service.answer(put(3, odd, None)).await.is_err());
    let walk = Ask::MoveItem {
        server: id.clone(),
        player: ALI.into(),
        from: 0,
        to: 12,
    };
    b.service.answer(walk).await.unwrap();
    let mut found = Vec::new();
    for _ in 0..50 {
        found = bag(ALI).await.unwrap();
        if found[0].1 == "wood" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(found, [at(0, "wood", 500), at(12, "rock", 1)]);
    let vitals = |water| Ask::SetVitals {
        server: id.clone(),
        player: ALI.into(),
        health: Some(90.0),
        food: Some(400),
        water: Some(water),
    };
    assert!(b.service.answer(vitals(251)).await.is_err());
    b.service.answer(vitals(200)).await.unwrap();
    b.players(|p| p.iter().any(|p| p.water == Some(200))).await;
    let deeds = b.deeds(&id).await;
    assert_eq!(deeds.len(), 1);
    assert_eq!(deeds[0].note.as_deref(), Some("500 wood"));
    assert_eq!(deeds[0].name.as_deref(), Some("Ali Veli"));
    assert_eq!(b.stop(&id).await, State::Stopped);
    // Uçsuz sunucuda açık söylenir.
    assert!(b.service.answer(inventory(ALI)).await.is_err());
}

/// Yalnız istenince açılır; modemde kendi kapısı vardır, oyununkini bozmaz.
#[tokio::test]
async fn rust_plus_opens_only_when_asked() {
    let router = modem::Modem::new("88.230.1.2").await;
    let net = modem::network(vec![router.page.clone()]).await;
    let mut b = bench(|config| {
        config.net = net;
        config.local_only = false;
    })
    .await;
    tokio::spawn(b.service.clone().keep_gates());
    let id = b.installed("Köy", "").await;
    let reach = async |b: &Bench| {
        let server = id.clone();
        let ask_router = false;
        match b.service.answer(Ask::Reach { server, ask_router }).await {
            Ok(Reply::Reach { reach }) => reach,
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(reach(&b).await.companion, None);
    let set = |change| Ask::SetRust {
        server: id.clone(),
        change,
    };
    let port = {
        let free = std::net::TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)).unwrap();
        free.local_addr().unwrap().port()
    };
    let on = RustSettings {
        rust_plus: Some(true),
        rust_plus_port: Some(port),
        ..RustSettings::default()
    };
    b.service.answer(set(on)).await.unwrap();
    let server = id.clone();
    let gate = Ask::OpenGate { server, on: true };
    b.service.answer(gate).await.unwrap();
    assert!(matches!(b.start(&id).await, State::Running { .. }));
    let args = b.read(&id, "args.txt");
    assert!(args.contains(&format!("+app.listenip\n0.0.0.0\n+app.port\n{port}\n")));
    let mut last = None;
    for _ in 0..200 {
        last = reach(&b).await.companion;
        if last.as_ref().is_some_and(|c| c.gate == Gate::Open) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let last = last.unwrap();
    assert_eq!((last.port, last.gate), (port, Gate::Open));
    let rules = router.rules();
    assert_eq!(rules.len(), 3);
    assert!(rules.iter().any(|r| r.port == port && r.kind == "TCP"));

    // Kapatmak yeniden başlatmayı bekler.
    let off = RustSettings {
        rust_plus: Some(false),
        ..RustSettings::default()
    };
    b.service.answer(set(off)).await.unwrap();
    let server = id.clone();
    let Ok(Reply::RustSettings { restart, .. }) =
        b.service.answer(Ask::RustSettings { server }).await
    else {
        panic!()
    };
    assert!(restart);
    assert_eq!(b.stop(&id).await, State::Stopped);
}

#[tokio::test]
async fn extra_parameters_reach_the_game_but_not_ours() {
    let mut b = bench(|_| {}).await;
    let id = b.installed("Köy", "").await;
    let ask = |extra: &str| Ask::Configure {
        server: id.clone(),
        change: Change {
            extra: Some(extra.into()),
            ..Change::default()
        },
    };
    let refused = b.service.answer(ask("+rcon.ip 0.0.0.0")).await.unwrap_err();
    assert!(refused.contains("+rcon.ip"), "{refused}");
    assert_eq!(b.view(&id).extra, "");
    let good = "+server.tickrate 20 +server.motd \"hoş geldin\"";
    b.service.answer(ask(good)).await.unwrap();
    assert_eq!(b.view(&id).extra, good);
    assert!(matches!(b.start(&id).await, State::Running { .. }));
    let args = b.read(&id, "args.txt");
    assert!(
        args.ends_with("+server.tickrate\n20\n+server.motd\nhoş geldin"),
        "{args}"
    );
    b.service.answer(ask("")).await.unwrap();
    let server = id.clone();
    let settings = b.service.answer(Ask::RustSettings { server }).await;
    assert!(matches!(
        settings,
        Ok(Reply::RustSettings { restart: true, .. })
    ));
    assert_eq!(b.stop(&id).await, State::Stopped);
}

#[tokio::test]
async fn a_ready_map_replaces_the_world() {
    let mut b = bench(|_| {}).await;
    let id = b.installed("Köy", "").await;
    assert!(matches!(b.start(&id).await, State::Running { .. }));
    assert_eq!(b.stop(&id).await, State::Stopped);
    let data = b.folder(&id).join("server/dunya");
    fs::create_dir_all(&data).unwrap();
    fs::write(data.join("proceduralmap.1500.12345.291.map"), "eski").unwrap();

    let place = |name: &str| b.home.0.join(name).to_str().unwrap().to_owned();
    let (good, bad) = (place("Köyün Haritası.map"), place("bozuk.map"));
    fs::write(&good, synth::Synth::default().file()).unwrap();
    fs::write(&bad, "<html>").unwrap();
    let set = |map| Ask::SetMap {
        server: id.clone(),
        map,
        blueprints: false,
    };
    // Bozuk harita dünyaya dokunmadan geri çevrilir; evdeki adresi oyuncular açamaz.
    let file = |path: &str| MapChoice::File { path: path.into() };
    assert!(b.service.answer(set(file(&bad))).await.is_err());
    let url = "http://192.168.1.4/koy.map".into();
    let refused = b
        .service
        .answer(set(MapChoice::Url { url }))
        .await
        .unwrap_err();
    assert!(refused.contains("herkese açık"), "{refused}");
    assert!(data.join("proceduralmap.1500.12345.291.map").exists());

    let map = file(&good);
    let Ok(Reply::MapCheck { check }) = b.service.answer(Ask::CheckMap { map }).await else {
        panic!()
    };
    assert_eq!(check.name, "Köyün Haritası.map");
    b.service.answer(set(file(&good))).await.unwrap();
    assert_eq!(b.work_done(&id).await, None);
    assert_eq!(b.backups(&id).await[0].reason, BackupReason::BeforeWipe);
    assert!(!data.join("proceduralmap.1500.12345.291.map").exists());
    let view = b.view(&id);
    assert_eq!(view.map, Some(file("Köyün Haritası.map")));
    assert_eq!(view.world_size, Some(check.size));
    assert!(matches!(b.start(&id).await, State::Running { .. }));
    let args = b.read(&id, "args.txt");
    let after = args.split("+server.levelurl\n").nth(1).unwrap();
    let url = after.lines().next().unwrap();
    assert!(
        url.starts_with("file:///") && url.ends_with(".map"),
        "{url}"
    );
    assert!(!args.contains("+server.seed") && !args.contains("+server.worldsize"));
    assert_eq!(b.stop(&id).await, State::Stopped);

    // Aynı haritayla sıfırlamak onu korur, yeni tohum istemek bırakır.
    let wipe = |seed: Option<&str>| Ask::Wipe {
        server: id.clone(),
        blueprints: false,
        seed: seed.map(Into::into),
        world_size: None,
    };
    b.service.answer(wipe(None)).await.unwrap();
    assert_eq!(b.work_done(&id).await, None);
    assert_eq!(b.view(&id).map, Some(file("Köyün Haritası.map")));
    let made = MapChoice::Made {
        seed: Some(7),
        size: 2000,
    };
    b.service.answer(set(made.clone())).await.unwrap();
    assert_eq!(b.work_done(&id).await, None);
    assert_eq!(b.view(&id).map, Some(made));
    assert_eq!(
        fs::read_dir(b.folder(&id).join("harita")).unwrap().count(),
        0
    );

    // Yedekten dönünce hazır harita da geri gelir.
    let old = b.backups(&id).await;
    let old = old.iter().max_by_key(|backup| backup.made_ms).unwrap();
    let ask = Ask::Restore {
        server: id.clone(),
        backup: old.id.clone(),
    };
    b.service.answer(ask).await.unwrap();
    assert_eq!(b.work_done(&id).await, None);
    assert_eq!(b.view(&id).map, Some(file("Köyün Haritası.map")));
    assert_eq!(
        fs::read_dir(b.folder(&id).join("harita")).unwrap().count(),
        1
    );
}

/// Oyun haritayı programının yanına indirir, çalışma dizininde arar. Oxide'da ikisi ayrıdır.
#[tokio::test]
async fn a_ready_map_opens_with_oxide() {
    let mut b = bench(|_| {}).await;
    let id = b.installed("Köy", "").await;
    let install = Ask::InstallFramework {
        server: id.clone(),
        framework: FrameworkKind::Oxide,
        version: "2.0.8159".into(),
    };
    assert_eq!(b.plugin_work(install).await, None);
    let good = b.home.0.join("harita.map");
    fs::write(&good, synth::Synth::default().file()).unwrap();
    let path = good.to_str().unwrap().into();
    let set = Ask::SetMap {
        server: id.clone(),
        map: MapChoice::File { path },
        blueprints: false,
    };
    b.service.answer(set).await.unwrap();
    assert_eq!(b.work_done(&id).await, None);
    assert!(matches!(b.start(&id).await, State::Running { .. }));
    b.stop(&id).await;
    let args = b.read(&id, "args.txt");
    let name = args.split("+server.identity\n").nth(1).unwrap();
    let name = name.lines().next().unwrap();
    let own = b.folder(&id);
    let data = fs::canonicalize(own.join("server/dunya")).unwrap();
    for place in ["server", "oxide-oyun/server"] {
        let link = fs::canonicalize(own.join(place).join(name)).unwrap();
        assert_eq!(link, data, "{place}");
    }
    // Kopya bağla birlikte gider, dünya durur.
    fs::write(data.join("dunya.sav"), "dünya").unwrap();
    let remove = Ask::RemoveFramework { server: id.clone() };
    assert_eq!(b.plugin_work(remove).await, None);
    assert!(!own.join("oxide-oyun").exists());
    assert_eq!(b.read(&id, "server/dunya/dunya.sav"), "dünya");
}

/// Sırada hazır harita: önce o gelir, sonra üretilen. Harita bulunamazsa dünyaya dokunulmaz.
#[tokio::test]
async fn a_ready_map_takes_its_turn() {
    let mut b = bench(|_| {}).await;
    let id = b.installed("Köy", "").await;
    let old = b
        .data(&id, &["proceduralmap.1500.12345.291.map"])
        .join("proceduralmap.1500.12345.291.map");
    let ready = b.home.0.join("Ada.map");
    let made = MapChoice::Made {
        seed: Some(7),
        size: 2000,
    };
    let list = |first| WipePlan {
        maps: WipeMaps::List {
            maps: vec![first, made.clone()],
            shuffle: false,
        },
        ..plan(WipeEvery::Weekly)
    };
    let home = "http://192.168.1.4/koy.map".into();
    assert!(
        b.save_wipe(&id, list(MapChoice::Url { url: home }))
            .await
            .is_err()
    );
    let near = "Ada.map".into();
    assert!(
        b.save_wipe(&id, list(MapChoice::File { path: near }))
            .await
            .is_err()
    );
    let path = ready.to_str().unwrap().to_owned();
    b.save_wipe(&id, list(MapChoice::File { path }))
        .await
        .unwrap();

    let at = b.wipe_at(&id);
    b.service.wipe_due(at).await;
    b.line(&id, "yeniden denenecek").await;
    assert!(old.exists());
    assert!(b.backups(&id).await.is_empty());
    assert_eq!(b.wipe_at(&id), at);

    fs::write(&ready, synth::Synth::default().file()).unwrap();
    let run = Ask::RunWipe {
        server: id.clone(),
        wipe: b.view(&id).wipes[0].plan.id.clone(),
    };
    b.service.answer(run.clone()).await.unwrap();
    assert_eq!(b.work_done(&id).await, None);
    assert!(!old.exists());
    let name = "Ada.map".into();
    assert_eq!(b.view(&id).map, Some(MapChoice::File { path: name }));
    assert_eq!(b.view(&id).wipes[0].outlook.map, Some(made.clone()));

    let data = b.data(
        &id,
        &["Ada_12.map", "Ada_12.navmesh", "Ada_12_occlusion_3.dat"],
    );
    b.service.answer(run).await.unwrap();
    assert_eq!(b.work_done(&id).await, None);
    assert_eq!(fs::read_dir(data).unwrap().count(), 0);
    assert_eq!(b.view(&id).map, Some(made));
}
