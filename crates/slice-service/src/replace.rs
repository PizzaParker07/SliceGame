//! Yeni sürümün eski servisin yerine geçmesi: `slice-service --replace [--stop-servers]`.
//!
//! Arayüz, protokolü tutmayan servise iş yaptıramaz; bu yüzden değişimi yanındaki yeni servis
//! yapar. Eskisine `POST /v1/retire` der. Bu adres protokolden bağımsızdır, değişmemelidir.
//! Adresi bilmeyen ilk sürümlerle kendi protokollerinde konuşulur, sonra süreçleri kapatılır.

use std::{
    cmp::Ordering,
    fs::{self, File},
    path::Path,
    time::{Duration, Instant},
};

use futures_util::{SinkExt, StreamExt};
use reqwest::StatusCode;
use serde::Deserialize;
use serde_json::{Value, json};
use slice_proto::PROTOCOL;
use tokio_tungstenite::{connect_async, tungstenite::Message};

use crate::process::Running;

/// Sunucuların kapanıp eski servisin çıkması.
const PATIENCE: Duration = Duration::from_secs(180);
/// Tek yanıt için.
const ANSWER: Duration = Duration::from_secs(10);

#[derive(Debug, PartialEq)]
pub enum Refusal {
    /// Açık ya da kurulan sunucular var, hiçbir şeye dokunulmadı.
    Open(Vec<String>),
    /// Çalışan servis bizden yeni.
    Newer,
    Failed(String),
}

impl Refusal {
    /// Arayüz nedeni bundan anlar.
    pub fn code(&self) -> i32 {
        match self {
            Self::Failed(_) => 1,
            Self::Open(_) => 3,
            Self::Newer => 4,
        }
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Self::Open(names) => write!(f, "Önce şu sunucular kapanmalı: {}", names.join(", ")),
            Self::Newer => write!(f, "Daha yeni bir servis zaten çalışıyor."),
            Self::Failed(message) => write!(f, "{message}"),
        }
    }
}

impl From<String> for Refusal {
    fn from(message: String) -> Self {
        Self::Failed(message)
    }
}

impl From<&str> for Refusal {
    fn from(message: &str) -> Self {
        Self::Failed(message.into())
    }
}

/// `service.json`
#[derive(Deserialize)]
struct About {
    port: u16,
    protocol: u32,
    #[serde(default)]
    version: String,
    pid: u32,
}

impl About {
    /// Çalışan servisin bize göre yeri. Protokolü eski olan her durumda eskidir.
    fn age(&self) -> Ordering {
        let version = numbers(&self.version).cmp(&numbers(env!("CARGO_PKG_VERSION")));
        self.protocol.cmp(&PROTOCOL).then(version)
    }
}

/// "0.10.2" → [0, 10, 2]. Eksik ya da anlaşılmayan parça 0 sayılır.
fn numbers(version: &str) -> [u64; 3] {
    let mut parts = version.split('.').map(|part| part.parse().unwrap_or(0));
    [(); 3].map(|()| parts.next().unwrap_or(0))
}

