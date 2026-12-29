//! Sahte veriler. Gerçek servis bağlanınca bu dosya tamamen kalkacak.

pub const PLAYERS: [&str; 24] = [
    "Baran",
    "ece.exe",
    "KayaDelen",
    "Mira",
    "Tuna61",
    "deniz",
    "Poyraz",
    "Lodos",
    "Asya",
    "TasDevri",
    "Kerem",
    "nil",
    "Bozkurt",
    "Yaman",
    "suSam",
    "Rüzgar",
    "Alaz",
    "Defne",
    "Orkun",
    "çaylak_07",
    "Volkan",
    "İpek",
    "Sarp",
    "gececi",
];

macro_rules! avatars {
    ($($n:literal),*) => { [$(include_bytes!(concat!("../assets/avatars/", $n, ".png"))),*] };
}
pub const AVATARS: [&[u8]; 24] = avatars!(
    "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13", "14", "15", "16",
    "17", "18", "19", "20", "21", "22", "23"
);

pub const TEAMS: [&str; 6] = [
    "Demir Klan",
    "Kuzey 6",
    "Turuncu",
    "Gece Vardiyası",
    "Kaya",
    "Solo",
];

/// Bilerek geçersiz: gerçek bir Steam hesabına denk gelmesin.
pub fn steam_id(i: usize) -> String {
    format!("7656119000000{:04}", 1000 + i * 337)
}
pub fn minutes(i: usize) -> usize {
    ((i * 7) % 5) * 60 + (i * 23 + 11) % 60
}
pub fn ping(i: usize) -> usize {
    18 + (i * 29) % 90
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum State {
    Running,
    Restarting,
    Stopped,
}

pub struct Server {
    pub name: &'static str,
    pub address: &'static str,
    pub slots: u32,
    pub state: State,
}

/// Bir oyun ve o oyunun sunucuları. Minecraft gelince buraya eklenir.
pub struct Game {
    pub name: &'static str,
    pub servers: std::ops::Range<usize>,
}

pub const GAMES: [Game; 2] = [
    Game {
        name: "Rust",
        servers: 0..3,
    },
    Game {
        name: "Minecraft",
        servers: 3..3,
    },
];

pub fn servers() -> Vec<Server> {
    let s = |name, address, slots, state| Server {
        name,
        address,
        slots,
        state,
    };
    vec![
        s("Kuzey Adası", "192.168.1.20:28015", 100, State::Running),
        s("Hafta Sonu 3x", "192.168.1.20:28025", 50, State::Stopped),
        s("Test", "192.168.1.20:28035", 10, State::Stopped),
    ]
}

pub struct Plugin {
    pub name: &'static str,
    pub about: &'static str,
    pub version: &'static str,
    pub on: bool,
}

pub fn plugins() -> Vec<Plugin> {
    let p = |name, about, version, on| Plugin {
        name,
        about,
        version,
        on,
    };
    vec![
        p(
            "SliceGame Köprüsü",
            "Haritaya oyuncu ve üs konumlarını gönderir",
            "0.1.0",
            true,
        ),
        p(
            "Işınlanma",
            "Ev kaydetme ve arkadaşa ışınlanma",
            "2.4.1",
            true,
        ),
        p(
            "Kitler",
            "Başlangıç ve VIP malzeme paketleri",
            "4.4.0",
            true,
        ),
        p("Toplama Hızı", "Odun, taş ve metal çarpanı", "1.6.3", true),
        p(
            "Gece Atlama",
            "Oyuncu oylamasıyla geceyi geçer",
            "1.1.0",
            false,
        ),
        p(
            "Temizlik",
            "Sahipsiz yapıları wipe beklemeden siler",
            "3.0.2",
            false,
        ),
    ]
}

/// (ne zaman, neden, boyut)
pub const BACKUPS: [(&str, &str, &str); 5] = [
    ("Bugün 15.00", "Otomatik", "412 MB"),
    ("Bugün 09.00", "Otomatik", "409 MB"),
    ("Dün 21.14", "Güncelleme öncesi", "398 MB"),
    ("Dün 15.00", "Otomatik", "391 MB"),
    ("Cumartesi 20.58", "Wipe öncesi", "1,2 GB"),
];

/// (şikâyet edilen, şikâyet eden, neden, ne zaman)
pub const REPORTS: [(usize, usize, &str, &str); 5] = [
    (22, 5, "Duvar arkasından takip ediyor", "4 dk önce"),
    (22, 13, "Aimbot olabilir, 180 m'den üç kafa", "11 dk önce"),
    (9, 3, "Küfür ve taciz", "38 dk önce"),
    (16, 0, "Takım sınırını aşıyorlar", "1 sa önce"),
    (19, 7, "Kapı önünde sürekli bekliyor", "2 sa önce"),
];

/// (ad, neden, bitiş)
pub const BANS: [(&str, &str, &str); 4] = [
    ("xX_sniper_Xx", "Hile, EAC", "Kalıcı"),
    ("kral1453", "Çoklu hesap", "Kalıcı"),
    ("dondurma", "Irkçı söylem", "12 gün kaldı"),
    ("Tolga", "Açık kullanımı", "3 gün kaldı"),
];

/// (konuşan, mesaj)
pub const CHAT: [(usize, &str); 12] = [
    (0, "kuzeyde kar fırtınası var, mont alın"),
    (3, "selam herkese"),
    (17, "kim aldı benim atı"),
    (7, "karakola gelen var mı"),
    (12, "ayı kovalıyor yardım"),
    (3, "takas için hurdalıktayım"),
    (20, "kükürt satıyorum, 1000 e 200 hurda"),
    (5, "Sarp a dikkat edin bu arada"),
    (10, "wipe perşembe mi"),
    (0, "evet akşam 8"),
    (14, "helikopter fırlatma alanında"),
    (21, "gelen gelsin, 3 kişiyiz"),
];

/// Konsola arada bir düşen satırlar.
pub const EVENTS: [&str; 7] = [
    "Kayıt tamamlandı, 61.204 varlık 0,42 sn",
    "Sarp, Yaman tarafından öldürüldü (LR-300, 84 m)",
    "Devriye helikopteri haritaya girdi",
    "Kargo gemisi rotaya girdi",
    "nil bağlandı (Windows, 31 ms)",
    "Airdrop yola çıktı",
    "Bozkurt, bir ayı tarafından öldürüldü",
];
