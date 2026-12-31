//! Testler için sahte `java`: Paper'ın konsol biçimini taklit eder. Gerçek
//! Minecraft içermez. Davranışı çalışma klasöründeki `sahte.txt` belirler.

#[path = "../tests/ortak/canta.rs"]
mod canta;

use slice_service::snbt;
use std::{
    fs,
    io::{BufRead, Write},
    process::exit,
    time::Duration,
};

const UUID: &str = "069a79f4-44e9-4726-a5be-fca90e38aaf5";

/// Satır başlığı türe göre değişir; hangi tür olduğu başlatma argümanlarından anlaşılır.
static HEADER: std::sync::OnceLock<&str> = std::sync::OnceLock::new();

/// 1.6 ve öncesi: hata çıkışına, tarihle ve kendi sözleriyle yazar.
fn ancient() -> bool {
    fs::exists("cok-eski.txt").unwrap_or(false)
}

fn info(text: &str) {
    if ancient() {
        let text = match text {
            "Saved the game" => "Saved the world",
            "Saving the game (this may take a moment!)" => "Saving...",
            "Automatic saving is now disabled" => "Turned off world auto-saving",
            "Automatic saving is now enabled" => "Turned on world auto-saving",
            "Whitelist is now turned on" => "Turned on the whitelist",
            text => text,
        };
        return eprintln!("2013-07-01 12:00:00 [INFO] {text}");
    }
    let header = HEADER.get().unwrap_or(&"[12:00:00 INFO]");
    println!("{header}: {text}");
}

/// Forge, NeoForge ve Fabric kurucusu gibi: dosyaları bulunduğu klasöre koyar.
fn install(args: &[String]) {
    let installer = fs::read_to_string("kurucu.jar").unwrap();
    println!("Downloading libraries");
    let put = |path: &str| {
        let path = std::path::Path::new(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "x").unwrap();
    };
    let words: Vec<_> = installer.split(' ').collect();
    match words.as_slice() {
        ["cokecek", ..] => {
            println!("Failed to install: disk hatası");
            exit(1);
        }
        ["eksik", ..] => {}
        ["fabric", ..] => {
            assert!(args.iter().any(|a| a == "-downloadMinecraft"), "{args:?}");
            put("./fabric-server-launch.jar");
            put("./server.jar");
        }
        [group, version] => {
            assert!(args.iter().any(|a| a == "--installServer"), "{args:?}");
            put(&format!("libraries/{group}/{version}/unix_args.txt"));
            put(&format!("libraries/{group}/{version}/win_args.txt"));
            put("./user_jvm_args.txt");
            put("./run.sh");
        }
        _ => panic!("{installer}"),
    }
    println!("The server installed successfully");
}

/// Gerçek Paper 26.3 komut yanıtlarının başına bunu koyar, eskiler koymaz.
fn reply(text: &str) {
    let old = fs::exists("eski.txt").unwrap_or(false);
    info(&format!("{}{text}", if old { "" } else { "System chat: " }));
}

/// Zorla yüklenen chunk'lar; `forceload.txt` dünyaya kaydedilmiş gibidir.
struct Land;

