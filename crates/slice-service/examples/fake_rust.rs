//! Testler için sahte SteamCMD ve sahte Rust sunucusu. Oyundan hiçbir şey içermez; yazdığı
//! satırlar gerçek programların 30 Aralık 2026'daki satırlarına benzer.
//!
//! SteamCMD iken davranışını kurulum klasörünün yanındaki `sahte-steam.txt` belirler, sonra o
//! klasöre kendisini `RustDedicated` adıyla kopyalar.
//!
//! Windows dosyaları istenirse (Mac'teki gibi Wine ile) adı `RustDedicated.exe` olur.
//!
//! Sunucu iken davranışını çalışma dizinindeki `sahte.txt` belirler; argümanlarını `args.txt`,
//! kaydettiğini `kayit.txt` dosyasına yazar.

#[path = "../tests/ortak/derleme.rs"]
mod derleme;

use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::Path,
    process::exit,
    sync::{Arc, Mutex},
    time::Duration,
};

use futures_util::{SinkExt, StreamExt};
use tokio::sync::{broadcast, watch};
use tokio_tungstenite::tungstenite::{
    Message,
    handshake::server::{ErrorResponse, Request, Response},
};

const GAME: &str = if cfg!(windows) {
    "RustDedicated.exe"
} else {
    "RustDedicated"
};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|arg| arg == "--bekle") {
        std::thread::sleep(Duration::from_secs(60));
    } else if args.iter().any(|arg| arg == "+app_info_print") {
        // Çalışma dizini `<veri klasörü>/steam/komut`.
        let build = latest(Path::new("../.."));
        println!(
            "\"branches\"\n{{\n\"public\"\n{{\n\"buildid\"\t\t\"{build}\"\n\"timeupdated\"\t\t\"{}\"\n}}\n}}",
            fs::read_to_string("../../yayim.txt").unwrap_or_else(|_| "1".into())
        );
    } else if args.iter().any(|arg| arg == "+app_update") {
        steam(&args);
    } else {
        tokio::runtime::Runtime::new().unwrap().block_on(game(args));
    }
}

/// Gerçek sunucunun varsayılanları.
const SETTINGS: [(&str, &str); 13] = [
    ("server.hostname", ""),
    (
        "server.description",
        "No server description has been provided.",
    ),
    ("server.headerimage", ""),
    ("server.url", ""),
    ("server.pve", "False"),
    ("env.progresstime", "True"),
    ("decay.upkeep", "True"),
    ("server.radiation", "True"),
    ("server.events", "True"),
    ("env.daylength", "80"),
    ("server.idlekick", "30"),
    ("relationshipmanager.maxteamsize", "8"),
    ("decay.scale", "1"),
];

struct Game {
    settings: std::sync::Mutex<std::collections::HashMap<String, String>>,
    /// Bağlı konsollara giden iletiler.
    console: broadcast::Sender<String>,
    ready: watch::Sender<bool>,
    order: String,
}

fn message(id: i64, kind: &str, text: &str) -> String {
    serde_json::json!({"Message": text, "Identifier": id, "Type": kind, "Stacktrace": ""})
        .to_string()
}

impl Game {
    fn log(&self, kind: &str, text: &str) {
        println!("{text}");
        let _ = self.console.send(message(0, kind, text));
    }

