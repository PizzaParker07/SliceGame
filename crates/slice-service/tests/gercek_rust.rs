//! Gerçek Rust sunucusuyla deneme; elle çalıştırılır. Steam'den 1,4 GB indirir, 6 GB yer ister:
//!
//! `SLICE_RUST_EV=<boş klasör> cargo test -p slice-service --test gercek_rust -- --ignored --nocapture`
//!
//! Klasör silinmez; ikinci çalıştırma inen dosyaları kullanır.

use std::{path::PathBuf, time::Duration};

use slice_proto::*;
use slice_service::{Config, Service, TileRequest, TileSource};
use tokio::{sync::broadcast::Receiver, time::timeout};

async fn until(
    events: &mut Receiver<Event>,
    id: &ServerId,
    wanted: impl Fn(&State) -> bool,
) -> State {
    let wait = async {
        loop {
            match events.recv().await {
                Ok(Event::Server { server }) if server.id == *id => {
                    println!("{:?}", server.state);
                    if wanted(&server.state) {
                        return server.state;
                    }
                }
                Ok(Event::Line { line, .. }) => println!("  {:?} {}", line.kind, line.text),
                _ => {}
            }
        }
    };
    timeout(Duration::from_secs(15 * 60), wait)
        .await
        .expect("beklenen durum gelmedi")
}

fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("SLICE_RUST_EV").expect("SLICE_RUST_EV boş"))
}

fn open() -> (Service, Receiver<Event>) {
    let service = Service::open(Config {
        local_only: true,
        ..Config::new(home())
    })
    .unwrap();
    let events = service.events();
    (service, events)
}

/// Klasördeki sunucu; yoksa kurar.
async fn installed(service: &Service, events: &mut Receiver<Event>) -> ServerId {
    let settled = |s: &State| !matches!(s, State::Installing { .. });
    if let Some(server) = service.servers().into_iter().next() {
        return server.id;
    }
    let server = NewServer {
        name: "Köy \"Deneme\" +server.maxplayers 77".into(),
        game: Game::Rust,
        software: Software::Facepunch,
        version: None,
        port: 28415,
        slots: 5,
        memory_mb: 4096,
        invite_only: false,
        seed: Some("12345".into()),
        world_size: Some(1000),
    };
    let reply = service.answer(Ask::Create { server }).await.unwrap();
    let Reply::Created { server } = reply else {
        panic!("{reply:?}");
    };
    // Yarıda bırakıp sürdür.
    let part = |s: &State| {
        settled(s) || matches!(s, State::Installing { done, .. } if (0.2..0.9).contains(done))
    };
    let state = until(events, &server.id, part).await;
    if settled(&state) {
        // Dosyalar zaten vardı.
        assert_eq!(state, State::Stopped);
        return server.id;
    }
    let cancel = Ask::CancelInstall {
        server: server.id.clone(),
    };
    service.answer(cancel).await.unwrap();
    until(events, &server.id, |s| matches!(s, State::Failed { .. })).await;
    let start = Ask::Start {
        server: server.id.clone(),
    };
    service.answer(start).await.unwrap();
    assert_eq!(until(events, &server.id, settled).await, State::Stopped);
    server.id
}

async fn start(service: &Service, events: &mut Receiver<Event>, id: &ServerId) {
    let start = Ask::Start { server: id.clone() };
    service.answer(start).await.unwrap();
    let state = until(events, id, |s| !matches!(s, State::Starting { .. })).await;
    assert!(matches!(state, State::Running { .. }), "{state:?}");
}

async fn stop(service: &Service, events: &mut Receiver<Event>, id: &ServerId) {
    let asked = std::time::Instant::now();
    let stop = Ask::Stop { server: id.clone() };
    service.answer(stop).await.unwrap();
    let state = until(events, id, |s| !matches!(s, State::Stopping)).await;
    assert_eq!(state, State::Stopped);
    println!("{:?} içinde kapandı", asked.elapsed());
}

