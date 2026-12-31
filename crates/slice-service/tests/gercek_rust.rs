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
    mut wanted: impl FnMut(&State) -> bool,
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
        // Mac'teki yolu Linux'ta denemek için: `SLICE_RUST_WINE=/usr/bin/wine`.
        rust_wine: std::env::var_os("SLICE_RUST_WINE").map(Into::into),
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
        only_here: false,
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
    let ended = |s: &State| matches!(s, State::Stopped | State::Crashed { .. });
    let state = until(events, id, ended).await;
    assert_eq!(state, State::Stopped);
    println!("{:?} içinde kapandı", asked.elapsed());
}

/// Kare hızı, sürüm, sohbet ve yasaklar.
async fn talk(service: &Service, events: &mut Receiver<Event>, id: &ServerId) {
    // Ağ izin vermiyorsa `Some(false)`: hata değil, ama bir dakikada mutlaka belli olmalı.
    let end = std::time::Instant::now() + Duration::from_secs(70);
    let steam = loop {
        let server = service.servers().into_iter().find(|s| s.id == *id);
        match server.unwrap().steam {
            Some(steam) => break steam,
            None => assert!(std::time::Instant::now() < end, "Steam durumu belli olmadı"),
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    };
    println!("Steam'e bağlı: {steam}");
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
    let ask = Ask::Deeds { server: id.clone() };
    let Ok(Reply::Deeds { deeds }) = service.answer(ask).await else {
        panic!("işlemler yok");
    };
    let last = deeds[deeds.len() - 2..].iter().map(|deed| deed.kind);
    assert!(last.eq([DeedKind::Ban, DeedKind::Unban]), "{deeds:?}");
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
        // Hangi karede olduğu haritaya bağlı.
        let tiles = (-4..4).flat_map(|x| (-4..4).map(move |z| (x, z)));
        let no_build = tiles.into_iter().find_map(|(x, z)| {
            service.maps().no_build(&TileRequest {
                server: id.clone(),
                folder: home().join("servers").join(&id.0),
                world: World::Overworld,
                zoom: 3,
                x,
                z,
            })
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

/// Önce ilk denemeyi çalıştırın. Ortak dosyalar eskiyse (SteamCMD: `-beta last-month`) gerçek
/// güncelleme de denenir.
#[test]
#[ignore = "gerçek sunucuyu açar"]
fn the_real_world_survives_a_backup_a_restore_and_an_update() {
    const CUPBOARD: &str = "entity.find_entity cupboard.tool.deployed";
    async fn cupboards(service: &Service, id: &ServerId) -> usize {
        let ask = |line: &str| Ask::Console {
            server: id.clone(),
            line: line.into(),
        };
        service.answer(ask("say sayim")).await.unwrap();
        service.answer(ask(CUPBOARD)).await.unwrap();
        tokio::time::sleep(Duration::from_secs(3)).await;
        let ask = Ask::History {
            server: id.clone(),
            limit: 2000,
        };
        let Ok(Reply::History { lines }) = service.answer(ask).await else {
            panic!("geçmiş yok");
        };
        let from = lines
            .iter()
            .rposition(|line| line.text == CUPBOARD)
            .unwrap();
        let rows = lines[from..].iter();
        rows.filter(|line| line.text.starts_with("sv ")).count()
    }
    async fn done(events: &mut Receiver<Event>) {
        let wait = async {
            loop {
                match events.recv().await {
                    Ok(Event::BackupWork {
                        work: Some(work), ..
                    }) => println!("{work:?}"),
                    Ok(Event::BackupWork { error, .. }) => return assert_eq!(error, None),
                    _ => {}
                }
            }
        };
        timeout(Duration::from_secs(300), wait).await.unwrap();
    }
    async fn latest(service: &Service, id: &ServerId) -> String {
        let ask = Ask::Backups { server: id.clone() };
        let Ok(Reply::Backups { backups, .. }) = service.answer(ask).await else {
            panic!("yedekler yok");
        };
        println!("{:?}", backups.last());
        backups.last().unwrap().id.clone()
    }
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let (service, mut events) = open();
        let id = service.servers()[0].id.clone();
        start(&service, &mut events, &id).await;
        println!("{}", service.servers()[0].version);
        let before = cupboards(&service, &id).await;
        let spawn = Ask::Console {
            server: id.clone(),
            line: "entity.spawn cupboard.tool.deployed 10,60,10".into(),
        };
        service.answer(spawn.clone()).await.unwrap();
        assert_eq!(cupboards(&service, &id).await, before + 1);
        let back_up = Ask::BackUp { server: id.clone() };
        service.answer(back_up).await.unwrap();
        done(&mut events).await;
        let backup = latest(&service, &id).await;
        let asked = std::time::Instant::now();
        let ask = Ask::Things { server: id.clone() };
        let Ok(Reply::Things { things }) = service.answer(ask).await else {
            panic!("araçlar gelmedi");
        };
        let mut kinds: Vec<_> = things.iter().map(|thing| thing.kind.as_str()).collect();
        kinds.sort();
        println!("{} şey, {:?}: {kinds:?}", things.len(), asked.elapsed());
        let cupboard = things
            .iter()
            .rfind(|t| t.kind == "cupboard.tool.deployed")
            .unwrap();
        assert_eq!((cupboard.x, cupboard.z), (10.0, -10.0));
        // Yedekten sonrası geri dönüşte kaybolmalı.
        service.answer(spawn).await.unwrap();
        assert_eq!(cupboards(&service, &id).await, before + 2);
        stop(&service, &mut events, &id).await;
        let restore = Ask::Restore {
            server: id.clone(),
            backup,
        };
        service.answer(restore).await.unwrap();
        done(&mut events).await;
        start(&service, &mut events, &id).await;
        assert_eq!(cupboards(&service, &id).await, before + 1);
        stop(&service, &mut events, &id).await;

        let update = Ask::Update {
            server: id.clone(),
            version: None,
        };
        service.answer(update).await.unwrap();
        done(&mut events).await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        if matches!(service.servers()[0].state, State::Installing { .. }) {
            let settled = |s: &State| !matches!(s, State::Installing { .. });
            assert_eq!(until(&mut events, &id, settled).await, State::Stopped);
        }
        start(&service, &mut events, &id).await;
        println!("{}", service.servers()[0].version);
        println!(
            "güncellemeden sonra dolap: {}",
            cupboards(&service, &id).await
        );
        println!("{}", service.servers()[0].version);
        stop(&service, &mut events, &id).await;
    });
}

/// Veritabanındaki satır sayısı; dosya yoksa `None`.
fn rows(data: &std::path::Path, file: &str, table: &str) -> Option<i64> {
    let database = rusqlite::Connection::open_with_flags(
        data.join(file),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE,
    );
    let count = |row: &rusqlite::Row<'_>| row.get(0);
    let ask = format!("SELECT count(*) FROM {table}");
    database.ok()?.query_row(&ask, [], count).ok()
}

#[test]
#[ignore = "gerçek sunucuyu açar"]
fn the_real_server_is_wiped_while_open() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let (service, mut events) = open();
        let id = service.servers()[0].id.clone();
        let data = home().join("servers").join(&id.0).join("server/dunya");
        // Oyuncu yok; oynamış gibi satır konur.
        let put = |file: &str, sql: &str| {
            let database = rusqlite::Connection::open(data.join(file)).unwrap();
            database.execute_batch(sql).unwrap();
        };
        let one = "INSERT OR REPLACE INTO data VALUES";
        put(
            "player.blueprints.20.db",
            &format!("{one}('76561198000000001', x'0801', 1)"),
        );
        put(
            "player.deaths.20.db",
            &format!("{one}('76561198000000001', 1, 2, x'0801')"),
        );
        put(
            "player.identities.20.db",
            &format!("{one}(76561198000000001, 'Ali')"),
        );
        start(&service, &mut events, &id).await;
        let old = service.servers()[0].seed.clone();
        let asked = std::time::Instant::now();
        let wipe = Ask::Wipe {
            server: id.clone(),
            blueprints: false,
            seed: Some("4242".into()),
            world_size: None,
        };
        service.answer(wipe).await.unwrap();
        let mut closed = false;
        let running = until(&mut events, &id, |s| {
            closed |= matches!(s, State::Stopped);
            closed && matches!(s, State::Running { .. } | State::Crashed { .. })
        });
        assert!(matches!(running.await, State::Running { .. }));
        println!(
            "{old:?} → {:?}, {:?}",
            service.servers()[0].seed,
            asked.elapsed()
        );
        stop(&service, &mut events, &id).await;
        let names = std::fs::read_dir(&data).unwrap().flatten();
        let maps: Vec<_> = names
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|name| name.starts_with("proceduralmap"))
            .collect();
        println!("{maps:?}");
        assert!(maps.iter().all(|name| name.contains(".4242.")));
        assert_eq!(rows(&data, "player.blueprints.20.db", "data"), Some(1));
        assert_eq!(rows(&data, "player.identities.20.db", "data"), Some(1));
        assert_eq!(rows(&data, "player.deaths.20.db", "data"), Some(0));
    });
}

