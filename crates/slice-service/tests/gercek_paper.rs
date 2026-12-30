//! Gerçek Paper ile elle çalıştırılan deneme. İnternetten indirir, geçici klasörde
//! açar, bitince kapatıp siler. `cargo test` bunu çalıştırmaz.
//!
//! Minecraft EULA'sını (https://aka.ms/MinecraftEULA) onaylayan kişi şöyle çalıştırır:
//! `SLICE_EULA_ONAY=evet cargo test -p slice-service --test gercek_paper -- --ignored --nocapture`

use std::{
    fs,
    net::{Ipv4Addr, TcpListener},
    time::Duration,
};

use slice_proto::*;
use slice_service::{Config, Service, files};
use tokio::sync::broadcast::Receiver;

/// Koşula uyan ilk habere kadar bekler, bu arada konsolu ekrana yazar.
async fn until<T>(events: &mut Receiver<Event>, mut pick: impl FnMut(&Event) -> Option<T>) -> T {
    let wait = async {
        loop {
            let event = events.recv().await.expect("haberler kesildi");
            match &event {
                Event::Line { line, .. } => println!("{:?} {}", line.kind, line.text),
                Event::Server { server } => println!("== {:?}", server.state),
                other => println!("-- {other:?}"),
            }
            if let Event::Server { server } = &event
                && let State::Crashed { reason } | State::Failed { reason } = &server.state
            {
                panic!("olmadı: {reason}");
            }
            if let Some(found) = pick(&event) {
                return found;
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(300), wait)
        .await
        .expect("beklenen haber gelmedi")
}

async fn state(events: &mut Receiver<Event>, wanted: fn(&State) -> bool) {
    until(events, |e| {
        matches!(e, Event::Server { server } if wanted(&server.state)).then_some(())
    })
    .await;
}

async fn text(events: &mut Receiver<Event>, wanted: &str) {
    until(events, |e| {
        matches!(e, Event::Line { line, .. }
            if line.kind != LineKind::Command && line.text.contains(wanted))
        .then_some(())
    })
    .await;
}

#[tokio::test]
#[ignore = "gerçek Paper indirir ve EULA onayı ister"]
async fn real_paper_starts_answers_and_stops() {
    assert_eq!(
        std::env::var("SLICE_EULA_ONAY").as_deref(),
        Ok("evet"),
        "önce Minecraft EULA'sını okuyup onaylayın: https://aka.ms/MinecraftEULA"
    );
    let home = std::env::temp_dir().join(format!("slice-gercek-{}", files::random_hex(8).unwrap()));
    fs::create_dir_all(&home).unwrap();
    println!("klasör: {}", home.display());
    let service = Service::open(Config::new(home.clone())).unwrap();
    // Sınama yarıda kalsa da oyun süreci açık bırakılmaz.
    let test = tokio::spawn(play(service.clone())).await;
    service.shutdown().await;
    let _ = fs::remove_dir_all(&home);
    test.unwrap();
}

async fn play(service: Service) {
    let mut events = service.events();
    let port = TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0))
        .and_then(|l| l.local_addr())
        .unwrap()
        .port();
    let server = NewServer {
        name: "Gerçek deneme".into(),
        game: Game::Minecraft,
        software: Software::Paper,
        version: None,
        port,
        slots: 5,
        memory_mb: 2048,
        invite_only: true,
        seed: None,
        world_size: None,
        only_here: false,
    };
    let Ok(Reply::Created { server }) = service.answer(Ask::Create { server }).await else {
        panic!("oluşturulamadı")
    };
    let id = server.id;
    state(&mut events, |s| *s == State::NeedsEula).await;
    service
        .answer(Ask::AcceptEula { server: id.clone() })
        .await
        .unwrap();
    service
        .answer(Ask::Start { server: id.clone() })
        .await
        .unwrap();
    state(&mut events, |s| matches!(s, State::Running { .. })).await;

    let tps = until(&mut events, |e| match e {
        Event::Stats { stats, .. } => stats.tps,
        _ => None,
    })
    .await;
    assert!(tps > 0.0);

    let console = |line: &str| Ask::Console {
        server: id.clone(),
        line: line.into(),
    };
    service.answer(console("list")).await.unwrap();
    text(&mut events, "players online").await;
    // Oyuncu yok; yanıtın biçimi bir zırh askısında görülür.
    service.answer(console("forceload add 0 0")).await.unwrap();
    text(&mut events, "force loaded").await;
    let summon = "summon armor_stand 0.5 100 0.5 {NoGravity:1b}";
    service.answer(console(summon)).await.unwrap();
    text(&mut events, "Summoned new").await;
    let data = "data get entity @e[type=armor_stand,limit=1] Pos";
    service.answer(console(data)).await.unwrap();
    text(&mut events, " has the following entity data: [0.5d, ").await;

    let Ok(Reply::History { lines }) = service
        .answer(Ask::History {
            server: id.clone(),
            limit: 2000,
        })
        .await
    else {
        panic!()
    };
    assert!(!lines.iter().any(|l| l.text.starts_with("TPS from")));

    service.answer(Ask::Stop { server: id }).await.unwrap();
    state(&mut events, |s| *s == State::Stopped).await;
}
