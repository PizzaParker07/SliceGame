//! Minecraft'ın yönetim protokolü (1.21.9'dan beri): `ws://127.0.0.1:<port>`, JSON-RPC 2.0.
//!
//! Konsolun yapamadığını yapar: yetkiyi seviyesiyle verir, dünyayı konsola yalnız bir satır
//! düşürerek kaydeder. Yalnızca bu bilgisayardan ve sırla girilir. Bağlanılamazsa her işlev `None`
//! döner; çağıran konsol yoluna geçer.
//!
//! ```ignore
//! match instance.quiet_save(false).await {
//!     Some(true) => {}  // kaydedildi
//!     Some(false) => {} // kayıt kapalı: yedek alınıyor ya da kullanıcı `save-off` yazmış
//!     None => {}        // protokol yok, `save-all` yazılmalı
//! }
//! ```

use std::{
    collections::HashMap,
    fmt,
    net::{Ipv4Addr, TcpListener},
    path::Path,
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use slice_proto::State;
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{Message, client::IntoClientRequest, http::HeaderValue},
};

use crate::{
    Result,
    allow::property,
    files::{self, random_hex},
    service::Instance,
    software::numbers,
};

const ACCESS: &str = "slice-yonetim.json";
const ENABLED: &str = "management-server-enabled";
const HOST: &str = "management-server-host";
const PORT: &str = "management-server-port";
const SECRET: &str = "management-server-secret";
const TLS: &str = "management-server-tls-enabled";
const CONNECT: Duration = Duration::from_secs(3);
/// Büyük dünyanın kaydı uzun sürebilir; oyun o sırada yanıt vermez.
const REPLY: Duration = Duration::from_secs(60);
/// Bağlanılamayan sunucu her istekte yeniden denenmez.
const AGAIN: Duration = Duration::from_secs(30);

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Access {
    port: u16,
    secret: String,
}

/// Sır hata ayıklama yazısına da düşmesin.
impl fmt::Debug for Access {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Access({})", self.port)
    }
}

fn local(host: &str) -> bool {
    ["localhost", "127.0.0.1"].contains(&host)
}

/// Dosyada yazan ayarlarla bağlanılabiliyorsa.
fn usable(folder: &Path) -> Option<Access> {
    let is =
        |key, wanted: &str| property(folder, key).is_some_and(|v| v.eq_ignore_ascii_case(wanted));
    let host = property(folder, HOST).unwrap_or_else(|| "localhost".into());
    let port = property(folder, PORT)?
        .parse()
        .ok()
        .filter(|port| *port != 0)?;
    let good = is(ENABLED, "true") && is(TLS, "false") && local(&host);
    good.then_some(Access {
        port,
        secret: property(folder, SECRET)?,
    })
}

/// Açılıştan hemen önce: protokolü açar. Kullanıcı bu ayarlara dokunmuşsa onunkiler kalır.
pub fn prepare(folder: &Path, version: Option<&str>) -> Result<Option<Access>> {
    if !version.and_then(numbers).is_some_and(|v| v >= [1, 21, 9]) {
        return Ok(None);
    }
    let kept = std::fs::read(folder.join(ACCESS)).ok();
    let kept: Option<Access> = kept.and_then(|text| serde_json::from_slice(&text).ok());
    let written = property(folder, SECRET);
    let enabled = property(folder, ENABLED).is_some_and(|v| v.eq_ignore_ascii_case("true"));
    let ours = kept.filter(|access| Some(&access.secret) == written.as_ref());
    let touched = match &ours {
        // Kapatmış ya da portunu, adresini değiştirmiş.
        Some(ours) => usable(folder).as_ref() != Some(ours),
        // Oyun bu satırları kapalı olarak kendisi yazar; açık ya da dolu olan kullanıcınındır.
        None => {
            let filled = |key| property(folder, key).is_some_and(|value| !value.is_empty());
            enabled
                || filled("management-server-tls-keystore")
                || filled("management-server-allowed-origins")
        }
    };
    if touched {
        return Ok(usable(folder));
    }
    let free = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).and_then(|bound| bound.local_addr());
    let access = Access {
        port: free
            .map_err(|e| format!("Boş port bulunamadı: {e}"))?
            .port(),
        // Oyun tam 40 harf ve rakam ister, yoksa açılmaz.
        secret: match ours {
            Some(ours) => ours.secret,
            None => random_hex(20)?,
        },
    };
    let text = serde_json::to_vec(&access).map_err(|e| e.to_string())?;
    files::write_atomic(&folder.join(ACCESS), &text)?;
    let path = folder.join("server.properties");
    let new = files::set_properties(
        &files::read_or_empty(&path)?,
        &[
            (ENABLED, "true".into()),
            (HOST, "127.0.0.1".into()),
            (PORT, access.port.to_string()),
            (SECRET, access.secret.clone()),
            (TLS, "false".into()),
        ],
    );
    files::write_atomic(&path, new.as_bytes())?;
    Ok(Some(access))
}

