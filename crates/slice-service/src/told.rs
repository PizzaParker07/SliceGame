//! Minecraft'ın konsola yazdığı yönetim satırları: atma, yasaklama, yetki, oyun kipi. Metinler
//! 1.4.7, 1.7.10, 1.12.2, 1.13.2, 1.16.5 ve 26.4.1'in dil dosyalarındandır.

use slice_proto::{Deed, DeedKind, GameMode, Role};

use crate::{console::valid_name, deeds};

#[derive(Clone, Debug, PartialEq)]
pub enum Told {
    Deed(Deed),
    Mode { player: String, mode: GameMode },
}

/// `[Ali: Kicked Veli: küfür]` → (Ali, Kicked ...). Konsolun ve komut bloğununki yapansızdır.
fn split(text: &str) -> (Option<&str>, &str) {
    let inside = text.strip_prefix('[').and_then(|t| t.strip_suffix(']'));
    let Some((by, said)) = inside.and_then(|t| t.split_once(": ")) else {
        return (None, text);
    };
    let console = ["Server", "Rcon", "CONSOLE"].contains(&by);
    (Some(by).filter(|by| valid_name(by) && !console), said)
}

fn between<'a>(text: &'a str, start: &str, end: &str) -> Option<&'a str> {
    let name = text.strip_prefix(start)?.strip_suffix(end)?;
    valid_name(name).then_some(name)
}

/// Neden yazılmamışsa oyun kendi sözünü koyar.
pub fn reason(text: &str) -> Option<String> {
    let text = text.trim().trim_matches('\'');
    let own = ["Kicked by an operator", "Banned by an operator"];
    let given = !text.is_empty() && !own.contains(&text.trim_end_matches('.'));
    given.then(|| text.to_owned())
}

fn with_reason<'a>(text: &'a str, start: &str) -> Option<(&'a str, Option<String>)> {
    let (name, why) = text.strip_prefix(start)?.split_once(": ")?;
    valid_name(name).then(|| (name, reason(why)))
}

fn deed(text: &str) -> Option<(DeedKind, &str, Option<String>)> {
    use DeedKind::*;
    // 1.12 ve öncesi. Sırası önemlidir: "Kicked Ali from the game: 'x'" yenisine de benzer.
    if let Some((name, why)) = text
        .strip_prefix("Kicked ")
        .and_then(|t| t.split_once(" from the game: "))
    {
        return valid_name(name).then(|| (Kick, name, reason(why)));
    }
    let plain = [
        (Kick, "Kicked ", " from the game"),
        (Ban, "Banned player ", ""),
        (Unban, "Unbanned player ", ""),
        (Unban, "Unbanned ", ""),
        (Promote, "Made ", " a server operator"),
        (Promote, "Opped ", ""),
        (Demote, "Made ", " no longer a server operator"),
        (Demote, "De-opped ", ""),
        // 1.2.5: önce `CONSOLE: ` yazar.
        (Kick, "Kicking ", ""),
        (Ban, "Banning ", ""),
        (Unban, "Pardoning ", ""),
        (Promote, "Opping ", ""),
        (Demote, "De-opping ", ""),
    ];
    let found = plain
        .into_iter()
        .find_map(|(kind, start, end)| Some((kind, between(text, start, end)?, None)));
    found.or_else(|| {
        let (kind, start) = [(Kick, "Kicked "), (Ban, "Banned ")]
            .into_iter()
            .find(|(_, start)| text.starts_with(start))?;
        let (name, why) = with_reason(text, start)?;
        Some((kind, name, why))
    })
}

fn mode(text: &str) -> Option<GameMode> {
    // 1.13'ten önce `Creative Mode`; bazı eklentiler ve 1.2.5 yalnız adı ya da sayıyı yazar.
    let word = text.trim().trim_end_matches(['.', '!']);
    let word = word.strip_suffix(" Mode").unwrap_or(word);
    match word.to_ascii_lowercase().as_str() {
        "survival" | "0" => Some(GameMode::Survival),
        "creative" | "1" => Some(GameMode::Creative),
        "adventure" | "2" => Some(GameMode::Adventure),
        "spectator" | "3" => Some(GameMode::Spectator),
        _ => None,
    }
}

