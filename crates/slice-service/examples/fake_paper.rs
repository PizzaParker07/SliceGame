//! Testler için sahte `java`: Paper'ın konsol biçimini taklit eder. Gerçek
//! Minecraft içermez. Davranışı çalışma klasöründeki `sahte.txt` belirler.

use std::{
    fs,
    io::{BufRead, Write},
    process::exit,
    time::{Duration, Instant},
};

const UUID: &str = "069a79f4-44e9-4726-a5be-fca90e38aaf5";

/// Satır başlığı türe göre değişir; hangi tür olduğu başlatma argümanlarından anlaşılır.
static HEADER: std::sync::OnceLock<&str> = std::sync::OnceLock::new();

fn info(text: &str) {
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

type Chunk = (i32, i32);

/// Zorla yüklenen chunk'lar, Vanilla gibi: `forceload add` hazır olmayan chunk'ı ana döngüde
/// bekler, iki chunk çevresi arkada üretilir. `forceload.txt` dünyaya kaydedilmiş gibidir.
/// `yavas.txt`: bir chunk'ın süresi ve bekçinin sınırı, ms.
struct Land {
    each: Duration,
    ready: std::collections::HashMap<Chunk, Instant>,
    /// Arkadaki işçilerin boşalacağı an.
    busy: Instant,
    written: std::collections::BTreeSet<Chunk>,
}

impl Land {
    fn new() -> Self {
        Self {
            each: slow().0,
            ready: Default::default(),
            busy: Instant::now(),
            written: Default::default(),
        }
    }

    /// Dört işçi birlikte çalışır.
    fn generate(&mut self, chunk: Chunk) -> Instant {
        let start = self.busy.max(Instant::now());
        *self.ready.entry(chunk).or_insert_with(|| {
            self.busy = start + self.each / 4;
            start + self.each
        })
    }

    fn force(&mut self, (x, z): Chunk) {
        let ready = self.generate((x, z));
        std::thread::sleep(ready.saturating_duration_since(Instant::now()));
        for dx in -2..=2 {
            for dz in -2..=2 {
                self.generate((x + dx, z + dz));
            }
        }
    }

    /// Bitenleri bölge dosyalarına yazar; içlerinde yalnızca durumları vardır.
    fn save(&mut self) {
        let now = Instant::now();
        let done = self.ready.iter().filter(|(_, at)| **at <= now);
        let all: std::collections::BTreeSet<Chunk> = done.map(|(chunk, _)| *chunk).collect();
        let new = all.difference(&self.written).map(|c| (c.0 >> 5, c.1 >> 5));
        let changed: std::collections::BTreeSet<Chunk> = new.collect();
        let dir = std::path::Path::new("world/dimensions/minecraft/overworld/region");
        fs::create_dir_all(dir).unwrap();
        let mut packed = flate2::write::ZlibEncoder::new(Vec::new(), Default::default());
        let status = b"\x0a\0\0\x08\0\x06Status\0\x0eminecraft:full\0";
        packed.write_all(status).unwrap();
        let packed = packed.finish().unwrap();
        for region in changed {
            let mut file = vec![0; 8192];
            for (x, z) in all.iter().filter(|c| (c.0 >> 5, c.1 >> 5) == region) {
                let at = ((z & 31) * 32 + (x & 31)) as usize * 4;
                let place = ((file.len() / 4096) as u32) << 8 | 1;
                file[at..at + 4].copy_from_slice(&place.to_be_bytes());
                file.extend((packed.len() as u32 + 1).to_be_bytes());
                file.push(2);
                file.extend(&packed);
                file.resize(file.len().next_multiple_of(4096), 0);
            }
            let path = dir.join(format!("r.{}.{}.mca", region.0, region.1));
            fs::write(path.with_extension("yeni"), file).unwrap();
            fs::rename(path.with_extension("yeni"), path).unwrap();
        }
        self.written = all;
    }

    fn execute(&mut self, command: &str) {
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
        // Vanilla'da bu soru da üretilen chunk'ı bekler; hiç sorulmamalı.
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
                    self.force((x, z));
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

fn slow() -> (Duration, Duration) {
    let text = fs::read_to_string("yavas.txt").unwrap_or_default();
    let mut numbers = text.split(' ').filter_map(|n| n.trim().parse().ok());
    let mut next = |usual| Duration::from_millis(numbers.next().unwrap_or(usual));
    (next(4), next(60_000))
}

/// Konsol satırları, oyunun adımlarıyla: biriken komutların hepsi tek adımda çalışır. En uzun
/// adım `en-uzun-adim.txt`'ye yazılır; sınırı aşınca bekçi sunucuyu kapatır.
struct Ticks {
    lines: std::sync::mpsc::Receiver<String>,
    start: Instant,
    longest: Duration,
    limit: Duration,
}

impl Ticks {
    fn new() -> Self {
        let (send, lines) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for line in std::io::stdin().lock().lines() {
                let _ = send.send(line.unwrap());
            }
        });
        Self {
            lines,
            start: Instant::now(),
            longest: Duration::ZERO,
            limit: slow().1,
        }
    }
}

impl Iterator for Ticks {
    type Item = String;

    fn next(&mut self) -> Option<String> {
        let took = self.start.elapsed();
        if took > self.longest {
            self.longest = took;
            let _ = fs::write("en-uzun-adim.txt", took.as_millis().to_string());
        }
        if took > self.limit {
            info("A single server tick took 60.00 seconds (should be max 0.05)");
            exit(1);
        }
        self.lines.try_recv().ok().or_else(|| {
            let line = self.lines.recv().ok();
            self.start = Instant::now();
            line
        })
    }
}

/// Dünya ilk kayıtta diske iner: doğuş noktası (-160, 48).
fn save_world() {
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
    if mode == "port" {
        println!("[12:00:00 WARN]: **** FAILED TO BIND TO PORT!");
        return;
    }
    info("Preparing level \"world\"");
    info("Done (1.234s)! For help, type \"help\"");
    let mut saving = true;
    let mut rules = rules();
    let mut land = Land::new();
    for line in Ticks::new() {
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
            execute if execute.starts_with("execute in ") => land.execute(execute),
            rule if rule.starts_with("gamerule ") => game_rule(rule, &mut rules),
            "difficulty" => reply("The difficulty is Easy"),
            "difficulty hard" => reply("The difficulty has been set to Hard"),
            co if co.starts_with("co ") => undo(co, &mode),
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
                land.save();
                reply("Saving the game (this may take a moment!)");
                reply("Saved the game");
            }
            "seed" => reply("Seed: [-4172144997902289642]"),
            "forge tps" => {
                reply("Dim minecraft:overworld: Mean tick time: 0.4 ms. Mean TPS: 20.000");
                reply("Overall: Mean tick time: 0.4 ms. Mean TPS: 20.000");
            }
            "neoforge tps" => reply("Overall: 20.000 TPS (0.4 ms/tick)"),
            "tick query" => {
                reply("The game is running normally");
                reply(
                    "Target tick rate: 20.0 per second.\nAverage time per tick: 1.0ms (Target: 50.0ms)",
                );
                reply("Percentiles: P50: 1.0ms P95: 1.0ms P99: 1.0ms. Sample: 100");
            }
            "tps" => reply("TPS from last 1m, 5m, 15m: *20.0, 19.9, 20.0"),
            "data get entity Ali Dimension" => {
                reply("Ali has the following entity data: \"minecraft:overworld\"");
            }
            "data get entity Ali Pos" => {
                reply("Ali has the following entity data: [10.5d, 70.0d, -20.5d]");
            }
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
