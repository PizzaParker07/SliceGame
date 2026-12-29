//! CoreProtect'in kayıtlarından zarar olaylarını çıkarır. Veritabanı yalnızca okunur.
//!
//! Zarar: bir oyuncunun koyduğu bloğu başkasının kırması ya da onun sandığından alması.
//! Suçlama kayda dayanır; oyuncu olmayan nedenler oyuncuya yazılmaz.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::Path,
    time::Duration,
};

use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use slice_proto::{Cause, Culprit, Goods, Harm, HarmState, World};

use crate::{Result, console::valid_name};

const DAYS: i64 = 30;
/// Aynı olay sayılan en uzun ara (sn) ve en uzak yer (blok).
const GAP: i64 = 10 * 60;
const NEAR: i32 = 16;
/// Tek olayın en geniş kenarı. Resme ve geri almanın yarıçapına sığmalı.
const WIDEST: i32 = 96;
/// Bundan az blok kırılmış ve eşya alınmamışsa gösterilmez.
const FEWEST: usize = 3;
const MOST_STEPS: usize = 12;
const MOST_MARKS: usize = 60;
/// Çok kalabalık sunucuda bakılan en yeni kayıt sayısı.
const MOST_ROWS: i64 = 1_000_000;
/// Geri alınmış sayılması için geri gelen pay. CoreProtect ateş, su gibi birkaç şeyi hiç
/// geri koymaz.
const MOSTLY: f32 = 0.8;

pub type Place = (i32, i32, i32);

/// Olayın resim için gereken bir değişikliği.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub time: i64,
    pub at: Place,
    /// Değişmeden önceki ve sonraki blok, `minecraft:oak_stairs[facing=east]` gibi; `None` hava.
    pub before: Option<String>,
    pub after: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub harm: Harm,
    pub changes: Vec<Change>,
    /// CoreProtect'teki dünya adı.
    pub world: String,
    /// Kayıttaki saniyeler.
    pub from: i64,
    pub to: i64,
    pub low: Place,
    pub high: Place,
}

impl Event {
    /// `step` anında olayın her yeri: orada o an ne var? `None` hava.
    pub fn at_step(&self, step: u8) -> Vec<(Place, Option<String>)> {
        let steps = usize::from(self.harm.steps.max(1));
        let done = self.changes.len() * usize::from(step).min(steps) / steps;
        let mut places: BTreeMap<Place, Option<String>> = BTreeMap::new();
        for change in &self.changes {
            places.entry(change.at).or_insert(change.before.clone());
        }
        for change in &self.changes[..done] {
            places.insert(change.at, change.after.clone());
        }
        places.into_iter().collect()
    }

    /// `co rollback` ya da `co restore`. Kişiler, zaman ve yer olayla sınırlıdır.
    pub fn command(&self, undo: bool, items_only: bool, now: i64) -> Result<String> {
        let names: Vec<&str> = self.harm.culprits.iter().map(|c| c.name.as_str()).collect();
        // Adlar veritabanından gelir ama konsola yazılacak; yine de süzülür.
        if names.is_empty() || !names.iter().all(|name| valid_culprit(name)) {
            return Err("Kayıttaki adlardan biri komutta kullanılamıyor.".into());
        }
        // Komut yazılana kadar geçen süre ve saniyeye yuvarlama için pay.
        let oldest = (now - self.from).max(0) + 3;
        let newest = (now - self.to - 3).max(0);
        let time = if newest == 0 {
            format!("{oldest}s")
        } else {
            format!("{oldest}s-{newest}s")
        };
        let middle = |a: i32, b: i32| a + (b - a) / 2;
        let (low, high) = (self.low, self.high);
        let at = (
            middle(low.0, high.0),
            middle(low.1, high.1),
            middle(low.2, high.2),
        );
        let reach = (high.0 - at.0, high.1 - at.1, high.2 - at.2);
        let mut command = format!(
            "co {} u:{} t:{time} c:{},{},{} r:{}x{}x{}",
            if undo { "rollback" } else { "restore" },
            names.join(","),
            at.0,
            at.1,
            at.2,
            reach.0.max(1),
            reach.1.max(1),
            reach.2.max(1)
        );
        // Konsolun varsayılan dünyası ana dünyadır; ötekiler ayrıca söylenir.
        if self.harm.world != World::Overworld {
            let plain = |c: char| c.is_alphanumeric() || "_-.".contains(c);
            if !self.world.chars().all(plain) {
                return Err("Dünyanın adı komutta kullanılamıyor.".into());
            }
            command += &format!(" r:#{}", self.world);
        }
        if items_only {
            command += " a:container";
        }
        Ok(command)
    }
}

