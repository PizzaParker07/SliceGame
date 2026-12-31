//! Oyuncunun belli bir yerine eşya koymak ve eşyayı bir yerden ötekine taşımak.
//!
//! Oyuncu o sırada oynuyordur. Bu yüzden her adım tek komuttur: `execute ... if <yerlerde tam da
//! gördüğümüz eşyalar var> run <değiştir>`. Oyun koşula ve değişikliğe aynı anda bakar. Üstüne
//! yazılan her eşyanın bir kopyasının başka bir yerde durduğu da koşulun içindedir; oyuncu araya
//! girerse komut hiçbir şey yapmaz. En kötü sonuç fazladan bir kopyadır, kayıp olmaz.

use std::time::Duration;

use slice_proto::{Deed, DeedKind, Game, Reply, ServerId, Stack, State};
use tokio::sync::mpsc;

use crate::{
    Result, console, deeds,
    itemlist::{stack, valid_id},
    process::Input,
    rules::{Expect, say_within},
    service::Service,
    snbt::{self, Value},
    software::numbers,
};

const PATIENCE: Duration = Duration::from_secs(8);
/// İçi dolu sandıklar gibi uzun eşyalar komuta üç kez yazılır.
const LONGEST: usize = 60_000;
const BAG: std::ops::RangeInclusive<i32> = 0..=35;

/// Sürümün komut ve kayıt biçimi.
#[derive(Clone, Copy, Debug)]
struct Style {
    /// 1.21.5'ten beri zırh ve ikinci el `equipment` altındadır.
    apart: bool,
    /// 1.17'den beri `item replace`; öncesinde `replaceitem`.
    item: bool,
    /// 1.20.5'ten beri özellikler `components` altındadır; öncesinde `tag`.
    components: bool,
}

impl Style {
    fn of(version: &str) -> Result<Self> {
        let version = numbers(version).unwrap_or([u32::MAX; 3]);
        if version < [1, 13, 0] {
            return Err(
                "Bu Minecraft sürümü oyuncunun envanterini söylemiyor; eşya yerine konamaz. \
                 1.13 ve sonrasında yapılabilir."
                    .into(),
            );
        }
        Ok(Self {
            apart: version >= [1, 21, 5],
            item: version >= [1, 17, 0],
            components: version >= [1, 20, 5],
        })
    }
}

/// Komuttaki adı. Numaralar `Reply::Inventory`'dekilerdir.
fn place(slot: i32) -> Option<String> {
    Some(match slot {
        0..=8 => format!("hotbar.{slot}"),
        9..=35 => format!("inventory.{}", slot - 9),
        100 => "armor.feet".into(),
        101 => "armor.legs".into(),
        102 => "armor.chest".into(),
        103 => "armor.head".into(),
        -106 => "weapon.offhand".into(),
        _ => return None,
    })
}

fn worn(slot: i32) -> Option<&'static str> {
    match slot {
        100 => Some("feet"),
        101 => Some("legs"),
        102 => Some("chest"),
        103 => Some("head"),
        -106 => Some("offhand"),
        _ => None,
    }
}

/// Bir yerde duran eşya.
#[derive(Clone, Debug)]
pub struct Held {
    stack: Stack,
    /// Oyunun yazdığı bütün özellikler, yeri dışında: koşula aynen konur.
    body: String,
    /// 1.20.4 ve öncesinin özellikleri.
    tag: String,
    value: Value,
}

/// Yer, orada olması gereken ve onunla karışabilecek eşya.
type When<'a> = (i32, Option<&'a Held>, Option<&'a Held>);

/// Oyunun kısmi karşılaştırması: `wanted` koşulu `found`'a da uyar mı?
fn part_of(wanted: &Value, found: &Value) -> bool {
    match (wanted, found) {
        (Value::Map(wanted), Value::Map(found)) => (wanted.iter())
            .all(|(key, value)| found.get(key).is_some_and(|other| part_of(value, other))),
        (Value::List(wanted), Value::List(found)) => {
            let any = |value| found.iter().any(|other| part_of(value, other));
            wanted.iter().all(any) && (found.is_empty() || !wanted.is_empty())
        }
        _ => wanted == found,
    }
}

impl PartialEq for Held {
    fn eq(&self, other: &Self) -> bool {
        self.value == other.value
    }
}

