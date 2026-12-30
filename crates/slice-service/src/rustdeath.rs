//! Kim kimi öldürdü: sunucunun konsola kendiliğinden yazdığı ölüm satırları. Hangi biçimlerin
//! gerçekten görüldüğü docs/rust.md'de.

use std::{fs, path::Path};

use slice_proto::{Death, DeathCause};

use crate::{
    Result, files,
    rusttrack::{position, steam_id, triple},
};

pub const FILE: &str = "slice-olumler.json";
const KEPT: usize = 500;

const KILLED: &str = " was killed by ";
const DIED: &str = " died (";

/// `Ali[7656...]`. Kimlik SteamID64 değilse bot ya da NPC'dir.
fn person(text: &str) -> Option<(&str, &str)> {
    text.strip_suffix(']')?.rsplit_once('[')
}

/// Kurbanı oyuncu olan ölüm satırı.
pub fn read(line: &str, at_ms: u64) -> Option<Death> {
    // Oyuncu adında da bu sözcükler geçebilir: önünde kimlik olan yer aranır.
    let split = |mark: &'static str| {
        line.match_indices(mark).find_map(|(at, _)| {
            let (name, id) = person(&line[..at])?;
            steam_id(id).then(|| (name, id, &line[at + mark.len()..], mark))
        })
    };
    let (victim_name, victim, rest, mark) = split(KILLED).or_else(|| split(DIED))?;
    let (by, place) = match rest.trim_end().rsplit_once(" at (") {
        Some((by, place)) => (by, place.strip_suffix(')').and_then(triple)),
        None => (rest.trim_end(), None),
    };
    let by = if mark == DIED {
        by.trim_end_matches(')')
    } else {
        by
    };
    let killer = person(by).filter(|(_, id)| id.bytes().all(|b| b.is_ascii_digit()));
    let (cause, by_id, by_name) = match killer {
        Some((_, id)) if id == victim => (DeathCause::Suicide, None, None),
        Some((name, id)) if steam_id(id) => (DeathCause::Player, Some(id), Some(name)),
        Some((name, _)) => (DeathCause::Npc, None, Some(name)),
        None if by.eq_ignore_ascii_case("suicide") => (DeathCause::Suicide, None, None),
        None if by.eq_ignore_ascii_case("fall") => (DeathCause::Fall, None, None),
        None => (DeathCause::Other, None, Some(by)),
    };
    let text = |text: &str| Some(text.trim().to_owned()).filter(|text| !text.is_empty());
    Some(Death {
        at_ms,
        victim: victim.to_owned(),
        victim_name: text(victim_name),
        by: by_id.map(str::to_owned),
        by_name: by_name.and_then(text),
        cause,
        position: place.map(position),
        raw: line.to_owned(),
    })
}

pub fn list(folder: &Path) -> Vec<Death> {
    let text = fs::read(folder.join(FILE)).ok();
    text.and_then(|text| serde_json::from_slice(&text).ok())
        .unwrap_or_default()
}

pub fn keep(folder: &Path, death: Death) -> Result<()> {
    let mut all = list(folder);
    all.push(death);
    let from = all.len().saturating_sub(KEPT);
    let text = serde_json::to_vec(&all[from..]).map_err(|e| e.to_string())?;
    files::write_atomic(&folder.join(FILE), &text)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALI: &str = "76561198000000001";
    const CAN: &str = "76561198000000002";

    /// Gerçek sunucunun satırları (2638); kurbanın numarası SteamID64 ile değiştirildi.
    #[test]
    fn real_lines_are_read() {
        let line = format!("Ali[{ALI}] was killed by Scientist[64] at (42.00, 40.00, 40.00)");
        let death = read(&line, 5).unwrap();
        assert_eq!((death.victim.as_str(), death.cause), (ALI, DeathCause::Npc));
        assert_eq!(death.victim_name.as_deref(), Some("Ali"));
        assert_eq!(
            (death.by, death.by_name.as_deref()),
            (None, Some("Scientist"))
        );
        let at = death.position.unwrap();
        assert_eq!((at.x, at.y, at.z), (42.0, 40.0, -40.0));
        assert_eq!(death.raw, line);

        let line = format!("Ali[{ALI}] was killed by Suicide at (5.00, 60.00, -9.00)");
        assert_eq!(read(&line, 5).unwrap().cause, DeathCause::Suicide);
        // Bot kurban listeyi doldurmaz.
        assert_eq!(
            read("61[61] was killed by Suicide at (5.00, 60.00, -9.00)", 5),
            None
        );
    }

    /// Bunlar gerçekte görülmedi; oyundaki parçalardan ve yayımlanmış örneklerden.
    #[test]
    fn likely_lines_are_read() {
        let killed = |rest: &str| read(&format!("Ali[{ALI}]{rest}"), 5).unwrap();
        let death = killed(&format!(" was killed by Can[{CAN}] at (1.00, 2.00, 3.00)"));
        assert_eq!(
            (death.cause, death.by.as_deref()),
            (DeathCause::Player, Some(CAN))
        );
        assert_eq!(death.by_name.as_deref(), Some("Can"));
        assert_eq!(
            killed(" was killed by fall at (1.00, 2.00, 3.00)").cause,
            DeathCause::Fall
        );
        assert_eq!(killed(" died (Fall)").cause, DeathCause::Fall);
        let hunger = killed(" died (Hunger)");
        assert_eq!((hunger.cause, hunger.position), (DeathCause::Other, None));
        assert_eq!(hunger.by_name.as_deref(), Some("Hunger"));
        let own = killed(&format!(" was killed by Ali[{ALI}]"));
        assert_eq!((own.cause, own.by), (DeathCause::Suicide, None));
    }

    #[test]
    fn odd_names_do_not_confuse() {
        let line = format!(
            "x was killed by y[{ALI}] was killed by [Klan] Can (at)[{CAN}] at (1.00, 2.00, 3.00)"
        );
        let death = read(&line, 5).unwrap();
        assert_eq!(death.victim_name.as_deref(), Some("x was killed by y"));
        assert_eq!(death.by_name.as_deref(), Some("[Klan] Can (at)"));
        assert_eq!(death.by.as_deref(), Some(CAN));
        for line in [
            "",
            " was killed by ",
            "Ali was killed by Can",
            "[] died (x)",
        ] {
            assert_eq!(read(line, 5), None, "{line}");
        }
    }
}