    /// Komutun yanıtları; bilinmeyene hiç yoktur.
    fn answer(&self, id: i64, command: &str) -> Vec<String> {
        let one = |text: &str| vec![message(id, "Generic", text)];
        let real = |text: &str| {
            let value: serde_json::Value = serde_json::from_str(text).unwrap();
            one(value["Message"].as_str().unwrap())
        };
        match command {
            "server.save" | "quit" => {
                let mut file = fs::File::options()
                    .create(true)
                    .append(true)
                    .open("kayit.txt")
                    .unwrap();
                writeln!(file, "{command}").unwrap();
                fs::create_dir_all("server/dunya").unwrap();
                fs::write("server/dunya/x.sav", "dünya").unwrap();
                ["Saved 987 ents", "Saving complete", ""]
                    .map(|text| message(id, "Generic", text))
                    .into()
            }
            "playerlist" => {
                let list = fs::read_to_string("oyuncular.json").unwrap_or_else(|_| "[]".into());
                one(&list)
            }
            "server.playerlistpos" => one(
                "SteamID DisplayName POS ROT \n76561198000000001 Ali Veli (0.00, 60.00, -300.00) (1.00, 0.00, 0.00) \n",
            ),
            "status" => one(
                "hostname: x\n\nid                name      ping connected addr owner violation \
                 kicks entityId \n76561198000000001 \"Ali Veli\" 42 60s 1.2.3.4:5 0.0 0 12299 \n",
            ),
            "entity.find_entity player/player" => {
                real(include_str!("../tests/veri-rust/find_player.jsonl"))
            }
            "entity.find_entity content/vehicles" => {
                real(include_str!("../tests/veri-rust/find_cargo.jsonl"))
            }
            "entity.find_entity cupboard.tool" => {
                real(include_str!("../tests/veri-rust/find_cupboard.jsonl"))
            }
            _ if command.starts_with("entity.find_entity") => {
                real(include_str!("../tests/veri-rust/find_heli.jsonl"))
            }
            "world.monuments" => real(include_str!("../tests/veri-rust/monuments.jsonl")),
            "serverinfo" => real(include_str!("../tests/veri-rust/serverinfo.jsonl")),
            "server.writecfg" => {
                fs::create_dir_all("server/dunya/cfg").unwrap();
                let bans = fs::read_to_string("yasak.txt").unwrap_or_default();
                fs::write("server/dunya/cfg/bans.cfg", bans).unwrap();
                let staff = fs::read_to_string("yetkili.txt").unwrap_or_default();
                fs::write("server/dunya/cfg/users.cfg", staff).unwrap();
                one("Config Saved")
            }
            "bans" => {
                let bans = fs::read_to_string("yasak.txt").unwrap_or_default();
                let bans = bans.lines().map(|line| {
                    let id: u64 = line.split(' ').nth(1).unwrap().parse().unwrap();
                    let text = |at| line.split('"').nth(at);
                    serde_json::json!({"steamid": id, "group": "Banned", "username": text(1),
                        "notes": text(3), "expiry": -1})
                });
                one(&serde_json::Value::from_iter(bans).to_string())
            }
            _ if command.starts_with("kick 76561198000000001 ") => {
                fs::write("oyuncular.json", "[]").unwrap();
                fs::write("atilan.txt", command).unwrap();
                one("Kicked: Ali Veli")
            }
            _ if command.starts_with("kick ") => one("Player not found"),
            // Gerçeğinin üç yanıtı; verdiğini günlüğe yazar, o da yanıt olarak gelir.
            _ if command.starts_with("inventory.giveto ") => {
                let words: Vec<&str> = command.split(' ').collect();
                match (words[1], words[2], words[3]) {
                    ("76561198000000001", "wood", "6400") => {
                        one("Couldn't give item (inventory full?)")
                    }
                    ("76561198000000001", "wood", n) => {
                        one(&format!(" [ServerVar] giving Ali Veli {n} x Wood"))
                    }
                    ("76561198000000001", ..) => one("Invalid Item!"),
                    _ => one("Couldn't find player!"),
                }
            }
            _ if command.starts_with("banid ") => {
                let id = command.split(' ').nth(1).unwrap();
                let old = fs::read_to_string("yasak.txt").unwrap_or_default();
                if old.contains(id) {
                    return one(&format!("User {id} is already banned"));
                }
                fs::write("yasak.txt", format!("{old}{command} -1\n")).unwrap();
                one(&format!("Banned User: {id}"))
            }
            _ if command.starts_with("unban ") => {
                let id = command.split(' ').nth(1).unwrap();
                let old = fs::read_to_string("yasak.txt").unwrap_or_default();
                let left: String = (old.lines())
                    .filter(|line| !line.contains(id))
                    .map(|line| format!("{line}\n"))
                    .collect();
                if left == old {
                    return one(&format!("User {id} isn't banned"));
                }
                fs::write("yasak.txt", left).unwrap();
                one(&format!("Unbanned User: {id}"))
            }
            // Ayarlar: `ad` okur, `ad "değer"` yazar. Gerçeği gibi yalnız bellekte durur.
            _ if SETTINGS
                .iter()
                .any(|(name, _)| command.split(' ').next() == Some(name)) =>
            {
                let (name, new) = match command.split_once(' ') {
                    Some((name, new)) => (name, Some(new.trim_matches('"'))),
                    None => (command, None),
                };
                let mut now = self.settings.lock().unwrap();
                if let Some(new) = new {
                    let new = match new {
                        "true" => "True",
                        "false" => "False",
                        new => new,
                    };
                    now.insert(name.to_owned(), new.to_owned());
                }
                let usual = SETTINGS.iter().find(|(known, _)| *known == name).unwrap().1;
                let value = now.get(name).map_or(usual, String::as_str);
                one(&format!("{name}: \"{value}\""))
            }
            // `ihbar <satır>`: oyuncu ihbar etmiş gibi günlüğe yazar.
            _ if command.starts_with("ihbar ") => {
                self.log("Generic", &command[6..]);
                Vec::new()
            }
            // Gerçeği gibi: biri ötekinin yerine geçer, `users.cfg` ancak `writecfg` ile yazılır.
            _ if [
                "ownerid ",
                "moderatorid ",
                "removeowner ",
                "removemoderator ",
            ]
            .iter()
            .any(|start| command.starts_with(start)) =>
            {
                let id = command.split(' ').nth(1).unwrap();
                let old = fs::read_to_string("yetkili.txt").unwrap_or_default();
                let mut left: String = (old.lines())
                    .filter(|line| !line.contains(id))
                    .map(|line| format!("{line}\n"))
                    .collect();
                if !command.starts_with("remove") {
                    left += &format!("{command}\n");
                }
                fs::write("yetkili.txt", left).unwrap();
                one("tamam")
            }
            _ if command.starts_with("say ") => {
                let said = serde_json::json!({"Channel": 2, "Message": &command[4..],
                    "UserId": "0", "Username": "SERVER", "Color": "#eee", "Time": 1});
                vec![
                    message(-1, "Chat", &said.to_string()),
                    message(id, "Generic", ""),
                ]
            }
            "steam-kes" => {
                self.log("Warning", "SteamServer Disconnected (NoConnection)");
                Vec::new()
            }
            "steam-ver" => {
                self.log("Generic", "SteamServer Connected");
                Vec::new()
            }
            "derle" => {
                BROKEN.iter().for_each(|line| self.log("Error", line));
                Vec::new()
            }
            _ if command.starts_with("c.setmodule ") || command.starts_with("c.loadmodule ") => {
                one(&module(command))
            }
            // Gerçeği de yeniden yüklemenin satırlarını yanıt olarak verir.
            _ if command.starts_with("c.reload ") => {
                fs::write("yeniden.txt", command).unwrap();
                one("Loaded plugin Köy Meydanı v1.1.0 by Ayşe [66ms]")
            }
            "oxide.reload KoyMeydani" => {
                fs::write("yeniden.txt", command).unwrap();
                one("Loaded plugin Köy Meydanı v1.1.0 by Ayşe")
            }
            "oxide.unload KoyMeydani" => {
                fs::write("yeniden.txt", command).unwrap();
                one("Unloaded plugin Köy Meydanı v1.1.0 by Ayşe")
            }
            "oxide.derle" => one(
                "Error while compiling KoyMeydani: Cannot implicitly convert | Line: 7, Pos: 24",
            ),
            "uzun" => one(&"satır\n".repeat(2000)),
            "version" => one("Protocol: 2638.291.1\nBranch: release"),
            _ => Vec::new(),
        }
    }
}