impl Held {
    /// `data`: oyunun söylediği eşya. `slot`: yazıyorsa yeri.
    fn read(data: &str) -> Option<(Self, Option<i32>)> {
        let fields = snbt::fields(data)?;
        let Value::Map(mut value) = snbt::parse(data)? else {
            return None;
        };
        let slot = match value.remove("Slot") {
            Some(slot) => Some(slot.int()?),
            None => None,
        };
        let count = value.get("count").or_else(|| value.get("Count"));
        let stack = Stack {
            id: value.get("id")?.text()?.to_owned(),
            count: count.map_or(Some(1), |c| c.int()?.try_into().ok())?,
        };
        let tag = fields.iter().find(|(key, _)| key == "tag");
        let body: Vec<String> = (fields.iter())
            .filter(|(key, _)| key != "Slot")
            .map(|(key, text)| format!("{key}:{text}"))
            .collect();
        let found = Self {
            tag: tag.map(|(_, text)| (*text).to_owned()).unwrap_or_default(),
            body: body.join(","),
            value: Value::Map(value),
            stack,
        };
        // Ad komuta yazılacak; oyunun söylediğine de güvenilmez.
        let plain = valid_id(&found.stack.id) && !data.contains(char::is_control);
        plain.then_some((found, slot))
    }
}

impl Style {
    /// Yerdeki eşyayı gösteren yol.
    fn path(self, slot: i32) -> String {
        match worn(slot).filter(|_| self.apart) {
            Some(worn) => format!("equipment.{worn}"),
            None => format!("Inventory[{{Slot:{slot}b}}]"),
        }
    }

    /// `execute` koşulu. `None`: o yer boş.
    ///
    /// Oyunun karşılaştırması kısmidir: "hasarlı kılıç", hasarlı ve büyülü kılıca da uyar.
    /// `other`: orada durabilecek öteki eşya; karışacaksa o olmadığı da sorulur.
    fn when(self, slot: i32, held: Option<&Held>, other: Option<&Held>) -> String {
        let ask = |word: &str, body: &str| {
            let nbt = match worn(slot).filter(|_| self.apart) {
                Some(worn) => format!("{{equipment:{{{worn}:{{{body}}}}}}}"),
                None if body.is_empty() => format!("{{Inventory:[{{Slot:{slot}b}}]}}"),
                None => format!("{{Inventory:[{{Slot:{slot}b,{body}}}]}}"),
            };
            format!(" {word} entity @s[nbt={nbt}]")
        };
        let Some(held) = held else {
            return ask("unless", "");
        };
        let mut all = ask("if", &held.body);
        // Özelliği olmayan eşya, özelliklisiyle karışmasın.
        let kind = if self.components { "components" } else { "tag" };
        if held.value.get(kind).is_none() {
            all += &ask("unless", &format!("{kind}:{{}}"));
        }
        if let Some(other) =
            other.filter(|other| *other != held && part_of(&held.value, &other.value))
        {
            all += &ask("unless", &other.body);
        }
        all
    }

    fn step(self, player: &str, when: &[When], change: &str) -> String {
        let when: String = when
            .iter()
            .map(|(s, held, other)| self.when(*s, *held, *other))
            .collect();
        format!("execute as {player}{when} run {change}")
    }

    fn put(self, slot: i32, stack: Option<&Stack>) -> Option<String> {
        let place = place(slot)?;
        let (id, count) = stack.map_or(("minecraft:air", 1), |s| (s.id.as_str(), s.count));
        Some(if self.item {
            format!("item replace entity @s {place} with {id} {count}")
        } else {
            format!("replaceitem entity @s {place} {id} {count}")
        })
    }

    /// Bütün özellikleriyle kopyalar.
    fn copy(self, from: i32, to: i32, held: &Held) -> Option<String> {
        let (from, to) = (place(from)?, place(to)?);
        Some(if self.item {
            format!("item replace entity @s {to} from entity @s {from}")
        } else {
            let Stack { id, count } = &held.stack;
            format!("replaceitem entity @s {to} {id}{} {count}", held.tag)
        })
    }

    /// Boş yere taşır: önce kopya, kopya yerindeyse eskisi silinir.
    fn shift(self, player: &str, from: (i32, &Held), to: i32) -> Option<Vec<String>> {
        let (from, held) = from;
        Some(vec![
            self.step(
                player,
                &[(from, Some(held), None), (to, None, None)],
                &self.copy(from, to, held)?,
            ),
            self.step(
                player,
                &[(from, Some(held), None), (to, Some(held), None)],
                &self.put(from, None)?,
            ),
        ])
    }

