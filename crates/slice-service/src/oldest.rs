//! Eski Minecraft sürümlerinin farkları. Metinler oyunun kendi dosyalarından okundu
//! (1.2.5, 1.3.2, 1.4.7, 1.5.2, 1.6.4, 1.7.2, 1.7.9, 1.7.10 ve 1.8.9 sunucuları; Paper
//! 1.7.10 ve 1.8.8'in Bukkit'ten gelen kendi sözleri vardır).

use std::borrow::Cow;

use slice_proto::Software;

use crate::{
    install::{Download, Hash},
    software::numbers,
};

/// Bilinmeyen sürüm yeni sayılır.
fn before(version: Option<&str>, limit: [u32; 3]) -> bool {
    version.and_then(numbers).is_some_and(|v| v < limit)
}

/// `data get`, `execute ... run` ve bugünkü yanıt metinleri 1.13'te geldi.
pub fn is_old(version: Option<&str>) -> bool {
    before(version, [1, 13, 0])
}

/// `whitelist.json` yerine satır satır `white-list.txt`.
pub fn plain_whitelist(version: Option<&str>) -> bool {
    before(version, [1, 7, 6])
}

/// `server.properties` içinde oyun kipi ve zorluk sayıyla yazılır.
pub fn plain_bans(version: Option<&str>) -> bool {
    before(version, [1, 3, 0])
}

pub fn numbered_properties(version: Option<&str>) -> bool {
    before(version, [1, 14, 0])
}

/// `save-all flush` 1.5'te geldi. Paper 1.8.8'de ana iş parçacığını sonsuz döngüye sokar: 66
/// saniyede 38 milyon günlük satırı, 3 GB. 1.12'ye kadar yalnızca düz `save-all` yazılır, `flush`
/// denenmez bile; bölge dosyalarının durulması zaten ayrıca beklenir.
pub fn no_flush(version: Option<&str>) -> bool {
    is_old(version)
}

/// Biçimli sohbet metni 1.7.2'de geldi.
pub fn no_tellraw(version: Option<&str>) -> bool {
    before(version, [1, 7, 2])
}

/// Ekranın ortasındaki yazı 1.8'de geldi.
pub fn no_title(version: Option<&str>) -> bool {
    before(version, [1, 8, 0])
}

/// 1.2.5 yalnızca bunu tanır, sonrakiler ikisini de.
pub fn no_gui(version: Option<&str>) -> &'static str {
    if is_old(version) { "nogui" } else { "--nogui" }
}

/// Kaynak hangi Java'yı istediğini yazmıyorsa (1.6 gibi).
pub fn java(version: &str) -> Option<u32> {
    before(Some(version), [1, 17, 0]).then_some(8)
}

/// 1.12 ve öncesinin yanıtlarını bugünküne çevirir; gerisi tek biçimi tanır.
pub fn modern(text: &str) -> Cow<'_, str> {
    // 1.2.5 yetkiliye ve günlüğe aynı satırı yazar.
    let text = text.strip_prefix("CONSOLE: ").unwrap_or(text);
    let new = match text {
        "Turned on world auto-saving" | "Enabling level saving.." | "Enabled level saving.." => {
            "Automatic saving is now enabled"
        }
        "Turned off world auto-saving" | "Disabling level saving.." | "Disabled level saving.." => {
            "Automatic saving is now disabled"
        }
        "Saving..." | "Forcing save.." | "Flushing all saves" | "Flushing completed" => {
            "Saving the game"
        }
        // Paper 1.8.8 bazı metinleri çevirmeden, anahtarıyla yazar.
        "commands.save.start" | "commands.save.flushStart" | "commands.save.flushEnd" => {
            "Saving the game"
        }
        "commands.save.success" => "Saved the game",
        "commands.save.disabled" => "Automatic saving is now disabled",
        "commands.save.enabled" => "Automatic saving is now enabled",
        "commands.save-off.alreadyOff" => "Saving is already turned off",
        "commands.save-on.alreadyOn" => "Saving is already turned on",
        "commands.gamerule.success" => "Game rule has been updated",
        "Saved the world" | "Save complete." => "Saved the game",
        "Turned on the whitelist" | "Turned on white-listing" => "Whitelist is now turned on",
        "Turned off the whitelist" | "Turned off white-listing" => "Whitelist is now turned off",
        _ => return Cow::from(longer(text).unwrap_or_else(|| text.to_owned())),
    };
    new.into()
}

