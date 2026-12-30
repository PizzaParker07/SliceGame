//! Gerçek Rust sunucusu ve gerçek Carbon ile deneme; elle çalıştırılır:
//!
//! `SLICE_RUST_EV=<gercek_rust'ın klasörü> cargo test -p slice-service --test gercek_carbon -- --ignored --nocapture`
//!
//! Yayım bilgisi GitHub'dan sorulur. GitHub API'sine çıkılamayan yerde `SLICE_CARBON=<adres>`
//! verilir: `<adres>/surumler`, `<adres>/yayim` ve `<adres>/` altındaki paket.

use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

use slice_proto::*;
use slice_service::{Config, Service, install::Sources};
use tokio::{sync::broadcast::Receiver, time::timeout};

const PLUGIN: &str = include_str!("carbon-ornek/SliceDeneme.cs");
const MEASURE: &str = include_str!("carbon-ornek/SliceOlcu.cs");
const BROKEN: &str = include_str!("carbon-ornek/SliceBozuk.cs");

struct Bench {
    service: Service,
    events: Receiver<Event>,
    id: ServerId,
}

impl Bench {
    async fn wait<T>(&mut self, what: &str, pick: impl Fn(Event) -> Option<T>) -> T {
        let wait = async {
            loop {
                let Ok(event) = self.events.recv().await else {
                    continue;
                };
                if let Event::Line { line, .. } = &event
                    && !line.text.contains("Navmesh")
                {
                    println!("  {}", line.text);
                }
                if let Some(found) = pick(event) {
                    return found;
                }
            }
        };
        let found = timeout(Duration::from_secs(300), wait).await;
        found.unwrap_or_else(|_| panic!("gelmedi: {what}"))
    }

    async fn ask(&self, ask: Ask) -> Reply {
        self.service.answer(ask).await.unwrap()
    }

    async fn work(&mut self, ask: Ask) {
        self.ask(ask).await;
        let done = |event| match event {
            Event::PluginWork {
                work: None, error, ..
            } => Some(error),
            _ => None,
        };
        assert_eq!(self.wait("eklenti işi", done).await, None);
    }

    async fn state(&mut self, wanted: fn(&State) -> bool) {
        let state = move |event| match event {
            Event::Server { server } if wanted(&server.state) => Some(()),
            Event::Server { server } => {
                assert!(!matches!(server.state, State::Crashed { .. }), "{server:?}");
                None
            }
            _ => None,
        };
        self.wait("durum", state).await;
    }

    async fn line(&mut self, text: &'static str) {
        let line = move |event| match event {
            Event::Line { line, .. } => line.text.contains(text).then_some(()),
            _ => None,
        };
        self.wait(text, line).await;
    }

    async fn plugin(&self) -> Plugin {
        let server = self.id.clone();
        match self.ask(Ask::Plugins { server }).await {
            Reply::Plugins { plugins, .. } => plugins.into_iter().next().unwrap(),
            other => panic!("{other:?}"),
        }
    }

    async fn multiply(&mut self, gather: f32, stack: f32, said: &'static str) {
        let server = self.id.clone();
        let change = ModuleChange {
            gather: Some(gather),
            stack: Some(stack),
        };
        self.ask(Ask::SetModules { server, change }).await;
        self.measure(said).await;
    }

    async fn measure(&mut self, said: &'static str) {
        self.ask(Ask::Console {
            server: self.id.clone(),
            line: "slice.olcu".into(),
        })
        .await;
        self.line(said).await;
    }