    /// İki dolu yeri değiştirir; `spare` çantanın boş bir yeridir. `x`: seçici olan (zırh) yer.
    fn swap(
        self,
        player: &str,
        x: (i32, &Held),
        y: (i32, &Held),
        spare: i32,
    ) -> Option<Vec<String>> {
        let ((x, a), (y, b)) = (x, y);
        let (is_a, is_b) = (|at| (at, Some(a), Some(b)), |at| (at, Some(b), Some(a)));
        let step = |when: &[When], change: &str| self.step(player, when, change);
        Some(vec![
            step(
                &[is_a(x), is_b(y), (spare, None, None)],
                &self.copy(x, spare, a)?,
            ),
            step(&[is_a(spare), is_a(x), is_b(y)], &self.copy(y, x, b)?),
            step(&[is_a(spare), is_b(x), is_b(y)], &self.copy(spare, y, a)?),
            // Oyun `y`'ye koymayı reddettiyse geri dönülür.
            step(&[is_a(spare), is_b(x), is_b(y)], &self.copy(spare, x, a)?),
            // Fazla kopya ancak ikisi de yerindeyse silinir.
            step(&[is_a(spare), is_a(y), is_b(x)], &self.put(spare, None)?),
            step(&[is_a(spare), is_a(x), is_b(y)], &self.put(spare, None)?),
        ])
    }
}

/// Konsol satırı bu yerin sorusunun yanıtı mı? `Some(None)`: orası boş.
pub fn heard<'a>(text: &'a str, player: &str, slot: i32, path: &str) -> Option<Option<&'a str>> {
    if let Some((who, data)) = text.split_once(" has the following entity data: ") {
        // Görünen ada takım eki gelebilir: "[VIP] Ali"
        let mut words = who.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'));
        let (_, told) = Held::read(data)?;
        let apart = !path.starts_with("Inventory");
        let ours = if apart {
            told.is_none()
        } else {
            told == Some(slot)
        };
        return (ours && words.any(|word| word == player)).then_some(Some(data));
    }
    let empty = text.strip_prefix("Found no elements matching ") == Some(path)
        // 1.13
        || text.strip_prefix("Can't get ").and_then(|t| t.strip_suffix("; tag doesn't exist"))
            == Some(path);
    empty.then_some(None)
}

/// Sorunun oyuncu gittiği için yanıtsız kaldığını söyleyen satır.
pub fn gone(text: &str) -> bool {
    text == "No entity was found"
}

struct Hands {
    style: Style,
    player: String,
    input: mpsc::Sender<Input>,
}

impl Hands {
    async fn look(&self, slot: i32) -> Result<Option<Held>> {
        let path = self.style.path(slot);
        let command = format!("data get entity {} {path}", self.player);
        let expect = Expect::Slot {
            player: self.player.clone(),
            slot,
            path: path.clone(),
        };
        let answer = say_within(&self.input, command, expect, false, PATIENCE).await?;
        let answer = answer.ok_or("Sunucu envanter komutunu tanımadı.")?;
        if gone(&answer) {
            return Err("Oyuncu oyunda değil.".into());
        }
        let found = heard(&answer, &self.player, slot, &path).flatten();
        found
            .map(|data| Held::read(data).map(|(held, _)| held))
            .map_or(Ok(None), |held| {
                held.map(Some).ok_or("Eşya okunamadı.".into())
            })
    }

    fn run(&self, shown: String, steps: Vec<String>) -> Result<()> {
        if steps.iter().any(|step| step.len() > LONGEST) {
            return Err("Bu eşyanın içi çok dolu, buradan taşınamıyor.".into());
        }
        let ask = Input::Steps { shown, steps };
        (self.input.try_send(ask)).map_err(|_| "Sunucu komutları okumuyor.".into())
    }
}

fn found(held: Option<&Held>) -> Option<&Stack> {
    held.map(|held| &held.stack)
}

const TOUCHED: &str = "Oyuncu o yeri az önce değiştirdi, dokunulmadı. Yeniden deneyin.";