#[test]
#[ignore = "gerçek sunucuyu açar, beş dakika sürer"]
fn the_real_server_wipes_itself_on_time() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let (service, mut events) = open();
        let id = service.servers()[0].id.clone();
        start(&service, &mut events, &id).await;
        let at = jiff::Zoned::now() + jiff::SignedDuration::from_secs(150);
        let plan = WipePlan {
            id: String::new(),
            name: "Deneme".into(),
            about: String::new(),
            on: true,
            when: WipeWhen {
                every: WipeEvery::Weekly,
                day: at.weekday().to_monday_one_offset() as u8,
                hour: at.hour() as u8,
                minute: at.minute() as u8,
                date: None,
            },
            parts: WipeParts {
                world: true,
                blueprints_every: Some(1),
                ..WipeParts::default()
            },
            maps: WipeMaps::List {
                maps: vec![MapChoice::Made {
                    seed: Some(777),
                    size: 1000,
                }],
                shuffle: false,
            },
            extra: Vec::new(),
            warn: vec![1],
            message: String::new(),
        };
        let ask = Ask::SaveWipe {
            server: id.clone(),
            plan,
        };
        service.answer(ask).await.unwrap();
        let first = || service.servers()[0].wipes[0].clone();
        let planned = first().outlook.next_ms[0];
        let timer = Ask::Console {
            server: id.clone(),
            line: "wipetimer.wipeunixtimestampoverride".into(),
        };
        service.answer(timer).await.unwrap();
        println!("{at} → {planned}");
        tokio::spawn(service.clone().keep_wipes());
        let mut closed = None;
        let running = until(&mut events, &id, |s| {
            if matches!(s, State::Stopping) {
                closed = Some(slice_service::files::now_ms());
            }
            closed.is_some() && matches!(s, State::Running { .. } | State::Crashed { .. })
        });
        assert!(matches!(running.await, State::Running { .. }));
        let late = closed.unwrap() - planned;
        println!("{late} ms sonra kapandı");
        assert!(late < 60_000);
        let server = service.servers().remove(0);
        assert_eq!(server.seed.as_deref(), Some("777"));
        assert!(first().outlook.next_ms[0] > planned);
        let end = Ask::DeleteWipe {
            server: id.clone(),
            wipe: first().plan.id,
        };
        service.answer(end).await.unwrap();
        stop(&service, &mut events, &id).await;
    });
}

