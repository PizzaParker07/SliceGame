//! Rust oyununun sunucusu: sahte SteamCMD ve sahte sunucuyla (`examples/fake_rust.rs`).
#![cfg(not(target_os = "macos"))] // Rust sunucusu Mac'te yok.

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
use slice_service::{Config, Service, files, install::Sources};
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

async fn sources() -> Sources {
    let archive = Bytes::from(archive());
    let router = Router::new().fallback(move |request: Request| {
        let path = request.uri().path();
        let known = path == "/steamcmd.zip" || path == "/steamcmd_linux.tar.gz";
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
        stop_after: Duration::from_secs(5),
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
        Ask::BackUp { server: id.clone() },
        Ask::Plugins { server: id.clone() },
        Ask::AcceptEula { server: id.clone() },
    ] {
        assert!(b.service.answer(ask.clone()).await.is_err(), "{ask:?}");
    }
}