impl Service {
    fn hands(&self, server: &ServerId, player: &str) -> Result<Hands> {
        let instance = self.instance(server)?;
        if instance.game != Game::Minecraft {
            return Err("Bu yalnızca Minecraft sunucularında var.".into());
        }
        let style = Style::of(&instance.version().ok_or("Önce sunucu kurulmalı.")?)?;
        let data = instance.lock();
        if !matches!(data.state, State::Running { .. }) {
            return Err("Eşya koymak için sunucu açık olmalı.".into());
        }
        let named = |p: &&slice_proto::Player| p.name.eq_ignore_ascii_case(player);
        let player = data.players.iter().find(named);
        let player = player.ok_or("Oyuncu oyunda değil.")?.name.clone();
        if !console::valid_name(&player) {
            return Err("Oyuncu adı geçersiz.".into());
        }
        Ok(Hands {
            style,
            player,
            input: data.input.clone().ok_or("Sunucu kapalı.")?,
        })
    }

    pub(crate) async fn put_item(
        &self,
        server: &ServerId,
        player: &str,
        slot: i32,
        item: Option<Stack>,
        was: Option<Stack>,
    ) -> Result<Reply> {
        let hands = self.hands(server, player)?;
        let there = place(slot).ok_or("Böyle bir yer yok.")?;
        if let Some(item) = &item {
            if !valid_id(&item.id) {
                return Err("Eşyanın kimliği geçersiz.".into());
            }
            // Modların yığın boyu bilinmez; oyunun kendi üst sınırı 99'dur.
            let most = if item.id.starts_with("minecraft:") {
                stack(&item.id)
            } else {
                99
            };
            if !(1..=most).contains(&item.count) {
                return Err(format!("Buraya bu eşyadan 1 ile {most} arası konabilir."));
            }
        }
        let instance = self.instance(server)?;
        let _turn = instance.hands.lock().await;
        let old = hands.look(slot).await?;
        if found(old.as_ref()) != was.as_ref() {
            return Err(TOUCHED.into());
        }
        if old.is_none() && item.is_none() {
            return Ok(Reply::Done);
        }
        let change = hands
            .style
            .put(slot, item.as_ref())
            .ok_or("Böyle bir yer yok.")?;
        let step = hands
            .style
            .step(&hands.player, &[(slot, old.as_ref(), None)], &change);
        hands.run(change.replace("@s", &hands.player), vec![step])?;
        let new = hands.look(slot).await?;
        if found(new.as_ref()) != item.as_ref() {
            return Err(if new == old {
                format!(
                    "Oyun bu eşyayı oraya ({there}) koymadı: ya oraya uymuyor ya da böyle bir eşya yok."
                )
            } else {
                TOUCHED.into()
            });
        }
        // Aynısı zaten oradaysa verilmiş bir şey yoktur.
        if let Some(item) = item.filter(|item| Some(item) != was.as_ref()) {
            instance.note(Deed {
                note: Some(format!("{} {}", item.count, item.id)),
                ..deeds::new(DeedKind::Give, &hands.player)
            });
        }
        Ok(Reply::Done)
    }

    pub(crate) async fn move_item(
        &self,
        server: &ServerId,
        player: &str,
        from: i32,
        to: i32,
    ) -> Result<Reply> {
        let hands = self.hands(server, player)?;
        let (Some(old), Some(new)) = (place(from), place(to)) else {
            return Err("Böyle bir yer yok.".into());
        };
        if from == to {
            return Ok(Reply::Done);
        }
        let instance = self.instance(server)?;
        let _turn = instance.hands.lock().await;
        let a = hands.look(from).await?.ok_or(TOUCHED)?;
        let b = hands.look(to).await?;
        if b.as_ref() == Some(&a) {
            return Ok(Reply::Done);
        }
        let mut spare = None;
        let steps = match &b {
            None => hands.style.shift(&hands.player, (from, &a), to),
            Some(b) => {
                let bag = self.inventory(server, hands.player.clone()).await?;
                let free = |slot: &i32| !bag.iter().any(|item| item.slot == *slot);
                let free = BAG
                    .rev()
                    .find(free)
                    .ok_or("Yerlerini değiştirmek için oyuncunun çantasında bir boş yer olmalı.")?;
                spare = Some(free);
                // Zırh yeri her eşyayı almaz: önce o denenir, almazsa hiçbir şey değişmez.
                let (x, y) = if worn(from).is_some() {
                    ((from, &a), (to, b))
                } else {
                    ((to, b), (from, &a))
                };
                hands.style.swap(&hands.player, x, y, free)
            }
        };
        let shown = format!("{} · {old} → {new}", hands.player);
        hands.run(shown, steps.ok_or("Böyle bir yer yok.")?)?;
        let now = (hands.look(from).await?, hands.look(to).await?);
        let left = match spare {
            Some(spare) => hands.look(spare).await?,
            None => None,
        };
        if left.is_some_and(|left| left == a || Some(&left) == b.as_ref()) {
            return Err(
                "Oyuncu o anda eşyalarını oynattı. Kaybolan bir şey yok, ama çantasında \
                 fazladan bir kopya kalmış olabilir."
                    .into(),
            );
        }
        if now.1.as_ref() == Some(&a) && now.0 == b {
            return Ok(Reply::Done);
        }
        if now.0.as_ref() == Some(&a) && now.1 == b {
            return Err(format!(
                "Oyun bu eşyayı oraya ({new}) koymadı: oraya uymuyor olabilir."
            ));
        }
        if now.0.as_ref() == Some(&a) && now.1.as_ref() == Some(&a) {
            return Err("Oyuncu o anda eşyalarını oynattı: eşya iki yerde de duruyor.".into());
        }
        Err(TOUCHED.into())
    }
}