/// Oyunun içindeki uç gibi (`rustagent/`): tek oyuncunun çantasını tutar.
fn live() {
    use std::io::{BufRead, BufReader};
    const ALI: &str = "76561198000000001";
    let door = fs::read_to_string(std::env::var("SLICE_CANLI").unwrap()).unwrap();
    let (port, secret) = door.trim().split_once('\n').unwrap();
    let mut out = std::net::TcpStream::connect(format!("127.0.0.1:{port}")).unwrap();
    writeln!(out, "{secret}\nH\ttick\ttrue").unwrap();
    let mut bag: BTreeMap<i32, String> = BTreeMap::from([(0, "rock 1".to_owned())]);
    let mut picked = false;
    let lines = BufReader::new(out.try_clone().unwrap()).lines();
    for line in lines.map_while(Result::ok) {
        let parts: Vec<&str> = line.split('\t').collect();
        let mut done = "done";
        match parts[..] {
            ["W", "1"] => {
                writeln!(out, "V\t{ALI}\t60.5\t250\t99\nP\t{ALI}\t5\t60\t-7\t90\nG").unwrap();
            }
            ["S", who] => picked = who == ALI,
            ["I", _, ALI, slot, new, count, was, had] => {
                let slot = slot.parse().unwrap();
                let there = bag.get(&slot).cloned().unwrap_or(" 0".into());
                if there != format!("{was} {had}") {
                    done = "changed";
                } else if new.is_empty() {
                    bag.remove(&slot);
                } else {
                    bag.insert(slot, format!("{new} {count}"));
                }
            }
            ["M", _, ALI, from, to] => {
                let (from, to) = (from.parse().unwrap(), to.parse().unwrap());
                let (one, other) = (bag.remove(&from), bag.remove(&to));
                bag.extend(one.map(|item| (to, item)));
                bag.extend(other.map(|item| (from, item)));
            }
            ["V", _, ALI, health, food, water] => {
                writeln!(out, "V\t{ALI}\t{health}\t{food}\t{water}").unwrap();
            }
            _ => {}
        }
        if matches!(parts[0], "I" | "M" | "V") {
            writeln!(out, "R\t{}\t{done}", parts[1]).unwrap();
        }
        if picked && parts[0] != "V" && parts[0] != "W" {
            let items: String = bag.iter().map(|(k, v)| format!("{k} {v};")).collect();
            writeln!(out, "E\t{ALI}\t{items}").unwrap();
        }
    }
}

