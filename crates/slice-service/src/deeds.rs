//! İşlem geçmişi: kim atıldı, yasaklandı, yetki ya da eşya aldı. Minecraft ve Rust ortaktır.
//!
//! ```ignore
//! instance.note(Deed {
//!     name: Some("Ali".into()),
//!     note: Some("küfür".into()),
//!     ..deeds::new(DeedKind::Kick, "76561198000000001")
//! });
//! ```
//!
//! Aynı işlem iki yoldan bildirilebilir: panel yaptığını, konsol okuyucusu da oyunun satırını
//! yazar. Birkaç saniye içindeki ikisi tek kayıtta birleşir, bu yüzden çağıran düşünmek zorunda
//! değildir. Birleşen kayıt aynı `id` ile yeniden duyurulur.

use std::{
    fs,
    path::Path,
    sync::{Mutex, PoisonError},
};

use slice_proto::{Deed, DeedKind, Event};

use crate::{
    Result,
    files::{self, now_ms},
    service::Instance,
};

const FILE: &str = "slice-islemler.json";
const KEPT: usize = 500;
/// Oyunun yanıtı bu kadar gecikebilir.
const SAME_MS: u64 = 5000;

/// Dosyayı aynı anda iki yerden değiştirmemek için.
#[derive(Default)]
pub struct Deeds(Mutex<()>);

/// Boş alanları doldurulacak kayıt. `id`'yi [`Instance::note`] verir.
pub fn new(kind: DeedKind, player: impl Into<String>) -> Deed {
    Deed {
        id: 0,
        at_ms: now_ms(),
        kind,
        player: player.into(),
        name: None,
        by: None,
        role: None,
        note: None,
    }
}

/// Eskiden yeniye.
pub fn list(folder: &Path) -> Vec<Deed> {
    let text = fs::read(folder.join(FILE)).ok();
    text.and_then(|text| serde_json::from_slice(&text).ok())
        .unwrap_or_default()
}

/// Birbiriyle çelişmiyorlar: biri ötekinin bilmediğini söylüyor olabilir.
fn agree<T: PartialEq>(a: &Option<T>, b: &Option<T>) -> bool {
    a.is_none() || b.is_none() || a == b
}

fn same(old: &Deed, new: &Deed) -> bool {
    new.at_ms.abs_diff(old.at_ms) < SAME_MS
        && old.kind == new.kind
        && agree(&old.by, &new.by)
        && agree(&old.role, &new.role)
        && agree(&old.note, &new.note)
        // Aynı eşyanın üst üste verilmesi ayrı işlemlerdir.
        && old.kind != DeedKind::Give
}

/// Saklar. `None`: zaten aynen vardı.
fn keep(folder: &Path, mut new: Deed) -> Result<Option<Deed>> {
    let mut all = list(folder);
    // Araya başka işlem girdiyse (yasakla, kaldır, yine yasakla) bu yeni bir işlemdir.
    let theirs = |old: &&mut Deed| old.player.eq_ignore_ascii_case(&new.player);
    let last = all.iter_mut().rev().find(theirs);
    if let Some(old) = last.filter(|old| same(old, &new)) {
        let before = old.clone();
        old.name = old.name.take().or(new.name);
        old.by = old.by.take().or(new.by);
        old.role = old.role.or(new.role);
        old.note = old.note.take().or(new.note);
        if *old == before {
            return Ok(None);
        }
        new = old.clone();
    } else {
        let last = all.last().map_or(0, |deed| deed.id);
        new.id = new.at_ms.max(last + 1);
        all.push(new.clone());
    }
    let from = all.len().saturating_sub(KEPT);
    let text = serde_json::to_vec(&all[from..]).map_err(|e| e.to_string())?;
    files::write_atomic(&folder.join(FILE), &text)?;
    Ok(Some(new))
}

impl Instance {
    /// Geçmişe yazar ve duyurur. Yazılamazsa işlem yine yapılmıştır; yalnızca günlüğe düşer.
    pub fn note(&self, deed: Deed) {
        let kept = {
            let _one = self.deeds.0.lock().unwrap_or_else(PoisonError::into_inner);
            keep(self.folder(), deed)
        };
        match kept {
            Ok(Some(deed)) => self.send(Event::Deed {
                server: self.id.clone(),
                deed,
            }),
            Ok(None) => {}
            Err(e) => eprintln!("{}: işlem geçmişi yazılamadı: {e}", self.id.0),
        }
    }
}

#[cfg(test)]
mod tests {
    use slice_proto::Role;

    use super::*;

    #[test]
    fn two_reports_of_one_deed_become_one() {
        let name = format!("slice-islem-{}", files::random_hex(8).unwrap());
        let dir = files::Temporary(std::env::temp_dir().join(name));
        fs::create_dir(&dir.0).unwrap();
        let at = |at_ms, deed: Deed| keep(&dir.0, Deed { at_ms, ..deed }).unwrap();
        let first = at(1000, new(DeedKind::Kick, "Ali")).unwrap();
        // Oyunun satırı nedeni de söyler.
        let told = Deed {
            note: Some("küfür".into()),
            ..new(DeedKind::Kick, "ali")
        };
        let whole = at(3000, told.clone()).unwrap();
        assert_eq!((whole.id, whole.at_ms), (first.id, 1000));
        assert_eq!(whole.note.as_deref(), Some("küfür"));
        assert_eq!(at(3500, told.clone()), None);
        assert!(at(9000, told).is_some(), "sonraki atma ayrıdır");
        let role = |role| Deed {
            role: Some(role),
            ..new(DeedKind::Promote, "Ali")
        };
        at(20_000, role(Role::Owner));
        at(20_001, role(Role::Moderator));
        for _ in 0..2 {
            let log = Deed {
                note: Some("64 minecraft:oak_log".into()),
                ..new(DeedKind::Give, "Ali")
            };
            at(20_002, log);
        }
        let all = list(&dir.0);
        assert_eq!(all.len(), 6);
        assert!(all.windows(2).all(|w| w[0].id < w[1].id));
        for (i, kind) in [DeedKind::Ban, DeedKind::Unban, DeedKind::Ban]
            .into_iter()
            .enumerate()
        {
            at(30_000 + i as u64, new(kind, "Can"));
        }
        assert_eq!(list(&dir.0).len(), 9);
        for i in 0..KEPT as u64 {
            at(100_000 + i, new(DeedKind::Ban, format!("p{i}")));
        }
        let all = list(&dir.0);
        assert_eq!((all.len(), all[0].player.as_str()), (KEPT, "p0"));
    }
}
