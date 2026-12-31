//! Diske henüz yazılmamış bloklar. Oyunun içindeki aracı değişikliği anında bildirir; oyun aynı
//! chunk'ı ancak saniyeler sonra yazar. Aradaki sürede okunan chunk'ın üstüne bunlar konur.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::BlockChange;
use crate::blocks::{self, AIR};
use crate::numbers::State;
use crate::surface::{Chunk, Edit, Edits};

type At = (i32, i32);
/// Chunk içindeki yer: `(y, z * 16 + x)`.
type Spot = (i32, usize);

/// Dünya başına tutulan blok.
pub const MOST: usize = 200_000;
/// Chunk sütunlarının yüksekliği 16 bite, bölüm numarası 8 bite sığmalı.
const HEIGHTS: std::ops::Range<i32> = -2032..2032;
/// Bundan sonra yazılmış chunk değişikliği kesinlikle içerir. Oyun chunk'ı bellekten kopyalar,
/// dosyaya sırası gelince yazar; yoğunlukta araya saniyeler girer.
const CERTAIN: Duration = Duration::from_secs(15);
/// Blok da aynı görünüyorsa bu kadarı yeter. Yazılma zamanı tam saniyedir.
const LIKELY: Duration = Duration::from_secs(2);

/// Bir chunk'ın bekleyen blokları.
pub struct Live {
    /// İçerik değiştikçe değişir; hiçbir zaman eskisine dönmez.
    pub serial: u64,
    pub edits: Arc<Edits>,
    /// Ne zaman ve kaçıncı sırada geldiler.
    ages: HashMap<Spot, (SystemTime, u64)>,
}

/// Bir chunk'ın okunmaya başlandığı andaki hâli.
pub type Snapshot = (u64, Arc<Edits>);

pub struct Overlay {
    chunks: HashMap<At, Live>,
    count: usize,
    most: usize,
    clock: u64,
}

impl Default for Overlay {
    fn default() -> Self {
        // Karo önbelleği diskte kalır: önceki açılışın sayıları bir daha çıkmamalı.
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        Self {
            chunks: HashMap::new(),
            count: 0,
            most: MOST,
            clock: now.map_or(1, |now| now.as_nanos() as u64),
        }
    }
}

impl Overlay {
    #[cfg(test)]
    pub fn with_room(most: usize) -> Self {
        Self {
            most,
            ..Self::default()
        }
    }

    pub fn snapshot(&self, chunk: At) -> Option<Snapshot> {
        let live = self.chunks.get(&chunk)?;
        Some((live.serial, live.edits.clone()))
    }

    pub fn serial(&self, chunk: At) -> Option<u64> {
        self.chunks.get(&chunk).map(|live| live.serial)
    }

    /// Görünüşü değişen chunk'lar. Aynı bloğa sonra gelen geçerlidir.
    pub fn put(&mut self, changes: &[BlockChange], when: SystemTime) -> HashSet<At> {
        let mut changed = HashSet::new();
        let mut known: HashMap<Option<&str>, Edit> = HashMap::new();
        for change in changes.iter().filter(|c| HEIGHTS.contains(&c.y)) {
            let name = change.block.as_deref();
            let edit = known.entry(name).or_insert_with(|| edit(name));
            let chunk = (change.x >> 4, change.z >> 4);
            let spot = (change.y, ((change.z & 15) * 16 + (change.x & 15)) as usize);
            self.clock += 1;
            let live = self.chunks.entry(chunk).or_insert_with(|| Live {
                serial: 0,
                edits: Arc::default(),
                ages: HashMap::new(),
            });
            let new = live.ages.insert(spot, (when, self.clock)).is_none();
            self.count += new as usize;
            if new || live.edits.get(&spot) != Some(&*edit) {
                Arc::make_mut(&mut live.edits).insert(spot, edit.clone());
                live.serial = self.clock;
                changed.insert(chunk);
            }
        }
        if self.count > self.most {
            changed.extend(self.make_room());
        }
        changed
    }

    /// En eskileri atar; onda bir boş yer açılır ki her blokta yeniden sıralanmasın.
    fn make_room(&mut self) -> Vec<At> {
        let ages = self.chunks.values().flat_map(|live| live.ages.values());
        let mut orders: Vec<u64> = ages.map(|(_, order)| *order).collect();
        let extra = (self.count - self.most + self.most / 10).min(orders.len() - 1);
        let (_, &mut limit, _) = orders.select_nth_unstable(extra);
        let old = |live: &Live| -> Vec<Spot> {
            let spots = live.ages.iter().filter(|(_, (_, order))| *order < limit);
            spots.map(|(spot, _)| *spot).collect()
        };
        let all = self.chunks.iter().map(|(at, live)| (*at, old(live)));
        let gone: Vec<_> = all.filter(|(_, spots)| !spots.is_empty()).collect();
        for (at, spots) in &gone {
            self.remove(*at, spots);
        }
        gone.into_iter().map(|(at, _)| at).collect()
    }

    fn remove(&mut self, chunk: At, spots: &[Spot]) {
        let Some(live) = self.chunks.get_mut(&chunk) else {
            return;
        };
        let edits = Arc::make_mut(&mut live.edits);
        for spot in spots {
            edits.remove(spot);
            self.count -= live.ages.remove(spot).is_some() as usize;
        }
        self.clock += 1;
        live.serial = self.clock;
        if live.ages.is_empty() {
            self.chunks.remove(&chunk);
        }
    }

