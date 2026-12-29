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

pub const TEAMS: [&str; 6] = [
    "Demir Klan",
    "Kuzey 6",
    "Turuncu",
    "Gece Vardiyası",
    "Kaya",
    "Solo",
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum State {
    Running,
    Restarting,
    Stopped,
}

pub struct Server {
    pub name: &'static str,
    pub game: &'static str,
    pub address: &'static str,
    pub slots: u32,
    pub online: u32,
    pub wipe: &'static str,
    pub state: State,
}

pub fn servers() -> Vec<Server> {
    vec![
        Server {
            name: "Kuzey Adası",
            game: "Rust",
            address: "192.168.1.20:28015",
            slots: 100,
            online: 24,
            wipe: "3 gün 4 saat",
            state: State::Running,
        },
        Server {
            name: "Hafta Sonu 3x",
            game: "Rust",
            address: "192.168.1.20:28025",
            slots: 50,
            online: 0,
            wipe: "Cuma 21.00",
            state: State::Stopped,
        },
        Server {
            name: "Test",
            game: "Rust",
            address: "192.168.1.20:28035",
            slots: 10,
            online: 0,
            wipe: "Yok",
            state: State::Stopped,
        },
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
            "Canlı haritaya oyuncu ve üs konumlarını gönderir",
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

pub struct Backup {
    pub when: &'static str,
    pub why: &'static str,
    pub size: &'static str,
}

pub const BACKUPS: [Backup; 5] = [
    Backup {
        when: "Bugün 15.00",
        why: "Otomatik",
        size: "412 MB",
    },
    Backup {
        when: "Bugün 09.00",
        why: "Otomatik",
        size: "409 MB",
    },
    Backup {
        when: "Dün 21.14",
        why: "Güncelleme öncesi",
        size: "398 MB",
    },
    Backup {
        when: "Dün 15.00",
        why: "Otomatik",
        size: "391 MB",
    },
    Backup {
        when: "Cumartesi 20.58",
        why: "Wipe öncesi",
        size: "1,2 GB",
    },
];

/// Konsola arada bir düşen satırlar.
pub const CHATTER: [&str; 10] = [
    "Kayıt tamamlandı, 61.204 varlık 0,42 sn",
    "Lodos: outpost'a gelen var mı",
    "Sarp, Yaman tarafından öldürüldü (LR-300, 84 m)",
    "Devriye helikopteri haritaya girdi",
    "Mira: takas için K12'deyim",
    "Kargo gemisi rotaya girdi",
    "nil bağlandı (Windows, 31 ms)",
    "Airdrop yola çıktı",
    "Defne: kim aldı benim atı",
    "Bozkurt, bir ayı tarafından öldürüldü",
];
