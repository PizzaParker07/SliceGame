//! Testler için sahte SteamCMD ve sahte Rust sunucusu. Oyundan hiçbir şey içermez; yazdığı
//! satırlar gerçek programların 30 Aralık 2026'daki satırlarına benzer.
//!
//! SteamCMD iken davranışını kurulum klasörünün yanındaki `sahte-steam.txt` belirler, sonra o
//! klasöre kendisini `RustDedicated` adıyla kopyalar.

use std::{fs, path::Path, process::exit, time::Duration};

const GAME: &str = if cfg!(windows) {
    "RustDedicated.exe"
} else {
    "RustDedicated"
};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|arg| arg == "--bekle") {
        std::thread::sleep(Duration::from_secs(60));
    } else if args.iter().any(|arg| arg == "+app_update") {
        steam(&args);
    }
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
    fs::copy(std::env::current_exe().unwrap(), folder.join(GAME)).unwrap();
    println!("\u{1b}[0m Update state (0x81) verifying update, progress: 50.00 (1 / 2)");
    fs::write(
        folder.join("steamapps/appmanifest_258550.acf"),
        "\"AppState\"\n{\n\t\"StateFlags\"\t\t\"4\"\n\t\"buildid\"\t\t\"27502668\"\n}\n",
    )
    .unwrap();
    let count = fs::read_to_string(beside.join("kurulum.txt")).unwrap_or_default();
    fs::write(beside.join("kurulum.txt"), count + "x").unwrap();
    println!("\u{1b}[0mSuccess! App '258550' fully installed.");
}