fn valid_culprit(name: &str) -> bool {
    match name.strip_prefix('#') {
        Some(cause) => {
            !cause.is_empty() && cause.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
        }
        None => valid_name(name),
    }
}

/// Zarar veren, oyuncu olmayan nedenler. Piston, su, yaprak dökülmesi gibi sıradan
/// olaylar burada yoktur ve zarar sayılmaz.
fn cause(name: &str) -> Option<Cause> {
    let Some(what) = name.strip_prefix('#') else {
        return Some(Cause::Player);
    };
    Some(match what {
        "tnt" => Cause::Tnt,
        "creeper" => Cause::Creeper,
        "fire" | "lava" => Cause::Fire,
        "explosion" | "enderman" | "ghast" | "fireball" | "wither" | "wither_skull"
        | "enderdragon" | "dragon" | "ravager" | "zombie" | "silverfish" | "lightning" | "bed"
        | "respawn_anchor" | "end_crystal" | "tnt_minecart" => Cause::Other,
        _ => return None,
    })
}

/// Son 30 günün olayları, yeniden eskiye. `now`: saniye.
pub fn read(database: &Path, now: i64) -> Result<Vec<Event>> {
    let failed = |e: rusqlite::Error| explain(&e);
    // Yalnızca okur: oyunun yazmasını kilitlemez (WAL), dosyayı değiştirmez.
    let db =
        Connection::open_with_flags(database, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(failed)?;
    db.busy_timeout(Duration::from_secs(3)).map_err(failed)?;
    check(&db)?;
    // Bütün sorgular aynı ana baksın.
    let db = db.unchecked_transaction().map_err(failed)?;
    let names = Names::load(&db).map_err(failed)?;
    let incidents = incidents(&db, &names, now - DAYS * 86_400).map_err(failed)?;
    let events = gather(incidents);
    let mut found = Vec::new();
    for group in events {
        if let Some(event) = describe(&db, &names, group).map_err(failed)? {
            found.push(event);
        }
    }
    found.sort_by_key(|e| std::cmp::Reverse(e.to));
    Ok(found)
}

fn explain(error: &rusqlite::Error) -> String {
    use rusqlite::ErrorCode;
    let why = match error.sqlite_error_code() {
        Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => {
            "CoreProtect kayıtları şu an kilitli. Biraz sonra yeniden deneyin."
        }
        Some(ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt) => {
            "CoreProtect'in kayıt dosyası bozuk."
        }
        Some(ErrorCode::CannotOpen) => "CoreProtect'in kayıt dosyası açılamadı.",
        _ => return format!("CoreProtect kayıtları okunamadı: {error}"),
    };
    why.into()
}

/// Bildiğimiz sütunlar yoksa tahmin yürütme.
fn check(db: &Connection) -> Result<()> {
    const NEEDED: [(&str, &str); 6] = [
        (
            "co_block",
            "time,user,wid,x,y,z,type,blockdata,action,rolled_back",
        ),
        (
            "co_container",
            "time,user,wid,x,y,z,type,amount,action,rolled_back",
        ),
        ("co_user", "id,user"),
        ("co_material_map", "id,material"),
        ("co_world", "id,world"),
        ("co_blockdata_map", "id,data"),
    ];
    for (table, columns) in NEEDED {
        let have: rusqlite::Result<HashSet<String>> = db
            .prepare("SELECT lower(name) FROM pragma_table_info(?1)")
            .and_then(|mut q| q.query_map([table], |row| row.get(0))?.collect());
        let have = have.map_err(|e| explain(&e))?;
        if !columns.split(',').all(|column| have.contains(column)) {
            return Err(format!(
                "CoreProtect'in bu sürümünün kayıt düzeni tanınmıyor ({table})."
            ));
        }
    }
    Ok(())
}

struct Names {
    users: HashMap<i64, String>,
    materials: HashMap<i64, String>,
    worlds: HashMap<i64, (World, String)>,
    block_data: HashMap<i64, String>,
}

impl Names {
    fn load(db: &Connection) -> rusqlite::Result<Self> {
        let map = |sql: &str| -> rusqlite::Result<HashMap<i64, String>> {
            let mut query = db.prepare(sql)?;
            let rows = query.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
            rows.collect()
        };
        let worlds = map("SELECT id, world FROM co_world WHERE world IS NOT NULL")?;
        let kind = |name: &str| {
            if name.ends_with("_nether") {
                World::Nether
            } else if name.ends_with("_the_end") {
                World::End
            } else {
                World::Overworld
            }
        };
        // Eklentilerin açtığı ek dünyalar sözleşmede yok. Ana dünya ilk kaydedilendir.
        let first = worlds.iter().filter(|(_, n)| kind(n) == World::Overworld);
        let first = first.min_by_key(|(id, _)| **id).map(|(_, n)| n.clone());
        let ours = |name: &str| {
            first.as_deref().is_some_and(|first| {
                name == first
                    || name.strip_suffix("_nether") == Some(first)
                    || name.strip_suffix("_the_end") == Some(first)
            })
        };
        Ok(Self {
            users: map("SELECT id, user FROM co_user WHERE user IS NOT NULL")?,
            materials: map("SELECT id, material FROM co_material_map WHERE material IS NOT NULL")?,
            block_data: map("SELECT id, data FROM co_blockdata_map WHERE data IS NOT NULL")?,
            worlds: (worlds.into_iter())
                .filter(|(_, name)| ours(name))
                .map(|(id, name)| (id, (kind(&name), name)))
                .collect(),
        })
    }

    fn material(&self, id: i64) -> Option<String> {
        let name = self.materials.get(&id)?.to_lowercase();
        Some(if name.contains(':') {
            name
        } else {
            format!("minecraft:{name}")
        })
    }

    /// Blok durumu, virgülle ayrılmış numaralar olarak saklanır.
    fn block(&self, id: i64, data: Option<&[u8]>) -> Option<String> {
        let name = self.material(id)?;
        let states = data.and_then(|data| {
            let text = std::str::from_utf8(data).ok()?;
            let parts = text.split(',').filter(|part| !part.is_empty());
            let states: Option<Vec<&str>> = parts
                .map(|part| {
                    self.block_data
                        .get(&part.trim().parse().ok()?)
                        .map(String::as_str)
                })
                .collect();
            states.filter(|s| !s.is_empty())
        });
        Some(match states {
            Some(states) => format!("{name}[{}]", states.join(",")),
            None => name,
        })
    }
}

struct Incident {
    time: i64,
    wid: i64,
    at: Place,
    victim: i64,
    culprit: String,
    /// Geri alınmış mı?
    back: bool,
    id: String,
    what: What,
}

enum What {
    Broken { block: Option<String>, item: String },
    Taken { item: String, count: u32 },
}

/// Kayıtlar zaman sırasıyla eklenir, zaman için ayrı dizin ise yoktur; sıra numarasında
/// ikili aramayla başlangıcı bulur.
fn first_row(db: &Connection, table: &str, since: i64) -> rusqlite::Result<i64> {
    let newest: Option<i64> =
        db.query_row(&format!("SELECT max(rowid) FROM {table}"), [], |r| r.get(0))?;
    let newest = newest.unwrap_or(0);
    let mut query = db.prepare(&format!(
        "SELECT time FROM {table} WHERE rowid >= ?1 ORDER BY rowid LIMIT 1"
    ))?;
    let (mut low, mut high) = (0, newest + 1);
    while low < high {
        let middle = low + (high - low) / 2;
        let time: Option<i64> = query.query_row([middle], |r| r.get(0)).optional()?;
        if time.is_some_and(|time| time < since) {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    Ok(low.max(newest - MOST_ROWS))
}

fn incidents(db: &Connection, names: &Names, since: i64) -> rusqlite::Result<Vec<Incident>> {
    // O yere bu kayıttan önce son dokunan; geri alınmış kayıtlar olmamış sayılır.
    let mut before = db.prepare(
        "SELECT user, action FROM co_block \
         WHERE wid = ?1 AND x = ?2 AND z = ?3 AND time <= ?4 AND y = ?5 AND rowid < ?6 \
         AND action IN (0, 1) AND coalesce(rolled_back, 0) NOT IN (1, 3) \
         ORDER BY time DESC, rowid DESC LIMIT 1",
    )?;
    let mut owner =
        |wid: i64, (x, y, z): Place, time: i64, row: i64| -> rusqlite::Result<Option<i64>> {
            let last: Option<(i64, i64)> = before
                .query_row(params![wid, x, z, time, y, row], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
                .optional()?;
            Ok(last.and_then(|(user, action)| {
                let player = names
                    .users
                    .get(&user)
                    .is_some_and(|name| !name.starts_with('#'));
                (action == 1 && player).then_some(user)
            }))
        };
    let mut found = Vec::new();

    let start = first_row(db, "co_block", since)?;
    let mut query = db.prepare(
        "SELECT rowid, time, user, wid, x, y, z, type, blockdata, coalesce(rolled_back, 0) \
         FROM co_block WHERE rowid >= ?1 AND action = 0 AND time >= ?2 ORDER BY rowid",
    )?;
    let mut rows = query.query(params![start, since])?;
    while let Some(row) = rows.next()? {
        let (id, time, user, wid): (i64, i64, i64, i64) =
            (row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?);
        let at = (row.get(4)?, row.get(5)?, row.get(6)?);
        let Some(culprit) = names.users.get(&user).filter(|name| cause(name).is_some()) else {
            continue;
        };
        if !names.worlds.contains_key(&wid) {
            continue;
        }
        let kind: i64 = row.get(7)?;
        let Some(item) = names.material(kind) else {
            continue;
        };
        let Some(victim) = owner(wid, at, time, id)?.filter(|victim| *victim != user) else {
            continue;
        };
        let rolled: i64 = row.get(9)?;
        found.push(Incident {
            time,
            wid,
            at,
            victim,
            culprit: culprit.clone(),
            back: matches!(rolled, 1 | 3),
            id: format!("b{id}"),
            what: What::Broken {
                block: names.block(kind, bytes(row.get_ref(8)?)),
                item,
            },
        });
    }

    let start = first_row(db, "co_container", since)?;
    let mut query = db.prepare(
        "SELECT rowid, time, user, wid, x, y, z, type, amount, action, coalesce(rolled_back, 0) \
         FROM co_container WHERE rowid >= ?1 AND time >= ?2 ORDER BY rowid",
    )?;
    let mut rows = query.query(params![start, since])?;
    // Kendi koyduğunu geri almak zarar değildir.
    let mut own: HashMap<(i64, i64, Place, i64), i64> = HashMap::new();
    while let Some(row) = rows.next()? {
        let (id, time, user, wid): (i64, i64, i64, i64) =
            (row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?);
        let at = (row.get(4)?, row.get(5)?, row.get(6)?);
        let (kind, amount, action, rolled): (i64, i64, i64, i64) =
            (row.get(7)?, row.get(8)?, row.get(9)?, row.get(10)?);
        let back = matches!(rolled, 1 | 3);
        let mine = own.entry((user, wid, at, kind)).or_default();
        if action == 1 {
            if !back {
                *mine += amount;
            }
            continue;
        }
        let stolen = (amount - *mine).max(0);
        if !back {
            *mine = (*mine - amount).max(0);
        }
        let known = names.users.get(&user).filter(|name| cause(name).is_some());
        let (Some(culprit), Some(item)) = (known, names.material(kind)) else {
            continue;
        };
        if action != 0 || stolen == 0 || !names.worlds.contains_key(&wid) {
            continue;
        }
        // Sandığın kırılmasıyla dökülenler kırmayla aynı saniyededir; sahibi kırmadan öncekidir.
        let before_break = db
            .prepare_cached(
                "SELECT min(rowid) FROM co_block WHERE wid = ?1 AND x = ?2 AND z = ?3 \
                 AND time BETWEEN ?4 - 2 AND ?4 AND y = ?5 AND action = 0 AND user = ?6",
            )?
            .query_row(params![wid, at.0, at.2, time, at.1, user], |r| {
                r.get::<_, Option<i64>>(0)
            })?;
        let row = before_break.unwrap_or(i64::MAX);
        let Some(victim) = owner(wid, at, time, row)?.filter(|victim| *victim != user) else {
            continue;
        };
        found.push(Incident {
            time,
            wid,
            at,
            victim,
            culprit: culprit.clone(),
            back,
            id: format!("k{id}"),
            what: What::Taken {
                item,
                count: stolen.try_into().unwrap_or(u32::MAX),
            },
        });
    }
    found.sort_by_key(|i| i.time);
    Ok(found)
}

fn bytes(value: rusqlite::types::ValueRef<'_>) -> Option<&[u8]> {
    match value {
        rusqlite::types::ValueRef::Blob(b) | rusqlite::types::ValueRef::Text(b) => Some(b),
        _ => None,
    }
}

struct Group {
    incidents: Vec<Incident>,
    low: Place,
    high: Place,
    last: i64,
}

fn stretch(low: Place, high: Place, at: Place) -> (Place, Place) {
    (
        (low.0.min(at.0), low.1.min(at.1), low.2.min(at.2)),
        (high.0.max(at.0), high.1.max(at.1), high.2.max(at.2)),
    )
}

/// Aynı kişinin yerindeki yakın zararları tek olayda toplar.
fn gather(incidents: Vec<Incident>) -> Vec<Group> {
    let mut done = Vec::new();
    let mut open: HashMap<(i64, i64), Vec<Group>> = HashMap::new();
    for incident in incidents {
        let groups = open.entry((incident.wid, incident.victim)).or_default();
        done.extend(groups.extract_if(.., |g| incident.time - g.last > GAP));
        let at = incident.at;
        let near = groups.iter_mut().find(|g| {
            let away = |v: i32, low: i32, high: i32| (low - v).max(v - high).max(0);
            let close = away(at.0, g.low.0, g.high.0) <= NEAR
                && away(at.1, g.low.1, g.high.1) <= NEAR
                && away(at.2, g.low.2, g.high.2) <= NEAR;
            let (low, high) = stretch(g.low, g.high, at);
            close && high.0 - low.0 < WIDEST && high.2 - low.2 < WIDEST
        });
        match near {
            Some(group) => {
                (group.low, group.high) = stretch(group.low, group.high, at);
                group.last = incident.time;
                group.incidents.push(incident);
            }
            None => groups.push(Group {
                low: at,
                high: at,
                last: incident.time,
                incidents: vec![incident],
            }),
        }
    }
    done.extend(open.into_values().flatten());
    done
}

fn add(goods: &mut BTreeMap<String, u32>, item: &str, count: u32) {
    let sum = goods.entry(item.to_owned()).or_default();
    *sum = sum.saturating_add(count);
}

fn sorted(goods: BTreeMap<String, u32>) -> Vec<Goods> {
    let mut goods: Vec<Goods> = (goods.into_iter())
        .map(|(id, count)| Goods { id, count })
        .collect();
    goods.sort_by_key(|g| std::cmp::Reverse(g.count));
    goods
}

fn describe(db: &Connection, names: &Names, group: Group) -> rusqlite::Result<Option<Event>> {
    let broken = |i: &&Incident| matches!(i.what, What::Broken { .. });
    let blocks = group.incidents.iter().filter(broken).count();
    let taken = group.incidents.len() - blocks;
    if blocks < FEWEST && taken == 0 {
        return Ok(None);
    }
    let first = &group.incidents[0];
    let (from, to, wid) = (first.time, group.last, first.wid);
    let (world, world_name) = names.worlds[&wid].clone();

    let mut culprits: BTreeMap<&str, (u32, BTreeMap<String, u32>)> = BTreeMap::new();
    let mut lost = BTreeMap::new();
    for incident in &group.incidents {
        let culprit = culprits.entry(&incident.culprit).or_default();
        match &incident.what {
            What::Broken { item, .. } => {
                culprit.0 += 1;
                add(&mut lost, item, 1);
            }
            What::Taken { item, count } => {
                add(&mut culprit.1, item, *count);
                add(&mut lost, item, *count);
            }
        }
    }
    let mut culprits: Vec<Culprit> = (culprits.into_iter())
        .map(|(name, (broken, taken))| Culprit {
            cause: cause(name).unwrap_or(Cause::Other),
            name: name.to_owned(),
            broken,
            taken: sorted(taken),
        })
        .collect();
    let weight =
        |c: &Culprit| u64::from(c.broken) + c.taken.iter().map(|g| u64::from(g.count)).sum::<u64>();
    culprits.sort_by_key(|c| std::cmp::Reverse(weight(c)));

    let share = |all: usize, back: usize| all == 0 || back as f32 >= all as f32 * MOSTLY;
    let back = |blocks: bool| {
        let same = |i: &&Incident| broken(i) == blocks && i.back;
        group.incidents.iter().filter(same).count()
    };
    let state = match (share(blocks, back(true)), share(taken, back(false))) {
        (true, true) => HarmState::Undone,
        (false, true) if taken > 0 => HarmState::ItemsBack,
        _ => HarmState::Open,
    };

    let changes = changes(db, names, &group, from, to)?;
    let mut moments: Vec<i64> = changes.iter().map(|c| c.time).collect();
    moments.dedup();
    let span = (to - from).max(1) as f32;
    let mut marks: Vec<f32> = Vec::new();
    for incident in &group.incidents {
        let mark = (incident.time - from) as f32 / span;
        if marks
            .last()
            .is_none_or(|last| mark - last >= 1.0 / MOST_MARKS as f32)
        {
            marks.push(mark);
        }
    }
    let harm = Harm {
        id: first.id.clone(),
        world,
        victim: names.users[&first.victim].clone(),
        from_ms: from.max(0) as u64 * 1000,
        to_ms: to.max(0) as u64 * 1000,
        view: view(group.low, group.high),
        culprits,
        broken: blocks as u32,
        lost: sorted(lost),
        marks,
        steps: moments.len().clamp(1, MOST_STEPS) as u8,
        state,
    };
    Ok(Some(Event {
        harm,
        changes,
        world: world_name,
        from,
        to,
        low: group.low,
        high: group.high,
    }))
}

/// Kırılanlar ve zarar verenlerin o sırada oraya koydukları, zaman sırasıyla.
fn changes(
    db: &Connection,
    names: &Names,
    group: &Group,
    from: i64,
    to: i64,
) -> rusqlite::Result<Vec<Change>> {
    let mut changes: Vec<Change> = (group.incidents.iter())
        .filter_map(|i| match &i.what {
            What::Broken { block, .. } => Some(Change {
                time: i.time,
                at: i.at,
                before: block.clone(),
                after: None,
            }),
            What::Taken { .. } => None,
        })
        .collect();
    let culprits: HashSet<&str> = group.incidents.iter().map(|i| i.culprit.as_str()).collect();
    // Dizin (wid, x, z, time): sütun sütun sorulur, aralıklar en çok 96 blok.
    let mut query = db.prepare_cached(
        "SELECT time, user, y, z, type, blockdata FROM co_block \
         WHERE wid = ?1 AND x = ?2 AND z BETWEEN ?3 AND ?4 AND time BETWEEN ?5 AND ?6 \
         AND y BETWEEN ?7 AND ?8 AND action = 1",
    )?;
    let (low, high, wid) = (group.low, group.high, group.incidents[0].wid);
    for x in low.0..=high.0 {
        let mut rows = query.query(params![wid, x, low.2, high.2, from, to, low.1, high.1])?;
        while let Some(row) = rows.next()? {
            let user: i64 = row.get(1)?;
            if names
                .users
                .get(&user)
                .is_some_and(|name| culprits.contains(name.as_str()))
            {
                changes.push(Change {
                    time: row.get(0)?,
                    at: (x, row.get(2)?, row.get(3)?),
                    before: None,
                    after: names.block(row.get(4)?, bytes(row.get_ref(5)?)),
                });
            }
        }
    }
    changes.sort_by_key(|c| c.time);
    Ok(changes)
}

/// 3:2, en az 48×32, en çok 192×128; olay ortada.
fn view(low: Place, high: Place) -> [i32; 4] {
    const EDGE: i32 = 8;
    let wide = high.0 - low.0 + 1 + EDGE * 2;
    let deep = high.2 - low.2 + 1 + EDGE * 2;
    let part = ((wide + 2) / 3).max((deep + 1) / 2).clamp(16, 64);
    let x = low.0 + (high.0 - low.0) / 2 - part * 3 / 2;
    let z = low.2 + (high.2 - low.2) / 2 - part;
    [x, z, x + part * 3, z + part * 2]
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::files;

    const NOW: i64 = 1_800_000_000;

    /// CoreProtect 25.0'ın SQLite düzeni.
    pub const SCHEMA: &str = "
        PRAGMA journal_mode = WAL;
        CREATE TABLE co_user (id INTEGER PRIMARY KEY ASC, time INTEGER, user TEXT, uuid TEXT);
        CREATE TABLE co_world (id INTEGER, world TEXT);
        CREATE TABLE co_material_map (id INTEGER, material TEXT);
        CREATE TABLE co_blockdata_map (id INTEGER, data TEXT);
        CREATE TABLE co_block (time INTEGER, user INTEGER, wid INTEGER, x INTEGER, y INTEGER,
            z INTEGER, type INTEGER, data INTEGER, meta BLOB, blockdata BLOB, action INTEGER,
            rolled_back INTEGER);
        CREATE INDEX block_index ON co_block (wid, x, z, time);
        CREATE TABLE co_container (time INTEGER, user INTEGER, wid INTEGER, x INTEGER, y INTEGER,
            z INTEGER, type INTEGER, data INTEGER, amount INTEGER, metadata BLOB, action INTEGER,
            rolled_back INTEGER);
        INSERT INTO co_user VALUES (1, 0, 'Ali', ''), (2, 0, 'Yaman', ''), (3, 0, '#tnt', ''),
            (4, 0, '#piston', ''), (5, 0, 'Baran', '');
        INSERT INTO co_world VALUES (1, 'world'), (2, 'world_nether'), (3, 'baska');
        INSERT INTO co_material_map VALUES (1, 'minecraft:oak_planks'), (2, 'minecraft:chest'),
            (3, 'minecraft:diamond'), (4, 'minecraft:oak_stairs'), (5, 'minecraft:tnt');
        INSERT INTO co_blockdata_map VALUES (1, 'facing=east'), (2, 'half=bottom');";

    struct Log {
        db: Connection,
        file: files::Temporary,
    }

    impl Log {
        fn new() -> Self {
            let name = format!("slice-zarar-test-{}.db", files::random_hex(8).unwrap());
            let file = files::Temporary(std::env::temp_dir().join(name));
            let db = Connection::open(&file.0).unwrap();
            db.execute_batch(SCHEMA).unwrap();
            Self { db, file }
        }

        fn block(&self, ago: i64, user: i64, wid: i64, at: Place, kind: i64, action: i64) {
            self.db
                .execute(
                    "INSERT INTO co_block VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, NULL, ?8, ?9, 0)",
                    params![
                        NOW - ago,
                        user,
                        wid,
                        at.0,
                        at.1,
                        at.2,
                        kind,
                        (kind == 4).then_some(&b"1,2"[..]),
                        action
                    ],
                )
                .unwrap();
        }

        fn chest(&self, ago: i64, user: i64, at: Place, amount: i64, action: i64) {
            self.db.execute(
                "INSERT INTO co_container VALUES (?1, ?2, 1, ?3, ?4, ?5, 3, 0, ?6, NULL, ?7, 0)",
                params![NOW - ago, user, at.0, at.1, at.2, amount, action],
            ).unwrap();
        }

        fn read(&self) -> Vec<Event> {
            read(&self.file.0, NOW).unwrap()
        }
    }

    #[test]
    fn a_ruined_house_is_one_event() {
        let log = Log::new();
        // Ev otuz günden eski olabilir; sahibi yine bilinir.
        for x in 0..5 {
            log.block(90 * 86_400, 1, 1, (x, 64, 0), 4, 1);
        }
        log.block(90 * 86_400, 1, 1, (6, 64, 0), 2, 1);
        log.chest(80 * 86_400, 1, (6, 64, 0), 20, 1);
        log.block(1000, 5, 1, (2, 65, 2), 1, 1); // Baran'ın kendi yeri
        for x in 0..3 {
            log.block(600 - i64::from(x) * 10, 2, 1, (x, 64, 0), 4, 0);
        }
        log.block(560, 3, 1, (3, 64, 0), 4, 0);
        log.block(555, 2, 1, (3, 64, 0), 5, 1); // yerine TNT koydu
        log.chest(550, 2, (6, 64, 0), 12, 0);

        let events = log.read();
        assert_eq!(events.len(), 1);
        let harm = &events[0].harm;
        assert_eq!(
            (harm.victim.as_str(), harm.world, harm.broken),
            ("Ali", World::Overworld, 4)
        );
        let brief: Vec<_> = harm
            .culprits
            .iter()
            .map(|c| (c.name.as_str(), c.cause, c.broken))
            .collect();
        assert_eq!(
            brief,
            [("Yaman", Cause::Player, 3), ("#tnt", Cause::Tnt, 1)]
        );
        assert_eq!(
            harm.culprits[0].taken,
            [Goods {
                id: "minecraft:diamond".into(),
                count: 12
            }]
        );
        assert_eq!(harm.lost[0].count, 12);
        assert_eq!((harm.state, harm.steps), (HarmState::Open, 5));
        assert_eq!((harm.marks[0], *harm.marks.last().unwrap()), (0.0, 1.0));
        let [x0, z0, x1, z1] = harm.view;
        assert_eq!((x1 - x0, z1 - z0), (48, 32));
        assert!(x0 < 0 && x1 > 6 && z0 < 0 && z1 > 0);

        let stairs = Some("minecraft:oak_stairs[facing=east,half=bottom]".to_owned());
        assert!(events[0].at_step(0).iter().all(|(_, b)| *b == stairs));
        let end = events[0].at_step(harm.steps);
        assert_eq!(end[0], ((0, 64, 0), None));
        assert_eq!(end[3].1.as_deref(), Some("minecraft:tnt"));
        assert_eq!(
            events[0]
                .at_step(1)
                .iter()
                .filter(|(_, b)| b.is_none())
                .count(),
            1
        );

        assert_eq!(
            events[0].command(true, false, NOW).unwrap(),
            "co rollback u:Yaman,#tnt t:603s-547s c:3,64,0 r:3x1x1"
        );
        assert!(
            events[0]
                .command(false, true, NOW)
                .unwrap()
                .starts_with("co restore ")
        );
        assert!(
            events[0]
                .command(true, true, NOW)
                .unwrap()
                .ends_with(" a:container")
        );
    }

    #[test]
    fn ordinary_life_is_not_harm() {
        let log = Log::new();
        for x in 0..5 {
            log.block(5000, 1, 1, (x, 64, 0), 1, 1);
            log.block(4000, 1, 1, (x, 64, 0), 1, 0); // kendi evini yıktı
            log.block(3900, 2, 1, (x, 64, 0), 1, 0); // sahibi kalmamış yer
            log.block(3000, 2, 1, (x, 60, 9), 1, 0); // doğal arazi
            log.block(5000, 1, 1, (x, 70, 0), 1, 1);
            log.block(2000, 4, 1, (x, 70, 0), 1, 0); // piston
            log.block(5000, 1, 3, (x, 80, 0), 1, 1);
            log.block(2000, 2, 3, (x, 80, 0), 1, 0); // eklenti dünyası
        }
        // İki blok az sayılır.
        log.block(5000, 1, 1, (50, 64, 0), 1, 1);
        log.block(5000, 1, 1, (51, 64, 0), 1, 1);
        log.block(1000, 2, 1, (50, 64, 0), 1, 0);
        log.block(1000, 2, 1, (51, 64, 0), 1, 0);
        // Kendi koyduğunu geri aldı.
        log.block(5000, 1, 1, (90, 64, 0), 2, 1);
        log.chest(900, 2, (90, 64, 0), 5, 1);
        log.chest(800, 2, (90, 64, 0), 5, 0);
        assert_eq!(log.read(), []);
        // Fazlası hırsızlıktır.
        log.chest(700, 2, (90, 64, 0), 1, 0);
        assert_eq!(log.read()[0].harm.lost[0].count, 1);
    }

    #[test]
    fn far_or_late_harm_is_separate_and_old_is_left_out() {
        let log = Log::new();
        let ruin = |ago: i64, x: i32, wid: i64| {
            for i in 0..3 {
                log.block(ago + 1000, 1, wid, (x + i, 64, 0), 1, 1);
            }
            for i in 0..3 {
                log.block(ago, 2, wid, (x + i, 64, 0), 1, 0);
            }
        };
        ruin(40 * 86_400, 0, 1);
        ruin(9000, 100, 1);
        ruin(9000, 200, 1);
        ruin(5000, 100, 1);
        ruin(300, 0, 2);
        let events = log.read();
        let brief: Vec<_> = events.iter().map(|e| (NOW - e.to, e.low.0)).collect();
        assert_eq!(brief.len(), 4);
        assert_eq!(brief[0], (300, 0));
        assert_eq!(events[0].harm.world, World::Nether);
        let command = events[0].command(true, false, NOW).unwrap();
        assert!(command.ends_with(" r:#world_nether"), "{command}");
        let ids: HashSet<_> = events.iter().map(|e| &e.harm.id).collect();
        assert_eq!(ids.len(), 4);
    }

    #[test]
    fn undone_harm_is_recognised() {
        let log = Log::new();
        for x in 0..3 {
            log.block(5000, 1, 1, (x, 64, 0), 1, 1);
        }
        log.block(5000, 1, 1, (3, 64, 0), 2, 1);
        for x in 0..3 {
            log.block(100, 2, 1, (x, 64, 0), 1, 0);
        }
        log.chest(100, 2, (3, 64, 0), 4, 0);
        let id = log.read()[0].harm.id.clone();
        log.db
            .execute("UPDATE co_container SET rolled_back = 1", [])
            .unwrap();
        assert_eq!(log.read()[0].harm.state, HarmState::ItemsBack);
        log.db
            .execute("UPDATE co_block SET rolled_back = 1 WHERE action = 0", [])
            .unwrap();
        let again = &log.read()[0].harm;
        assert_eq!((again.state, &again.id), (HarmState::Undone, &id));
        // Geri gelen blok yeniden kırılırsa sahibi hâlâ Ali'dir.
        for x in 0..3 {
            log.block(10, 5, 1, (x, 64, 0), 1, 0);
        }
        assert!(
            log.read()[0]
                .harm
                .culprits
                .iter()
                .any(|c| c.name == "Baran")
        );
    }

    #[test]
    fn unreadable_records_are_explained() {
        let place = files::Temporary(
            std::env::temp_dir().join(format!("slice-zarar-{}", files::random_hex(8).unwrap())),
        );
        assert!(read(&place.0, NOW).unwrap_err().contains("açılamadı"));
        assert!(!place.0.exists(), "salt okunur açış dosya yaratmamalı");
        std::fs::write(&place.0, "bu bir veritabani degil, duz yazi ".repeat(100)).unwrap();
        assert!(read(&place.0, NOW).unwrap_err().contains("bozuk"));

        let log = Log::new();
        log.db
            .execute_batch("ALTER TABLE co_block RENAME COLUMN rolled_back TO baska")
            .unwrap();
        assert!(read(&log.file.0, NOW).unwrap_err().contains("tanınmıyor"));

        // Oyun yazarken (WAL) okunabilir ve oyunu engellemez.
        let log = Log::new();
        log.db.execute_batch("BEGIN IMMEDIATE").unwrap();
        log.block(10, 1, 1, (0, 0, 0), 1, 1);
        assert_eq!(read(&log.file.0, NOW), Ok(vec![]));
        log.db.execute_batch("COMMIT").unwrap();
        // Tam kilit
        log.db
            .execute_batch("PRAGMA journal_mode = DELETE; BEGIN EXCLUSIVE")
            .unwrap();
        assert!(read(&log.file.0, NOW).unwrap_err().contains("kilitli"));
    }

    #[test]
    fn strange_names_never_reach_the_console() {
        for good in ["Yaman", "#tnt", "#end_crystal"] {
            assert!(valid_culprit(good));
        }
        for bad in ["", "#", "a b", "Ali\nstop", "#tnt r:#global", "a,b"] {
            assert!(!valid_culprit(bad), "{bad}");
        }
    }
}
