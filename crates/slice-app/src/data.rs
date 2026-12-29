//! Örnek Minecraft verisi. Servis bağlanınca bu dosya kalkacak.

use crate::{art::Thing, map::Spot};
use Thing::*;

pub const DIMS: [&str; 3] = ["Dünya", "Nether", "End"];
pub const MODES: [&str; 4] = ["Hayatta kalma", "Yaratıcı", "Macera", "İzleyici"];

pub struct Person {
    pub name: &'static str,
    pub dim: usize,
    pub home: Spot,
    pub hearts: usize,
    pub food: usize,
    pub level: u32,
    pub progress: f32,
    pub mode: usize,
    pub minutes: u32,
    pub hotbar: [Option<(Thing, u32)>; 9],
}

#[rustfmt::skip]
pub fn people() -> Vec<Person> {
    let kit = [Some((Sword, 1)), Some((Pickaxe, 1)), Some((Bow, 1)), Some((Bread, 14)), Some((Torch, 64)), Some((Stone, 64)), Some((Planks, 48)), Some((Pearl, 3)), None];
    let light = [Some((Pickaxe, 1)), Some((Bread, 6)), Some((Torch, 31)), Some((Grass, 9)), None, None, None, None, None];
    let deep = [Some((Sword, 1)), Some((Bow, 1)), Some((Pickaxe, 1)), Some((Apple, 5)), Some((Obsidian, 14)), Some((Torch, 22)), Some((Pearl, 6)), None, None];
    let p = |name, dim, home, hearts, food, level, mode, minutes, hotbar| Person {
        name, dim, home, hearts, food, level, progress: (level * 37 % 100) as f32 / 100.0, mode, minutes, hotbar,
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
pub const BAG: [Option<(Thing, u32)>; 27] = [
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
