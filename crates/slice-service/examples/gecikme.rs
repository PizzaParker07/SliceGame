//! Haritanın gecikmesini gerçek sunucuda ölçer: konsoldan blok koyar, kırar; diske yazılmasını,
//! karo haberini ve 3B parçanın değişmesini bekler. Servis ve sunucu açık olmalı, yerin chunk'ı
//! yüklü olmalı (oyuncu yakında ya da `forceload`). Dünyayı değiştirir, deneme sunucusunda kullan.
//!
//! `cargo run --release -p slice-service --example gecikme -- <sunucu> <dünya> <x> <y> <z>
//! [ev klasörü]`

use std::{
    fs,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use futures_util::{SinkExt, StreamExt};
use slice_proto::{Ask, Event, PROTOCOL, Reply, ServerId, ToClient, ToService};
use tokio_tungstenite::{connect_async, tungstenite::Message};

type Failure = Box<dyn std::error::Error>;

/// Sığmayan değişiklik bu kadar beklenir.
const PATIENCE: Duration = Duration::from_secs(150);
const USAGE: &str = "Kullanım: gecikme <sunucu> <overworld|nether|end> <x> <y> <z> [ev klasörü]";

/// Bölge dosyasında chunk'ın yeri ve yazılma zamanı.
fn entry(region: &Path, x: i32, z: i32) -> Option<[u8; 8]> {
    let (cx, cz) = (x >> 4, z >> 4);
    let mut file = fs::File::open(region.join(format!("r.{}.{}.mca", cx >> 5, cz >> 5))).ok()?;
    let at = ((cz & 31) * 32 + (cx & 31)) as u64 * 4;
    let mut entry = [0; 8];
    for (half, page) in entry.as_chunks_mut::<4>().0.iter_mut().zip([0, 4096]) {
        file.seek(SeekFrom::Start(page + at)).ok()?;
        file.read_exact(half).ok()?;
    }
    Some(entry)
}

fn region(folder: &Path, world: &str) -> Option<PathBuf> {
    let (new, old) = match world {
        "overworld" => ("overworld", ""),
        "nether" => ("the_nether", "DIM-1"),
        _ => ("the_end", "DIM1"),
    };
    let properties = fs::read_to_string(folder.join("server.properties")).ok()?;
    let mut lines = properties.lines();
    let name = lines.find_map(|line| line.strip_prefix("level-name="));
    let world = folder.join(name.unwrap_or("world").trim());
    let new = world.join("dimensions/minecraft").join(new).join("region");
    Some(if new.is_dir() {
        new
    } else {
        world.join(old).join("region")
    })
}

#[tokio::main]
async fn main() -> Result<(), Failure> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [server, world, x, y, z, rest @ ..] = &args[..] else {
        return Err(USAGE.into());
    };
    let (x, y, z): (i32, i32, i32) = (x.parse()?, y.parse()?, z.parse()?);
    let home = match rest.first() {
        Some(home) => PathBuf::from(home),
        None => slice_service::files::home()?,
    };
    let about: serde_json::Value = serde_json::from_slice(&fs::read(home.join("service.json"))?)?;
    let port = about["port"].as_u64().ok_or("service.json bozuk")?;
    let token = fs::read_to_string(home.join("token"))?.trim().to_owned();
    let folder = home.join("servers").join(server);
    let region = region(&folder, world).ok_or("dünya bulunamadı")?;
    let id = ServerId::parse(server).ok_or("sunucunun adı geçersiz")?;

    let (mut socket, _) = connect_async(format!("ws://127.0.0.1:{port}/v1")).await?;
    let mut count = 0;
    let mut message = |ask: Ask| -> Result<Message, Failure> {
        count += 1;
        let text = serde_json::to_string(&ToService { id: count, ask })?;
        Ok(Message::text(text))
    };
    let hello = Ask::Hello {
        protocol: PROTOCOL,
        token: token.clone(),
    };
    socket.send(message(hello)?).await?;
    let http = reqwest::Client::builder().no_proxy().build()?;
    let get = async |path: String| {
        let url = format!("http://127.0.0.1:{port}/v1/servers/{server}/{path}");
        let request = http
            .get(url)
            .header("authorization", format!("Bearer {token}"));
        request.send().await?.bytes().await
    };
    let (px, pz) = (x.div_euclid(32), z.div_euclid(32));
    let piece = || get(format!("worlds/{world}/solid/{px}/{pz}.bin"));
    get("look".into()).await?;
    // Harita ilk istekte açılır.
    piece().await?;
    let dimension = match world.as_str() {
        "overworld" => "overworld",
        "nether" => "the_nether",
        _ => "the_end",
    };

    let players = Ask::Players { server: id.clone() };
    socket.send(message(players)?).await?;
    let asked = Instant::now();
    while asked.elapsed() < Duration::from_secs(5) {
        let wait = tokio::time::timeout(Duration::from_secs(1), socket.next());
        let Ok(Some(got)) = wait.await else { continue };
        if let Message::Text(text) = got?
            && let Ok(ToClient::Reply {
                reply: Reply::Players { players },
                ..
            }) = serde_json::from_str(&text)
        {
            if players.is_empty() {
                println!(
                    "UYARI: içeride oyuncu yok. Servis o zaman dünyayı sık kaydettirmez; ölçülen \
                     yalnızca oyunun kendi yazmasıdır (aynı chunk ~10 sn'de bir)."
                );
            }
            break;
        }
    }

    // İstek: haberden parçanın indirilmesine kadar. Arayüz buna kendi karelerini ekler.
    println!("adım               disk     haber    istek    parça");
    // İkinci adım ilkinin ardından, 10 sn dolmadan gelir: oyunun aynı chunk'ı bekletmesi ölçülür.
    for (step, block) in ["gold_block", "air", "oak_log", "air"].iter().enumerate() {
        // Önceki adımın geç gelen haberi bu adımınki sanılmasın.
        let quiet = Instant::now();
        while quiet.elapsed() < Duration::from_millis(1500) {
            let left = Duration::from_millis(1500).saturating_sub(quiet.elapsed());
            if let Ok(Some(got)) = tokio::time::timeout(left, socket.next()).await {
                got?;
            }
        }
        let last = piece().await?;
        let before = entry(&region, x, z);
        let line = format!("execute in minecraft:{dimension} run setblock {x} {y} {z} {block}");
        let console = Ask::Console {
            server: id.clone(),
            line,
        };
        socket.send(message(console)?).await?;
        let start = Instant::now();
        let (mut disk, mut news, mut shown) = (None, None, None);
        let mut looked = Instant::now();
        // Haber geldi ama parça aynı: birkaç saniye daha bak, sonra adımı bitir.
        let mut same = None::<Instant>;
        while shown.is_none()
            && start.elapsed() < PATIENCE
            && same.is_none_or(|at| at.elapsed() < Duration::from_secs(5))
        {
            if looked.elapsed() > Duration::from_secs(15) {
                looked = Instant::now();
                get("look".into()).await?;
            }
            if disk.is_none() && entry(&region, x, z) != before {
                disk = Some(start.elapsed());
            }
            let wait = tokio::time::timeout(Duration::from_millis(50), socket.next());
            let Ok(Some(got)) = wait.await else { continue };
            let Message::Text(text) = got? else { continue };
            let Ok(ToClient::Event {
                event: Event::Tiles {
                    server: of, tiles, ..
                },
            }) = serde_json::from_str(&text)
            else {
                continue;
            };
            let ours = (x.div_euclid(128), z.div_euclid(128));
            if of != id || !tiles.iter().any(|t| t.zoom == 0 && (t.x, t.z) == ours) {
                continue;
            }
            let heard = start.elapsed();
            let now = piece().await?;
            news.get_or_insert(heard);
            if now != last {
                (news, shown) = (Some(heard), Some(start.elapsed()));
            } else if same.is_none() {
                same = Some(Instant::now());
            }
        }
        let text = |at: Option<Duration>| {
            at.map_or("-".into(), |at| format!("{:.2} sn", at.as_secs_f32()))
        };
        println!(
            "{step}. {block:<12} {:>8} {:>8} {:>8} {:>8}{}",
            text(disk),
            text(news),
            text(shown.zip(news).map(|(shown, news)| shown - news)),
            text(shown),
            if same.is_some() && shown.is_none() {
                "  parça aynı (yer görünmüyor olabilir)"
            } else {
                ""
            }
        );
        if step == 1 {
            tokio::time::sleep(Duration::from_secs(12)).await;
        }
    }
    Ok(())
}