    /// Chunk `written` anında yazılmış. Artık diskte de olan blokları bırakır.
    pub fn settle(&mut self, chunk: At, disk: &Chunk, written: u32) {
        let Some(live) = self.chunks.get(&chunk) else {
            return;
        };
        let written = UNIX_EPOCH + Duration::from_secs(written as u64);
        let on_disk = |(spot, (when, _)): &(&Spot, &(SystemTime, u64))| {
            let after = |gap: Duration| written >= *when + gap;
            let same = || match live.edits.get(*spot) {
                Some(edit) => disk.shows(spot.0, spot.1, &state(&edit.look)),
                None => Same::Yes,
            };
            after(CERTAIN)
                || match same() {
                    Same::Yes => true,
                    Same::Perhaps => after(LIKELY),
                    Same::No => false,
                }
        };
        let spots = live.ages.iter().filter(on_disk).map(|(spot, _)| *spot);
        let spots: Vec<Spot> = spots.collect();
        if !spots.is_empty() {
            self.remove(chunk, &spots);
        }
    }

    pub fn clear(&mut self) -> Vec<At> {
        self.count = 0;
        self.chunks.drain().map(|(at, _)| at).collect()
    }
}

/// Diskteki blok beklenenle aynı mı?
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Same {
    Yes,
    /// Çelişmiyor ama dosya bazı özellikleri yazmamış (26.3'ten beri varsayılanlar yazılmaz).
    Perhaps,
    No,
}

fn edit(name: Option<&str>) -> Edit {
    Edit {
        style: name.map_or(AIR, blocks::parse),
        look: name.unwrap_or("minecraft:air").to_owned(),
    }
}

/// "minecraft:oak_stairs[facing=east,half=bottom]"
pub fn state(look: &str) -> State {
    let (name, props) = look.split_once('[').unwrap_or((look, ""));
    let props = props.trim_end_matches(']').split(',');
    let props = props.filter_map(|prop| prop.split_once('='));
    State {
        name: match name.contains(':') {
            true => name.to_owned(),
            false => format!("minecraft:{name}"),
        },
        props: props
            .map(|(key, value)| (key.to_owned(), value.to_owned()))
            .collect(),
    }
}

/// 4×4 chunk'ın bekleyen blokları, 3B örücünün istediği biçimde.
#[derive(Default)]
pub struct Pending {
    pub states: Vec<State>,
    /// Chunk'ın sırası (`z * 4 + x`), yükseklik, sütun ve `states` içindeki yeri; hava `None`.
    pub cells: Vec<(usize, i32, usize, Option<usize>)>,
}

impl Pending {
    pub fn new(chunks: &[Option<Snapshot>; 16]) -> Self {
        let mut pending = Self::default();
        let mut known: HashMap<&str, usize> = HashMap::new();
        for (i, (_, edits)) in chunks
            .iter()
            .enumerate()
            .filter_map(|(i, chunk)| Some((i, chunk.as_ref()?)))
        {
            for (&(y, column), edit) in edits.iter() {
                let state = (edit.style != AIR).then(|| {
                    *known.entry(&edit.look).or_insert_with(|| {
                        pending.states.push(state(&edit.look));
                        pending.states.len() - 1
                    })
                });
                pending.cells.push((i, y, column, state));
            }
        }
        pending
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(x: i32, y: i32, block: Option<&str>) -> BlockChange {
        BlockChange {
            x,
            y,
            z: 0,
            block: block.map(str::to_owned),
        }
    }

    #[test]
    fn the_oldest_blocks_make_room() {
        let mut overlay = Overlay::with_room(100);
        let now = SystemTime::now();
        for x in 0..100 {
            overlay.put(&[change(x, 5, Some("stone"))], now);
        }
        assert_eq!(overlay.count, 100);
        let first = overlay.serial((0, 0));
        // Yinelenen blok yer tutmaz, görünüşü de değiştirmez.
        assert!(overlay.put(&[change(3, 5, Some("stone"))], now).is_empty());
        assert_eq!(overlay.serial((0, 0)), first);

        let changed = overlay.put(&[change(200, 5, None)], now);
        assert_eq!(changed, HashSet::from([(0, 0), (12, 0)]));
        assert_eq!(overlay.count, 90);
        let left = overlay.snapshot((0, 0)).unwrap().1;
        assert!(left.contains_key(&(5, 3)), "az önce yenilendi");
        assert!(!left.contains_key(&(5, 4)) && left.contains_key(&(5, 15)));
        let all: usize = overlay.chunks.values().map(|live| live.edits.len()).sum();
        assert_eq!(all, overlay.count);
        let count = overlay.chunks.len();
        assert_eq!(overlay.clear().len(), count);
        assert!(overlay.chunks.is_empty() && overlay.count == 0);
    }

    #[test]
    fn heights_outside_the_world_are_ignored() {
        let mut overlay = Overlay::default();
        let far = [i32::MIN, -2033, 2032, i32::MAX].map(|y| change(0, y, None));
        assert!(overlay.put(&far, SystemTime::now()).is_empty());
        let edge = BlockChange {
            z: i32::MIN,
            ..change(i32::MAX, 0, Some("a"))
        };
        assert_eq!(overlay.put(&[edge], SystemTime::now()).len(), 1);
    }
}