/// `op_role`: oyunun `op` komutunun verdiği yetki.
pub fn read(text: &str, op_role: impl FnOnce() -> Option<Role>) -> Option<Told> {
    let text = text.strip_prefix("CONSOLE: ").unwrap_or(text);
    let (by, said) = split(text);
    if let Some(rest) = said.strip_prefix("Set own game mode to ") {
        let (player, mode) = (by?.to_owned(), mode(rest)?);
        return Some(Told::Mode { player, mode });
    }
    if let Some((name, rest)) = said
        .strip_prefix("Set ")
        .and_then(|t| t.split_once("'s game mode to "))
    {
        let mode = mode(rest).filter(|_| valid_name(name))?;
        let player = name.to_owned();
        return Some(Told::Mode { player, mode });
    }
    let (kind, name, note) = deed(said)?;
    Some(Told::Deed(Deed {
        by: by.map(str::to_owned),
        role: if kind == DeedKind::Promote {
            op_role()
        } else {
            None
        },
        note,
        ..deeds::new(kind, name)
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_versions_words_are_known() {
        use DeedKind::*;
        for (text, kind, player, by, note) in [
            ("Kicked Ali: Kicked by an operator", Kick, "Ali", None, None),
            (
                "[Veli: Kicked Ali: çok: ayıp]",
                Kick,
                "Ali",
                Some("Veli"),
                Some("çok: ayıp"),
            ),
            ("Banned Ali: Banned by an operator.", Ban, "Ali", None, None),
            ("[Server: Banned Ali: hile]", Ban, "Ali", None, Some("hile")),
            ("[Veli: Unbanned Ali]", Unban, "Ali", Some("Veli"), None),
            ("Made Ali a server operator", Promote, "Ali", None, None),
            (
                "[Veli: Made Ali no longer a server operator]",
                Demote,
                "Ali",
                Some("Veli"),
                None,
            ),
            (
                "Kicked Ali from the game: 'küfür'",
                Kick,
                "Ali",
                None,
                Some("küfür"),
            ),
            ("Kicked Ali from the game", Kick, "Ali", None, None),
            ("[Veli: Banned player Ali]", Ban, "Ali", Some("Veli"), None),
            ("Unbanned player Ali", Unban, "Ali", None, None),
            ("Opped Ali", Promote, "Ali", None, None),
            ("[Veli: De-opped Ali]", Demote, "Ali", Some("Veli"), None),
            ("CONSOLE: Banning Ali", Ban, "Ali", None, None),
        ] {
            let Some(Told::Deed(deed)) = read(text, || Some(Role::Owner)) else {
                panic!("{text}")
            };
            let found = (
                deed.kind,
                deed.player.as_str(),
                deed.by.as_deref(),
                deed.note.as_deref(),
            );
            assert_eq!(found, (kind, player, by, note), "{text}");
            assert_eq!(deed.role.is_some(), kind == Promote, "{text}");
        }
        for text in [
            "Banned IP 1.2.3.4: x",
            "Banned IP address 1.2.3.4",
            "Nothing changed. The player is already banned",
            "Could not ban player Ali",
            "Made a server operator",
            "Set the time to 5",
            "Opped a b",
        ] {
            assert_eq!(read(text, || None), None, "{text}");
        }
    }

    #[test]
    fn mode_changes_are_heard_at_once() {
        for (text, player, wanted) in [
            (
                "[Ali: Set own game mode to Creative Mode]",
                "Ali",
                GameMode::Creative,
            ),
            (
                "Set Ali's game mode to Spectator Mode",
                "Ali",
                GameMode::Spectator,
            ),
            (
                "[Veli: Set Ali's game mode to Survival Mode]",
                "Ali",
                GameMode::Survival,
            ),
        ] {
            let told = Told::Mode {
                player: player.into(),
                mode: wanted,
            };
            assert_eq!(read(text, || None), Some(told), "{text}");
        }
        assert_eq!(read("Set own game mode to Creative Mode", || None), None);
    }
}
