//! `ws://127.0.0.1:<port>/v1` ve harita karosu yolu.

use std::{
    path::PathBuf,
    sync::{Arc, atomic::AtomicBool},
    time::Duration,
};

use axum::{
    Router,
    body::Bytes,
    extract::{
        Path, Request, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderMap, StatusCode, Uri, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use slice_proto::{Ask, PROTOCOL, Reply, ServerId, ToClient, ToService, World};
use tokio::sync::{Semaphore, broadcast::error::RecvError, mpsc};

use crate::{
    Service,
    iconpack::Pack,
    seedmap::{Guessed, quietly},
};

pub struct TileRequest {
    pub server: ServerId,
    /// Sunucunun kendi klasörü; dünya dosyaları bunun altındadır.
    pub folder: PathBuf,
    pub world: World,
    pub zoom: u8,
    pub x: i32,
    pub z: i32,
}

/// 32×32 blokluk 3B parça ya da yakın karo; `x` ve `z` blok konumunun 32'ye bölümü.
/// `far`: 128×128 blokluk kaba ufuk parçası, 128'e bölümü.
pub struct PieceRequest {
    pub server: ServerId,
    pub folder: PathBuf,
    pub world: World,
    pub far: bool,
    /// Gezilmemiş yerleri dolduran hesap.
    pub(crate) guess: Option<Guessed>,
    /// İstemci vazgeçince yanar.
    pub(crate) stop: Arc<AtomicBool>,
    pub x: i32,
    pub z: i32,
}

impl PieceRequest {
    /// Tahminsiz istek.
    pub fn new(server: ServerId, folder: PathBuf, world: World, far: bool, x: i32, z: i32) -> Self {
        Self {
            server,
            folder,
            world,
            far,
            guess: None,
            stop: Arc::default(),
            x,
            z,
        }
    }
}

/// Harita karosu çizen ve 3B parça ören bölüm. Hepsi engelleyen işlere ayrılmış iş
/// parçacığında çağrılır.
pub trait TileSource: Send + Sync + 'static {
    /// 512×512 PNG; karo yoksa `None`.
    fn tile(&self, request: &TileRequest) -> Option<Vec<u8>>;
    /// `slice_proto::solid` biçiminde; orada tamamlanmış chunk yoksa `None`.
    fn piece(&self, request: &PieceRequest) -> Option<Bytes>;
    /// Özgün dokulu yakın karo, 512×512 PNG; dokular inmemişse `None`.
    fn close(&self, request: &PieceRequest) -> Option<Vec<u8>>;
    /// Rust'ta inşaat yasağı olan yerler, saydam PNG.
    fn no_build(&self, _request: &TileRequest) -> Option<Vec<u8>> {
        None
    }
    /// Rust'ta zoom 0 karosunun ağaçsız ve kayasız hâli.
    fn ground(&self, _request: &PieceRequest) -> Option<Vec<u8>> {
        None
    }
    /// Parçaların dokusu, PNG. Dünya yokken de vardır.
    fn atlas(&self, server: &ServerId, folder: &std::path::Path) -> Option<Vec<u8>>;
}

struct Api {
    service: Service,
    token: String,
    tiles: Arc<dyn TileSource>,
    /// Uzak zoom uzun sürebilir ve zaten tek tek çizilir; yakın karoların yerini tutmasın.
    near: Arc<Semaphore>,
    far: Arc<Semaphore>,
    pieces: Arc<Semaphore>,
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
        pieces: Arc::new(Semaphore::new(3)),
    });
    Router::new()
        .route("/v1", get(connect))
        .route("/v1/retire", post(retire))
        .route(
            "/v1/servers/{server}/worlds/{world}/tiles/{zoom}/{x}/{file}",
            get(tile),
        )
        .route(
            "/v1/servers/{server}/worlds/{world}/nobuild/{zoom}/{x}/{file}",
            get(no_build),
        )
        .route(
            "/v1/servers/{server}/worlds/{world}/ground/{x}/{file}",
            get(ground),
        )
        .route(
            "/v1/servers/{server}/worlds/{world}/solid/{x}/{file}",
            get(piece),
        )
        .route(
            "/v1/servers/{server}/worlds/{world}/far/{x}/{file}",
            get(far),
        )
        .route(
            "/v1/servers/{server}/worlds/{world}/close/{x}/{file}",
            get(close),
        )
        .route(
            "/v1/servers/{server}/worlds/{world}/seed/{zoom}/{x}/{file}",
            get(seed_tile),
        )
        .route("/v1/servers/{server}/atlas.png", get(atlas))
        .route("/v1/servers/{server}/look", get(look))
        .route("/v1/servers/{server}/backups/{file}", get(backup_picture))
        .route(
            "/v1/servers/{server}/harms/{harm}/{file}",
            get(harm_picture),
        )
        .route("/v1/servers/{server}/logo.png", get(logo))
        .route("/v1/servers/{server}/banner.png", get(banner))
        .route("/v1/plugins/{file}", get(plugin_icon))
        .route("/v1/items/{file}", get(item_icon))
        .route("/v1/servers/{server}/icons.bin", get(icon_pack))
        .route("/v1/servers/{server}/items/{file}", get(server_icon))
        .route("/v1/faces/{file}", get(face))
        .route("/v1/skins/{file}", get(skin))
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

