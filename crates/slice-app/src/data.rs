//! Örnek Minecraft verisi. Servis bağlanınca bu dosya kalkacak.

use std::collections::BTreeMap;
use std::time::Instant;

use gpui::SharedString;
use slice_3d::Track;
use slice_proto::Position;

use crate::{art::Thing, map::Spot};
use Thing::*;

pub const DIMS: [&str; 3] = ["Dünya", "Nether", "End"];
pub const MODES: [&str; 4] = ["Hayatta kalma", "Yaratıcı", "Macera", "İzleyici"];

/// Bir yuvadaki eşya. Resmi olmayan eşya adının başıyla gösterilir.
#[derive(Clone, PartialEq, Debug)]
pub struct Stack {
    /// Oyundaki tam kimliği: "minecraft:diamond_sword", "rifle.ak". Örnekte boştur.
    pub id: SharedString,
    pub thing: Option<Thing>,
    /// Oyundaki adı, örneğin "diamond_sword". Örnekte boştur.
    pub key: SharedString,
    pub name: SharedString,
    pub count: u32,
}

impl Stack {
    pub fn from_id(id: &str, count: u32) -> Self {
        let name = id.split_once(':').map_or(id, |(_, name)| name);
        let ends = |tail: &str| name.ends_with(tail);
        let thing = match name {
            "bow" | "crossbow" => Some(Bow),
            "bread" => Some(Bread),
            "diamond" => Some(Diamond),
            "ender_pearl" => Some(Pearl),
            "stone" | "cobblestone" | "andesite" | "cobbled_deepslate" | "gravel" => Some(Stone),
            "grass_block" | "dirt" => Some(Grass),
            "sand" | "sandstone" => Some(Sand),
            "obsidian" => Some(Obsidian),
            "tnt" => Some(Tnt),
            _ if ends("_sword") => Some(Sword),
            _ if ends("_pickaxe") => Some(Pickaxe),
            _ if ends("apple") => Some(Apple),
            _ if ends("torch") => Some(Torch),
            _ if ends("_planks") => Some(Planks),
            _ if ends("_log") || ends("_wood") => Some(Log),
            _ if ends("glass") => Some(Glass),
            _ => None,
        };
        Self {
            id: id.to_owned().into(),
            thing,
            // Modların eşyaları aynı adı taşıyabilir; onların kimliği tam kalır.
            key: match id.split_once(':') {
                Some((from, _)) if from != "minecraft" => id.to_owned().into(),
                _ => name.to_owned().into(),
            },
            name: name.replace('_', " ").into(),
            count,
        }
    }
}

pub struct Person {
    pub name: SharedString,
    pub dim: usize,
    /// Yeri biliniyor mu? Bilinmiyorsa haritada görünmez.
    pub placed: bool,
    pub height: f32,
    /// Bildirilen yerlerden çıkan yol; haritadaki simge de 3B'deki gövde de bunu izler.
    pub track: Track,
    pub home: Spot,
    pub hearts: Option<usize>,
    pub food: Option<usize>,
    pub level: Option<u32>,
    pub progress: f32,
    pub mode: Option<usize>,
    pub minutes: u32,
    /// Rust: SteamID64 ve gecikme (ms).
    pub steam: Option<String>,
    pub ping: Option<u32>,
    pub hotbar: [Option<Stack>; 9],
    pub bag: Vec<Option<Stack>>,
    /// Baştan ayağa.
    pub armour: [Option<Stack>; 4],
    /// Sol el.
    pub left: Option<Stack>,
    /// Rust oyuncusunun üstündekiler, yuva numarasıyla.
    pub pack: BTreeMap<i32, Stack>,
    /// Üstünde ne olduğu en az bir kez okundu. Okunmadıysa boş yuva gösterilmez.
    pub searched: bool,
    /// Oyunun verdiği sayılar; `hearts` ve `food` bunların onda biridir.
    pub health: Option<f32>,
    pub kcal: Option<u32>,
    pub water: Option<u32>,
}