/// Protokolün kendi günlük satırları; hepsini biz doğururuz, konsolda yer kaplamasınlar.
pub fn chatter(text: &str) -> bool {
    [
        "RPC Connection #",
        "Management connection opened for ",
        "Management connection closed for ",
        "Json-RPC Management connection listening on ",
        "Starting json RPC server on ",
    ]
    .iter()
    .any(|start| text.starts_with(start))
}

struct Call {
    method: &'static str,
    params: Value,
    reply: oneshot::Sender<Result<Value>>,
}

/// Sunucunun bu açılışındaki bağlantı. İlk istekte kurulur.
#[derive(Default)]
pub struct Manager(Mutex<Option<mpsc::Sender<Call>>>);

impl Manager {
    /// `None`: bu açılışta protokol yok. Önceki bağlantı kapanır.
    pub fn renew(&self, access: Option<Access>) {
        let sender = access.map(|access| {
            let (send, calls) = mpsc::channel(32);
            tokio::spawn(serve(access, calls));
            send
        });
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = sender;
    }

    /// `None`: ulaşılamadı. `Err`: oyun isteği geri çevirdi.
    pub async fn call(&self, method: &'static str, params: Value) -> Option<Result<Value>> {
        let calls = self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()?;
        let (reply, answer) = oneshot::channel();
        let call = Call {
            method,
            params,
            reply,
        };
        calls.send(call).await.ok()?;
        tokio::time::timeout(REPLY, answer).await.ok()?.ok()
    }
}

fn request(access: &Access) -> Option<tokio_tungstenite::tungstenite::http::Request<()>> {
    let url = format!("ws://127.0.0.1:{}/", access.port);
    let mut request = url.into_client_request().ok()?;
    let mut value = HeaderValue::from_str(&format!("Bearer {}", access.secret)).ok()?;
    value.set_sensitive(true);
    request.headers_mut().insert("Authorization", value);
    Some(request)
}

/// Bağlantı kurulamaz ya da koparsa bekleyenlerin göndericisi düşer, soran `None` görür.
async fn serve(access: Access, mut calls: mpsc::Receiver<Call>) {
    let mut failed: Option<Instant> = None;
    while let Some(first) = calls.recv().await {
        if failed.is_some_and(|at| at.elapsed() < AGAIN) {
            continue;
        }
        let Some(request) = request(&access) else {
            return;
        };
        let Ok(Ok((mut socket, _))) = tokio::time::timeout(CONNECT, connect_async(request)).await
        else {
            failed = Some(Instant::now());
            continue;
        };
        failed = None;
        let mut waiting = HashMap::new();
        let mut last = 0u64;
        let mut next = Some(first);
        loop {
            if let Some(call) = next.take() {
                last += 1;
                let text = json!({
                    "jsonrpc": "2.0", "id": last, "method": call.method, "params": call.params,
                });
                if socket.send(Message::text(text.to_string())).await.is_err() {
                    break;
                }
                waiting.retain(|_, reply: &mut oneshot::Sender<_>| !reply.is_closed());
                waiting.insert(last, call.reply);
            }
            tokio::select! {
                call = calls.recv() => match call {
                    Some(call) => next = Some(call),
                    None => {
                        let _ = socket.close(None).await;
                        return;
                    }
                },
                // Oyunun kendiliğinden yolladıkları da okunur, yoksa onda birikir.
                frame = socket.next() => match frame {
                    Some(Ok(Message::Text(text))) => {
                        let value: Value = serde_json::from_str(&text).unwrap_or_default();
                        if let Some(reply) = value["id"].as_u64().and_then(|id| waiting.remove(&id)) {
                            let _ = reply.send(read(value));
                        }
                    }
                    Some(Ok(_)) => {}
                    Some(Err(_)) | None => break,
                },
            }
        }
    }
}

fn read(mut value: Value) -> Result<Value> {
    match value.get("error") {
        None => Ok(value["result"].take()),
        Some(error) => {
            let said = |key| error[key].as_str();
            let why = said("data")
                .or_else(|| said("message"))
                .unwrap_or("bilinmiyor");
            Err(format!("Sunucu isteği geri çevirdi: {why}"))
        }
    }
}