/// Veri klasörünün kilidi; bu durdukça başka servis açılmaz. Süreç ölünce kendiliğinden kalkar.
/// `replace`: kilit eski bir servisteyse yerine geçilir, `true` ise açık sunucuları da kapatır.
pub async fn lock(home: &Path, replace: Option<bool>) -> Result<File, Refusal> {
    let file = File::create(home.join("service.lock"))
        .map_err(|e| format!("Kilit dosyası açılamadı: {e}"))?;
    if file.try_lock().is_ok() {
        return Ok(file);
    }
    let busy = "Servis bu veri klasöründe zaten çalışıyor.";
    let stop = replace.ok_or(busy)?;
    let about: About = fs::read(home.join("service.json"))
        .ok()
        .and_then(|text| serde_json::from_slice(&text).ok())
        .ok_or("Çalışan servisin bilgisi okunamadı.")?;
    match about.age() {
        Ordering::Greater => return Err(Refusal::Newer),
        Ordering::Equal => return Err(busy.into()),
        Ordering::Less => {}
    }
    let token = fs::read_to_string(home.join("token"))
        .map_err(|e| format!("Servis anahtarı okunamadı: {e}"))?;
    retire(&about, token.trim(), stop).await?;
    let end = Instant::now() + PATIENCE;
    while file.try_lock().is_err() {
        if Instant::now() > end {
            return Err("Eski servis kapanmadı.".into());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Ok(file)
}

async fn retire(about: &About, token: &str, stop: bool) -> Result<(), Refusal> {
    let lost = |_| "Eski servise ulaşılamadı.";
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(ANSWER)
        .build()
        .map_err(lost)?;
    let answer = client
        .post(format!("http://127.0.0.1:{}/v1/retire", about.port))
        .query(&[("stop", stop)])
        .bearer_auth(token)
        .send()
        .await
        .map_err(lost)?;
    match answer.status() {
        StatusCode::OK => Ok(()),
        StatusCode::CONFLICT => Err(Refusal::Open(answer.json().await.unwrap_or_default())),
        StatusCode::NOT_FOUND => first_versions(about, token, stop).await,
        status => Err(format!("Eski servis {} yanıtı verdi.", status.as_u16()).into()),
    }
}

/// `/v1/retire`'ı bilmeyen sürümler. Sunucuların durumuna bakılır, açık yoksa süreç kapatılır.
async fn first_versions(about: &About, token: &str, stop: bool) -> Result<(), Refusal> {
    let mut old = Old::meet(about, token).await?;
    let end = Instant::now() + PATIENCE;
    let mut told = Vec::new();
    loop {
        let open: Vec<(String, String, String)> = (old.servers().await?.into_iter())
            .filter(|(.., state)| {
                matches!(
                    state.as_str(),
                    "installing" | "starting" | "running" | "stopping"
                )
            })
            .collect();
        if open.is_empty() {
            break;
        }
        if !stop {
            return Err(Refusal::Open(
                open.into_iter().map(|(_, name, _)| name).collect(),
            ));
        }
        if Instant::now() > end {
            return Err("Sunucular kapanmadı, eski servise dokunulmadı.".into());
        }
        for (id, _, state) in open {
            if matches!(state.as_str(), "starting" | "running") && !told.contains(&id) {
                old.ask(json!({"ask": "stop", "server": id})).await?;
                told.push(id);
            }
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    let process = Running::named(about.pid, "slice-service").ok_or("Eski servis bulunamadı.")?;
    process.close(Duration::from_secs(30)).await;
    Ok(())
}

/// Eski servisle kendi protokolünde konuşma. İletiler bizim türlerimize uymayabilir, yalnızca
/// ilk sürümden beri değişmeyen alanlara bakılır.
struct Old {
    socket: tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
    id: u64,
}

impl Old {
    async fn meet(about: &About, token: &str) -> Result<Self, String> {
        let (socket, _) = connect_async(format!("ws://127.0.0.1:{}/v1", about.port))
            .await
            .map_err(|_| "Eski servise ulaşılamadı.")?;
        let mut old = Self { socket, id: 0 };
        old.ask(json!({"ask": "hello", "protocol": about.protocol, "token": token}))
            .await?;
        Ok(old)
    }

    async fn ask(&mut self, mut ask: Value) -> Result<Value, String> {
        self.id += 1;
        ask["id"] = self.id.into();
        let talk = async {
            let text = Message::text(ask.to_string());
            self.socket.send(text).await.ok()?;
            loop {
                let Message::Text(text) = self.socket.next().await?.ok()? else {
                    continue;
                };
                let answer: Value = serde_json::from_str(&text).ok()?;
                if answer["id"] == self.id {
                    return Some(answer);
                }
            }
        };
        let answer = tokio::time::timeout(ANSWER, talk).await.ok().flatten();
        let mut answer = answer.ok_or("Eski servis yanıt vermedi.")?;
        match answer["kind"].as_str() {
            Some("reply") => Ok(answer["reply"].take()),
            _ => Err(format!(
                "Eski servis kabul etmedi: {}",
                answer["message"].as_str().unwrap_or("nedeni bilinmiyor")
            )),
        }
    }

    /// Kimlik, ad ve durum.
    async fn servers(&mut self) -> Result<Vec<(String, String, String)>, String> {
        let answer = self.ask(json!({"ask": "servers"})).await?;
        let servers = answer["servers"].as_array();
        let text = |server: &Value, key: &str| Some(server[key].as_str()?.to_owned());
        let read = |s: &Value| Some((text(s, "id")?, text(s, "name")?, text(s, "state")?));
        // Anlaşılmayan yanıtta "açık sunucu yok" sanılmasın.
        servers
            .and_then(|servers| servers.iter().map(read).collect())
            .ok_or_else(|| "Eski servisin sunucuları okunamadı.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_compared_as_numbers() {
        assert_eq!(numbers("0.10.2"), [0, 10, 2]);
        assert!(numbers("0.10.0") > numbers("0.9.9"));
        assert_eq!(numbers("1.2"), numbers("1.2.0"));
        assert_eq!(numbers(""), [0; 3]);
        let age = |protocol, version: &str| {
            let version = version.to_owned();
            let (port, pid) = (1, 1);
            let about = About {
                port,
                protocol,
                version,
                pid,
            };
            about.age()
        };
        let ours = env!("CARGO_PKG_VERSION");
        assert_eq!(age(PROTOCOL, ours), Ordering::Equal);
        assert_eq!(age(PROTOCOL, "0.0.0"), Ordering::Less);
        assert_eq!(age(PROTOCOL, "999.0.0"), Ordering::Greater);
        assert_eq!(age(PROTOCOL - 1, "999.0.0"), Ordering::Less);
        assert_eq!(age(PROTOCOL + 1, "0.0.1"), Ordering::Greater);
    }
}