#[cfg(test)]
#[path = "../tests/ortak/canta.rs"]
mod bag;

#[cfg(test)]
mod tests {
    use super::{bag::Bag, *};

    const NEW: Style = Style {
        apart: true,
        item: true,
        components: true,
    };
    const PLAIN: &str = r#"id: "minecraft:iron_sword", count: 1"#;
    const HURT: &str =
        r#"id: "minecraft:iron_sword", count: 1, components: {"minecraft:damage": 3}"#;
    const MAGIC: &str = r#"id: "minecraft:iron_sword", count: 1, components: {"minecraft:damage": 3, "minecraft:custom_name": '"a]}\\"b"', "minecraft:enchantments": {"minecraft:unbreaking": 3}}"#;
    const DIRT: &str = r#"id: "minecraft:dirt", count: 64"#;
    const PLATE: &str = r#"id: "minecraft:iron_chestplate", count: 1"#;

    fn bag(apart: bool, slots: &[(i32, &str)]) -> Bag {
        let slots = slots.iter().map(|(slot, body)| (*slot, (*body).to_owned()));
        Bag {
            slots: slots.collect(),
            apart,
        }
    }

    fn held(body: &str) -> Held {
        Held::read(&format!("{{{body}}}")).unwrap().0
    }

    fn at(bag: &Bag, slot: i32) -> Option<&str> {
        bag.slots.get(&slot).map(String::as_str)
    }

    #[test]
    fn slots_keep_the_inventorys_numbers() {
        // `Reply::Inventory` ile aynı numara, oyunun koda gömülü adları.
        for (slot, name) in [
            (0, "hotbar.0"),
            (8, "hotbar.8"),
            (9, "inventory.0"),
            (35, "inventory.26"),
            (100, "armor.feet"),
            (101, "armor.legs"),
            (102, "armor.chest"),
            (103, "armor.head"),
            (-106, "weapon.offhand"),
        ] {
            assert_eq!(place(slot).as_deref(), Some(name));
        }
        for bad in [-1, 36, 99, 104, 106] {
            assert_eq!(place(bad), None, "{bad}");
        }
        assert!(Style::of("1.12.2").is_err());
        let old = Style::of("1.16.5").unwrap();
        assert!(!old.item && !old.apart && !old.components);
        let middle = Style::of("1.21.4").unwrap();
        assert!(middle.item && !middle.apart && middle.components);
        assert_eq!(middle.path(103), "Inventory[{Slot:103b}]");
        assert_eq!(NEW.path(103), "equipment.head");
    }

    #[test]
    fn answers_belong_to_the_asked_place() {
        let path = NEW.path(9);
        let text = r#"[VIP] Ali has the following entity data: {Slot: 9b, id: "minecraft:dirt", count: 2}"#;
        assert!(heard(text, "Ali", 9, &path).unwrap().is_some());
        for (player, slot) in [("Al", 9), ("Ali", 10)] {
            assert_eq!(heard(text, player, slot, &NEW.path(slot)), None);
        }
        // Servisin öteki soruları karışmaz.
        for other in [
            "Ali has the following entity data: {head: {id: \"minecraft:dirt\", count: 1}}",
            "Ali has the following entity data: []",
            "Found no elements matching equipment",
        ] {
            assert_eq!(heard(other, "Ali", 103, "equipment.head"), None, "{other}");
        }
        for empty in [
            "Found no elements matching equipment.head",
            "Can't get equipment.head; tag doesn't exist",
        ] {
            assert_eq!(heard(empty, "Ali", 103, "equipment.head"), Some(None));
        }
        assert!(Held::read("{id: \"a b\", count: 1}").is_none());
    }

