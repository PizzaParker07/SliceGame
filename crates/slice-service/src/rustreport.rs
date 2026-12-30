//! Oyuncuların F7 ile yaptığı ihbarlar.
//!
//! **Biçim gerçek ihbarla doğrulanmadı.** Belge yalnızca "konsola kısa bir özet" diyor
//! (<https://wiki.facepunch.com/rust/receiving-reports>). Oyunda ` reported ` parçası var; alan
//! adları da aynı sayfadaki örnekten. O yüzden okuma esnektir ve satırın aslı hep saklanır.

use std::{fs, path::Path};

use serde_json::Value;
use slice_proto::{Report, ReportKind};

use crate::{Result, files, rusttrack::steam_id};

const FILE: &str = "slice-ihbarlar.json";
const KEPT: usize = 100;
/// Aynı ihbar hem özet satırı hem ayrıntılı ileti olarak gelebilir.
const SAME_MS: u64 = 3000;

/// Yazıdaki ilk SteamID64 ve ondan önceki ad: `Ali[7656...]`, `Ali (7656...)`.
fn person(text: &str) -> (Option<String>, Option<String>) {
    let digits = text.split(|c: char| !c.is_ascii_digit());
    let id = digits.into_iter().find(|word| steam_id(word));
    let name = match id.and_then(|id| text.find(id)) {
        Some(at) => &text[..at],
        None => text,
    };
    let name = name.trim_matches(|c: char| c.is_whitespace() || "[(/\"'".contains(c));
    let name = Some(name.to_owned()).filter(|name| !name.is_empty());
    (id.map(str::to_owned), name)
}

/// Konsoldaki özet satırı. İçinde kimlik geçmeyen satır ihbar sayılmaz: oyun `reported`
/// sözcüğünü başka yerde de kullanabilir.
pub fn from_line(line: &str, at_ms: u64) -> Option<Report> {
    let (left, right) = line.split_once(" reported ")?;
    let (by, by_name) = person(left);
    let (target, target_name) = person(right);
    if by.is_none() && target.is_none() {
        return None;
    }
    let after = (target.as_ref()).and_then(|id| Some(&right[right.find(id)? + id.len()..]));
    let subject = after.map(|text| text.trim_matches(|c: char| " ])-:\"".contains(c)));
    Some(Report {
        id: at_ms,
        at_ms,
        by,
        by_name,
        target,
        target_name,
        kind: None,
        subject: subject.filter(|s| !s.is_empty()).map(str::to_owned),
        message: None,
        raw: line.to_owned(),
    })
}

/// RCON'un `Type: "Report"` iletisi.
pub fn from_message(text: &str, at_ms: u64) -> Report {
    let value: Value = serde_json::from_str(text).unwrap_or_default();
    let field = |names: &[&str]| {
        let fields = value.as_object()?;
        let same = |key: &str| names.iter().any(|name| key.eq_ignore_ascii_case(name));
        let (_, value) = fields.iter().find(|(key, _)| same(key))?;
        match value {
            Value::String(text) => Some(text.clone()).filter(|text| !text.is_empty()),
            Value::Number(number) => Some(number.to_string()),
            _ => None,
        }
    };
    let id = |names: &[&str]| field(names).filter(|id| steam_id(id));
    let kind = field(&["Type"]).and_then(|kind| match kind.to_ascii_lowercase().as_str() {
        "0" | "general" => Some(ReportKind::General),
        "1" | "bug" => Some(ReportKind::Bug),
        "2" | "cheat" => Some(ReportKind::Cheat),
        "3" | "abuse" => Some(ReportKind::Abuse),
        "4" | "idea" => Some(ReportKind::Idea),
        _ => None,
    });
    Report {
        id: at_ms,
        at_ms,
        by: id(&["PlayerId", "UserId"]),
        by_name: field(&["PlayerName", "UserName"]),
        target: id(&["TargetId"]),
        target_name: field(&["TargetName"]),
        kind,
        subject: field(&["Subject"]),
        message: field(&["Message"]),
        raw: text.chars().take(4000).collect(),
    }
}