/// Carbon gibi: açıp kapatınca bellektekini dosyaya yazar, dosyayı yalnız istenince okur.
fn module(command: &str) -> String {
    static KEPT: Mutex<BTreeMap<String, serde_json::Value>> = Mutex::new(BTreeMap::new());
    let words: Vec<&str> = command.split(' ').collect();
    let args: Vec<String> = std::env::args().collect();
    let root = after(&args, "-carbon.rootdir").unwrap();
    let path = Path::new(root).join(format!("modules/{}/config.json", words[1]));
    let read = || {
        let text = fs::read_to_string(&path).unwrap_or("{}".into());
        serde_json::from_str::<serde_json::Value>(&text).unwrap()
    };
    let mut kept = KEPT.lock().unwrap();
    let json = kept.entry(words[1].into()).or_insert_with(read);
    if words[0] == "c.loadmodule" {
        *json = read();
        return format!("Reloaded '{}' module config & data.", words[1]);
    }
    let on = words[2] == "1";
    if json["Enabled"] == on {
        return format!("{} is already set.", words[1]);
    }
    json["Enabled"] = on.into();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, json.to_string()).unwrap();
    format!("{} marked.", words[1])
}

/// Carbon'un gerçek satırları.
const BROKEN: [&str; 3] = [
    "Failed compiling 'KoyMeydani.cs':",
    "  1. Cannot implicitly convert type 'string' to 'int' [CS0029]",
    "     (KoyMeydani 121 line 7)",
];