impl Instance {
    /// Açık dünyayı `save-all` yazmadan kaydeder; oyun yazmayı bitirince döner. `flush` yoksa
    /// chunk dosyaları birkaç saniye daha yazılabilir.
    ///
    /// Protokolün kaydı `save-off`'u da çiğner. Yedeğin kopyaladığı dosyalar değişmesin diye önce
    /// kaydın açık olduğu sorulur.
    #[allow(dead_code, reason = "harita yenilemesi çağıracak")]
    pub async fn quiet_save(&self, flush: bool) -> Option<bool> {
        if !matches!(self.lock().state, State::Running { .. }) {
            return None;
        }
        let auto = "minecraft:serversettings/autosave";
        let on = self.manager.call(auto, json!([])).await?.ok()?;
        if on.as_bool() != Some(true) {
            return Some(false);
        }
        let done = (self.manager)
            .call("minecraft:server/save", json!({ "flush": flush }))
            .await?;
        // Sonuç oyunun `saveEverything`'inden gelir.
        done.ok()?.as_bool().filter(|done| *done)
    }

    /// Yetkiyi seviyesiyle verir. Verilip verilmediği `ops.json`'dan denetlenmelidir.
    pub async fn give_level(&self, name: &str, level: u64) -> Option<()> {
        let add = json!({ "add": [{
            "player": { "name": name },
            "permissionLevel": level,
            "bypassesPlayerLimit": false,
        }]});
        let done = self.manager.call("minecraft:operators/add", add).await?;
        done.ok().map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn the_users_own_settings_stay() {
        let name = format!("slice-yonetim-{}", random_hex(8).unwrap());
        let dir = files::Temporary(std::env::temp_dir().join(name));
        let folder = &dir.0;
        fs::create_dir(folder).unwrap();
        let file = folder.join("server.properties");
        let v = Some("26.3");
        assert_eq!(prepare(folder, Some("1.21.8")).unwrap(), None);
        assert!(!file.exists());

        // Oyunun kendi yazdığı, el değmemiş hâl.
        let fresh = "motd=a\nmanagement-server-enabled=false\nmanagement-server-host=localhost\n\
                     management-server-port=0\nmanagement-server-secret=oyununki\n\
                     management-server-tls-enabled=true\nmanagement-server-tls-keystore=\n";
        fs::write(&file, fresh).unwrap();
        let first = prepare(folder, v).unwrap().unwrap();
        assert_eq!(first.secret.len(), 40);
        assert!(!format!("{first:?}").contains(&first.secret));
        assert_eq!(usable(folder), Some(first.clone()));
        let again = prepare(folder, v).unwrap().unwrap();
        assert_eq!(again.secret, first.secret);

        // Kapatırsa kapalı kalır, başka port yazarsa onunla konuşulur.
        let text = fs::read_to_string(&file).unwrap();
        let off = text.replace("enabled=true", "enabled=false");
        fs::write(&file, &off).unwrap();
        assert_eq!(prepare(folder, v).unwrap(), None);
        assert_eq!(fs::read_to_string(&file).unwrap(), off);
        let own = files::set_properties(&text, &[(PORT, "4321".into())]);
        fs::write(&file, &own).unwrap();
        assert_eq!(prepare(folder, v).unwrap().unwrap().port, 4321);
        assert_eq!(fs::read_to_string(&file).unwrap(), own);

        // Baştan kendisi açmış, TLS'li: ne dokunulur ne bağlanılır.
        fs::remove_file(folder.join(ACCESS)).unwrap();
        let own = fresh.replace("enabled=false", "enabled=true");
        fs::write(&file, &own).unwrap();
        assert_eq!(prepare(folder, v).unwrap(), None);
        assert_eq!(fs::read_to_string(&file).unwrap(), own);
    }

    #[tokio::test]
    async fn answers_find_their_questions() {
        let door = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let access = Access {
            port: door.local_addr().unwrap().port(),
            secret: "s".repeat(40),
        };
        tokio::spawn(async move {
            let (stream, _) = door.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
            while let Some(Ok(Message::Text(text))) = socket.next().await {
                let asked: Value = serde_json::from_str(&text).unwrap();
                let news =
                    json!({"jsonrpc": "2.0", "method": "minecraft:notification/server/saving"});
                socket.send(Message::text(news.to_string())).await.unwrap();
                let reply = match asked["method"].as_str().unwrap() {
                    "a" => json!({"id": asked["id"], "result": asked["params"]}),
                    "kapat" => return,
                    _ => json!({"id": asked["id"], "error": {"code": -1, "message": "yok"}}),
                };
                socket.send(Message::text(reply.to_string())).await.unwrap();
            }
        });
        let manager = Manager::default();
        assert_eq!(manager.call("a", json!([])).await, None);
        manager.renew(Some(access));
        assert_eq!(manager.call("a", json!([7])).await, Some(Ok(json!([7]))));
        assert!(manager.call("b", json!([])).await.unwrap().is_err());
        // Koptu, sonra da kapı kapalı: çağıran beklemeden konsola geçer.
        assert_eq!(manager.call("kapat", json!([])).await, None);
        assert_eq!(manager.call("a", json!([])).await, None);
    }
}
