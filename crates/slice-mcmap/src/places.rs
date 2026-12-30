//! Oyunun yerleştirdiği yapılar: chunk'ların `structures.starts` kayıtları.
//!
//! Yapının yeri chunk üretiminin ilk adımında belli olur ve bir daha değişmez. Bu yüzden yarım
//! chunk'larda da vardır ve her chunk bir kez okunur.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use slice_proto::Place;

use crate::nbt::{Broken, COMPOUND, INT, INTS, LIST, Reader, Result, STRING};
use crate::region::{self, Region, Stamp};
use crate::world::spread;

type At = (i32, i32);
/// Bozuk ya da uydurma dünyada liste sonsuza gitmesin.
const MAX_PLACES: usize = 200_000;
const MAX_NAME: usize = 200;
const MAX_IN_CHUNK: usize = 64;

#[derive(Default)]
pub struct Places {
    dir: PathBuf,
    regions: HashMap<At, Seen>,
}

struct Seen {
    /// Bölgede okunacak bir şey kalmadıysa damgası; kaldıysa `None`.
    stamp: Option<Stamp>,
    /// Yapı kaydı okunmuş chunk'lar.
    done: [bool; 1024],
    found: BTreeMap<usize, Vec<Place>>,
}

impl Places {
    /// Yeni chunk'ları okur, bütün yapıları ada ve yere göre sıralı döndürür.
    pub fn read(&mut self, dir: &Path) -> Vec<Place> {
        if self.dir != dir {
            (self.dir, self.regions) = (dir.to_owned(), HashMap::new());
        }
        if let Ok(files) = region::scan(dir) {
            self.regions
                .retain(|at, _| files.iter().any(|f| f.at == *at));
            let fresh: Vec<_> = files
                .into_iter()
                .filter_map(|file| {
                    let known = self.regions.get(&file.at).and_then(|seen| seen.stamp);
                    // Windows, açık dosyanın yazılma zamanını geç günceller.
                    let changed = cfg!(windows) || known != Some(file.stamp);
                    changed.then(|| (Mutex::new(self.regions.remove(&file.at)), file))
                })
                .collect();
            spread(fresh.len(), |i| {
                let (slot, file) = &fresh[i];
                let mut slot = slot.lock().unwrap_or_else(PoisonError::into_inner);
                let old = slot.take().unwrap_or(Seen {
                    stamp: None,
                    done: [false; 1024],
                    found: BTreeMap::new(),
                });
                *slot = Some(update(old, file));
            });
            for (slot, file) in fresh {
                let seen = slot.into_inner().unwrap_or_else(PoisonError::into_inner);
                self.regions.extend(seen.map(|seen| (file.at, seen)));
            }
        }
        let all = self.regions.values().flat_map(|seen| seen.found.values());
        let all = all.flatten().map(|p| (&p.kind, p.x, p.z));
        // Aynı yapı iki chunk'ta kayıtlı olsa da bir kez.
        let all: BTreeSet<_> = all.collect();
        let places = all.into_iter().take(MAX_PLACES).map(|(kind, x, z)| Place {
            kind: kind.clone(),
            x,
            z,
            guess: false,
            name: None,
        });
        places.collect()
    }
}

fn update(mut seen: Seen, file: &region::Found) -> Seen {
    let Ok(mut region) = Region::open(&file.path) else {
        seen.stamp = None;
        return seen;
    };
    let mut whole = true;
    for i in 0..1024 {
        if region.header[i] == 0 {
            // Silinen chunk yeniden üretilebilir.
            seen.done[i] = false;
            seen.found.remove(&i);
            continue;
        }
        if seen.done[i] {
            continue;
        }
        let at = (
            file.at.0 * 32 + i as i32 % 32,
            file.at.1 * 32 + i as i32 / 32,
        );
        let read = region.chunk(at).ok().flatten();
        match read.map(|bytes| starts(&bytes, at)) {
            Some(Ok(Some(places))) => {
                seen.done[i] = true;
                if !places.is_empty() {
                    seen.found.insert(i, places);
                }
            }
            // Henüz yapı adımına gelmemiş ya da okunamadı: sonra yine bakılır.
            _ => whole = false,
        }
    }
    seen.stamp = whole.then_some(file.stamp);
    seen
}