/// Yeni sürüm yerimize geçecek (bkz. `replace`). Adresi ve yanıtları değiştirme: sonraki
/// sürümler bu sürümle böyle konuşur. 409: açık sunucuların adları, JSON dizi.
async fn retire(State(api): State<Arc<Api>>, headers: HeaderMap, uri: Uri) -> Response {
    if !api.trusts(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let stop = uri.query() == Some("stop=true");
    match api.service.retire(stop) {
        Ok(()) => StatusCode::OK.into_response(),
        Err(open) => {
            let names = serde_json::json!(open).to_string();
            let json = [(header::CONTENT_TYPE, "application/json")];
            (StatusCode::CONFLICT, json, names).into_response()
        }
    }
}

async fn connect(State(api): State<Arc<Api>>, upgrade: WebSocketUpgrade) -> Response {
    upgrade
        // Düzenleyicideki en büyük dosya 1 MB; JSON'da kaçışlarla birkaç katına çıkabilir.
        .max_message_size(8 * 1024 * 1024)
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
                            | Ask::Kick { .. }
                            | Ask::Ban { .. }
                            | Ask::Unban { .. }
                            | Ask::Bans { .. }
                            | Ask::Things { .. }
                            | Ask::SaveWipe { .. }
                            | Ask::DeleteWipe { .. }
                            | Ask::SkipWipe { .. }
                            | Ask::PreviewWipe { .. }
                            | Ask::RustSettings { .. }
                            | Ask::Staff { .. }
                            | Ask::Reach { .. }
                            | Ask::Files { .. }
                            | Ask::FindFiles { .. }
                            | Ask::ReadFile { .. }
                            | Ask::SaveFile { .. }
                            | Ask::MakeFolder { .. }
                            | Ask::RenameFile { .. }
                            | Ask::DeleteFile { .. }
                            | Ask::BringFile { .. }
                            | Ask::Unzip { .. }
                            | Ask::Trash { .. }
                            | Ask::Untrash { .. }
                            | Ask::EmptyTrash { .. }
                            | Ask::SetStaff { .. }
                            | Ask::SetRust { .. }
                            | Ask::Delete { .. }
                            | Ask::Allow { .. }
                            | Ask::Harms { .. }
                            | Ask::GameSettings { .. }
                            | Ask::Places { .. }
                            | Ask::SetGame { .. }
                            | Ask::Versions { .. }
                            | Ask::Plugins { .. }
                            | Ask::FindPlugins { .. }
                            | Ask::PluginOffer { .. }
                            | Ask::SwitchPlugin { .. }
                            | Ask::Framework { .. }
                            | Ask::ReadPlugin { .. }
                            | Ask::PluginSettings { .. }
                            | Ask::SavePluginSettings { .. }
                            | Ask::Items { .. }
                            | Ask::Give { .. }
                            | Ask::PutItem { .. }
                            | Ask::MoveItem { .. }
                            | Ask::SetVitals { .. }
                            | Ask::Modules { .. }
                            | Ask::SetModules { .. },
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

/// Bu sunucunun oyunundaki eşyanın simgesi.
async fn server_icon(
    state: State<Arc<Api>>,
    headers: HeaderMap,
    Path((server, file)): Path<(String, String)>,
) -> Response {
    let rust = ServerId::parse(&server).is_some_and(|id| state.0.service.is_rust(&id));
    if !rust {
        return item_icon(state, headers, Path(file)).await;
    }
    if !state.0.trusts(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    match file.strip_suffix(".png") {
        Some(name) => picture(state.0.service.rust_items().icon(name).await),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// Bütün simgeler. 503: hazırlanıyor, biraz sonra yeniden sorulmalı.
async fn icon_pack(
    State(api): State<Arc<Api>>,
    headers: HeaderMap,
    Path(server): Path<String>,
) -> Response {
    if !api.trusts(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let Some(server) = ServerId::parse(&server) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    match api.service.icon_pack(&server).await {
        Pack::Ready(bytes) => bytes.into_response(),
        Pack::Later => StatusCode::SERVICE_UNAVAILABLE.into_response(),
        Pack::Never => StatusCode::NOT_FOUND.into_response(),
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
    // Oyunun kendi eşyası adıyla, modunki kimliğiyle istenir: `create:cogwheel`.
    let icon = match name.strip_prefix("minecraft:").unwrap_or(name) {
        name if name.contains(':') => api.service.mod_icon(name).await,
        name => api.service.items().icon(name).await,
    };
    picture(icon)
}

async fn face(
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
    picture(api.service.face(name).await)
}

/// 64×64 görünüm. Kolların ince olduğunu `x-slim: 1` başlığı söyler.
async fn skin(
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
    let Some(skin) = api.service.skin(name).await else {
        return picture(None);
    };
    let mut answer = picture(Some(skin.png));
    let slim = header::HeaderValue::from_static(if skin.slim { "1" } else { "0" });
    answer.headers_mut().insert("x-slim", slim);
    answer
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

/// Rust: sunucu listesindeki logo ve kapak resmi; ayarlardaki adresten inip küçültülür.
async fn logo(api: State<Arc<Api>>, headers: HeaderMap, server: Path<String>) -> Response {
    look_picture(api, headers, server, true).await
}

async fn banner(api: State<Arc<Api>>, headers: HeaderMap, server: Path<String>) -> Response {
    look_picture(api, headers, server, false).await
}

async fn look_picture(
    State(api): State<Arc<Api>>,
    headers: HeaderMap,
    Path(server): Path<String>,
    logo: bool,
) -> Response {
    if !api.trusts(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let Some(server) = ServerId::parse(&server) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    match api.service.look_picture(&server, logo).await {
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

/// Karonun adresi: sunucu, dünya, zoom, x ve uzantısıyla z.
type Address = Path<(String, String, u8, i32, String)>;

async fn tile(State(api): State<Arc<Api>>, headers: HeaderMap, address: Address) -> Response {
    draw_tile(&api, &headers, address, |tiles, request| {
        tiles.tile(request)
    })
    .await
}

async fn no_build(State(api): State<Arc<Api>>, headers: HeaderMap, address: Address) -> Response {
    draw_tile(&api, &headers, address, |tiles, request| {
        tiles.no_build(request)
    })
    .await
}

async fn ground(State(api): State<Arc<Api>>, headers: HeaderMap, spot: Spot) -> Response {
    if !api.trusts(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let Some(request) = piece_request(&api, spot, ".png") else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let tiles = api.tiles.clone();
    in_turn(&api.near, "image/png", move || tiles.ground(&request)).await
}

async fn draw_tile(
    api: &Api,
    headers: &HeaderMap,
    Path((server, world, zoom, x, file)): Address,
    draw: fn(&dyn TileSource, &TileRequest) -> Option<Vec<u8>>,
) -> Response {
    if !api.trusts(headers) {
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
    let tiles = api.tiles.clone();
    in_turn(queue, "image/png", move || draw(&*tiles, &request)).await
}

/// Yolun son üç parçası: dünya, x ve uzantısıyla z.
type Spot = Path<(String, String, i32, String)>;

fn piece_request(api: &Api, spot: Spot, ending: &str) -> Option<PieceRequest> {
    let Path((server, world, x, file)) = spot;
    let server = ServerId::parse(&server)?;
    Some(PieceRequest {
        folder: api.service.map_folder(&server)?,
        server,
        world: serde_json::from_value(world.into()).ok()?,
        far: false,
        guess: None,
        stop: Arc::default(),
        x,
        z: file.strip_suffix(ending)?.parse().ok()?,
    })
}

async fn piece(state: State<Arc<Api>>, headers: HeaderMap, spot: Spot) -> Response {
    solid(state, headers, spot, false).await
}

async fn far(state: State<Arc<Api>>, headers: HeaderMap, spot: Spot) -> Response {
    solid(state, headers, spot, true).await
}

async fn solid(State(api): State<Arc<Api>>, headers: HeaderMap, spot: Spot, far: bool) -> Response {
    if !api.trusts(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let Some(request) = piece_request(&api, spot, ".bin") else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let (server, world) = (request.server.clone(), request.world);
    let service = api.service.clone();
    let guess = tokio::task::spawn_blocking(move || service.guessed(&server, world));
    let guess = guess.await.ok().flatten();
    let tiles = api.tiles.clone();
    let kind = "application/octet-stream";
    if guess.is_none() {
        let request = PieceRequest { far, ..request };
        return in_turn(&api.pieces, kind, move || tiles.piece(&request)).await;
    }
    // Tahmin işlemciyi yorar: düşük öncelikle, istemci vazgeçerse yarıda bırakarak.
    let work = move |stop| {
        let request = PieceRequest {
            far,
            guess,
            stop,
            ..request
        };
        tiles.piece(&request)
    };
    match quietly(&api.pieces, work).await.flatten() {
        Some(body) => ([(header::CONTENT_TYPE, kind)], body).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn close(State(api): State<Arc<Api>>, headers: HeaderMap, spot: Spot) -> Response {
    if !api.trusts(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let Some(request) = piece_request(&api, spot, ".png") else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let tiles = api.tiles.clone();
    in_turn(&api.near, "image/png", move || tiles.close(&request)).await
}

async fn seed_tile(
    State(api): State<Arc<Api>>,
    headers: HeaderMap,
    Path((server, world, zoom, x, file)): Path<(String, String, u8, i32, String)>,
) -> Response {
    if !api.trusts(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let request = || {
        let world: World = serde_json::from_value(world.into()).ok()?;
        let z = file.strip_suffix(".png")?.parse().ok()?;
        Some((ServerId::parse(&server)?, world, (zoom, x, z)))
    };
    let Some((server, world, at)) = request() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    picture(api.service.seed_tile(&server, world, at).await)
}

/// Arayüz haritaya yakından bakarken arada bir ister; ekran dururken başka istek gelmez.
async fn look(
    State(api): State<Arc<Api>>,
    headers: HeaderMap,
    Path(server): Path<String>,
) -> StatusCode {
    if !api.trusts(&headers) {
        return StatusCode::UNAUTHORIZED;
    }
    let Some(server) = ServerId::parse(&server) else {
        return StatusCode::NOT_FOUND;
    };
    api.service.look_near(&server);
    StatusCode::NO_CONTENT
}

async fn atlas(
    State(api): State<Arc<Api>>,
    headers: HeaderMap,
    Path(server): Path<String>,
) -> Response {
    if !api.trusts(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let server = ServerId::parse(&server);
    let place = server.and_then(|id| Some((api.service.map_folder(&id)?, id)));
    let Some((folder, server)) = place else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let tiles = api.tiles.clone();
    let draw = move || tiles.atlas(&server, &folder);
    in_turn(&api.pieces, "image/png", draw).await
}

/// Sırası gelince çizer. İstemci vazgeçse de çizim sürer; sırası ancak bitince boşalır.
async fn in_turn<T: IntoResponse + Send + 'static>(
    queue: &Arc<Semaphore>,
    kind: &'static str,
    draw: impl FnOnce() -> Option<T> + Send + 'static,
) -> Response {
    let Ok(turn) = queue.clone().acquire_owned().await else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let draw = move || {
        let _turn = turn;
        draw()
    };
    match tokio::task::spawn_blocking(draw).await {
        // Tür en son yazılır: gövdenin kendi türünün yerine geçer.
        Ok(Some(body)) => {
            let mut response = body.into_response();
            let kind = header::HeaderValue::from_static(kind);
            response.headers_mut().insert(header::CONTENT_TYPE, kind);
            response
        }
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}
