//! Gerçek Rust sunucusunun içindeki uçla deneme; elle çalıştırılır. Oyuncu gerektirmez: yanına
//! `rustagent/deneme/Govde.cs`'ten derlenen DLL konur, o da sahte oyuncu gövdesi koyar
//! (rustagent/BENIOKU.md).
//!
//! `SLICE_RUST_EV=<gercek_rust'ın klasörü> cargo test -p slice-service --test gercek_canli -- --ignored --nocapture`
//!
//! Wine ile: `SLICE_RUST_WINE=/usr/bin/wine`. Gövde kayda geçer, deneme bitince dünya silinir.

use std::{fs, path::PathBuf, time::Duration};

use slice_proto::*;
use slice_service::{Config, Service};
use tokio::time::sleep;

const ALI: &str = "76561198000000001";

fn stack(id: &str, count: u32) -> Option<Stack> {
    Some(Stack {
        id: id.into(),
        count,
    })
}

#[tokio::test]
#[ignore = "gerçek sunucuyu açar"]
async fn the_live_line_works_in_the_real_game() {
    let home = PathBuf::from(std::env::var_os("SLICE_RUST_EV").expect("SLICE_RUST_EV boş"));
    let wine: Option<PathBuf> = std::env::var_os("SLICE_RUST_WINE").map(Into::into);
    let service = Service::open(Config {
        local_only: true,
        rust_wine: wine,
        ..Config::new(home.clone())
    })
    .unwrap();
    let mut events = service.events();
    let id = service.servers()[0].id.clone();
    let folder = home.join("servers").join(&id.0);
    let _ = fs::remove_dir_all(folder.join("server/dunya"));
    // Oxide'lı sunucunun oyunu kendi klasöründedir; gövde de oradaki `HarmonyMods`'a konur.
    let own = folder.join("oxide-oyun");
    let game = if own.is_dir() { own } else { home.join("rust") };
    let order = game.join("slice-govde.txt");
    let server = || id.clone();
    let ask = |ask| service.answer(ask);
    ask(Ask::Start { server: server() }).await.unwrap();
    let state = || service.servers()[0].state.clone();
    while !matches!(state(), State::Running { .. }) {
        assert!(!matches!(state(), State::Crashed { .. }), "{:?}", state());
        sleep(Duration::from_millis(500)).await;
    }
    fs::write(&order, ALI).unwrap();
    let players = async || match ask(Ask::Players { server: server() }).await.unwrap() {
        Reply::Players { players } => players,
        other => panic!("{other:?}"),
    };
    let mut ali = None;
    for _ in 0..120 {
        ali = (players().await.into_iter()).find(|p| p.water.is_some() && p.position.is_some());
        if ali.is_some() {
            break;
        }
        sleep(Duration::from_millis(500)).await;
    }
    let ali = ali.expect("oyuncu canlı görünmedi");
    println!("{ali:?}");
    assert!(ali.food.is_some() && ali.position.is_some());

    let bag = async || {
        let ask = service.answer(Ask::Inventory {
            server: server(),
            player: ALI.into(),
        });
        let Ok(Reply::Inventory { mut items }) = ask.await else {
            panic!("çanta gelmedi");
        };
        items.sort_by_key(|item| item.slot);
        let items = items.into_iter().map(|i| (i.slot, i.id, i.count));
        items.collect::<Vec<_>>()
    };
    let at = |slot, id: &str, count| (slot, id.to_owned(), count);
    let put = |slot, item, was| {
        ask(Ask::PutItem {
            server: server(),
            player: ALI.into(),
            slot,
            item,
            was,
        })
    };
    let walk = |from, to| {
        ask(Ask::MoveItem {
            server: server(),
            player: ALI.into(),
            from,
            to,
        })
    };
    assert_eq!(bag().await, []);
    ask(Ask::Give {
        server: server(),
        player: ALI.into(),
        item: "wood".into(),
        count: 100,
    })
    .await
    .unwrap();
    sleep(Duration::from_millis(400)).await;
    assert_eq!(bag().await, [at(10, "wood", 100)], "eski yoldan verme");
    put(2, stack("rifle.ak", 1), None).await.unwrap();
    let changed = put(2, stack("rock", 1), None).await.unwrap_err();
    assert!(changed.contains("değiştirdi"), "{changed}");
    let many = put(33, stack("wood", 999_999), None).await.unwrap_err();
    assert!(many.contains("1000"), "{many}");
    walk(2, 10).await.unwrap();
    sleep(Duration::from_millis(400)).await;
    let swapped = [at(2, "wood", 100), at(10, "rifle.ak", 1)];
    assert_eq!(bag().await, swapped, "yer değiştirdiler");
    put(100, stack("hat.beenie", 1), None).await.unwrap();
    let clash = put(101, stack("metal.facemask", 1), None).await;
    assert!(clash.unwrap_err().contains("birlikte"));
    assert!(walk(2, 100).await.is_err(), "odun giyilmez");
    put(2, None, stack("wood", 100)).await.unwrap();
    sleep(Duration::from_millis(400)).await;
    let left = [at(10, "rifle.ak", 1), at(100, "hat.beenie", 1)];
    assert_eq!(bag().await, left);

    let vitals = |health, food, water| {
        ask(Ask::SetVitals {
            server: server(),
            player: ALI.into(),
            health,
            food,
            water,
        })
    };
    vitals(Some(77.0), Some(400), Some(33)).await.unwrap();
    assert!(vitals(Some(0.0), None, None).await.is_err());
    assert!(vitals(None, None, Some(251)).await.is_err());
    let mut seen = (None, None, None);
    for _ in 0..10 {
        sleep(Duration::from_millis(500)).await;
        let ali = players().await.remove(0);
        seen = (ali.health.map(f32::round), ali.food, ali.water);
        if seen.2 == Some(33) {
            break;
        }
    }
    assert_eq!(seen, (Some(77.0), Some(400), Some(33)));

    while events.try_recv().is_ok() {}
    let start = std::time::Instant::now();
    fs::write(&order, "yuru").unwrap();
    let step = loop {
        if let Ok(Event::Moves { moves, .. }) = events.recv().await
            && moves.iter().any(|step| step.at.x > 4.0)
        {
            break start.elapsed();
        }
        assert!(start.elapsed() < Duration::from_secs(10), "adım gelmedi");
    };
    // Gövde dosyaya saniyede bir bakıyor.
    println!("adım {step:?} sonra geldi");

    fs::write(&order, "uyu").unwrap();
    sleep(Duration::from_secs(2)).await;
    let asleep = vitals(Some(50.0), None, None).await.unwrap_err();
    assert!(asleep.contains("uyuyor"), "{asleep}");
    let Reply::Deeds { deeds } = ask(Ask::Deeds { server: server() }).await.unwrap() else {
        panic!();
    };
    assert_eq!(deeds.last().unwrap().note.as_deref(), Some("1 hat.beenie"));
    ask(Ask::Stop { server: server() }).await.unwrap();
    while state() != State::Stopped {
        assert!(!matches!(state(), State::Crashed { .. }), "{:?}", state());
        sleep(Duration::from_millis(200)).await;
    }
    let _ = fs::remove_dir_all(folder.join("server/dunya"));
}