    async fn add(&mut self, path: &Path) {
        let ask = Ask::ReadPlugin {
            server: self.id.clone(),
            path: path.into(),
        };
        let Reply::PluginFile { sha256, .. } = self.ask(ask).await else {
            panic!();
        };
        self.work(Ask::AddPlugin {
            server: self.id.clone(),
            path: path.into(),
            sha256,
        })
        .await;
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "gerçek sunucu ister"]
async fn carbon_runs_in_the_real_game() {
    let home = PathBuf::from(std::env::var_os("SLICE_RUST_EV").expect("SLICE_RUST_EV boş"));
    let mut config = Config {
        local_only: true,
        // Mac'teki yolu Linux'ta denemek için: `SLICE_RUST_WINE=/usr/bin/wine`.
        rust_wine: std::env::var_os("SLICE_RUST_WINE").map(Into::into),
        ..Config::new(home.clone())
    };
    if let Ok(from) = std::env::var("SLICE_CARBON") {
        config.sources = Sources {
            carbon_builds: format!("{from}/surumler"),
            carbon_release: format!("{from}/yayim"),
            carbon_files: format!("{from}/"),
            ..config.sources
        };
    }
    let service = Service::open(config).unwrap();
    let old = service.servers().into_iter().next();
    let mut b = Bench {
        events: service.events(),
        service,
        id: old
            .as_ref()
            .map_or(ServerId("yok".into()), |s| s.id.clone()),
    };
    if old.is_none() {
        let server = NewServer {
            name: "Carbon".into(),
            game: Game::Rust,
            software: Software::Facepunch,
            version: None,
            port: 28435,
            slots: 5,
            memory_mb: 4096,
            invite_only: false,
            seed: Some("12345".into()),
            world_size: Some(1000),
            only_here: false,
        };
        let Reply::Created { server } = b.ask(Ask::Create { server }).await else {
            panic!();
        };
        b.id = server.id;
        b.state(|s| *s == State::Stopped).await;
    }
    let id = b.id.clone();
    let server = || id.clone();
    let framework = b.ask(Ask::Framework { server: server() }).await;
    let Reply::Framework { framework } = framework else {
        panic!();
    };
    println!("{framework:?}");
    b.work(Ask::InstallFramework {
        server: server(),
        version: framework.latest.expect("sürüm bilinmiyor"),
    })
    .await;
    let file = home.join("deneme.cs");
    fs::write(&file, PLUGIN).unwrap();
    b.add(&file).await;

    // Ayarlanmış açılır: Carbon eksik ayarları kendisi tamamlamalı.
    let measure = home.join("olcu.cs");
    fs::write(&measure, MEASURE).unwrap();
    b.add(&measure).await;
    b.ask(Ask::SetModules {
        server: server(),
        change: ModuleChange {
            gather: Some(3.0),
            stack: Some(2.0),
        },
    })
    .await;

    b.ask(Ask::Start { server: server() }).await;
    b.state(|s| matches!(s, State::Running { .. })).await;
    // Açılışın ilk satırları konsolda gösterilmez, Carbon'un kendi kaydındadır.
    let log = home
        .join("servers")
        .join(&id.0)
        .join("carbon/logs/Carbon.Core.log");
    let log = fs::read_to_string(log).unwrap();
    assert!(log.contains("SLICE merhaba"), "{log}");
    assert!(log.contains("Analytics are OFF"), "{log}");
    assert!(!log.contains("Failed module"), "{log}");
    // Windows'ta Carbon'un kancası sunucuyu ortak klasöre taşıyordu.
    let world = home.join("servers").join(&id.0).join("server/dunya");
    let mut files = fs::read_dir(&world).unwrap().flatten();
    assert!(files.any(|e| e.path().extension().is_some_and(|x| x == "map")));
    assert!(!home.join("rust/server").exists(), "dünya ortak klasörde");
    let plugin = b.plugin().await;
    assert!(
        plugin.on && plugin.settings && plugin.trouble.is_none(),
        "{plugin:?}"
    );

    // Çarpanlar: açılışta, canlı değişince, yalnız biri ve ikisi de kapanınca.
    b.measure("yigin 2000 su 2147483647 toplama 300 kafatasi 100.")
        .await;
    b.multiply(
        1.5,
        5.0,
        "yigin 5000 su 2147483647 toplama 150 kafatasi 100.",
    )
    .await;
    b.multiply(
        1.0,
        5.0,
        "yigin 5000 su 2147483647 toplama 100 kafatasi 100.",
    )
    .await;
    b.multiply(
        1.0,
        1.0,
        "yigin 1000 su 2147483647 toplama 100 kafatasi 100.",
    )
    .await;
    b.multiply(
        2.0,
        1.0,
        "yigin 1000 su 2147483647 toplama 200 kafatasi 100.",
    )
    .await;

    // Ayar canlı değişir.
    let name = "SliceDeneme.cs".to_owned();
    let ask = Ask::PluginSettings {
        server: server(),
        file: name.clone(),
    };
    let Reply::PluginSettings { text, stamp } = b.ask(ask).await else {
        panic!();
    };
    b.ask(Ask::SavePluginSettings {
        server: server(),
        file: name.clone(),
        text: text.replace("merhaba", "selam"),
        stamp,
    })
    .await;
    b.line("SLICE selam").await;

    // Bozuk sürüm hatasını söyler, düzgünü gelince hata gider.
    fs::write(&file, PLUGIN.replace("Puts(", "Yok(")).unwrap();
    b.add(&file).await;
    b.line("Failed compiling").await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let trouble = b.plugin().await.trouble.expect("hata görülmedi");
    println!("{trouble}");
    assert!(trouble.contains("Derlenemedi, 22. satır"));
    fs::write(&file, PLUGIN).unwrap();
    b.add(&file).await;
    b.line("Loaded plugin Slice Deneme").await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(b.plugin().await.trouble, None);
    b.ask(Ask::SwitchPlugin {
        server: server(),
        file: name,
        on: false,
    })
    .await;
    b.line("Unloaded plugin Slice Deneme").await;

    // Bozuk örnek: hatası listede.
    fs::write(&file, BROKEN).unwrap();
    b.add(&file).await;
    b.line("Failed compiling 'SliceBozuk").await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let trouble = b.plugin().await.trouble.expect("hata görülmedi");
    assert!(trouble.contains("Derlenemedi, 10. satır"), "{trouble}");

    b.ask(Ask::Stop { server: server() }).await;
    b.state(|s| *s == State::Stopped).await;
    b.work(Ask::RemoveFramework { server: server() }).await;
    assert!(
        !home
            .join("servers")
            .join(&id.0)
            .join("carbon/managed")
            .exists()
    );
}