/// Kare hızı, sürüm, sohbet ve yasaklar.
async fn talk(service: &Service, events: &mut Receiver<Event>, id: &ServerId) {
    const ALI: &str = "76561198000000001";
    let say = Ask::Console {
        server: id.clone(),
        line: "say Merhaba dünya".into(),
    };
    service.answer(say).await.unwrap();
    let (mut fps, mut said) = (None, None);
    while fps.is_none() || said.is_none() {
        let event = timeout(Duration::from_secs(30), events.recv()).await;
        match event.expect("kare hızı ya da sohbet gelmedi") {
            Ok(Event::Stats { stats, .. }) => {
                println!("{stats:?}");
                fps = stats.fps;
            }
            Ok(Event::Line { line, .. }) if line.kind == LineKind::Chat => said = Some(line),
            _ => {}
        }
    }
    assert_eq!(said.unwrap().text, "Merhaba dünya");
    println!("{}", service.servers()[0].version);
    let bans = || async {
        let ask = Ask::Bans { server: id.clone() };
        match service.answer(ask).await.unwrap() {
            Reply::Bans { bans } => bans,
            other => panic!("{other:?}"),
        }
    };
    let ban = Ask::Ban {
        server: id.clone(),
        player: ALI.into(),
        reason: Some("kötü \"söz\"".into()),
    };
    service.answer(ban.clone()).await.unwrap();
    println!("{:?}", bans().await);
    assert_eq!(bans().await[0].reason.as_deref(), Some("kötü 'söz'"));
    println!("{:?}", service.answer(ban).await.unwrap_err());
    let kick = Ask::Kick {
        server: id.clone(),
        player: ALI.into(),
        reason: None,
    };
    println!("{:?}", service.answer(kick).await.unwrap_err());
    let unban = Ask::Unban {
        server: id.clone(),
        player: ALI.into(),
    };
    service.answer(unban).await.unwrap();
    assert!(bans().await.is_empty());
}

/// Kayıt dosyasının son yazıldığı an.
fn saved(id: &ServerId) -> Option<std::time::SystemTime> {
    let folder = home().join("servers").join(&id.0).join("server/dunya");
    let files = std::fs::read_dir(folder).ok()?.flatten();
    files
        .filter(|entry| entry.path().extension().is_some_and(|e| e == "sav"))
        .filter_map(|entry| entry.metadata().ok()?.modified().ok())
        .max()
}

#[test]
#[ignore = "Steam'den gerçek sunucuyu indirir ve açar"]
fn the_real_server_installs_opens_and_survives_a_crash_of_the_service() {
    let runtime = || tokio::runtime::Runtime::new().unwrap();
    // İlk servis: açar, kapatır, yeniden açar ve çöker.
    let first = runtime();
    let id = first.block_on(async {
        let (service, mut events) = open();
        let id = installed(&service, &mut events).await;
        start(&service, &mut events, &id).await;
        talk(&service, &mut events, &id).await;
        stop(&service, &mut events, &id).await;
        assert!(saved(&id).is_some(), "dünya kaydedilmedi");
        // Oyunun yazdığı gerçek harita çizilir.
        let ask = Ask::Map {
            server: id.clone(),
            world: World::Overworld,
        };
        let Ok(Reply::Map { map }) = service.answer(ask).await else {
            panic!("harita yok");
        };
        println!("{map:?}");
        let png = service.maps().tile(&TileRequest {
            server: id.clone(),
            folder: home().join("servers").join(&id.0),
            world: World::Overworld,
            zoom: map.max_zoom,
            x: 0,
            z: 0,
        });
        let ask = Ask::Places {
            server: id.clone(),
            world: World::Overworld,
            area: [-3000, -3000, 3000, 3000],
        };
        let Ok(Reply::Places { places }) = service.answer(ask).await else {
            panic!("yerler yok");
        };
        println!("{} yer, ilki {:?}", places.len(), places.first());
        assert!(!places.is_empty());
        let no_build = service.maps().no_build(&TileRequest {
            server: id.clone(),
            folder: home().join("servers").join(&id.0),
            world: World::Overworld,
            zoom: 3,
            x: 0,
            z: -1,
        });
        std::fs::write(home().join("yasak.png"), no_build.expect("yasak yok")).unwrap();
        std::fs::write(home().join("karo.png"), png.expect("karo çizilmedi")).unwrap();
        start(&service, &mut events, &id).await;
        id
    });
    first.shutdown_background();
    let before = saved(&id);
    // İkinci servis: arkada kalanı tanır, kaydettirip kapatır.
    runtime().block_on(async {
        let (service, mut events) = open();
        let server = service.servers().remove(0);
        println!("{:?}", server.state);
        assert!(matches!(server.state, State::Crashed { .. }));
        stop(&service, &mut events, &id).await;
        assert!(saved(&id) > before, "arkada kalan dünya kaydedilmedi");
    });
}
