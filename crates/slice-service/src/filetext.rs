//! Düzenleyicinin gördüğü metin: kodlama, satır sonları ve gizlenen şifreler.

use crate::Result;

const HIDDEN: &str = "(gizli)";
const SECRETS: [&str; 3] = [
    "rcon.password",
    "management-server-secret",
    "management-server-tls-keystore-password",
];

/// Diskteki yazım; kaydederken aynısı kullanılır.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Shape {
    mark: bool,
    crlf: bool,
}

fn decode(bytes: &[u8]) -> Result<(Shape, String)> {
    let mark = bytes.starts_with(b"\xEF\xBB\xBF");
    let bytes = if mark { &bytes[3..] } else { bytes };
    if bytes.contains(&0) {
        return Err("Bu bir metin dosyası değil.".into());
    }
    let text = std::str::from_utf8(bytes)
        .map_err(|_| "Bu dosyanın yazısı UTF-8 değil, burada açılırsa harfleri bozulur.")?;
    let lines = text.matches('\n').count();
    let crlf = lines > 0 && text.matches("\r\n").count() * 2 > lines;
    Ok((Shape { mark, crlf }, text.replace("\r\n", "\n")))
}

/// Satırdaki şifrenin adı ve değerin başladığı yer.
fn secret(line: &str, spaced: bool) -> Option<(&'static str, &str)> {
    let start = line.len() - line.trim_start().len();
    let mut key = String::new();
    let mut escaped = false;
    let mut end = line.len();
    for (at, c) in line[start..].char_indices() {
        // `rcon\.password` da aynı anahtardır.
        if c == '\\' && !escaped {
            escaped = true;
            continue;
        }
        if !escaped && (c == '=' || c == ':' || c.is_whitespace()) {
            end = start + at;
            break;
        }
        escaped = false;
        key.push(c.to_ascii_lowercase());
    }
    let name = SECRETS.into_iter().find(|name| *name == key)?;
    let rest = &line[end..];
    let gap = rest.len() - rest.trim_start().len();
    let rest = &rest[gap..];
    let value = if rest.starts_with(['=', ':']) {
        1 + rest[1..].len() - rest[1..].trim_start().len()
    } else if spaced {
        0
    } else {
        return None;
    };
    Some((name, &line[end + gap + value..]))
}

/// Ters bölüyle biten satır, `.properties`'te sonrakinde sürer.
fn continues(line: &str) -> bool {
    line.bytes().rev().take_while(|b| *b == b'\\').count() % 2 == 1
}

/// Sırasıyla (şifrenin adı, değerden öncesi, asıl satırlar).
type Part<'a> = (Option<&'static str>, &'a str, String);

fn parts<'a>(text: &'a str, spaced: bool) -> Vec<Part<'a>> {
    let mut lines = text.split('\n');
    let mut all = Vec::new();
    while let Some(line) = lines.next() {
        match secret(line, spaced).filter(|(_, value)| !value.is_empty()) {
            None => all.push((None, "", line.to_owned())),
            Some((name, value)) => {
                let mut whole = line.to_owned();
                let mut last = line;
                while continues(last)
                    && let Some(more) = lines.next()
                {
                    whole.push('\n');
                    whole.push_str(more);
                    last = more;
                }
                all.push((Some(name), &line[..line.len() - value.len()], whole));
            }
        }
    }
    all
}

fn spaced(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.contains(".properties") || name.contains(".cfg")
}

/// Dosyanın gösterilecek hâli.
pub fn show(name: &str, bytes: &[u8]) -> Result<String> {
    let (_, text) = decode(bytes)?;
    let lines = parts(&text, spaced(name)).into_iter();
    let lines = lines.map(|(name, before, whole)| match name {
        Some(_) => format!("{before}{HIDDEN}"),
        None => whole,
    });
    Ok(lines.collect::<Vec<_>>().join("\n"))
}

/// Yazılacak baytlar. Elleşilmemiş `(gizli)` değerlerin yerine diskteki gelir.
pub fn store(name: &str, text: &str, disk: Option<&[u8]>) -> Result<Vec<u8>> {
    let (shape, before) = match disk {
        Some(bytes) => decode(bytes)?,
        None => (
            Shape {
                mark: false,
                crlf: false,
            },
            String::new(),
        ),
    };
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    if text.contains('\0') {
        return Err("Metinde yazılamayan bir harf var.".into());
    }
    let known = parts(&before, spaced(name));
    let lines = parts(&text, spaced(name)).into_iter();
    let lines = lines.map(|(name, start, whole)| {
        if name.is_none() || whole[start.len()..].trim() != HIDDEN {
            return whole;
        }
        let real = known.iter().rev().find(|(other, ..)| *other == name);
        real.map_or(start.to_owned(), |(.., real)| real.clone())
    });
    let mut text = lines.collect::<Vec<_>>().join("\n");
    if shape.crlf {
        text = text.replace('\n', "\r\n");
    }
    let mark: &[u8] = if shape.mark { b"\xEF\xBB\xBF" } else { b"" };
    Ok([mark, text.as_bytes()].concat())
}

