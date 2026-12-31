//! Sunucunun çöp kutusu: silinenler ve kaydedilen dosyaların eski hâlleri.
//!
//! `slice-cop/<kimlik>/` içinde `kayit.json` ve taşınan şeyin kendisi (`icerik`) durur. Aynı
//! diskte taşındığı için büyük klasör de hemen gider.

use std::{
    fs,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use slice_proto::TrashItem;

use crate::{
    Result,
    files::{self, now_ms, random_hex},
    work::refuse_link,
};

pub const FOLDER: &str = "slice-cop";
const NOTE: &str = "kayit.json";
const THING: &str = "icerik";
/// Aşılınca en eskiler kalıcı olarak silinir.
const MOST: u64 = 5 * 1024 * 1024 * 1024;
/// Bir dosyanın saklanan eski hâlleri.
const COPIES: usize = 10;

#[derive(Serialize, Deserialize)]
struct Note {
    path: String,
    folder: bool,
    bytes: u64,
    at_ms: u64,
    old: bool,
}

fn bin(root: &Path) -> Result<PathBuf> {
    let bin = root.join(FOLDER);
    fs::create_dir_all(&bin).map_err(|e| format!("Çöp klasörü açılamadı: {e}"))?;
    refuse_link(&bin)?;
    Ok(bin)
}

fn good_id(id: &str) -> bool {
    (1..=40).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// Klasörün toplam boyu; bağların gittiği yer sayılmaz.
pub fn size(path: &Path) -> u64 {
    let Ok(data) = fs::symlink_metadata(path) else {
        return 0;
    };
    if !data.is_dir() {
        return data.len();
    }
    let entries = fs::read_dir(path).into_iter().flatten().flatten();
    entries.map(|entry| size(&entry.path())).sum()
}

/// `old`: dosya yerinde kalır, bir kopyası saklanır. Değilse taşınır.
pub fn put(root: &Path, full: &Path, path: &str, old: bool) -> Result<()> {
    let data = fs::symlink_metadata(full).map_err(|e| format!("Dosya okunamadı: {e}"))?;
    // Ada göre sıra, zamana göre sıradır; aynı anda gelen iki şey de sırasını korur.
    let last = all(root).first().map_or(0, |(_, note)| note.at_ms);
    let at_ms = now_ms().max(last + 1);
    let place = bin(root)?.join(format!("{at_ms:015}-{}", random_hex(4)?));
    fs::create_dir(&place).map_err(|e| format!("Çöp klasörü açılamadı: {e}"))?;
    let undo = files::Temporary(place.clone());
    let note = Note {
        path: path.to_owned(),
        folder: data.is_dir(),
        bytes: size(full),
        at_ms,
        old,
    };
    let text = serde_json::to_vec(&note).map_err(|e| e.to_string())?;
    files::write_atomic(&place.join(NOTE), &text)?;
    let to = place.join(THING);
    let done = if old {
        fs::copy(full, &to).map(|_| ())
    } else {
        fs::rename(full, &to)
    };
    done.map_err(|e| moved(&e))?;
    std::mem::forget(undo);
    trim(root, &place);
    Ok(())
}

pub fn moved(error: &std::io::Error) -> String {
    // 5: erişim engellendi, 32: başka program kullanıyor.
    let busy = cfg!(windows) && matches!(error.raw_os_error(), Some(5 | 32));
    if busy {
        "Dosyayı başka bir program kullanıyor. Açık olduğu pencereyi kapatıp yeniden deneyin."
            .into()
    } else {
        format!("Dosya taşınamadı: {error}")
    }
}

/// Yeniden eskiye.
fn all(root: &Path) -> Vec<(PathBuf, Note)> {
    let entries = fs::read_dir(root.join(FOLDER))
        .into_iter()
        .flatten()
        .flatten();
    let read = |entry: fs::DirEntry| {
        let kind = entry.file_type().ok()?;
        let good = kind.is_dir() && good_id(entry.file_name().to_str()?);
        let text = fs::read(good.then(|| entry.path())?.join(NOTE)).ok()?;
        Some((entry.path(), serde_json::from_slice(&text).ok()?))
    };
    let mut all: Vec<(PathBuf, Note)> = entries.filter_map(read).collect();
    all.sort_by(|a, b| b.0.cmp(&a.0));
    all
}

/// Yeni gelen (`keep`) hep kalır.
fn trim(root: &Path, keep: &Path) {
    let mut total = 0u64;
    let mut copies = std::collections::HashMap::new();
    for (place, note) in all(root) {
        total = total.saturating_add(note.bytes);
        let mut spare = false;
        if note.old {
            let count = copies.entry(note.path.clone()).or_insert(0);
            *count += 1;
            spare = *count > COPIES;
        }
        if place != keep && (spare || total > MOST) {
            total = total.saturating_sub(note.bytes);
            let _ = fs::remove_dir_all(place);
        }
    }
}

pub fn list(root: &Path) -> Vec<TrashItem> {
    let item = |(place, note): (PathBuf, Note)| {
        Some(TrashItem {
            id: place.file_name()?.to_str()?.to_owned(),
            path: note.path,
            folder: note.folder,
            bytes: note.bytes,
            at_ms: note.at_ms,
            old: note.old,
        })
    };
    all(root).into_iter().filter_map(item).collect()
}

/// Çöpteki şeyin eski yolu, eski hâl olup olmadığı ve şimdiki yeri.
pub fn find(root: &Path, id: &str) -> Result<(String, bool, PathBuf)> {
    let item = all(root)
        .into_iter()
        .find(|(place, _)| good_id(id) && place.ends_with(id));
    let (place, note) = item.ok_or("Bu artık çöpte değil.")?;
    Ok((note.path, note.old, place.join(THING)))
}

/// Kaydı siler; içindeki yerine konmuştur.
pub fn forget(root: &Path, id: &str) {
    if good_id(id) {
        let _ = fs::remove_dir_all(root.join(FOLDER).join(id));
    }
}

/// `None`: hepsini.
pub fn empty(root: &Path, id: Option<&str>) -> Result<()> {
    let mut failed = None;
    for (place, _) in all(root) {
        if id.is_none_or(|id| good_id(id) && place.ends_with(id))
            && let Err(e) = fs::remove_dir_all(&place)
        {
            failed = Some(format!("Bir kısmı silinemedi: {e}"));
        }
    }
    failed.map_or(Ok(()), Err)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_copies_do_not_pile_up() {
        let dir = std::env::temp_dir().join(format!("slice-cop-{}", random_hex(8).unwrap()));
        fs::create_dir(&dir).unwrap();
        let home = files::Temporary(dir);
        let root = &home.0;
        let file = root.join("a.txt");
        for i in 0..COPIES + 5 {
            fs::write(&file, i.to_string()).unwrap();
            put(root, &file, "a.txt", true).unwrap();
        }
        assert_eq!(list(root).len(), COPIES);
        put(root, &file, "a.txt", false).unwrap();
        assert!(!file.exists());
        let items = list(root);
        assert_eq!((items.len(), items[0].old), (COPIES + 1, false));
        let (path, old, thing) = find(root, &items[0].id).unwrap();
        assert_eq!((path.as_str(), old), ("a.txt", false));
        assert_eq!(fs::read_to_string(thing).unwrap(), (COPIES + 4).to_string());
        for id in ["", "..", "../..", "a/b"] {
            assert!(find(root, id).is_err());
        }
        empty(root, Some(&items[0].id)).unwrap();
        assert_eq!(list(root).len(), COPIES);
        empty(root, None).unwrap();
        assert!(list(root).is_empty());
    }
}