    #[test]
    fn things_move_whole_in_every_style() {
        let old = Style::of("1.16.5").unwrap();
        let sword = r#"id: "minecraft:iron_sword", Count: 1b, tag: {Damage: 3, display: {Name: '{"text":"a}]"}'}}"#;
        let new = Style::of("1.20.1").unwrap();
        for (style, item) in [(old, sword), (new, sword), (NEW, MAGIC)] {
            let mut bag = bag(style.apart, &[(3, item)]);
            for step in style.shift("Ali", (3, &held(item)), -106).unwrap() {
                bag.run(&step);
            }
            assert_eq!(at(&bag, 3), None, "{style:?}");
            assert_eq!(held(at(&bag, -106).unwrap()), held(item), "{style:?}");
        }
    }

    #[test]
    fn full_places_are_swapped() {
        // Benzer eşyalar da: biri ötekinin koşuluna uyar.
        for (a, b) in [
            (PLAIN, MAGIC),
            (MAGIC, PLAIN),
            (HURT, MAGIC),
            (MAGIC, HURT),
            (DIRT, MAGIC),
        ] {
            let mut bag = bag(true, &[(0, a), (20, b)]);
            for step in NEW.swap("Ali", (0, &held(a)), (20, &held(b)), 35).unwrap() {
                bag.run(&step);
            }
            assert_eq!((at(&bag, 0), at(&bag, 20)), (Some(b), Some(a)));
            assert_eq!(bag.slots.len(), 2);
        }
    }

    #[test]
    fn a_refused_place_changes_nothing() {
        // Toprak göğüse girmez. İkinci yer de seçiciyse geri alınır.
        let boots = r#"id: "minecraft:iron_boots", count: 1"#;
        for (x, y, a, b) in [
            (102, 5, PLATE, DIRT),
            (102, 100, PLATE, boots),
            (103, 100, DIRT, boots),
        ] {
            let before = bag(true, &[(x, a), (y, b)]);
            let mut bag = before.clone();
            for step in NEW.swap("Ali", (x, &held(a)), (y, &held(b)), 35).unwrap() {
                bag.run(&step);
            }
            assert_eq!(bag.slots, before.slots, "{x} {y}");
        }
        let mut bag = bag(true, &[(5, DIRT)]);
        for step in NEW.shift("Ali", (5, &held(DIRT)), 102).unwrap() {
            bag.run(&step);
        }
        assert_eq!(at(&bag, 5), Some(DIRT));
    }

    /// Oyuncu her iki adımın arasında rastgele oynatır; hiçbir eşya yok olmamalı.
    #[test]
    fn nothing_is_lost_while_the_player_plays() {
        let mut seed = 7u32;
        let mut random = move |most: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (seed >> 16) % most
        };
        let things = [PLAIN, HURT, MAGIC, DIRT];
        for round in 0..20_000 {
            let (a, b) = (things[random(4) as usize], things[random(4) as usize]);
            if a == b {
                continue;
            }
            let mut bag = bag(true, &[(0, a), (20, b)]);
            let mut cursor: Option<String> = None;
            let full = random(2) == 0;
            let steps = if full {
                NEW.swap("Ali", (0, &held(a)), (20, &held(b)), 35)
            } else {
                NEW.shift("Ali", (0, &held(a)), 35)
            };
            for step in steps.unwrap() {
                bag.run(&step);
                if random(3) == 0 {
                    // Tıklama: elindekiyle o yerdekini değiştirir.
                    let slot = [0, 20, 35, 4][random(4) as usize];
                    let taken = bag.slots.remove(&slot);
                    if let Some(item) = cursor.take() {
                        bag.slots.insert(slot, item);
                    }
                    cursor = taken;
                }
            }
            let left: Vec<&String> = bag.slots.values().chain(&cursor).collect();
            for item in [a, b] {
                assert!(
                    left.iter().any(|l| *l == item),
                    "{round}: {item} kayboldu: {left:?}"
                );
            }
        }
    }
}
