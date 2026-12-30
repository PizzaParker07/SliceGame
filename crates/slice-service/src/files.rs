//! Veri klasörü ve küçük dosya işleri.

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use crate::Result;

/// `SLICEGAME_HOME`, yoksa işletim sisteminin kullanıcı veri klasörü.
pub fn home() -> Result<PathBuf> {
    let var = |name: &str| {
        std::env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if let Some(dir) = var("SLICEGAME_HOME") {
        return std::path::absolute(dir)
            .map_err(|e| format!("SLICEGAME_HOME geçerli bir yol değil: {e}"));
    }
    let dir = if cfg!(windows) {
        var("LOCALAPPDATA").map(|d| d.join("SliceGame"))
    } else if cfg!(target_os = "macos") {
        var("HOME").map(|d| d.join("Library/Application Support/SliceGame"))
    } else {
        var("HOME").map(|d| d.join(".local/share/slicegame"))
    };
    dir.ok_or_else(|| "Veri klasörü bulunamadı. SLICEGAME_HOME değişkenini ayarlayın.".into())
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

pub fn random_hex(bytes: usize) -> Result<String> {
    let mut buffer = vec![0; bytes];
    getrandom::fill(&mut buffer).map_err(|e| format!("Rastgele sayı üretilemedi: {e}"))?;
    Ok(hex(&buffer))
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Olmayan dosya boş sayılır, okunamayan hatadır.
pub fn read_or_empty(path: &Path) -> Result<String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(format!("{} okunamadı: {e}", path.display())),
    }
}

/// Yarım dosya bırakmadan yazar: önce yanına yazar, sonra yerine taşır.
/// Unix'te dosyayı yalnızca sahibi okuyabilir.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut partial = path.as_os_str().to_owned();
    partial.push(".yeni");
    let partial = PathBuf::from(partial);
    let write = || {
        let mut options = fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(&partial)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&partial, path)
    };
    write().map_err(|e| format!("{} yazılamadı: {e}", path.display()))
}

/// Düşünce silinen geçici dosya ya da klasör; yarıda kesilen iş iz bırakmasın.
pub struct Temporary(pub PathBuf);

impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = if self.0.is_dir() {
            fs::remove_dir_all(&self.0)
        } else {
            fs::remove_file(&self.0)
        };
    }
}

/// Var olan anahtarı okur, yoksa ya da bozuksa yenisini üretir.
pub fn token(home: &Path) -> Result<String> {
    let path = home.join("token");
    if let Ok(text) = fs::read_to_string(&path) {
        let text = text.trim();
        if text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Ok(text.to_owned());
        }
    }
    let token = random_hex(32)?;
    write_atomic(&path, token.as_bytes())?;
    Ok(token)
}

/// `server.properties` içindeki verilen anahtarları değiştirir, gerisine dokunmaz.
pub fn set_properties(old: &str, values: &[(&str, String)]) -> String {
    let mut left: Vec<_> = values.iter().collect();
    let mut lines = Vec::new();
    for line in old.lines() {
        let key = line.split('=').next().unwrap_or("").trim();
        match left.iter().position(|(k, _)| *k == key) {
            Some(at) => {
                let (key, value) = left.remove(at);
                lines.push(format!("{key}={}", escape_property(value)));
            }
            // Aynı anahtar ikinci kez geçerse Java sonuncuyu okur, o yüzden atılır.
            None if values.iter().any(|(k, _)| *k == key) => {}
            None => lines.push(line.to_owned()),
        }
    }
    lines.extend(
        left.iter()
            .map(|(k, v)| format!("{k}={}", escape_property(v))),
    );
    lines.join("\n") + "\n"
}

/// `server.properties` değerindeki `\\:` ve `\\u00f6` gibi yazımları çözer.
pub fn unescape_property(value: &str) -> String {
    let mut units = Vec::new();
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        let c = match c {
            '\\' => match chars.next() {
                Some('u') => {
                    let code: String = chars.by_ref().take(4).collect();
                    units.extend(u16::from_str_radix(&code, 16).ok());
                    continue;
                }
                Some('n') => '\n',
                Some('t') => '\t',
                Some(c) => c,
                None => break,
            },
            c => c,
        };
        units.extend_from_slice(c.encode_utf16(&mut [0; 2]));
    }
    String::from_utf16_lossy(&units)
}

fn escape_property(value: &str) -> String {
    let mut out = String::new();
    for unit in value.encode_utf16() {
        match unit {
            0x5c => out.push_str("\\\\"),
            0x20..=0x7e => out.push(unit as u8 as char),
            _ => out.push_str(&format!("\\u{unit:04x}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn property_values_survive_the_trip() {
        for text in ["köy 🏠 evi", "a\\b", "minecraft:normal"] {
            assert_eq!(unescape_property(&escape_property(text)), text);
        }
        assert_eq!(
            unescape_property(r"minecraft\:large_biomes"),
            "minecraft:large_biomes"
        );
    }

    #[test]
    fn properties_keep_other_lines_and_cannot_be_injected() {
        let text = set_properties(
            "#not\nserver-port=1\npvp=false\nserver-port=2\n",
            &[("server-port", "25565".into()), ("motd", "Köy\nx=1".into())],
        );
        assert_eq!(
            text,
            "#not\nserver-port=25565\npvp=false\nmotd=K\\u00f6y\\u000ax=1\n"
        );
    }
}