fn longer(text: &str) -> Option<String> {
    let within = |start: &str, end: &str| text.strip_prefix(start)?.strip_suffix(end);
    if let Some(name) = within("Added ", " to white-list") {
        return Some(format!("Added {name} to the whitelist"));
    }
    if let Some(name) = within("Removed ", " from white-list") {
        return Some(format!("Removed {name} from the whitelist"));
    }
    if within("Could not add ", " to the whitelist").is_some() {
        return Some("That player does not exist".into());
    }
    if within("Could not remove ", " from the whitelist").is_some() {
        return Some("Player is not whitelisted".into());
    }
    if text.starts_with("commands.save.failed") {
        return Some("Unable to save the game".into());
    }
    if let Some(why) = text.strip_prefix("Saving failed: ") {
        return Some(format!("Unable to save the game: {why}"));
    }
    let level = text.strip_prefix("Set game difficulty to ");
    if let Some(level) = level.or_else(|| text.strip_prefix("Set difficulty to ")) {
        return Some(format!("The difficulty has been set to {level}"));
    }
    // 1.9 – 1.12
    if let Some(rest) = text.strip_prefix("Game rule ")
        && let Some((rule, value)) = (rest.split_once(" has been updated to "))
            .or_else(|| rest.split_once(" has been set to: "))
    {
        return Some(format!("Gamerule {rule} is now set to: {value}"));
    }
    let (rule, value) = text.split_once(" = ")?;
    let plain = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric());
    (plain(rule) && plain(value)).then(|| format!("Gamerule {rule} is currently set to: {value}"))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LogConfig {
    Mojang(Download),
    /// Bizim yazdığımız dosyanın içeriği.
    Own(&'static str),
}

/// Paper 1.7.10'un log4j'si eskidir ve sınıfları yeniden adlandırılmıştır.
const PAPER_1_7_10: &str = include_str!("log4j2_paper_1710.xml");

/// Log4Shell (CVE-2021-44228): sohbete yazılan bir satır sunucuda kod çalıştırabiliyordu.
/// Mojang'ın önerdiği önlemler: 1.7 – 1.16.5 için kendi ayar dosyası, 1.17 – 1.18 için bayrak.
/// Yanıt: ayar dosyası; 1.18.1'den beri oyunun kendisi düzgündür.
pub fn log_config(software: Software, version: &str, files: &str) -> Option<LogConfig> {
    let version = numbers(version)?;
    if software == Software::Paper && version == [1, 7, 10] {
        return Some(LogConfig::Own(PAPER_1_7_10));
    }
    // Paper 1.8.8'den beri düzeltilmiş log4j 2.17 ile gelir ve kendi satır biçimini kullanır.
    if software == Software::Paper && version >= [1, 8, 0] {
        return None;
    }
    let (hash, name, size) = if ([1, 7, 0]..[1, 12, 0]).contains(&version) {
        (
            "dd2b723346a8dcd48e7f4d245f6bf09e98db9696",
            "log4j2_17-111.xml",
            1215,
        )
    } else if ([1, 12, 0]..[1, 17, 0]).contains(&version) {
        (
            "02937d122c86ce73319ef9975b58896fc1b491d1",
            "log4j2_112-116.xml",
            1131,
        )
    } else {
        return None;
    };
    Some(LogConfig::Mojang(Download {
        name: name.into(),
        url: format!("{files}/v1/objects/{hash}/{name}"),
        hash: Hash::Sha1(hash.into()),
        size: Some(size),
    }))
}

/// Eski log4j'nin tanımadığı bayrak zararsızdır.
pub fn needs_log_flag(version: &str) -> bool {
    numbers(version).is_some_and(|v| ([1, 7, 0]..[1, 18, 1]).contains(&v))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_answers_become_modern_ones() {
        for (old, new) in [
            ("Saved the world", "Saved the game"),
            ("CONSOLE: Save complete.", "Saved the game"),
            (
                "CONSOLE: Disabling level saving..",
                "Automatic saving is now disabled",
            ),
            (
                "CONSOLE: Added Ali to white-list",
                "Added Ali to the whitelist",
            ),
            ("Added Ali to the whitelist", "Added Ali to the whitelist"),
            (
                "Could not add Ali to the whitelist",
                "That player does not exist",
            ),
            ("Turned off the whitelist", "Whitelist is now turned off"),
            (
                "keepInventory = false",
                "Gamerule keepInventory is currently set to: false",
            ),
            (
                "Game rule keepInventory has been updated to true",
                "Gamerule keepInventory is now set to: true",
            ),
            (
                "Set game difficulty to Hard",
                "The difficulty has been set to Hard",
            ),
            ("a b = c", "a b = c"),
            ("Seed: 5", "Seed: 5"),
            ("commands.save.flushEnd", "Saving the game"),
            ("commands.save.success", "Saved the game"),
            // Paper 1.8.8
            (
                "Disabled level saving..",
                "Automatic saving is now disabled",
            ),
            (
                "Set difficulty to HARD",
                "The difficulty has been set to HARD",
            ),
            (
                "Game rule doMobLoot has been set to: true",
                "Gamerule doMobLoot is now set to: true",
            ),
        ] {
            assert_eq!(modern(old), new, "{old}");
        }
    }

    #[test]
    fn each_version_has_its_own_ways() {
        assert!(is_old(Some("1.12.2")) && !is_old(Some("1.13")) && !is_old(None));
        assert!(plain_whitelist(Some("1.7.5")) && !plain_whitelist(Some("1.7.6")));
        assert!(no_flush(Some("1.8.8")) && !no_flush(Some("1.13")));
        assert_eq!((java("1.6.4"), java("1.17")), (Some(8), None));
        let config = |software, version| {
            log_config(software, version, "x").map(|config| match config {
                LogConfig::Mojang(file) => file.name,
                LogConfig::Own(_) => "bizim".into(),
            })
        };
        for (version, name, flag) in [
            ("1.6.4", None, false),
            ("1.7.2", Some("log4j2_17-111.xml"), true),
            ("1.11.2", Some("log4j2_17-111.xml"), true),
            ("1.12", Some("log4j2_112-116.xml"), true),
            ("1.16.5", Some("log4j2_112-116.xml"), true),
            ("1.17.1", None, true),
            ("1.18", None, true),
            ("1.18.1", None, false),
            ("26.3", None, false),
        ] {
            assert_eq!(
                config(Software::Vanilla, version).as_deref(),
                name,
                "{version}"
            );
            assert_eq!(needs_log_flag(version), flag, "{version}");
        }
        assert_eq!(config(Software::Paper, "1.7.10").as_deref(), Some("bizim"));
        assert!(PAPER_1_7_10.contains("RegexFilter"));
        assert!(config(Software::Paper, "1.8.8").is_none());
    }
}
