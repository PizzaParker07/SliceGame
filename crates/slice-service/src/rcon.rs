//! Rust sunucusunun WebRCON'u: `ws://127.0.0.1:<port>/<parola>`.
//!
//! Bir komuta birden çok ileti gelebilir, bilinmeyen komuta hiç gelmez, açılış bitmeden hiçbirine
//! gelmez. O yüzden burada yanıt beklenmez: gelen her ileti numarasıyla birlikte yukarı verilir.

use std::{path::Path, time::Duration};

use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use tokio::{sync::mpsc, task::JoinHandle, time::Instant};
use tokio_tungstenite::{connect_async_with_config, tungstenite};

use crate::{
    Result,
    files::{self, random_hex},
};

const ACCESS: &str = "slice-rcon.json";
/// Sunucu aynı adresten bir saniye geçmeden ikinci bağlantıyı almıyor.
const AGAIN: Duration = Duration::from_millis(1500);

/// Bağlanmak için gerekenler. Servis çökerse arkada kalan sunucuya bununla ulaşılır.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Access {
    pub port: u16,
    /// Sunucu listesinin portu; başka sunucu bunu seçmesin.
    pub query: u16,
    pub password: String,
}

impl Access {
    pub fn read(folder: &Path) -> Option<Self> {
        let text = std::fs::read(folder.join(ACCESS)).ok()?;
        serde_json::from_slice(&text).ok()
    }

    /// Parola sunucuya özeldir ve kalıcıdır, port her açılışta yeniden seçilir.
    pub fn renew(folder: &Path, port: u16, query: u16) -> Result<Self> {
        let old = Self::read(folder).map(|access| access.password);
        let good = |text: &String| text.len() == 48 && text.bytes().all(|b| b.is_ascii_hexdigit());
        let password = match old.filter(good) {
            Some(password) => password,
            None => random_hex(24)?,
        };
        let access = Self {
            port,
            query,
            password,
        };
        let text = serde_json::to_vec(&access).map_err(|e| e.to_string())?;
        files::write_atomic(&folder.join(ACCESS), &text)?;
        Ok(access)
    }

    fn url(&self) -> String {
        format!("ws://127.0.0.1:{}/{}", self.port, self.password)
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Message {
    /// Komutun numarası. 0 günlük satırı, -1 sohbet.
    pub identifier: i64,
    #[serde(rename = "Message")]
    pub text: String,
    /// "Generic", "Warning", "Error", "Chat"
    #[serde(rename = "Type", default)]
    pub kind: String,
}

#[derive(Debug, PartialEq)]
pub enum News {
    Open,
    Message(Message),
    Closed,
}

/// Koparsa kendiliğinden yeniden bağlanır. Düşünce bağlantı kapanır.
pub struct Link {
    commands: mpsc::Sender<String>,
    pub news: mpsc::Receiver<News>,
    task: JoinHandle<()>,
}

impl Link {
    pub fn open(access: &Access) -> Self {
        let (commands, asked) = mpsc::channel(256);
        let (send, news) = mpsc::channel(1024);
        let task = tokio::spawn(keep(access.url(), asked, send));
        Self {
            commands,
            news,
            task,
        }
    }

    /// `false`: kuyruk dolu. Bağlantı yokken yollanan komut atılır.
    pub fn ask(&self, id: i64, command: &str) -> bool {
        let text = serde_json::json!({
            "Identifier": id, "Message": command, "Name": "SliceGame",
        });
        self.commands.try_send(text.to_string()).is_ok()
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn keep(url: String, mut asked: mpsc::Receiver<String>, news: mpsc::Sender<News>) {
    // Bütün varlıkların dökümü megabaytlarca olabilir.
    let limits = tungstenite::protocol::WebSocketConfig::default()
        .max_message_size(Some(64 << 20))
        .max_frame_size(Some(64 << 20));
    loop {
        let link = connect_async_with_config(&url, Some(limits), true);
        if let Ok(Ok((mut socket, _))) = tokio::time::timeout(Duration::from_secs(10), link).await {
            // Kopukken yazılanlar bayattır.
            while asked.try_recv().is_ok() {}
            if news.send(News::Open).await.is_err() {
                return;
            }
            loop {
                tokio::select! {
                    command = asked.recv() => {
                        let Some(command) = command else { return };
                        if socket.send(tungstenite::Message::text(command)).await.is_err() {
                            break;
                        }
                    }
                    frame = socket.next() => match frame {
                        Some(Ok(tungstenite::Message::Text(text))) => {
                            if let Ok(message) = serde_json::from_str(&text)
                                && news.send(News::Message(message)).await.is_err()
                            {
                                return;
                            }
                        }
                        Some(Ok(_)) => {}
                        Some(Err(_)) | None => break,
                    },
                }
            }
            if news.send(News::Closed).await.is_err() {
                return;
            }
        }
        tokio::time::sleep(AGAIN).await;
    }
}

/// Arkada kalan sunucuyu kapattırır; `quit` dünyayı kendisi kaydeder. Yalnızca isteği iletir.
/// Açılışı bitmemiş sunucu yanıt vermez, o zaman `patience` dolunca döner.
pub async fn quit(folder: &Path, patience: Duration) -> bool {
    let Some(access) = Access::read(folder) else {
        return false;
    };
    let mut link = Link::open(&access);
    let end = Instant::now() + patience;
    let mut asked = false;
    while let Ok(Some(news)) = tokio::time::timeout_at(end, link.news.recv()).await {
        match news {
            News::Open => {
                link.ask(1, "quit");
                asked = true;
            }
            News::Closed if asked => return true,
            News::Message(_) | News::Closed => {}
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::Temporary;

    #[test]
    fn real_messages_are_read() {
        let text = include_str!("../tests/veri-rust/kendiliginden.jsonl");
        let message: Message = serde_json::from_str(text).unwrap();
        assert_eq!((message.identifier, message.kind.as_str()), (-1, "Chat"));
        let text = include_str!("../tests/veri-rust/bans.jsonl");
        let message: Message = serde_json::from_str(text).unwrap();
        assert_eq!((message.identifier, message.text.as_str()), (9, ""));
    }

    #[test]
    fn the_password_is_long_and_stays() {
        let name = format!("slice-rcon-{}", random_hex(8).unwrap());
        let folder = Temporary(std::env::temp_dir().join(name));
        std::fs::create_dir_all(&folder.0).unwrap();
        let first = Access::renew(&folder.0, 1, 5).unwrap();
        assert_eq!(first.password.len(), 48);
        let second = Access::renew(&folder.0, 2, 5).unwrap();
        assert_eq!((second.port, &second.password), (2, &first.password));
        // Kısa ya da yola sızabilecek parola kabul edilmez.
        std::fs::write(
            folder.0.join(ACCESS),
            r#"{"port":1,"query":5,"password":"../x"}"#,
        )
        .unwrap();
        assert_eq!(Access::renew(&folder.0, 3, 5).unwrap().password.len(), 48);
    }
}
