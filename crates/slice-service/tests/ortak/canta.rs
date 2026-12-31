// Oyunun `item replace`, `replaceitem` ve `data get entity` komutlarının küçük bir taklidi.
// Hem birim testleri hem sahte sunucu kullanır; `snbt`'yi içine alan verir.

use std::collections::BTreeMap;

use super::snbt::{self, Value};

/// Yer numarasından eşyanın oyunun yazdığı hâline (yeri olmadan).
#[derive(Clone, Debug, Default)]
pub struct Bag {
    pub slots: BTreeMap<i32, String>,
    /// 1.21.5'ten beri.
    pub apart: bool,
}

const WORN: [(&str, i32); 5] = [
    ("feet", 100),
    ("legs", 101),
    ("chest", 102),
    ("head", 103),
    ("offhand", -106),
];

/// Oyunun kısmi karşılaştırması: istenende yazmayan alana bakılmaz.
fn fits(wanted: &Value, found: Option<&Value>) -> bool {
    match (wanted, found) {
        (Value::Map(wanted), Some(Value::Map(found))) => wanted
            .iter()
            .all(|(key, value)| fits(value, found.get(key))),
        (Value::List(wanted), Some(Value::List(found))) if wanted.is_empty() => found.is_empty(),
        (Value::List(wanted), Some(Value::List(found))) => wanted
            .iter()
            .all(|value| found.iter().any(|other| fits(value, Some(other)))),
        (wanted, found) => Some(wanted) == found,
    }
}

fn slot(name: &str) -> i32 {
    let (group, rest) = name.split_once('.').unwrap();
    match group {
        "hotbar" => rest.parse().unwrap(),
        "inventory" => rest.parse::<i32>().unwrap() + 9,
        _ => WORN.iter().find(|(worn, _)| *worn == rest).unwrap().1,
    }
}

impl Bag {
    pub fn text(&self) -> String {
        let bag = self
            .slots
            .iter()
            .filter(|(slot, _)| !self.apart || (0..36).contains(*slot));
        let bag: Vec<String> = bag.map(|(slot, body)| with(*slot, body)).collect();
        format!("[{}]", bag.join(", "))
    }

    pub fn worn(&self) -> String {
        let worn = WORN.iter().filter_map(|(name, slot)| {
            let body = self.slots.get(slot)?;
            Some(format!("{name}: {{{body}}}"))
        });
        format!("{{{}}}", worn.collect::<Vec<_>>().join(", "))
    }

    fn put(&mut self, to: i32, body: Option<String>) -> String {
        // Göğüs, bacak ve ayak yalnızca kendi zırhını alır; baş her şeyi alır.
        let kind = [(100, "boots"), (101, "leggings"), (102, "chestplate")];
        let needs = kind.iter().find(|(slot, _)| *slot == to);
        if let (Some(body), Some((_, needs))) = (&body, needs)
            && !body.contains(needs)
        {
            return "No targets accepted item into slot".into();
        }
        match body {
            Some(body) => self.slots.insert(to, body),
            None => self.slots.remove(&to),
        };
        "Replaced a slot on Ali with [x]".into()
    }

    /// Oyunun yanıtı. Koşulu tutmayan komut bir şey yazmaz.
    pub fn run(&mut self, command: &str) -> Option<String> {
        if let Some(path) = command.strip_prefix("data get entity Ali ") {
            let at = if let Some(name) = path.strip_prefix("equipment.") {
                slot(&format!("armor.{name}"))
            } else {
                let number = path.strip_prefix("Inventory[{Slot:")?;
                number.strip_suffix("b}]")?.parse().unwrap()
            };
            return Some(match self.slots.get(&at) {
                Some(body) if path.starts_with("equipment") => {
                    format!("Ali has the following entity data: {{{body}}}")
                }
                Some(body) => format!("Ali has the following entity data: {}", with(at, body)),
                None => format!("Found no elements matching {path}"),
            });
        }
        let mut rest = command.strip_prefix("execute as Ali")?;
        while !rest.starts_with(" run ") {
            let (positive, after) = match rest.strip_prefix(" if entity @s[nbt=") {
                Some(after) => (true, after),
                None => (
                    false,
                    rest.strip_prefix(" unless entity @s[nbt=").expect(command),
                ),
            };
            let ends = after.match_indices("}]").map(|(at, _)| at + 1);
            let found = ends.filter_map(|at| Some((snbt::parse(&after[..at])?, at)));
            let (wanted, at) = found.last().expect(command);
            let now = format!("{{Inventory: {}, equipment: {}}}", self.text(), self.worn());
            let now = snbt::parse(&now).expect("çanta okunamadı");
            if fits(&wanted, Some(&now)) != positive {
                return None;
            }
            rest = &after[at + 1..];
        }
        let change = &rest[5..];
        if let Some(change) = change.strip_prefix("item replace entity @s ") {
            let (to, what) = change.split_once(' ').unwrap();
            let body = match what.strip_prefix("from entity @s ") {
                Some(from) => self.slots.get(&slot(from)).cloned(),
                None => {
                    let (id, count) = what.strip_prefix("with ")?.split_once(' ').unwrap();
                    fresh(id, "", count, "count: ", "")
                }
            };
            return Some(self.put(slot(to), body));
        }
        let change = change
            .strip_prefix("replaceitem entity @s ")
            .expect(command);
        let (to, what) = change.split_once(' ').unwrap();
        let (what, count) = what.rsplit_once(' ').unwrap();
        let (id, tag) = what.split_at(what.find('{').unwrap_or(what.len()));
        Some(self.put(slot(to), fresh(id, tag, count, "Count: ", "b")))
    }
}

fn with(slot: i32, body: &str) -> String {
    format!("{{Slot: {slot}b, {body}}}")
}

fn fresh(id: &str, tag: &str, count: &str, name: &str, end: &str) -> Option<String> {
    let tag = if tag.is_empty() {
        String::new()
    } else {
        format!(", tag: {tag}")
    };
    (id != "minecraft:air").then(|| format!("id: \"{id}\", {name}{count}{end}{tag}"))
}