#[test]
#[ignore = "gerçek sunucuyu açar"]
fn the_real_server_keeps_its_settings() {
    async fn read(service: &Service, id: &ServerId) -> RustSettings {
        let ask = Ask::RustSettings { server: id.clone() };
        match service.answer(ask).await.unwrap() {
            Reply::RustSettings { settings, .. } => settings,
            other => panic!("{other:?}"),
        }
    }
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let (service, mut events) = open();
        let id = service.servers()[0].id.clone();
        let wanted = RustSettings {
            only_here: Some(true),
            description: Some("Birinci satır\nikinci 'tırnak' +server.maxplayers 77".into()),
            header_image: Some("https://ornek.com/a.png?b=1&c=%20d".into()),
            website: Some("https://ornek.com".into()),
            pve: Some(true),
            day_minutes: Some(45),
            time_passes: Some(false),
            decay: Some(0.5),
            upkeep: Some(false),
            radiation: Some(false),
            events: Some(false),
            idle_kick_minutes: Some(0),
            max_team: Some(3),
            logo_image: Some("https://ornek.com/logo.png".into()),
            save_seconds: Some(300),
            rust_plus: Some(false),
            rust_plus_port: Some(28_100),
        };
        start(&service, &mut events, &id).await;
        println!("oyunun varsayılanları: {:?}", read(&service, &id).await);
        let set = Ask::SetRust {
            server: id.clone(),
            change: wanted.clone(),
        };
        service.answer(set).await.unwrap();
        assert_eq!(read(&service, &id).await, wanted, "açıkken");
        stop(&service, &mut events, &id).await;
        start(&service, &mut events, &id).await;
        tokio::time::sleep(Duration::from_secs(3)).await;
        assert_eq!(read(&service, &id).await, wanted, "yeniden açılınca");
        stop(&service, &mut events, &id).await;
    });
}

