use std::{fs, net::Ipv4Addr};

use slice_service::{
    Config, Service, api, files,
    replace::{self, Refusal},
    straight,
};

#[tokio::main]
async fn main() {
    if let Err(refusal) = run().await {
        eprintln!("slice-service: {refusal}");
        std::process::exit(refusal.code());
    }
}

/// `--replace`: çalışan eski sürümün yerine geç. `--stop-servers`: gerekirse sunucularını kapat.
fn wish() -> Result<Option<bool>, Refusal> {
    let (mut replace, mut stop) = (false, false);
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--replace" => replace = true,
            "--stop-servers" => stop = true,
            _ => return Err(format!("Bilinmeyen seçenek: {arg}").into()),
        }
    }
    Ok(replace.then_some(stop))
}

async fn run() -> Result<(), Refusal> {
    let replace = wish()?;
    let home = files::home()?;
    fs::create_dir_all(&home).map_err(|e| format!("{} açılamadı: {e}", home.display()))?;
    let home = straight::path(&home);
    // İki servis aynı sunucuları yönetmesin.
    let _lock = replace::lock(&home, replace).await?;

    let token = files::token(&home)?;
    let service = Service::open(Config::new(home.clone()))?;
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .map_err(|e| format!("Port açılamadı: {e}"))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let about = serde_json::json!({
        "port": port,
        "version": env!("CARGO_PKG_VERSION"),
        "protocol": slice_proto::PROTOCOL,
        "pid": std::process::id(),
    });
    let about_path = home.join("service.json");
    files::write_atomic(&about_path, about.to_string().as_bytes())?;
    println!("slice-service 127.0.0.1:{port} · {}", home.display());

    tokio::spawn(service.clone().keep_maps_fresh());
    tokio::spawn(service.clone().keep_backups());
    tokio::spawn(service.clone().watch_rust());
    tokio::spawn(service.clone().keep_wipes());
    tokio::spawn(service.clone().keep_restarts());
    tokio::spawn(service.clone().keep_gates());
    let router = api::router(service.clone(), token, service.maps());
    let result = tokio::select! {
        result = async { axum::serve(listener, router).await } => {
            result.map_err(|e| format!("Bağlantılar dinlenemiyor: {e}").into())
        }
        () = asked_to_quit() => Ok(()),
        () = service.retired() => Ok(()),
    };
    let _ = fs::remove_file(about_path);
    println!("Sunucular kapatılıyor.");
    service.shutdown().await;
    result
}

#[cfg(unix)]
async fn asked_to_quit() {
    use tokio::signal::unix::{SignalKind, signal};
    match signal(SignalKind::terminate()) {
        Ok(mut terminate) => {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = terminate.recv() => {}
            }
        }
        Err(_) => {
            let _ = tokio::signal::ctrl_c().await;
        }
    }
}

#[cfg(windows)]
async fn asked_to_quit() {
    use tokio::signal::windows::{ctrl_break, ctrl_close, ctrl_shutdown};
    let (Ok(mut stop), Ok(mut close), Ok(mut shutdown)) =
        (ctrl_break(), ctrl_close(), ctrl_shutdown())
    else {
        let _ = tokio::signal::ctrl_c().await;
        return;
    };
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = stop.recv() => {}
        _ = close.recv() => {}
        _ = shutdown.recv() => {}
    }
}