async fn game(args: Vec<String>) {
    let exe = std::env::current_exe().unwrap();
    fs::write("program.txt", exe.to_str().unwrap()).unwrap();
    // Oxide'ın kopyası sunucunun kendi klasöründe açılır.
    let own = exe.parent().unwrap().ends_with("oxide-oyun");
    if own {
        let heart = exe.with_file_name("RustDedicated_Data/Managed/Oxide.Core.dll");
        assert!(heart.is_file() && !exe.with_file_name("winhttp.dll").exists());
        // Oxide bilinmeyeni kendi varsayılanıyla kurar.
        fs::create_dir_all("oxide/plugins").unwrap();
    }
    if !own && exe.extension().is_some_and(|end| end == "exe") {
        // Windows sunucusu oyunun klasöründe açılır, verisinin yeri kimlikte yazar.
        let folder = after(&args, "+server.identity")
            .and_then(|identity| {
                identity
                    .strip_prefix("../../")?
                    .strip_suffix("/server/dunya")
            })
            .expect("kimlik sunucunun klasörünü göstermiyor");
        assert!(Path::new("Bundles/Bundles").is_file());
        std::env::set_current_dir(Path::new("..").join(folder)).unwrap();
    }
    fs::write("args.txt", args.join("\n")).unwrap();
    let hook = std::env::var("DOORSTOP_TARGET_ASSEMBLY").unwrap_or_default();
    fs::write("kanca.txt", hook).unwrap();
    assert!(Path::new("Bundles/Bundles").is_file());
    assert!(Path::new("cfg/ai/bot").is_file());
    let order = fs::read_to_string("sahte.txt").unwrap_or_default();
    let order = order.trim().to_owned();
    println!("[UnityMemory] motorun ayrıntısı");
    println!("Bootstrap Startup");
    if order == "canli" {
        std::thread::spawn(live);
    }
    // Oyun açılırken yetkilileri dosyadan okur.
    if let Ok(staff) = fs::read_to_string("server/dunya/cfg/users.cfg") {
        fs::write("yetkili.txt", staff).unwrap();
    }
    let forever = || std::future::pending::<()>();
    if order == "bozuk" {
        println!("Couldn't load root AssetBundle - /x/Bundles/Bundles");
        return forever().await;
    }
    let port = after(&args, "+rcon.port").unwrap();
    let listener = tokio::net::TcpListener::bind(format!("127.0.0.1:{port}"))
        .await
        .unwrap();
    if order == "derlenmez" {
        BROKEN.iter().for_each(|line| println!("{line}"));
    }
    println!("WebSocket RCON Started on 127.0.0.1:{port}");
    let game = Arc::new(Game {
        settings: Default::default(),
        console: broadcast::channel(1024).0,
        ready: watch::channel(false).0,
        order,
    });
    let password = after(&args, "+rcon.password").unwrap().to_owned();
    let shared = game.clone();
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            tokio::spawn(client(shared.clone(), socket, password.clone()));
        }
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    game.log("Generic", "[2.5s] Loading Monument Prefabs");
    match game.order.as_str() {
        "port-dolu" => {
            println!("Couldn't create server on port 28215 (Startup Error)");
            return forever().await;
        }
        "yavas" => return forever().await,
        "coker" => {
            println!("NullReferenceException: sahte hata");
            exit(3);
        }
        _ => {}
    }
    if game.order == "eski-kayit" {
        game.log(
            "Warning",
            "Couldn't load server/dunya/y.sav - file doesn't exist",
        );
    }
    game.log("Warning", "Missing EnvSync - creating");
    game.log("Generic", "Server startup complete");
    game.ready.send_replace(true);
    if game.order == "steam-yok" {
        game.log("Warning", "SteamServer Connection Failure (NoConnection)");
    } else {
        game.log("Generic", "SteamServer Connected");
    }
    forever().await;
}

async fn client(game: Arc<Game>, socket: tokio::net::TcpStream, password: String) {
    #[allow(clippy::result_large_err)] // Kütüphanenin istediği imza.
    let check = |request: &Request, response: Response| {
        if request.uri().path() == format!("/{password}") {
            Ok(response)
        } else {
            Err(ErrorResponse::new(None))
        }
    };
    let Ok(socket) = tokio_tungstenite::accept_hdr_async(socket, check).await else {
        return;
    };
    let (mut send, mut receive) = socket.split();
    let mut console = game.console.subscribe();
    let mut ready = game.ready.subscribe();
    loop {
        tokio::select! {
            Ok(text) = console.recv() => {
                if send.send(Message::text(text)).await.is_err() {
                    return;
                }
            }
            Some(Ok(Message::Text(text))) = receive.next(), if *ready.borrow() => {
                let asked: serde_json::Value = serde_json::from_str(&text).unwrap();
                let id = asked["Identifier"].as_i64().unwrap();
                let command = asked["Message"].as_str().unwrap();
                if command == "kopar" {
                    return;
                }
                if game.order == "kaydetmez" && matches!(command, "server.save" | "quit") {
                    continue;
                }
                if command.starts_with("c.") && command.contains("module StackManager") {
                    // Gerçeğinde ilk satır, dosya yazılmadan gelir.
                    let early = message(id, "Generic", "Rolling back item manager");
                    let _ = send.send(Message::text(early)).await;
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                for text in game.answer(id, command) {
                    if send.send(Message::text(text)).await.is_err() {
                        return;
                    }
                }
                if command == "quit" {
                    // Gerçeği de kendini böyle öldürüyor.
                    println!("[Raknet] Server Shutting Down (quit)");
                    let me = sysinfo::Pid::from_u32(std::process::id());
                    let mut system = sysinfo::System::new().unwrap();
                    system.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[me]), true);
                    system.process(me).unwrap().kill();
                    exit(1);
                }
            }
            _ = ready.changed() => {}
            else => return,
        }
    }
}