/// Chunk'ta başlayan yapılar; yapı adımı henüz yapılmamışsa `None`.
fn starts(bytes: &[u8], at: At) -> Result<Option<Vec<Place>>> {
    let mut found = Vec::new();
    let (mut x, mut z, mut decided) = (None, None, false);
    let mut field = |r: &mut Reader, tag: u8, name: &str| {
        match (name, tag) {
            ("xPos", INT) => x = Some(r.integer(tag)?),
            ("zPos", INT) => z = Some(r.integer(tag)?),
            ("Status" | "status", STRING) => {
                decided = !matches!(r.string()?, "minecraft:empty" | "empty" | "");
            }
            ("structures" | "Structures", COMPOUND) => r.compound(|r, tag, name| {
                if !matches!((name, tag), ("starts" | "Starts", COMPOUND)) {
                    return r.skip(tag);
                }
                r.compound(|r, tag, name| {
                    if tag != COMPOUND {
                        return r.skip(tag);
                    }
                    let place = start(r, name, at)?;
                    if found.len() < MAX_IN_CHUNK {
                        found.extend(place);
                    }
                    Ok(())
                })
            })?,
            _ => r.skip(tag)?,
        }
        Ok(())
    };
    Reader::root(bytes)?.compound(|r, tag, name| match (name, tag) {
        ("Level", COMPOUND) => r.compound(|r, tag, name| field(r, tag, name)),
        _ => field(r, tag, name),
    })?;
    if (x, z) != (Some(at.0 as i64), Some(at.1 as i64)) {
        return Err(Broken);
    }
    Ok(decided.then_some(found))
}

fn start(r: &mut Reader, key: &str, at: At) -> Result<Option<Place>> {
    let mut id = String::new();
    // Oyunun komutu da başlangıç chunk'ını gösterir; ilk parça (köy meydanı) daha isabetlidir.
    let mut middle = (at.0 * 16 + 8, at.1 * 16 + 8);
    let mut first = true;
    r.compound(|r, tag, name| {
        match (name, tag) {
            ("id", STRING) => id = r.string()?.to_owned(),
            ("Children" | "children", LIST) => r.list(|r, tag| {
                if tag != COMPOUND {
                    return Err(Broken);
                }
                r.compound(|r, tag, name| {
                    if !matches!((name, tag), ("BB" | "bounding_box", INTS)) {
                        return r.skip(tag);
                    }
                    let bounds = r.ints()?;
                    if let (true, Ok(b)) = (first, <[[u8; 4]; 6]>::try_from(bounds)) {
                        let b = b.map(|v| i32::from_be_bytes(v) as i64);
                        let place = ((b[0] + b[3]).div_euclid(2), (b[2] + b[5]).div_euclid(2));
                        // Uydurma bir kutu yapıyı dünyanın öbür ucuna atmasın.
                        let near = |v: i64, chunk: i32| (v - chunk as i64 * 16).abs() < 512;
                        if near(place.0, at.0) && near(place.1, at.1) {
                            middle = (place.0 as i32, place.1 as i32);
                        }
                        first = false;
                    }
                    Ok(())
                })
            })?,
            _ => r.skip(tag)?,
        }
        Ok(())
    })?;
    // "INVALID": burada bakıldı, yapı çıkmadı.
    if id == "INVALID" {
        return Ok(None);
    }
    let name = if id.is_empty() { key } else { &id };
    if name.is_empty() || name.len() > MAX_NAME {
        return Ok(None);
    }
    let name = name.to_ascii_lowercase();
    let kind = if name.contains(':') {
        name
    } else {
        format!("minecraft:{name}")
    };
    let (x, z) = middle;
    Ok(Some(Place {
        kind,
        x,
        z,
        guess: false,
        name: None,
    }))
}