impl Person {
    pub fn stranger(name: &str) -> Self {
        Self {
            name: name.to_owned().into(),
            dim: 0,
            placed: false,
            height: 64.0,
            track: Track::new([0.0, 64.0, 0.0], None, Instant::now()),
            home: (0.0, 0.0),
            hearts: None,
            food: None,
            level: None,
            progress: 0.0,
            mode: None,
            minutes: 0,
            steam: None,
            ping: None,
            hotbar: Default::default(),
            bag: vec![None; 27],
            armour: Default::default(),
            left: None,
            pack: BTreeMap::new(),
            searched: false,
            health: None,
            kcal: None,
            water: None,
        }
    }

    /// Bildirilen yer. `live`: anlık akıştan; değilse iki saniyede bir gelen listeden. İlk
    /// kez göründüyse ya da başka dünyaya geçtiyse `true`: yolu baştan başlar.
    pub fn stand(&mut self, at: &Position, yaw: Option<f32>, live: bool, now: Instant) -> bool {
        // Akış sürerken listedeki yer ve dünya daha eskidir.
        if !live && self.placed && self.track.is_live(now) {
            return false;
        }
        let (dim, spot) = (at.world as usize, [at.x, at.y, at.z]);
        let fresh = !self.placed || self.dim != dim;
        if fresh {
            self.track = Track::new(spot, yaw, now);
            self.height = at.y as f32;
        }
        if live {
            self.track.go(spot, yaw, now);
        } else {
            self.track.report(spot, yaw, now);
        }
        (self.placed, self.dim) = (true, dim);
        fresh
    }
}

fn stack(item: Option<(Thing, u32)>) -> Option<Stack> {
    item.map(|(thing, count)| Stack {
        id: SharedString::default(),
        thing: Some(thing),
        key: "".into(),
        name: "".into(),
        count,
    })
}

#[rustfmt::skip]
pub fn people() -> Vec<Person> {
    let kit = [Some((Sword, 1)), Some((Pickaxe, 1)), Some((Bow, 1)), Some((Bread, 14)), Some((Torch, 64)), Some((Stone, 64)), Some((Planks, 48)), Some((Pearl, 3)), None];
    let light = [Some((Pickaxe, 1)), Some((Bread, 6)), Some((Torch, 31)), Some((Grass, 9)), None, None, None, None, None];
    let deep = [Some((Sword, 1)), Some((Bow, 1)), Some((Pickaxe, 1)), Some((Apple, 5)), Some((Obsidian, 14)), Some((Torch, 22)), Some((Pearl, 6)), None, None];
    let p = |name: &str, dim, home, hearts, food, level: u32, mode, minutes, hotbar: [Option<(Thing, u32)>; 9]| Person {
        dim, placed: true, home, hearts: Some(hearts), food: Some(food), level: Some(level), mode: Some(mode), minutes,
        progress: (level * 37 % 100) as f32 / 100.0,
        hotbar: hotbar.map(stack),
        bag: BAG.map(stack).to_vec(),
        ..Person::stranger(name)
    };
    vec![
        p("Baran", 0, (109.0, 76.0), 10, 9, 21, 0, 220, light),
        p("Lodos", 1, (150.0, 95.0), 3, 4, 47, 0, 185, deep),
        p("Asya", 0, (172.0, 74.0), 6, 8, 12, 1, 171, light),
        p("Mira", 0, (126.0, 97.0), 8, 6, 32, 0, 252, kit),
        p("Tuna", 0, (74.0, 60.0), 10, 10, 8, 0, 96, light),
        p("Defne", 0, (136.0, 110.0), 10, 7, 26, 0, 140, kit),
        p("Kerem", 0, (178.0, 120.0), 5, 5, 17, 0, 104, light),
        p("nil", 0, (92.0, 128.0), 9, 9, 4, 0, 33, light),
        p("İpek", 2, (130.0, 92.0), 10, 10, 30, 3, 31, light),
        p("Yaman", 0, (90.0, 98.0), 10, 8, 19, 0, 88, kit),
        p("Ece", 0, (160.0, 92.0), 7, 7, 14, 0, 62, light),
        p("Volkan", 1, (122.0, 100.0), 8, 6, 39, 0, 58, deep),
        p("suSam", 1, (176.0, 66.0), 6, 3, 28, 0, 47, deep),
        p("gececi", 0, (150.0, 66.0), 10, 10, 2, 0, 6, light),
    ]
}

