//! Kullanıcının eklediği başlangıç parametreleri.
//!
//! Rust'ta `+server.x 5` çiftleri, Minecraft'ta Java seçenekleridir. SliceGame'in yönettikleri geri
//! çevrilir: çalışma düzeni bozulur ya da ayar iki yerden birden değişirdi. Rust aynı ayarın
//! ilkini dinliyor (gerçek sunucuda denendi), bunlar yine de sona eklenir.

use std::{process::Stdio, time::Duration};

use slice_proto::{Change, Game, ServerId};

use crate::{Result, java, process::hide_window, rustset, service::Service};

const MOST: usize = 2000;

/// Yalnız SliceGame'in verdiği Rust ayarları; tam adlar ve `x.` biçiminde aileler.
const OURS: [&str; 19] = [
    "rcon.",
    "app.port",
    "app.listenip",
    "server.ip",
    "server.port",
    "server.queryport",
    "server.identity",
    "server.level",
    "server.levelurl",
    // Haritayı ve resmini Facepunch'a yollar.
    "server.autouploadmap",
    "server.autouploadmapimages",
    "server.printreportstoconsole",
    "wipetimer.wipeunixtimestampoverride",
    "batchmode",
    "nographics",
    "logfile",
    "carbon.",
    "global.quit",
    "global.restart",
];
/// Ayarlar sayfasında yeri olanlar.
const ELSEWHERE: [&str; 4] = [
    "server.hostname",
    "server.maxplayers",
    "server.seed",
    "server.worldsize",
];

/// Java'da SliceGame'in verdikleri ya da oyunu hiç açtırmayacaklar.
const JAVA_OURS: [&str; 17] = [
    "-jar",
    "-cp",
    "-classpath",
    "--class-path",
    "-javaagent",
    "-agentlib",
    "-agentpath",
    "-version",
    "--version",
    "-showversion",
    "-help",
    "--help",
    "-?",
    "-Dfile.encoding",
    "-Dstdin.encoding",
    "-Dstdout.encoding",
    "-Dstderr.encoding",
];

/// Yazıyı parçalara böler. `"` içindeki boşluk ayırmaz.
fn split(text: &str) -> Result<Vec<String>> {
    if text.chars().count() > MOST {
        return Err(format!("Ek parametreler en çok {MOST} karakter olabilir."));
    }
    let (mut parts, mut part, mut quoted, mut begun) = (Vec::new(), String::new(), false, false);
    for c in text.chars() {
        match c {
            '"' => (quoted, begun) = (!quoted, true),
            c if c.is_whitespace() && !quoted => {
                if begun {
                    parts.push(std::mem::take(&mut part));
                }
                begun = false;
            }
            c if c.is_control() => {
                return Err("Ek parametrelerde görünmeyen bir işaret var.".into());
            }
            c => {
                part.push(c);
                begun = true;
            }
        }
    }
    if quoted {
        return Err("Açılan tırnak kapanmamış.".into());
    }
    if begun {
        parts.push(part);
    }
    Ok(parts)
}

/// Denetlenmiş yazının parçaları.
pub fn parts(text: &str) -> Vec<String> {
    split(text).unwrap_or_default()
}

fn join(parts: &[String]) -> String {
    let quoted = |part: &String| match part.is_empty() || part.contains(char::is_whitespace) {
        true => format!("\"{part}\""),
        false => part.clone(),
    };
    parts.iter().map(quoted).collect::<Vec<_>>().join(" ")
}

/// Rust parametrelerinin adları, yazılış sırasıyla.
pub fn names(text: &str) -> Vec<String> {
    let mut names = Vec::new();
    let parts = parts(text);
    let mut rest = parts.iter();
    while let Some(name) = rest.next() {
        names.extend(name.strip_prefix('+').map(str::to_owned));
        rest.next();
    }
    names
}

fn check_rust(parts: &[String]) -> Result<()> {
    let mut seen: Vec<String> = Vec::new();
    let mut rest = parts.iter();
    while let Some(part) = rest.next() {
        let name = part.trim_start_matches(['+', '-']).to_lowercase();
        let ours = |own: &&str| name == *own || own.ends_with('.') && name.starts_with(*own);
        if OURS.iter().any(ours) || name.starts_with("doorstop") {
            return Err(format!(
                "{part} SliceGame'in yönettiği bir ayar, buradan değişmez."
            ));
        }
        if ELSEWHERE.contains(&name.as_str()) || rustset::names().contains(&name.as_str()) {
            return Err(format!(
                "{part} için Ayarlar'da ayrı bir yer var, oradan değiştirin."
            ));
        }
        let good = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_');
        if !part.starts_with('+') || !name.contains('.') || !name.chars().all(good) {
            return Err(format!(
                "\"{part}\" anlaşılmadı. Her ayar +server.ad değer biçiminde yazılır."
            ));
        }
        let value = rest.next();
        let number = |value: &str| value.parse::<f64>().is_ok();
        if value.is_none_or(|v| v.starts_with(['+', '-']) && !number(v)) {
            return Err(format!("{part} ayarının değeri yok."));
        }
        if seen.contains(&name) {
            return Err(format!("{part} iki kez yazılmış."));
        }
        seen.push(name);
    }
    Ok(())
}