impl Land {
    fn execute(command: &str) {
        let words: Vec<_> = command.split(' ').collect();
        let numbers = |from: usize| -> Vec<i32> {
            let words = words[from..].iter();
            words
                .filter_map(|w| w.parse::<i32>().ok())
                .map(|n| n.div_euclid(16))
                .collect()
        };
        let world = words[2];
        if world == "minecraft:the_end" {
            reply("Unknown dimension 'minecraft:the_end'");
            return reply(&format!("...{command}<--[HERE]"));
        }
        assert_eq!(words[4], "forceload", "{command}");
        let saved = fs::read_to_string("forceload.txt").unwrap_or_default();
        let mut forced: std::collections::BTreeSet<(i32, i32)> = saved
            .lines()
            .filter_map(|l| l.split_once(' '))
            .map(|(x, z)| (x.parse().unwrap(), z.parse().unwrap()))
            .collect();
        if words[5] == "query" {
            let list: Vec<_> = forced.iter().map(|(x, z)| format!("[{x}, {z}]")).collect();
            return reply(&match list.len() {
                0 => format!("No force loaded chunks were found in {world}"),
                1 => format!("A force loaded chunk was found in {world} at: {}", list[0]),
                n => format!(
                    "{n} force loaded chunks were found in {world} at: {}",
                    list.join(", ")
                ),
            });
        }
        if words[5] == "remove" && fs::exists("birakma.txt").unwrap() {
            return reply("Unknown dimension 'x'");
        }
        let area = numbers(6);
        let mut count = 0;
        for x in area[0]..=area[2] {
            for z in area[1]..=area[3] {
                count += 1;
                if words[5] == "add" {
                    forced.insert((x, z));
                } else {
                    forced.remove(&(x, z));
                }
            }
        }
        assert!(count <= 256 && forced.len() <= 300, "{command}");
        let text: String = forced.iter().map(|(x, z)| format!("{x} {z}\n")).collect();
        fs::write("forceload.txt", text).unwrap();
        let word = if words[5] == "add" {
            "Marked"
        } else {
            "Unmarked"
        };
        reply(&format!(
            "{word} {count} chunks in {world} from [0, 0] to [1, 1] to be force loaded"
        ));
    }
}

/// Oyunun belleğinde bekleyen değişiklik: `bekleyen/` içindekiler kayıtla dünyaya geçer.
fn save_waiting() {
    let Ok(waiting) = fs::read_dir("bekleyen") else {
        return;
    };
    let region = "world/dimensions/minecraft/the_nether/region";
    fs::create_dir_all(region).unwrap();
    for file in waiting.flatten() {
        let to = std::path::Path::new(region).join(file.file_name());
        fs::rename(file.path(), to).unwrap();
    }
}

/// Dünya ilk kayıtta diske iner: doğuş noktası (-160, 48).
fn save_world() {
    let region = "world/region/r.0.0.mca";
    let write = move || {
        fs::create_dir_all("world/region").unwrap();
        fs::write(region, vec![0; 8192]).unwrap();
    };
    if ancient() {
        // Eski sürüm "bitti" dedikten sonra da yazar.
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(700));
            write();
        });
    } else if !fs::exists(region).unwrap() {
        write();
    }
    use flate2::{Compression, write::GzEncoder};
    if fs::exists("world/level.dat").unwrap() {
        return;
    }
    let mut nbt = vec![10, 0, 0, 10, 0, 4];
    nbt.extend(b"Data");
    for (name, value) in [("SpawnX", -160i32), ("SpawnZ", 48)] {
        nbt.extend([3, 0, 6]);
        nbt.extend(name.as_bytes());
        nbt.extend(value.to_be_bytes());
    }
    nbt.extend([0, 0]);
    fs::create_dir_all("world").unwrap();
    let mut out = GzEncoder::new(
        fs::File::create("world/level.dat").unwrap(),
        Compression::fast(),
    );
    out.write_all(&nbt).unwrap();
    out.finish().unwrap();
}

type Rules = std::collections::HashMap<String, String>;