#[rustfmt::skip]
const BAG: [Option<(Thing, u32)>; 27] = [
    Some((Stone, 64)), Some((Stone, 64)), Some((Planks, 48)), Some((Glass, 20)), Some((Diamond, 7)), Some((Log, 32)), None, Some((Sand, 12)), None,
    Some((Grass, 9)), None, Some((Apple, 5)), Some((Obsidian, 4)), None, Some((Tnt, 2)), None, None, Some((Torch, 31)),
    None, None, None, Some((Planks, 64)), None, None, None, None, None,
];

pub const CHAT: [(usize, &str); 12] = [
    (1, "elmas buldum!!"),
    (2, "gece oluyor eve gelin"),
    (11, "kale burada, gelin"),
    (0, "kim yedi ekmekleri"),
    (3, "köprüyü bitirdim"),
    (5, "gölde balık var"),
    (12, "lavın yanında sandık buldum"),
    (6, "ormanda örümcek dolu"),
    (9, "ben bir şey kırmadım"),
    (4, "nehre köprü lazım"),
    (13, "selam yeni geldim"),
    (3, "hoş geldin, köy ortada"),
];

pub const EVENTS: [&str; 5] = [
    "Dünya kaydedildi",
    "Defne bir başarı kazandı: Bereketli Toprak",
    "suSam bir Ghast tarafından vuruldu",
    "Otomatik kayıt 0,3 sn sürdü",
    "Kerem bir örümcek tarafından öldürüldü",
];

pub struct Plugin {
    pub name: &'static str,
    pub icon: &'static str,
    pub color: u32,
    pub about: &'static str,
    pub options: [(&'static str, &'static str); 3],
    pub on: bool,
}

#[rustfmt::skip]
pub fn plugins() -> Vec<Plugin> {
    let p = |name, icon, color, on, about, options| Plugin { name, icon, color, about, options, on };
    vec![
        p("Arsa Koruma", "wall", 0x4FAE4A, true, "Herkes kendi arsasını çevirir, başkası orada blok kıramaz.", [("Kişi başı arsa", "3"), ("En büyük alan", "64 x 64"), ("Terk edilince", "30 gün")]),
        p("Para", "hand-coins", 0xFFC83D, true, "Oyunculara cüzdan verir, dükkânlar bunu kullanır.", [("Başlangıç", "100 altın"), ("Günlük faiz", "Kapalı"), ("Para adı", "altın")]),
        p("Ev ve Işınlanma", "house-line", 0x3F7DF0, true, "/ev yazan evine, /git yazan arkadaşına ışınlanır.", [("Ev sayısı", "2"), ("Bekleme", "30 sn"), ("Savaşta", "Kapalı")]),
        p("Blok Kaydı", "scroll", 0xF2553D, true, "Kim hangi bloğu kırdı, sandıktan ne aldı, hepsini yazar. Zararlar ekranı bunu kullanır.", [("Ne kadar saklasın", "30 gün"), ("Sandıkları izle", "Açık"), ("Kayıt boyutu", "640 MB")]),
        p("Sandık Kilidi", "treasure-chest", 0xA5673F, true, "Sandığı yalnız sahibi ve izin verdikleri açar.", [("Kapılar da", "Açık"), ("Takım açabilsin", "Açık"), ("Huni", "Engelli")]),
        p("Discord Köprüsü", "discord-logo", 0x5865F2, true, "Oyun sohbeti ile Discord kanalını birleştirir.", [("Kanal", "#oyun"), ("Giriş çıkışlar", "Açık"), ("Ölümler", "Açık")]),
        p("Rütbeler", "crown", 0x8A5CF0, true, "Oynadıkça rütbe atlatır, isimlerin önüne yazar.", [("Rütbe sayısı", "6"), ("Atlama", "Süreyle"), ("Renkler", "Açık")]),
        p("Günlük Ödül", "gift", 0xEC4F92, false, "Her gün ilk girişte küçük bir hediye verir.", [("Seri bonusu", "7 gün"), ("Hediye", "Rastgele"), ("Saat", "00.00")]),
        p("Mini Oyunlar", "game-controller", 0x18A3A3, false, "Köyün yanına arena kurar.", [("Arena", "1"), ("En az kişi", "4"), ("Ödül", "50 altın")]),
        p("Patlama Kapat", "bomb", 0x17191C, true, "Creeper ve TNT blok kırmaz, hasar verir.", [("Creeper", "Kırmaz"), ("TNT", "Kırar"), ("Ghast", "Kırmaz")]),
        p("Tarla Hızı", "plant", 0x5B9A38, false, "Ekinler çevrimdışıyken de büyür.", [("Hız", "2x"), ("Ağaçlar", "Kapalı"), ("Kemik tozu", "Normal")]),
    ]
}

