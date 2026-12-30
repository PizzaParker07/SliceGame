//! Gerçek Rust sunucusuyla deneme; elle çalıştırılır. Steam'den 1,4 GB indirir, 6 GB yer ister:
//!
//! `SLICE_RUST_EV=<boş klasör> cargo test -p slice-service --test gercek_rust -- --ignored --nocapture`
//!
//! Klasör silinmez; ikinci çalıştırma inen dosyaları kullanır.

use std::{path::PathBuf, time::Duration};

use slice_proto::*;
use slice_service::{Config, Service};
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

#[tokio::test]
#[ignore = "Steam'den gerçek sunucuyu indirir"]
async fn the_real_server_installs() {
    let home = PathBuf::from(std::env::var_os("SLICE_RUST_EV").expect("SLICE_RUST_EV boş"));
    let service = Service::open(Config::new(home.clone())).unwrap();
    let mut events = service.events();
    let known = service.servers().into_iter().next().map(|s| s.id);
    let id = match known {
        Some(id) => id,
        None => {
            let server = NewServer {
                name: "Deneme".into(),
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
            let part = |s: &State| matches!(s, State::Installing { done, .. } if *done > 0.2);
            until(&mut events, &server.id, part).await;
            let cancel = Ask::CancelInstall {
                server: server.id.clone(),
            };
            service.answer(cancel).await.unwrap();
            let start = Ask::Start {
                server: server.id.clone(),
            };
            until(&mut events, &server.id, |s| {
                matches!(s, State::Failed { .. })
            })
            .await;
            service.answer(start).await.unwrap();
            let settled = |s: &State| !matches!(s, State::Installing { .. });
            let state = until(&mut events, &server.id, settled).await;
            assert_eq!(state, State::Stopped);
            server.id
        }
    };
    assert!(
        home.join("servers")
            .join(&id.0)
            .join("Bundles/Bundles")
            .is_file()
    );
}