fn check_java(parts: &[String]) -> Result<()> {
    for part in parts {
        if part.starts_with("-Xmx") || part.starts_with("-Xms") {
            return Err(format!("{part} yerine Ayarlar'daki belleği değiştirin."));
        }
        let name = part.split(['=', ':']).next().unwrap_or(part);
        if JAVA_OURS.contains(&name) {
            return Err(format!(
                "{part} SliceGame'in yönettiği bir seçenek, buradan değişmez."
            ));
        }
        if part.starts_with("-XX:OnError") || part.starts_with("-XX:OnOutOfMemoryError") {
            return Err(format!("{part} bilgisayarda komut çalıştırır, eklenmedi."));
        }
        if !part.starts_with('-') || part.len() < 2 {
            return Err(format!(
                "\"{part}\" anlaşılmadı. Java seçenekleri - ile başlar, örneğin -XX:+UseZGC."
            ));
        }
    }
    Ok(())
}

/// Denetler; saklanacak düzgün hâlini döndürür.
pub fn check(game: Game, text: &str) -> Result<String> {
    let parts = split(text)?;
    match game {
        Game::Rust => check_rust(&parts)?,
        Game::Minecraft => check_java(&parts)?,
    }
    Ok(join(&parts))
}

impl Service {
    /// Java seçeneklerini Java'nın kendisine sorar: yanlış yazılan biri sunucuyu hiç açtırmaz.
    pub(crate) async fn check_extra(&self, server: &ServerId, change: &Change) -> Result<()> {
        let Some(extra) = change
            .extra
            .as_deref()
            .filter(|text| !text.trim().is_empty())
        else {
            return Ok(());
        };
        let instance = self.instance(server)?;
        let extra = check(instance.game, extra)?;
        let major = {
            let data = instance.lock();
            data.record.installed.as_ref().map(|i| i.java)
        };
        let Some(major) = major.filter(|_| instance.game == Game::Minecraft) else {
            return Ok(());
        };
        let config = self.config();
        let Some(java) = java::find(&config.home, major, config.system_java).await else {
            return Ok(());
        };
        let mut command = tokio::process::Command::new(java);
        command
            .args(parts(&extra))
            .arg("-version")
            .current_dir(instance.folder())
            .stdin(Stdio::null())
            .kill_on_drop(true);
        hide_window(&mut command);
        let asked = tokio::time::timeout(Duration::from_secs(20), command.output()).await;
        let Ok(Ok(answer)) = asked else {
            // Java yanıt vermediyse suç seçeneğin olmayabilir; açılışta görülür.
            return Ok(());
        };
        if answer.status.success() {
            return Ok(());
        }
        let text = [answer.stderr, answer.stdout].concat();
        let text = String::from_utf8_lossy(&text);
        let told = |line: &&str| !line.is_empty() && !line.starts_with("Picked up");
        let why = text.lines().map(str::trim).find(told).unwrap_or("");
        Err(format!("Java bu seçeneklerle açılmıyor: {why}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rust_settings_come_in_pairs() {
        let kept = check(
            Game::Rust,
            "  +server.tickrate 20\n+server.motd \"Köye hoş geldin\" ",
        );
        let kept = kept.unwrap();
        assert_eq!(kept, "+server.tickrate 20 +server.motd \"Köye hoş geldin\"");
        assert_eq!(parts(&kept)[3], "Köye hoş geldin");
        assert_eq!(names(&kept), ["server.tickrate", "server.motd"]);
        assert_eq!(check(Game::Rust, "+a.b -1").unwrap(), "+a.b -1");
        assert_eq!(check(Game::Rust, " ").unwrap(), "");
    }

    #[test]
    fn nobody_takes_over_the_server() {
        for bad in [
            "+rcon.ip 0.0.0.0",
            "+RCON.Password x",
            "-rcon.port 1",
            "+server.identity ../baska",
            "+server.port 1",
            "+app.listenip 0.0.0.0",
            "+server.autouploadmap true",
            "-logfile /tmp/x",
            "--doorstop-enabled true",
            "-carbon.rootdir /tmp",
            "+server.pve true",
            "+server.saveinterval 5",
            "+server.seed 5",
            "+server.x",
            "+server.x +server.y 1",
            "+server.x 1 +server.X 2",
            "server.x 1",
            "+quit 1",
            "+server.x \"yarım",
            "+server.x 1 2",
        ] {
            assert!(check(Game::Rust, bad).is_err(), "{bad}");
        }
        for bad in [
            "-Xmx20G",
            "-jar x.jar",
            "-javaagent:x.jar",
            "@dosya",
            "-XX:OnOutOfMemoryError=\"rm -rf x\"",
            "-Dfile.encoding=x",
            "nogui",
            "-version",
        ] {
            assert!(check(Game::Minecraft, bad).is_err(), "{bad}");
        }
        let good =
            "-XX:+UseG1GC -Dpaper.playerconnection.keepalive=60 --add-modules=jdk.incubator.vector";
        assert_eq!(check(Game::Minecraft, good).unwrap(), good);
    }
}
