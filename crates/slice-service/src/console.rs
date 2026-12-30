//! Paper'ın konsol satırlarını okur.

use slice_proto::LineKind;

/// Mojang adları. Konsol komutuna giren her ad önce buradan geçer.
pub fn valid_name(name: &str) -> bool {
    (1..=16).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// Kullanıcının yazdığı komutu tek satıra indirger; yapamıyorsa nedenini söyler.
pub fn command(line: &str) -> crate::Result<String> {
    let line = line.trim();
    let line = line.strip_prefix('/').unwrap_or(line);
    if line.is_empty() {
        return Err("Komut boş.".into());
    }
    if line.len() > 4096 {
        return Err("Komut çok uzun.".into());
    }
    if line.chars().any(char::is_control) {
        return Err("Komut tek satır olmalı.".into());
    }
    Ok(line.to_owned())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parsed {
    pub kind: LineKind,
    pub who: Option<String>,
    pub text: String,
    /// Satırın kendi `[saat DÜZEY]` başlığı vardı; yani sunucunun günlüğünden geldi.
    pub logged: bool,
    /// `System chat:` ile geldi: komut yanıtı ya da duyuru.
    pub system: bool,
}

/// Başlıksız satırlar (yığın izi gibi) önceki uyarı ya da hatanın devamıdır.
#[derive(Default)]
pub struct Reader {
    last: Option<LineKind>,
}

impl Reader {
    /// Boş satır `None` olur.
    pub fn read(&mut self, raw: &str, stderr: bool) -> Option<Parsed> {
        let clean = clean(raw);
        let line = clean.trim_end();
        let line = line.strip_prefix("> ").unwrap_or(line);
        if line.is_empty() {
            return None;
        }
        if log_noise(line) {
            return None;
        }
        let Some((kind, text)) = header(line).or_else(|| old_header(line)) else {
            let kind = match self.last {
                Some(kind) => kind,
                None if stderr => LineKind::Warn,
                None => LineKind::Info,
            };
            return Some(Parsed {
                kind,
                who: None,
                text: line.to_owned(),
                logged: false,
                system: false,
            });
        };
        self.last = (kind != LineKind::Info).then_some(kind);
        let (text, system) = match text.strip_prefix("System chat: ") {
            Some(rest) if kind == LineKind::Info => (rest, true),
            _ => (text, false),
        };
        let (kind, who, text) = match chat(text) {
            Some((who, said)) if kind == LineKind::Info => {
                (LineKind::Chat, who.map(str::to_owned), said)
            }
            _ => (kind, None, text),
        };
        Some(Parsed {
            kind,
            who,
            text: text.to_owned(),
            logged: true,
            system,
        })
    }
}

/// Renk kodlarını (ANSI ve `§x`) ve görünmez karakterleri atar.
pub fn clean(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{1b}' if chars.peek() == Some(&'[') => {
                chars.next();
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            }
            '§' => {
                chars.next();
            }
            '\t' => out.push(c),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// Satırın başlığını ayırır. Tanınan biçimler:
/// - Paper: `[12:34:56 INFO]: metin`
/// - Vanilla: `[12:34:56] [Server thread/INFO]: metin`
/// - Fabric: `[12:34:56] [main/INFO] (FabricLoader) metin`
/// - Forge ve NeoForge: `[12:34:56] [Server thread/INFO] [minecraft/MinecraftServer]: metin`,
///   saat yerine `29Dec2026 21:00:00.000` da olabilir
fn header(line: &str) -> Option<(LineKind, &str)> {
    let (time, rest) = line.strip_prefix('[')?.split_once(']')?;
    let clock = |text: &str| {
        text.starts_with(|c: char| c.is_ascii_digit()) && text.matches(':').count() == 2
    };
    if let Some((time, level)) = time.rsplit_once(' ')
        && let Some(kind) = level_kind(level)
    {
        return clock(time).then_some((kind, after_colon(rest)?));
    }
    if !clock(time.rsplit(' ').next()?) {
        return None;
    }
    let (thread, rest) = rest.strip_prefix(" [")?.split_once(']')?;
    let kind = level_kind(thread.rsplit('/').next()?)?;
    if let Some(text) = after_colon(rest) {
        return Some((kind, text));
    }
    if let Some(logger) = rest.strip_prefix(" [") {
        let (_, rest) = logger.split_once(']')?;
        return Some((kind, after_colon(rest)?));
    }
    let (_, said) = rest.strip_prefix(" (")?.split_once(')')?;
    Some((kind, said.strip_prefix(' ').unwrap_or(said)))
}

/// 1.6 ve öncesi: `2013-07-01 12:00:00 [INFO] metin`. Forge araya `[Minecraft-Server]` koyar.
fn old_header(line: &str) -> Option<(LineKind, &str)> {
    let (time, rest) = line.split_at_checked(19)?;
    let shape = time.bytes().enumerate().all(|(i, b)| match i {
        4 | 7 => b == b'-',
        10 => b == b' ',
        13 | 16 => b == b':',
        _ => b.is_ascii_digit(),
    });
    let (level, text) = rest.strip_prefix(" [")?.split_once(']')?;
    let kind = match level {
        "INFO" | "FINE" | "FINER" | "FINEST" | "CONFIG" => LineKind::Info,
        "WARNING" => LineKind::Warn,
        "SEVERE" => LineKind::Error,
        _ => return None,
    };
    let text = text.strip_prefix(' ').unwrap_or(text);
    let text = text.strip_prefix("[Minecraft-Server] ").unwrap_or(text);
    shape.then_some((kind, text))
}

/// Mojang'ın Log4Shell ayarı, penceresiz sunucuda olmayan pencere günlüğünü de ister; log4j
/// her açılışta bundan yakınır.
fn log_noise(line: &str) -> bool {
    line.contains(" main ERROR ")
        && (line.contains("element Queue ") || line.contains("\"ServerGuiConsole\""))
}

/// Boş iletinin sondaki boşluğu kırpılmış olabilir.
fn after_colon(rest: &str) -> Option<&str> {
    let text = rest.strip_prefix(':')?;
    Some(text.strip_prefix(' ').unwrap_or(text))
}

fn level_kind(level: &str) -> Option<LineKind> {
    match level {
        "INFO" | "DEBUG" | "TRACE" => Some(LineKind::Info),
        "WARN" => Some(LineKind::Warn),
        "ERROR" | "FATAL" => Some(LineKind::Error),
        _ => None,
    }
}

/// `<Ad> söz`, `[Not Secure] <Ad> söz` ve takım ön ekli `<[VIP] Ad> söz`.
/// `[Server] söz` (`say`, eski sürümlerde yalın) ve `[Not Secure] * Ad ...` (`me`) da sohbettir
/// ama konuşan oyuncu olarak gösterilmez.
fn chat(text: &str) -> Option<(Option<&str>, &str)> {
    match text.strip_prefix("[Not Secure] ") {
        Some(rest) => Some(match player_chat(rest) {
            Some((name, said)) => (Some(name), said),
            None => (None, rest),
        }),
        // 1.2.5 `[CONSOLE]` yazar.
        None if text.starts_with("[Server] ") || text.starts_with("[CONSOLE] ") => {
            Some((None, text))
        }
        None => player_chat(text).map(|(name, said)| (Some(name), said)),
    }
}

fn player_chat(text: &str) -> Option<(&str, &str)> {
    let (name, said) = text.strip_prefix('<')?.split_once("> ")?;
    let name = name.rsplit(' ').next()?;
    valid_name(name).then_some((name, said))
}

/// Oyun içinden verilen komutun sonucu konsola `[Ad: ...]` biçiminde düşer; içini verir.
pub fn said(text: &str) -> &str {
    text.strip_prefix('[')
        .and_then(|t| t.strip_suffix(']'))
        .and_then(|t| t.split_once(": "))
        .map_or(text, |(_, said)| said)
}

/// Sunucunun kendi durumuyla ilgili haberler.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum News<'a> {
    Ready,
    EulaNeeded,
    Uuid { name: &'a str, uuid: &'a str },
    Joined(&'a str),
    Left(&'a str),
}

/// Yalnızca sunucunun kendi günlük satırları için. Sohbet ve `System chat` buraya
/// gelmez, yoksa bir duyuru oyuncuyu çıkmış gösterebilirdi.
pub fn news(text: &str) -> Option<News<'_>> {
    if text.starts_with("Done (") && text.contains(")! For help") {
        return Some(News::Ready);
    }
    if text.starts_with("You need to agree to the EULA") {
        return Some(News::EulaNeeded);
    }
    if let Some((name, uuid)) = text
        .strip_prefix("UUID of player ")
        .and_then(|t| t.split_once(" is "))
    {
        let ok = uuid.len() == 36 && uuid.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-');
        return (valid_name(name) && ok).then_some(News::Uuid { name, uuid });
    }
    let end = text.find([' ', '['])?;
    let (name, rest) = text.split_at(end);
    // 1.2.5 adla adres arasına boşluk koyar.
    let address = rest.strip_prefix(' ').unwrap_or(rest);
    if !valid_name(name) {
        None
    } else if address.starts_with('[') && rest.contains("] logged in with entity id ") {
        Some(News::Joined(name))
    } else if rest == " left the game" || rest.starts_with(" lost connection: ") {
        Some(News::Left(name))
    } else {
        None
    }
}

/// Çökme nedenini hata satırlarından çıkarır. Tanınmazsa son hata satırı gösterilir.
pub fn crash_hint(line: &str) -> Option<&'static str> {
    const KNOWN: [(&str, &str); 6] = [
        (
            "FAILED TO BIND TO PORT",
            "Port başka bir program tarafından kullanılıyor.",
        ),
        (
            "Failed to bind to port",
            "Port başka bir program tarafından kullanılıyor.",
        ),
        ("OutOfMemoryError", "Sunucuya ayrılan bellek yetmedi."),
        (
            "Could not reserve enough space",
            "Bilgisayarda bu kadar boş bellek yok.",
        ),
        (
            "UnsupportedClassVersionError",
            "Java sürümü bu sunucu için uygun değil.",
        ),
        (
            "session.lock",
            "Dünya başka bir sunucu tarafından kullanılıyor.",
        ),
    ];
    KNOWN
        .iter()
        .find(|(sign, _)| line.contains(sign))
        .map(|(_, reason)| *reason)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn consoles_before_1_7_are_understood() {
        let read = |raw: &str| {
            let line = Reader::default().read(raw, true).unwrap();
            assert!(line.logged, "{raw}");
            (line.kind, line.who, line.text)
        };
        let day = "2013-07-01 12:00:00";
        let (kind, _, text) = read(&format!(
            "{day} [INFO] Done (5.1s)! For help, type \"help\" or \"?\""
        ));
        assert_eq!(kind, LineKind::Info);
        assert_eq!(news(&text), Some(News::Ready));
        let (.., text) = read(&format!(
            "{day} [INFO] [Minecraft-Server] Done (5.1s)! For help, type \"help\""
        ));
        assert_eq!(news(&text), Some(News::Ready));
        let (.., text) = read(&format!(
            "{day} [INFO] Ali [/127.0.0.1:5000] logged in with entity id 7 at (1.0, 2.0, 3.0)"
        ));
        assert_eq!(news(&text), Some(News::Joined("Ali")));
        assert_eq!(
            news("Ali lost connection: disconnect.quitting"),
            Some(News::Left("Ali"))
        );
        assert_eq!(read(&format!("{day} [SEVERE] bozuldu")).0, LineKind::Error);
        assert_eq!(read(&format!("{day} [WARNING] uyarı")).0, LineKind::Warn);
        let (kind, who, _) = read(&format!("{day} [INFO] <Ali> selam"));
        assert_eq!((kind, who.as_deref()), (LineKind::Chat, Some("Ali")));
        let said = read(&format!("{day} [INFO] [CONSOLE] merhaba"));
        assert_eq!((said.0, said.1), (LineKind::Chat, None));
        let noise = "2026-12-30 05:43:29,509 main ERROR Unable to locate appender \"ServerGuiConsole\" for logger config \"root\"";
        assert_eq!(Reader::default().read(noise, false), None);
    }

    fn read(raw: &str) -> Parsed {
        Reader::default().read(raw, false).unwrap()
    }

    #[test]
    fn levels_and_chat() {
        let info = read("[12:34:56 INFO]: Preparing level \"world\"\r");
        assert_eq!(
            (info.kind, info.text.as_str()),
            (LineKind::Info, "Preparing level \"world\"")
        );
        assert_eq!(read("[12:34:56 WARN]: [Vault] x").kind, LineKind::Warn);
        assert_eq!(
            read("[12:34:56] [Server thread/ERROR]: x").kind,
            LineKind::Error
        );
        assert_eq!(read("\u{1b}[31;1m[12:34:56 ERROR]: §cx\u{1b}[m").text, "x");

        for raw in [
            "[12:34:56 INFO]: <Ayse_1> selam <b> x",
            "[12:34:56 INFO]: [Not Secure] <Ayse_1> selam <b> x",
            "[12:34:56 INFO]: <[VIP] Ayse_1> selam <b> x",
        ] {
            let chat = read(raw);
            assert_eq!(chat.kind, LineKind::Chat);
            assert_eq!(chat.who.as_deref(), Some("Ayse_1"));
            assert_eq!(chat.text, "selam <b> x");
        }
        assert_eq!(read("[12:34:56 INFO]: <--[HERE]").kind, LineKind::Info);
    }

    #[test]
    fn every_kind_of_server_is_read() {
        for raw in [
            "[12:34:56 INFO]: <Ali> selam [x]: y",
            "[12:34:56] [Server thread/INFO]: <Ali> selam [x]: y",
            "[12:34:56] [Server thread/INFO] (Minecraft) <Ali> selam [x]: y",
            "[12:34:56] [Server thread/INFO] [minecraft/MinecraftServer]: <Ali> selam [x]: y",
            "[29Dec2026 21:00:00.000] [Server thread/INFO] [net.minecraft.server.MinecraftServer/]: <Ali> selam [x]: y",
        ] {
            let line = read(raw);
            assert_eq!(
                (line.who.as_deref(), line.text.as_str()),
                (Some("Ali"), "selam [x]: y"),
                "{raw}"
            );
        }
        let auth = read("[12:34:56] [User Authenticator #1/WARN] [minecraft/X]: uyarı");
        assert_eq!((auth.kind, auth.text.as_str()), (LineKind::Warn, "uyarı"));
        assert!(!read("[ALSOFT] [x/INFO]: y").logged);
        assert!(!read("[Ali: Saved the game]").logged);
    }

    #[test]
    fn real_paper_prefixes_are_removed() {
        let list = read("[12:34:56 INFO]: System chat: There are 0 of a max of 5 players online:");
        assert_eq!(list.text, "There are 0 of a max of 5 players online:");
        assert!(list.system && list.kind == LineKind::Info);
        let say = read("[12:34:56 INFO]: [Not Secure] [Server] merhaba koy");
        assert_eq!((say.kind, say.who), (LineKind::Chat, None));
        assert_eq!(say.text, "[Server] merhaba koy");
        assert!(!read("[12:34:56 INFO]: <Ali> System chat: x").system);
        // 1.16.5: başlığı ve ön eki farklı.
        let old =
            read("[12:34:56] [Server thread/INFO] [minecraft/DedicatedServer]: [Server] merhaba");
        assert_eq!((old.kind, old.who), (LineKind::Chat, None));
        assert_eq!(old.text, "[Server] merhaba");
        assert_eq!(
            read("[12:34:56 INFO]: [Server: Saved]").kind,
            LineKind::Info
        );
    }

    #[test]
    fn stack_traces_continue_the_error() {
        let mut reader = Reader::default();
        assert_eq!(
            reader.read("Applying patches", false).unwrap().kind,
            LineKind::Info
        );
        reader.read("[12:34:56 ERROR]: Boom", false);
        assert_eq!(
            reader.read("\tat a.b.C(D.java:1)", false).unwrap().kind,
            LineKind::Error
        );
        reader.read("[12:34:56 INFO]: ok", false);
        assert_eq!(reader.read("Applying", false).unwrap().kind, LineKind::Info);
        assert_eq!(reader.read("  \r", false), None);
        assert_eq!(
            reader.read("Picked up X", true).unwrap().kind,
            LineKind::Warn
        );
    }

    #[test]
    fn news_is_recognised_and_not_spoofed() {
        assert_eq!(
            news("Done (3.21s)! For help, type \"help\""),
            Some(News::Ready)
        );
        let uuid = "069a79f4-44e9-4726-a5be-fca90e38aaf5";
        assert_eq!(
            news(&format!("UUID of player Notch is {uuid}")),
            Some(News::Uuid {
                name: "Notch",
                uuid
            })
        );
        assert_eq!(
            news("Notch[/127.0.0.1:5000] logged in with entity id 7 at ([world]1.0, 2.0, 3.0)"),
            Some(News::Joined("Notch"))
        );
        assert_eq!(
            news("Notch lost connection: Disconnected"),
            Some(News::Left("Notch"))
        );
        assert_eq!(news("Notch left the game"), Some(News::Left("Notch")));
        assert_eq!(news("* Ali Notch left the game"), None);
        assert_eq!(news("[Ali] Notch left the game"), None);
        assert_eq!(news("Ali was slain by Notch left the game"), None);
    }

    #[test]
    fn commands_stay_on_one_line() {
        assert_eq!(command(" /say köy ").unwrap(), "say köy");
        for bad in ["", "/", "say a\nstop", "say a\rstop", &"a".repeat(5000)] {
            assert!(command(bad).is_err());
        }
        for bad in ["", "a b", "a\nb", "@a", "Çınar", "abcdefghijklmnopq"] {
            assert!(!valid_name(bad), "{bad}");
        }
    }
}