pub fn list(folder: &Path) -> Vec<Report> {
    let text = fs::read(folder.join(FILE)).ok();
    text.and_then(|text| serde_json::from_slice(&text).ok())
        .unwrap_or_default()
}

/// Saklar. Az önceki ihbarın öteki biçimiyse onu tamamlar; kimliği aynı kalır.
pub fn keep(folder: &Path, mut new: Report) -> Result<Report> {
    let mut all = list(folder);
    let twin = all.last().is_some_and(|old| {
        new.at_ms.saturating_sub(old.at_ms) < SAME_MS
            && new.target.is_some()
            && old.target == new.target
            && (old.by.is_none() || new.by.is_none() || old.by == new.by)
            // İki özet satırı iki ayrı ihbardır.
            && old.raw.starts_with('{') != new.raw.starts_with('{')
    });
    if twin && let Some(old) = all.pop() {
        let raw = if new.raw.starts_with('{') { &new } else { &old }
            .raw
            .clone();
        new = Report {
            id: old.id,
            at_ms: old.at_ms,
            by: new.by.or(old.by),
            by_name: new.by_name.or(old.by_name),
            target: new.target,
            target_name: new.target_name.or(old.target_name),
            kind: new.kind.or(old.kind),
            subject: new.subject.or(old.subject),
            message: new.message.or(old.message),
            raw,
        };
    }
    // Aynı milisaniyedeki iki ihbar karışmasın.
    while all.iter().any(|old| old.id == new.id) {
        new.id += 1;
    }
    all.push(new.clone());
    let from = all.len().saturating_sub(KEPT);
    let text = serde_json::to_vec(&all[from..]).map_err(|e| e.to_string())?;
    files::write_atomic(&folder.join(FILE), &text)?;
    Ok(new)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::{Temporary, random_hex};

    const ALI: &str = "76561198000000001";
    const CAN: &str = "76561198000000002";

    /// Satırlar varsayımdır; gerçek örnek gelince buraya konmalı.
    #[test]
    fn likely_shapes_are_read() {
        for line in [
            format!("[PlayerReport] Ali reported Can[{CAN}] - \"hile\""),
            format!("Ali[{ALI}] reported Can[{CAN}] - \"hile\""),
            format!("Ali ({ALI}) reported Can ({CAN}): hile"),
        ] {
            let report = from_line(&line, 5).unwrap();
            assert_eq!(report.target.as_deref(), Some(CAN), "{line}");
            assert_eq!(report.target_name.as_deref(), Some("Can"), "{line}");
            assert_eq!(report.subject.as_deref(), Some("hile"), "{line}");
            assert!(report.by_name.unwrap().ends_with("Ali"), "{line}");
            assert_eq!(report.raw, line);
        }
        assert_eq!(from_line("Steam reported an error", 5), None);
    }

    #[test]
    fn a_report_is_kept_once_and_the_oldest_leave() {
        let name = format!("slice-ihbar-{}", random_hex(8).unwrap());
        let folder = Temporary(std::env::temp_dir().join(name));
        fs::create_dir_all(&folder.0).unwrap();
        let text = format!(
            r#"{{"PlayerId":"{ALI}","PlayerName":"Ali","TargetId":"{CAN}","TargetName":"Can",
            "Subject":"hile","Message":"duvardan görüyor","Type":2}}"#
        );
        let line = from_line(&format!("Ali[{ALI}] reported Can[{CAN}]"), 1000).unwrap();
        let first = keep(&folder.0, line).unwrap();
        let whole = keep(&folder.0, from_message(&text, 1500)).unwrap();
        assert_eq!((whole.id, whole.kind), (first.id, Some(ReportKind::Cheat)));
        assert_eq!(whole.message.as_deref(), Some("duvardan görüyor"));
        assert_eq!(list(&folder.0).len(), 1);
        for at in 0..150 {
            keep(&folder.0, from_message(&text, 10_000 + at)).unwrap();
        }
        let all = list(&folder.0);
        assert_eq!((all.len(), all[99].at_ms), (100, 10_149));
        // Anlaşılmayan ileti de kaybolmaz.
        assert_eq!(from_message("?", 1).raw, "?");
    }
}
