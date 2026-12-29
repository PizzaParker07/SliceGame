//! `ws://127.0.0.1:<port>/v1` ve harita karosu yolu.

use std::{path::PathBuf, sync::Arc, time::Duration};

use axum::{
    Router,
    extract::{
        Path, Request, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderMap, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::get,
};
use slice_proto::{Ask, PROTOCOL, Reply, ServerId, ToClient, ToService, World};
use tokio::sync::{Semaphore, broadcast::error::RecvError, mpsc};

use crate::Service;

pub struct TileRequest {
    pub server: ServerId,
    /// Sunucunun kendi klasörü; dünya dosyaları bunun altındadır.
    pub folder: PathBuf,
    pub world: World,
    pub zoom: u8,
    pub x: i32,
    pub z: i32,
}

/// Harita karosu çizen parça.
pub trait TileSource: Send + Sync + 'static {
    /// 512×512 PNG; karo yoksa `None`. Engelleyen işlere ayrılmış iş parçacığında çağrılır.
    fn tile(&self, request: &TileRequest) -> Option<Vec<u8>>;
}

struct Api {
    service: Service,
    token: String,
    tiles: Arc<dyn TileSource>,
    /// Uzak zoom uzun sürebilir ve zaten tek tek çizilir; yakın karoların yerini tutmasın.
    near: Arc<Semaphore>,
    far: Arc<Semaphore>,
}

impl Api {
    fn trusts(&self, headers: &HeaderMap) -> bool {
        let sent = headers.get(header::AUTHORIZATION);
        let sent = sent.and_then(|h| h.to_str().ok()?.strip_prefix("Bearer "));
        sent.is_some_and(|token| same(token.trim(), &self.token))
    }
}

pub fn router(service: Service, token: String, tiles: Arc<dyn TileSource>) -> Router {
    let api = Arc::new(Api {
        service,
        token,
        tiles,
        near: Arc::new(Semaphore::new(3)),
        far: Arc::new(Semaphore::new(1)),
    });
    Router::new()
        .route("/v1", get(connect))
        .route(
            "/v1/servers/{server}/worlds/{world}/tiles/{zoom}/{x}/{file}",
            get(tile),
        )
        .route("/v1/servers/{server}/backups/{file}", get(backup_picture))
        .route(
            "/v1/servers/{server}/harms/{harm}/{file}",
            get(harm_picture),
        )
        .route("/v1/plugins/{file}", get(plugin_icon))
        .route("/v1/items/{file}", get(item_icon))
        .with_state(api)
        .layer(middleware::from_fn(refuse_browsers))
}

/// Web sayfaları yerel servise ulaşamasın. `Origin` yalın resim isteğinde gelmez,
/// o yüzden tarayıcıların her istekte yolladığı `Sec-Fetch-*` ve sahte ana makine
/// adı (DNS rebinding) da reddedilir.
async fn refuse_browsers(request: Request, next: Next) -> Response {
    if allowed(request.headers()) {
        next.run(request).await
    } else {
        StatusCode::FORBIDDEN.into_response()
    }
}

fn allowed(headers: &HeaderMap) -> bool {
    let host = headers.get(header::HOST).and_then(|h| h.to_str().ok());
    let host = host.map(|h| h.rsplit_once(':').map_or(h, |(name, _)| name));
    matches!(host, Some("127.0.0.1" | "localhost"))
        && !headers.contains_key(header::ORIGIN)
        && !headers.contains_key("sec-fetch-site")
        && !headers.contains_key("sec-fetch-mode")
}

async fn connect(State(api): State<Arc<Api>>, upgrade: WebSocketUpgrade) -> Response {
    upgrade
        .max_message_size(64 * 1024)
        .on_upgrade(move |socket| talk(api, socket))
}