/// (ne zaman, neden, o an, harita ortası)
pub const BACKUPS: [(&str, &str, &str, Spot); 5] = [
    (
        "Pzt 20.58",
        "Güncelleme öncesi",
        "9 kişi oyundaydı, 3,9 GB",
        (0.30, 0.30),
    ),
    (
        "Dün 15.00",
        "Otomatik",
        "6 kişi oyundaydı, 4,1 GB",
        (0.62, 0.55),
    ),
    (
        "Dün 23.00",
        "Otomatik",
        "12 kişi oyundaydı, 4,1 GB",
        (0.40, 0.45),
    ),
    (
        "Bugün 09.00",
        "Otomatik",
        "3 kişi oyundaydı, 4,2 GB",
        (0.43, 0.49),
    ),
    (
        "Bugün 15.00",
        "Otomatik",
        "11 kişi oyundaydı, 4,2 GB",
        (0.72, 0.38),
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn another_world_starts_a_new_path() {
        use slice_proto::World;
        use std::time::Duration;
        let at = |world, x| Position {
            world,
            x,
            y: 64.0,
            z: 0.0,
        };
        let start = Instant::now();
        let mut person = Person::stranger("Deniz");
        assert!(person.stand(&at(World::Overworld, 800.0), None, false, start));
        let later = |ms| start + Duration::from_millis(ms);
        assert!(!person.stand(&at(World::Overworld, 800.4), None, true, later(500)));
        // Kapıdan geçti: aradaki yol yürünmez.
        assert!(person.stand(&at(World::Nether, 100.0), None, true, later(600)));
        assert_eq!((person.dim, person.track.at(later(600)).at[0]), (1, 100.0));
        // Geçişten önce okunmuş liste onu geri götürmez; akış susunca liste yine geçerlidir.
        assert!(!person.stand(&at(World::Overworld, 800.4), None, false, later(700)));
        assert_eq!(person.dim, 1);
        assert!(person.stand(&at(World::Overworld, 790.0), None, false, later(9000)));
        assert_eq!(person.dim, 0);
    }

    #[test]
    fn items_get_the_closest_picture() {
        let thing = |id| Stack::from_id(id, 1).thing;
        assert_eq!(thing("minecraft:netherite_sword"), Some(Sword));
        assert_eq!(thing("minecraft:stripped_oak_log"), Some(Log));
        assert_eq!(thing("minecraft:elytra"), None);
        assert_eq!(
            Stack::from_id("minecraft:oak_boat", 1).name.as_ref(),
            "oak boat"
        );
    }
}