/// `eski.txt` varsa eski adlar; o sürümlerde PvP ve canavarlar gamerule değildir.
fn rules() -> Rules {
    let new = [
        ("keep_inventory", "false"),
        ("mob_griefing", "true"),
        ("pvp", "true"),
        ("fire_spread_radius_around_player", "64"),
        ("random_tick_speed", "3"),
        ("players_sleeping_percentage", "100"),
        ("advance_time", "true"),
        ("advance_weather", "true"),
        ("spawn_monsters", "true"),
        ("fall_damage", "true"),
    ];
    let old = [
        ("keepInventory", "false"),
        ("mobGriefing", "true"),
        ("doFireTick", "true"),
        ("randomTickSpeed", "3"),
    ];
    let old_names = fs::exists("eski.txt").unwrap_or(false);
    let rules = if old_names { &old[..] } else { &new[..] };
    rules
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

/// 1.4.7'nin kodundaki gibi; yalnızca bu kurallar vardır.
fn old_rule(command: &str, rules: &mut Rules) {
    let known = ["keepInventory", "mobGriefing", "doFireTick"];
    let words: Vec<_> = command.split(' ').collect();
    match words[1..] {
        [name, ..] if !known.contains(&name) => {
            reply(&format!("No game rule called '{name}' is available"));
        }
        [name] => {
            let value = rules.get(name).map_or("true", String::as_str);
            reply(&format!("{name} = {value}"));
        }
        [name, value] => {
            rules.insert(name.into(), value.into());
            reply("Game rule has been updated");
        }
        _ => panic!("{command}"),
    }
}

fn flood() -> ! {
    let mut out = std::io::BufWriter::new(std::io::stdout());
    loop {
        let line = b"[12:00:00 INFO]: ThreadedAnvilChunkStorage (world): All chunks are saved\n";
        if out.write_all(line).is_err() {
            exit(1);
        }
    }
}

fn game_rule(command: &str, rules: &mut Rules) {
    let old = fs::exists("eski.txt").unwrap_or(false);
    let (word, colon) = if old {
        ("Gamerule", ":")
    } else {
        ("Game rule", "")
    };
    let mut parts = command.split(' ').skip(1);
    let name = parts.next().unwrap();
    let Some(value) = rules.get_mut(name) else {
        reply("Incorrect argument for command");
        return reply(&format!("...{command}<--[HERE]"));
    };
    match parts.next() {
        None => reply(&format!("{word} {name} is currently set to{colon} {value}")),
        Some(new) => {
            *value = new.into();
            reply(&format!("{word} {name} is now set to{colon} {value}"));
        }
    }
}

/// CoreProtect gibi: kayıttaki satırları işaretler, dünyaya dokunmaz.
fn undo(command: &str, mode: &str) {
    let undo = command.starts_with("co rollback ");
    let word = if undo { "Rollback" } else { "Restore" };
    if mode == "tanimiyor" {
        return reply("CoreProtect - User \"#tnt\" not found.");
    }
    reply(&format!("CoreProtect - {word} started on \"yaman\"."));
    reply("CoreProtect - Found 1 chunk to modify.");
    reply("CoreProtect - Modified 1/1 chunk.");
    if mode == "yarida" {
        exit(1);
    }
    let db = rusqlite::Connection::open("plugins/CoreProtect/database.db").unwrap();
    let mark = |table: &str| {
        let sql = format!("UPDATE {table} SET rolled_back = ?1 WHERE action = 0");
        db.execute(&sql, [undo]).unwrap();
    };
    mark("co_container");
    if !command.ends_with(" a:container") {
        mark("co_block");
    }
    reply("-----");
    reply(&format!("CoreProtect - {word} completed for \"yaman\"."));
    reply("CoreProtect - Modified 4 items, 3 blocks, 1 chunk.");
}

/// Oyunun içindeki aracı gibi davranır.
/// `talks`: haber de yollar; yoksa yalnızca bağlanır.
fn live(path: &str, talks: bool) {
    use std::io::{BufRead, BufReader};
    let door = fs::read_to_string(path).unwrap();
    let mut door = door.lines();
    let port: u16 = door.next().unwrap().parse().unwrap();
    let mut wire = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    writeln!(wire, "{}", door.next().unwrap()).unwrap();
    if !talks {
        std::mem::forget(wire);
        return;
    }
    writeln!(wire, "H\tblock\ttrue\nH\ttick\ttrue").unwrap();
    std::thread::spawn(move || {
        let lines = BufReader::new(wire.try_clone().unwrap()).lines();
        for line in lines.map_while(Result::ok) {
            let parts: Vec<&str> = line.split('\t').collect();
            match parts[..] {
                ["W", "1"] => writeln!(wire, "P\tAli\tminecraft:the_nether\t1.5\t64\t-2\t-90\nG"),
                ["S", player] if !player.is_empty() => {
                    writeln!(wire, "E\t{player}\t0 minecraft:apple 7;39 iron_helmet 1;")
                }
                ["M", id, "Ali", "0", "39"] => writeln!(wire, "M\t{id}\tdone"),
                ["M", id, ..] => writeln!(wire, "M\t{id}\tgone"),
                _ => Ok(()),
            }
            .unwrap();
        }
    });
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "-version") {
        eprintln!("Property settings:\n    java.specification.version = 25\n");
        return;
    }
    if args.iter().any(|a| a == "kurucu.jar") {
        return install(&args);
    }
    let at = |start: &str| args.iter().position(|a| a.contains(start));
    let memory = at("-Xmx").unwrap();
    // Kullanıcının ayarları < bizim bellek sınırımız < oyunun kendisi.
    assert!(at("@user_").is_none_or(|user| user < memory), "{args:?}");
    let forge = at("_args.txt").is_some() && at("@libraries/").is_some_and(|at| at > memory);
    if forge {
        let _ = HEADER.set("[29Dec2026 12:00:00.000] [Server thread/INFO] [net.minecraft.X/]");
    } else if !fs::read_to_string("slice.json")
        .unwrap()
        .contains("\"paper\"")
    {
        let _ = HEADER.set("[12:00:00] [Server thread/INFO]");
    }
    let mode = fs::read_to_string("sahte.txt").unwrap_or_default();
    println!("Starting org.bukkit.craftbukkit.Main");
    if !fs::read_to_string("eula.txt").is_ok_and(|t| t.contains("eula=true")) {
        info(
            "You need to agree to the EULA in order to run the server. Go to eula.txt for more info.",
        );
        return;
    }
    let door = args.iter().find_map(|a| a.strip_prefix("-javaagent:"));
    match (mode.as_str(), door.and_then(|a| a.split_once('='))) {
        // Aracı Java'yı açtırmıyor; "hep" onsuz da açılmaz.
        ("aracisiz", Some(_)) | ("aracisiz hep", _) => {
            eprintln!("Error occurred during initialization of VM");
            std::process::exit(1);
        }
        (mode, Some((_, path))) => live(path, mode == "canli"),
        _ => {}
    }
    if mode == "port" {
        // Gerçek oyun porta, aracısı bağlandıktan saniyeler sonra gelir. Hemen kapanırsak Windows
        // yoldaki sırrı atar ve servis aracıyı bağlanmamış sayar.
        std::thread::sleep(std::time::Duration::from_millis(500));
        println!("[12:00:00 WARN]: **** FAILED TO BIND TO PORT!");
        return;
    }
    info("Preparing level \"world\"");
    info("Done (1.234s)! For help, type \"help\"");
    let mut saving = true;
    let mut rules = rules();
    let mut bag = canta::Bag {
        slots: [(0, r#"id: "minecraft:bread", count: 5"#.to_owned())].into(),
        apart: true,
    };
    for line in std::io::stdin().lock().lines() {
        let line = line.unwrap();
        let mut log = fs::OpenOptions::new();
        let mut log = log.create(true).append(true).open("komutlar.txt").unwrap();
        writeln!(log, "{line}").unwrap();
        match line.as_str() {
            "stop" if mode == "takil" => {}
            "stop" => {
                info("Stopping the server");
                return;
            }
            "gir" => {
                info(&format!("UUID of player Ali is {UUID}"));
                info("Ali[/127.0.0.1:5000] logged in with entity id 7 at ([world]1.0, 64.0, 2.0)");
                info("Ali joined the game");
                info("<Ali> selam köy");
            }
            "cik" => {
                info("Ali lost connection: Disconnected");
                info("Ali left the game");
            }
            "kapi" => info(
                "Disconnecting Baran (/127.0.0.1:41974): You are not whitelisted on this server!",
            ),
            give if give.starts_with("minecraft:give ") => {
                let words: Vec<&str> = give.split(' ').collect();
                match words[2] {
                    "minecraft:apple" => {
                        reply(&format!("Gave {} [Apple] to {}", words[3], words[1]))
                    }
                    item => reply(&format!("Unknown item '{item}'")),
                }
            }
            order if order.starts_with("minecraft:") => reply(&people(&order[10..])),
            "whitelist on" => reply("Whitelist is now turned on"),
            "whitelist off" => reply("Whitelist is now turned off"),
            "whitelist add yok" => reply("That player does not exist"),
            "whitelist add Ali" => {
                let list = r#"[{"uuid":"069a79f4-44e9-4726-a5be-fca90e38aaf5","name":"Ali"}]"#;
                fs::write("whitelist.json", list).unwrap();
                reply("Added Ali to the whitelist");
            }
            "whitelist remove Ali" => {
                fs::write("whitelist.json", "[]").unwrap();
                reply("Removed Ali from the whitelist");
            }
            execute if execute.starts_with("execute in ") => Land::execute(execute),
            old if ancient() && old.starts_with("gamerule ") => old_rule(old, &mut rules),
            "difficulty peaceful" | "seed" if fs::exists("1.2.5.txt").unwrap() => {
                reply("Unknown console command. Type \"help\" for help.");
            }
            "difficulty" if ancient() => panic!("eski sürümde sorulmaz"),
            // 1.4.7 sessizce uygular.
            "difficulty hard" if ancient() => {}
            rule if rule.starts_with("gamerule ") => game_rule(rule, &mut rules),
            "difficulty" => reply("The difficulty is Easy"),
            "difficulty hard" => reply("The difficulty has been set to Hard"),
            co if co.starts_with("co ") => undo(co, &mode),
            // Gerçek Paper 1.8.8 burada sonsuz döngüye girdi.
            "save-all flush"
                if fs::read_to_string("slice.json")
                    .unwrap()
                    .contains("\"1.8.8\"") =>
            {
                flood()
            }
            "sel" => {
                std::thread::spawn(|| flood());
            }
            line if line.starts_with("yaz ") => info(&line[4..]),
            "yuk" => {
                std::thread::spawn(|| {
                    loop {
                        std::hint::spin_loop();
                    }
                });
            }
            "cok" => {
                println!("[12:00:00 ERROR]: Encountered an unexpected exception");
                println!("java.lang.IllegalStateException: bozuldu");
                println!("\tat net.minecraft.Server.run(Server.java:1)");
                exit(1);
            }
            "save-off" if !saving => reply("Saving is already turned off"),
            "save-on" if saving => reply("Saving is already turned on"),
            "save-off" => {
                saving = false;
                reply("Automatic saving is now disabled");
            }
            "save-on" => {
                saving = true;
                reply("Automatic saving is now enabled");
            }
            "save-all" | "save-all flush" => {
                save_world();
                save_waiting();
                reply("Saving the game (this may take a moment!)");
                reply("Saved the game");
            }
            query if ancient() && (query.starts_with("data ") || query.ends_with(" flush")) => {
                panic!("bu sürümde yok: {query}")
            }
            "seed" => reply("Seed: [-4172144997902289642]"),
            "forge tps" => {
                reply("Dim minecraft:overworld: Mean tick time: 0.4 ms. Mean TPS: 20.000");
                reply("Overall: Mean tick time: 0.4 ms. Mean TPS: 20.000");
            }
            "neoforge tps" => reply("Overall: 20.000 TPS (0.4 ms/tick)"),
            "tick query" if fs::exists("tick-yok.txt").unwrap() => {
                reply("Unknown or incomplete command, see below for error");
                reply("tick query<--[HERE]");
            }
            "tick query" => {
                reply("The game is running normally");
                reply(
                    "Target tick rate: 20.0 per second.\nAverage time per tick: 1.0ms (Target: 50.0ms)",
                );
                reply("Percentiles: P50: 1.0ms P95: 1.0ms P99: 1.0ms. Sample: 100");
            }
            tell if tell.starts_with("tellraw @a ") => {}
            title if title.starts_with("title @a title ") => reply("Showing new title for Ali"),
            title if title.starts_with("title @a subtitle ") => {
                reply("Showing new subtitle for Ali");
            }
            title if title.starts_with("title @a times ") => {
                reply("Changed title display times for Ali");
            }
            "title @a reset" => reply("Reset title options for Ali"),
            "tps" => reply("TPS from last 1m, 5m, 15m: *20.0, 19.9, 20.0"),
            "data get entity Ali Dimension" => {
                reply("Ali has the following entity data: \"minecraft:overworld\"");
            }
            "data get entity Ali Pos" => {
                reply("Ali has the following entity data: [10.5d, 70.0d, -20.5d]");
            }
            "data get entity Ali Rotation" => {
                reply("Ali has the following entity data: [-90.0f, 10.0f]");
            }
            "data get entity Ali playerGameType" => reply("Ali has the following entity data: 0"),
            "data get entity Ali equipment" if bag.worn() == "{}" => {
                reply("Found no elements matching equipment");
            }
            "data get entity Ali equipment" => {
                reply(&format!(
                    "Ali has the following entity data: {}",
                    bag.worn()
                ));
            }
            "data get entity Ali Inventory" => {
                reply(&format!(
                    "Ali has the following entity data: {}",
                    bag.text()
                ));
            }
            place
                if place.starts_with("data get entity Ali Inventory[")
                    || place.starts_with("data get entity Ali equipment.")
                    || place.starts_with("execute as Ali ") =>
            {
                if let Some(answer) = bag.run(place) {
                    reply(&answer);
                }
            }
            "data get entity Ali foodLevel" => reply("Ali has the following entity data: 18"),
            "data get entity Ali XpLevel" => reply("Ali has the following entity data: 3"),
            "data get entity Ali XpP" => reply("Ali has the following entity data: 0.5f"),
            "data get entity Ali Health" => reply("Ali has the following entity data: 12.0f"),
            "data get entity Ali" => reply(
                r#"Ali has the following entity data: {Pos: [1.5d, 64.0d, 2.5d], Dimension: "minecraft:overworld", Health: 20.0f, foodLevel: 18, XpLevel: 3, XpP: 0.5f, playerGameType: 0, Inventory: [{Slot: 0b, id: "minecraft:bread", count: 5}]}"#,
            ),
            other => reply(&format!("komut: {other}")),
        }
    }
    // Paper, konsolu kapanınca da çalışmayı sürdürür.
    // Test bitince (hatayla da olsa) klasörü silinir; o zaman geride kalma.
    for _ in 0..600 {
        if !fs::exists("slice.json").unwrap_or(false) {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Atma, yasak ve yetki: oyun gibi dosyayı önce yazar, sonra söyler. `op` seviyeyi ayardan alır.
fn people(order: &str) -> String {
    let mut words = order.splitn(3, ' ');
    let (word, name) = (words.next().unwrap(), words.next().unwrap());
    let file = if word.ends_with("op") {
        "ops.json"
    } else {
        "banned-players.json"
    };
    let list = fs::read_to_string(file).unwrap_or_default();
    let named = format!("\"{name}\"").to_lowercase();
    let listed = list.to_lowercase().contains(&named);
    let level = fs::read_to_string("server.properties").unwrap_or_default();
    let level = if level.contains("op-permission-level=3") {
        3
    } else {
        4
    };
    let why = words.next().unwrap_or("Banned by an operator.");
    match (word, listed) {
        ("kick", _) if name != "Ali" => "No player was found".into(),
        ("kick", _) => format!("Kicked {name}: {why}"),
        ("ban", true) => "Nothing changed. The player is already banned".into(),
        ("ban", false) => {
            let text = format!(r#"[{{"uuid":"1","name":"{name}","reason":"{why}"}}]"#);
            fs::write(file, text).unwrap();
            format!("Banned {name}: {why}")
        }
        ("op", false) => {
            let text = format!(r#"[{{"uuid":"1","name":"{name}","level":{level}}}]"#);
            fs::write(file, text).unwrap();
            format!("Made {name} a server operator")
        }
        ("op", true) => "Nothing changed. The player already is an operator".into(),
        ("pardon", true) => {
            fs::write(file, "[]").unwrap();
            format!("Unbanned {name}")
        }
        ("pardon", false) => "Nothing changed. The player isn't banned".into(),
        ("deop", true) => {
            fs::write(file, "[]").unwrap();
            format!("Made {name} no longer a server operator")
        }
        _ => "Nothing changed. The player is not an operator".into(),
    }
}