/// Steam'deki güncel yapı; testler `guncel.txt` ile yükseltir.
fn latest(home: &Path) -> String {
    fs::read_to_string(home.join("guncel.txt")).unwrap_or_else(|_| "27502668".into())
}

fn after<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    let at = args.iter().position(|arg| arg == name)?;
    args.get(at + 1).map(String::as_str)
}

fn steam(args: &[String]) {
    let folder = Path::new(after(args, "+force_install_dir").unwrap());
    let beside = folder.parent().unwrap();
    assert_eq!(after(args, "+login"), Some("anonymous"));
    assert_eq!(after(args, "+app_update"), Some("258550"));
    println!("Redirecting stderr to 'x'");
    println!("\u{1b}[0mConnecting anonymously to Steam Public...\u{1b}[0mOK");
    let step = |part: f32| {
        println!("\u{1b}[0m Update state (0x61) downloading, progress: {part:.2} (1 / 5595739994)");
    };
    let order = fs::read_to_string(beside.join("sahte-steam.txt")).unwrap_or_default();
    match order.trim() {
        "dolu" => {
            println!("\u{1b}[0mError! App '258550' state is 0x202 after update job.");
            exit(8);
        }
        "kopuk" => {
            // Yalnızca ilk deneme kopar.
            fs::remove_file(beside.join("sahte-steam.txt")).unwrap();
            step(12.5);
            println!("\u{1b}[0mError! App '258550' state is 0x602 after update job.");
            exit(8);
        }
        "takil" => {
            step(40.0);
            // Gerçek `steamcmd.sh` gibi asıl iş çocukta.
            let child = std::process::Command::new(std::env::current_exe().unwrap())
                .arg("--bekle")
                .spawn()
                .unwrap();
            fs::write(beside.join("cocuk.txt"), child.id().to_string()).unwrap();
            let _ = { child }.wait();
            return;
        }
        _ => {}
    }
    for part in [0.0, 33.0, 66.0, 99.68] {
        step(part);
    }
    fs::create_dir_all(folder.join("Bundles")).unwrap();
    fs::create_dir_all(folder.join("steamapps")).unwrap();
    fs::write(folder.join("Bundles/Bundles"), "sahte").unwrap();
    fs::create_dir_all(folder.join("Bundles/items")).unwrap();
    let wood = r#"{"shortname": "wood", "Name": "Wood", "stackable": 1000}"#;
    fs::write(folder.join("Bundles/items/wood.json"), wood).unwrap();
    let managed = folder.join("RustDedicated_Data/Managed");
    fs::create_dir_all(&managed).unwrap();
    // Oyunun kodu her yapıda değişir.
    let build = fs::read_to_string(folder.join("../sahte-kod.txt")).unwrap_or("1".into());
    let heart = derleme::assembly(build.trim().parse().unwrap());
    fs::write(managed.join("Assembly-CSharp.dll"), heart).unwrap();
    fs::create_dir_all(folder.join("cfg/ai")).unwrap();
    fs::write(folder.join("cfg/ai/bot"), "sahte").unwrap();
    let foreign = after(args, "+@sSteamCmdForcePlatformType") == Some("windows");
    let game = if foreign { "RustDedicated.exe" } else { GAME };
    // Güncellerken eskisinin yerine geçer.
    let _ = fs::remove_file(folder.join(game));
    fs::copy(std::env::current_exe().unwrap(), folder.join(game)).unwrap();
    println!("\u{1b}[0m Update state (0x81) verifying update, progress: 50.00 (1 / 2)");
    fs::write(
        folder.join("steamapps/appmanifest_258550.acf"),
        format!(
            "\"AppState\"\n{{\n\t\"StateFlags\"\t\t\"4\"\n\t\"buildid\"\t\t\"{}\"\n}}\n",
            latest(beside)
        ),
    )
    .unwrap();
    let count = fs::read_to_string(beside.join("kurulum.txt")).unwrap_or_default();
    fs::write(beside.join("kurulum.txt"), count + "x").unwrap();
    println!("\u{1b}[0mSuccess! App '258550' fully installed.");
}