/// Biçimi bozuk görünen ayar dosyası için uyarı. Yazmayı engellemez: bazı eklentilerin
/// kendi biçimi vardır.
pub fn warning(name: &str, text: &str) -> Option<String> {
    let end = name.rsplit_once('.')?.1.to_ascii_lowercase();
    if text.trim().is_empty() {
        return None;
    }
    let (kind, line) = match end.as_str() {
        "json" => {
            let error = serde_json::from_str::<serde::de::IgnoredAny>(text).err()?;
            ("JSON", Some(error.line()))
        }
        "toml" => {
            let error = toml::from_str::<toml::Table>(text).err()?;
            let line = error.span().and_then(|span| text.get(..span.start));
            ("TOML", line.map(|before| before.matches('\n').count() + 1))
        }
        "yml" | "yaml" => {
            let error = serde_saphyr::from_str::<serde_json::Value>(text).err()?;
            let line = error.location().map(|at| at.line() as usize);
            ("YAML", line)
        }
        _ => return None,
    };
    let place = line.filter(|line| *line > 0);
    let place = place.map_or(String::new(), |line| format!(", {line}. satıra bakın"));
    Some(format!(
        "Kaydedildi ama {kind} yazımı bozuk görünüyor{place}."
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passwords_are_hidden_and_survive_saving() {
        let disk = "motd=Köy\r\n rcon\\.password : çok gizli\r\nrcon.port=25575\r\n\
                    management-server-secret=abc\\\r\ndef\r\nrcon.password=\r\n";
        let shown = show("server.properties", disk.as_bytes()).unwrap();
        assert!(!shown.contains("çok gizli") && !shown.contains("abc") && !shown.contains("def"));
        assert!(
            shown.contains(" rcon\\.password : (gizli)\nrcon.port=25575\n"),
            "{shown}"
        );
        let same = store("server.properties", &shown, Some(disk.as_bytes())).unwrap();
        assert_eq!(String::from_utf8(same).unwrap(), disk);
        // Yeni şifre yazılabilir, satır silinebilir.
        let new = shown
            .replace("motd=Köy", "motd=Ada")
            .replace(": (gizli)", ": yeni");
        let new = store("server.properties", &new, Some(disk.as_bytes())).unwrap();
        let new = String::from_utf8(new).unwrap();
        assert!(new.contains("motd=Ada\r\n rcon\\.password : yeni\r\n") && new.contains("abc\\"));
        let cfg = show("server.cfg", b"rcon.password \"x\"\nserver.pve true").unwrap();
        assert_eq!(cfg, "rcon.password (gizli)\nserver.pve true");
        // Kopyası ya da başka adla duranı da gizlenir.
        assert!(!show("not.txt", b"rcon.password=x").unwrap().contains('x'));
    }

    #[test]
    fn encoding_is_kept() {
        let disk = b"\xEF\xBB\xBFa: 1\n";
        assert_eq!(show("a.yml", disk).unwrap(), "a: 1\n");
        assert_eq!(
            store("a.yml", "a: 2\n", Some(disk)).unwrap(),
            b"\xEF\xBB\xBFa: 2\n"
        );
        assert!(show("a.txt", b"a\0b").is_err());
        assert!(show("a.txt", b"\xFEa").is_err());
        assert_eq!(store("a.txt", "a\r\nb", None).unwrap(), b"a\nb");
    }

    #[test]
    fn broken_settings_are_noticed() {
        assert_eq!(warning("a.json", "{\"a\": 1}"), None);
        assert!(
            warning("ops.json", "[\n{\"a\": 1},\n]")
                .unwrap()
                .contains("3. satır")
        );
        assert!(
            warning("a.toml", "a = 1\nb = \n")
                .unwrap()
                .contains("2. satır")
        );
        assert_eq!(warning("a.yml", "a:\n  - b\n  - c: 'ş'\n"), None);
        assert!(warning("a.yml", "a:\n\t- b\n c: [").is_some());
        assert_eq!(warning("a.txt", "{"), None);
    }
}