async fn talk(api: Arc<Api>, mut socket: WebSocket) {
    let first = tokio::time::timeout(Duration::from_secs(5), socket.recv()).await;
    let Ok(Some(Ok(Message::Text(text)))) = first else {
        return;
    };
    let hello = serde_json::from_str::<ToService>(&text);
    let refusal = match &hello {
        Ok(ToService {
            ask: Ask::Hello { protocol, token },
            ..
        }) => {
            if !same(token.trim(), &api.token) {
                Some("Anahtar yanlış.".to_owned())
            } else if *protocol != PROTOCOL {
                Some(format!(
                    "Uygulama ile servisin sürümü uyuşmuyor ({protocol} ve {PROTOCOL})."
                ))
            } else {
                None
            }
        }
        _ => Some("İlk ileti Hello olmalı.".into()),
    };
    let id = hello.map_or(0, |h| h.id);
    if let Some(message) = refusal {
        let _ = send(&mut socket, &ToClient::Failed { id, message }).await;
        let _ = socket.send(Message::Close(None)).await;
        return;
    }
    // Yanıttan önce abone ol ki arada haber kaçmasın.
    let mut events = api.service.events();
    let done = ToClient::Reply {
        id,
        reply: Reply::Done,
    };
    if !send(&mut socket, &done).await {
        return;
    }
    let (answers, mut answered) = mpsc::channel::<ToClient>(64);
    loop {
        tokio::select! {
            message = socket.recv() => match message {
                Some(Ok(Message::Text(text))) => match serde_json::from_str::<ToService>(&text) {
                    // Yavaş istekler ötekileri bekletmesin.
                    Ok(ask @ ToService {
                        ask:
                            Ask::Inventory { .. }
                            | Ask::Map { .. }
                            | Ask::Delete { .. }
                            | Ask::Allow { .. }
                            | Ask::Harms { .. }
                            | Ask::GameSettings { .. }
                            | Ask::Explore { .. }
                            | Ask::StopExplore { .. }
                            | Ask::Places { .. }
                            | Ask::SetGame { .. }
                            | Ask::Versions { .. }
                            | Ask::Plugins { .. }
                            | Ask::FindPlugins { .. }
                            | Ask::PluginOffer { .. }
                            | Ask::SwitchPlugin { .. },
                        ..
                    }) => {
                        let (service, answers) = (api.service.clone(), answers.clone());
                        tokio::spawn(async move {
                            let _ = answers.send(answer(&service, ask).await).await;
                        });
                    }
                    Ok(ask) => {
                        let reply = answer(&api.service, ask).await;
                        if !send(&mut socket, &reply).await {
                            return;
                        }
                    }
                    Err(_) => {
                        let id = serde_json::from_str::<serde_json::Value>(&text)
                            .ok()
                            .and_then(|v| v.get("id")?.as_u64())
                            .unwrap_or(0);
                        let message = "İstek anlaşılamadı.".into();
                        if !send(&mut socket, &ToClient::Failed { id, message }).await {
                            return;
                        }
                    }
                },
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                _ => return,
            },
            Some(reply) = answered.recv() => if !send(&mut socket, &reply).await {
                return;
            },
            event = events.recv() => {
                let news = match event {
                    Ok(event) => vec![event],
                    // Arayüz yetişemedi: kaçan satırlar gitti, durumu baştan anlat.
                    Err(RecvError::Lagged(_)) => api.service.snapshot(),
                    Err(RecvError::Closed) => return,
                };
                for event in news {
                    if !send(&mut socket, &ToClient::Event { event }).await {
                        return;
                    }
                }
            }
        }
    }
}

async fn answer(service: &Service, ask: ToService) -> ToClient {
    let id = ask.id;
    match service.answer(ask.ask).await {
        Ok(reply) => ToClient::Reply { id, reply },
        Err(message) => ToClient::Failed { id, message },
    }
}

/// Bağlantı koptuysa ya da karşı taraf uzun süre okumuyorsa `false`.
async fn send(socket: &mut WebSocket, message: &ToClient) -> bool {
    let Ok(text) = serde_json::to_string(message) else {
        return false;
    };
    let sending = socket.send(Message::Text(text.into()));
    matches!(
        tokio::time::timeout(Duration::from_secs(20), sending).await,
        Ok(Ok(()))
    )
}

/// Süresi, ilk farkın yerini ele vermeyen karşılaştırma.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

fn picture(png: Option<Vec<u8>>) -> Response {
    match png {
        Some(png) => ([(header::CONTENT_TYPE, "image/png")], png).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn item_icon(
    State(api): State<Arc<Api>>,
    headers: HeaderMap,
    Path(file): Path<String>,
) -> Response {
    if !api.trusts(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let Some(name) = file.strip_suffix(".png") else {
        return StatusCode::NOT_FOUND.into_response();
    };
    picture(api.service.items().icon(name).await)
}

async fn harm_picture(
    State(api): State<Arc<Api>>,
    headers: HeaderMap,
    Path((server, harm, file)): Path<(String, String, String)>,
) -> Response {
    if !api.trusts(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let (Some(server), Some(step)) = (ServerId::parse(&server), file.strip_suffix(".png")) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    picture(api.service.harm_picture(&server, &harm, step).await)
}

async fn plugin_icon(
    State(api): State<Arc<Api>>,
    headers: HeaderMap,
    Path(file): Path<String>,
) -> Response {
    if !api.trusts(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let Some(project) = file.strip_suffix(".png") else {
        return StatusCode::NOT_FOUND.into_response();
    };
    match api.service.modrinth().icon(project).await {
        Some(png) => ([(header::CONTENT_TYPE, "image/png")], png).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn backup_picture(
    State(api): State<Arc<Api>>,
    headers: HeaderMap,
    Path((server, file)): Path<(String, String)>,
) -> Response {
    if !api.trusts(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let path = || {
        let server = ServerId::parse(&server)?;
        api.service.folder(&server)?;
        let shelf = api.service.shelf(&server);
        let backup = shelf.find(file.strip_suffix(".png")?).ok()?;
        shelf.file(&backup.id, "png")
    };
    let Some(path) = path() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    match tokio::fs::read(path).await {
        Ok(png) => ([(header::CONTENT_TYPE, "image/png")], png).into_response(),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn tile(
    State(api): State<Arc<Api>>,
    headers: HeaderMap,
    Path((server, world, zoom, x, file)): Path<(String, String, u8, i32, String)>,
) -> Response {
    if !api.trusts(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let request = || {
        let server = ServerId::parse(&server)?;
        Some(TileRequest {
            folder: api.service.map_folder(&server)?,
            server,
            world: serde_json::from_value(world.into()).ok()?,
            zoom,
            x,
            z: file.strip_suffix(".png")?.parse().ok()?,
        })
    };
    let Some(request) = request() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let queue = if zoom <= 2 { &api.near } else { &api.far };
    let Ok(turn) = queue.clone().acquire_owned().await else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let tiles = api.tiles.clone();
    // İstemci vazgeçse de çizim sürer; sırası ancak bitince boşalır.
    let draw = move || {
        let _turn = turn;
        tiles.tile(&request)
    };
    match tokio::task::spawn_blocking(draw).await {
        Ok(Some(png)) => ([(header::CONTENT_TYPE, "image/png")], png).into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}