#[test]
#[ignore = "gerçek sunucuyu açar"]
fn the_real_server_knows_its_staff() {
    const ALI: &str = "76561198000000001";
    const CAN: &str = "76561198000000002";
    async fn staff(service: &Service, id: &ServerId) -> Vec<(String, Option<String>, Role)> {
        let ask = Ask::Staff { server: id.clone() };
        let Ok(Reply::Staff { staff }) = service.answer(ask).await else {
            panic!("liste gelmedi");
        };
        staff
            .into_iter()
            .map(|s| (s.player, s.name, s.role))
            .collect()
    }
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let (service, mut events) = open();
        let id = service.servers()[0].id.clone();
        let set = |player: &str, name: Option<&str>, role| Ask::SetStaff {
            server: id.clone(),
            player: player.into(),
            name: name.map(Into::into),
            role,
        };
        let one = |id: &str, name: &str, role| (id.to_owned(), Some(name.to_owned()), role);
        // Kapalıyken yazdığımızı oyun açılınca tanımalı.
        service
            .answer(set(ALI, Some("Ali \"Veli\" ğ"), Some(Role::Owner)))
            .await
            .unwrap();
        start(&service, &mut events, &id).await;
        let ali = one(ALI, "Ali 'Veli' ğ", Role::Owner);
        assert_eq!(staff(&service, &id).await, std::slice::from_ref(&ali));
        for role in [Role::Moderator, Role::Owner] {
            service
                .answer(set(CAN, Some("Can"), Some(role)))
                .await
                .unwrap();
            let mut now = staff(&service, &id).await;
            now.sort_by(|a, b| a.0.cmp(&b.0));
            assert_eq!(now, [ali.clone(), one(CAN, "Can", role)]);
        }
        stop(&service, &mut events, &id).await;
        assert_eq!(staff(&service, &id).await.len(), 2);
        service.answer(set(CAN, None, None)).await.unwrap();
        start(&service, &mut events, &id).await;
        assert_eq!(staff(&service, &id).await, [ali]);
        service.answer(set(ALI, None, None)).await.unwrap();
        assert!(staff(&service, &id).await.is_empty());
        stop(&service, &mut events, &id).await;
    });
}

#[test]
#[ignore = "gerçek sunucuyu açar"]
fn the_real_server_restarts_as_planned() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let (service, mut events) = open();
        let id = service.servers()[0].id.clone();
        start(&service, &mut events, &id).await;
        let soon = Ask::RestartIn {
            server: id.clone(),
            minutes: 1,
        };
        service.answer(soon).await.unwrap();
        tokio::spawn(service.clone().keep_restarts());
        let before = saved(&id);
        until(&mut events, &id, |s| *s == State::Stopping).await;
        until(&mut events, &id, |s| *s == State::Stopped).await;
        assert!(saved(&id) > before, "dünya kaydedilmeden kapandı");
        until(&mut events, &id, |s| matches!(s, State::Running { .. })).await;
        stop(&service, &mut events, &id).await;
    });
}

/// Arayüz kapalıymış gibi: haber dinlenmeden ölçülmeli. İki buçuk dakika sürer.
#[test]
#[ignore = "gerçek sunucuyu açar"]
fn the_real_server_is_measured_and_warns() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let (service, mut events) = open();
        let id = service.servers()[0].id.clone();
        let set = |memory_above_mb| Ask::SetAlarms {
            server: id.clone(),
            alarms: Alarms {
                memory_above_mb,
                speed_below: Some(1000.0),
                after_seconds: 5,
            },
        };
        start(&service, &mut events, &id).await;
        service.answer(set(Some(500))).await.unwrap();
        drop(events);
        tokio::time::sleep(Duration::from_secs(130)).await;
        let past = Ask::StatsPast {
            server: id.clone(),
            hours: 1,
        };
        let Ok(Reply::StatsPast { points }) = service.answer(past).await else {
            panic!("geçmiş yok");
        };
        println!("{points:#?}");
        let mut events = service.events();
        let on = |event: &Event| matches!(event, Event::Alarm { on: true, .. });
        let alarms = service
            .snapshot()
            .into_iter()
            .filter(on)
            .collect::<Vec<_>>();
        println!("{alarms:?}");
        assert_eq!(alarms.len(), 2);
        assert!(points.len() >= 2 && points.last().unwrap().fps.is_some());

        service.answer(set(None)).await.unwrap();
        let ended = async {
            loop {
                if let Ok(Event::Alarm {
                    on: false, kind, ..
                }) = events.recv().await
                {
                    return kind;
                }
            }
        };
        let ended = tokio::time::timeout(Duration::from_secs(10), ended).await;
        assert_eq!(ended, Ok(AlarmKind::Memory));
        stop(&service, &mut events, &id).await;
    });
}
