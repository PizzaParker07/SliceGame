//! Biyom → çim, yaprak ve su rengi. Renkler elle seçildi.

pub struct Biome {
    pub grass: [u8; 3],
    pub foliage: [u8; 3],
    pub water: [u8; 3],
}

const fn biome(grass: u32, foliage: u32, water: u32) -> Biome {
    const fn hex(rgb: u32) -> [u8; 3] {
        [(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8]
    }
    Biome {
        grass: hex(grass),
        foliage: hex(foliage),
        water: hex(water),
    }
}

/// `index` ilk uyan adı seçer; bu yüzden dar olan önce gelir. Sonuncusu her şeye uyar.
const TABLE: [(&str, Biome); 24] = [
    ("dark_forest", biome(0x4c8430, 0x2f5f2c, 0x3c6fd0)),
    ("pale_garden", biome(0x7a8270, 0x7d8674, 0x6c8494)),
    ("cherry", biome(0x8abf4c, 0x6fa63c, 0x4f9ad8)),
    ("dappled", biome(0x86a53c, 0x7a9434, 0x3f76d0)),
    ("birch", biome(0x74aa44, 0x5b9438, 0x3c6fd0)),
    ("flower_forest", biome(0x6cab3c, 0x458a2e, 0x3c6fd0)),
    ("forest", biome(0x5f9c38, 0x3f7d2a, 0x3c6fd0)),
    ("jungle", biome(0x4faa2c, 0x35862a, 0x2f86d0)),
    ("mangrove", biome(0x6f8a38, 0x6d8c28, 0x3f7272)),
    ("swamp", biome(0x5f7038, 0x5c6c34, 0x55704e)),
    ("savanna", biome(0xaca24a, 0x96943a, 0x3c74c8)),
    ("badlands", biome(0x94823e, 0x948038, 0x4a74c0)),
    ("desert", biome(0xb4aa4c, 0xa49a38, 0x3a86cc)),
    ("snowy", biome(0x74a07a, 0x568058, 0x3a5cc0)),
    ("frozen", biome(0x74a07a, 0x568058, 0x3a58c0)),
    ("grove", biome(0x74a07a, 0x568058, 0x3a5cc0)),
    ("taiga", biome(0x5f9450, 0x437444, 0x3a68c4)),
    ("windswept", biome(0x6f9e56, 0x528440, 0x3a6ccc)),
    ("meadow", biome(0x76b04e, 0x589a42, 0x2f7ad4)),
    ("warm_ocean", biome(0x78a83e, 0x4c8a30, 0x2fa8d8)),
    ("lukewarm", biome(0x78a83e, 0x4c8a30, 0x3590d8)),
    ("cold_ocean", biome(0x78a83e, 0x4c8a30, 0x3960c8)),
    ("mushroom", biome(0x5cb848, 0x35a02c, 0x5a78c0)),
    ("", biome(0x6ea83c, 0x4c8a30, 0x3c6fd0)),
];

pub fn index(name: &str) -> u8 {
    let last = TABLE.len() - 1;
    let found = TABLE.iter().position(|(part, _)| name.contains(part));
    found.unwrap_or(last) as u8
}

/// 1.18 öncesindeki sabit sayı numaraları. Mod biyomlarının numarası dünyaya göre değiştiği için
/// bilinmeyen sayılır.
pub fn from_number(number: i32) -> u8 {
    index(match number {
        2 | 17 | 130 => "desert",
        3 | 20 | 34 | 131 | 162 => "windswept",
        4 | 18 => "forest",
        5 | 19 | 32 | 33 | 133 | 160 | 161 => "taiga",
        6 | 134 => "swamp",
        10 | 11 | 50 | 140 => "frozen",
        12 | 13 | 26 | 30 | 31 | 158 => "snowy",
        14 | 15 => "mushroom",
        21..=23 | 149 | 151 | 168 | 169 => "jungle",
        27 | 28 | 155 | 156 => "birch",
        29 | 157 => "dark_forest",
        35 | 36 | 163 | 164 => "savanna",
        37..=39 | 165..=167 => "badlands",
        44 | 47 => "warm_ocean",
        45 | 48 => "lukewarm",
        46 | 49 => "cold_ocean",
        132 => "flower_forest",
        _ => "",
    })
}

pub fn get(index: u8) -> &'static Biome {
    &TABLE[(index as usize).min(TABLE.len() - 1)].1
}

/// Özgün dokular için renkler: oyunun 256×256'lık renk haritalarından, sıcaklık ve yağışa göre.
/// Her biyom için çim, yaprak, su.
pub fn original(grass: &[[u8; 4]], foliage: &[[u8; 4]]) -> Vec<[[u8; 3]; 3]> {
    let hex = |rgb: u32| [(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8];
    let pick = |map: &[[u8; 4]], heat: f32, rain: f32| {
        let (heat, rain) = (
            heat.clamp(0.0, 1.0),
            rain.clamp(0.0, 1.0) * heat.clamp(0.0, 1.0),
        );
        let at = ((1.0 - rain) * 255.0) as usize * 256 + ((1.0 - heat) * 255.0) as usize;
        map.get(at).map_or([128; 3], |p| [p[0], p[1], p[2]])
    };
    let each = TABLE.iter().map(|(name, _)| {
        let (heat, rain) = match *name {
            "birch" => (0.6, 0.6),
            "jungle" => (0.95, 0.9),
            "savanna" | "desert" | "badlands" => (1.0, 0.0),
            "snowy" | "frozen" | "grove" => (0.0, 0.5),
            "taiga" => (0.25, 0.8),
            "windswept" => (0.2, 0.3),
            "meadow" | "cherry" => (0.5, 0.8),
            "warm_ocean" | "lukewarm" | "cold_ocean" => (0.5, 0.5),
            "mushroom" => (0.9, 1.0),
            "" => (0.8, 0.4),
            _ => (0.7, 0.8),
        };
        let (mut top, mut leaf) = (pick(grass, heat, rain), pick(foliage, heat, rain));
        match *name {
            "dark_forest" => {
                let shade = hex(0x28340a);
                top = std::array::from_fn(|i| ((top[i] as u16 + shade[i] as u16) / 2) as u8);
            }
            "swamp" => (top, leaf) = (hex(0x6a7039), hex(0x6a7039)),
            "mangrove" => (top, leaf) = (hex(0x6a7039), hex(0x8db127)),
            "badlands" => (top, leaf) = (hex(0x90814d), hex(0x9e814d)),
            "cherry" => (top, leaf) = (hex(0xb6db61), hex(0xb6db61)),
            "pale_garden" => (top, leaf) = (hex(0x778272), hex(0x878d76)),
            _ => {}
        }
        let water = match *name {
            "swamp" => 0x617b64,
            "mangrove" => 0x3a7a6a,
            "warm_ocean" => 0x43d5ee,
            "lukewarm" => 0x45adf2,
            "cold_ocean" | "snowy" => 0x3d57d6,
            "frozen" => 0x3938c9,
            "cherry" => 0x5db7ef,
            "meadow" => 0x0e4ecf,
            "pale_garden" => 0x76889d,
            _ => 0x3f76e4,
        };
        [top, leaf, hex(water)]
    });
    each.collect()
}

/// Kendi renklerimiz, `original` ile aynı düzende.
pub fn own() -> Vec<[[u8; 3]; 3]> {
    let each = TABLE.iter().map(|(_, b)| [b.grass, b.foliage, b.water]);
    each.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn narrow_names_win() {
        assert_ne!(index("minecraft:dark_forest"), index("minecraft:forest"));
        assert_eq!(index("minecraft:old_growth_birch_forest"), index("birch"));
        assert_eq!(index("minecraft:plains"), 23);
        assert_eq!(index("mod:unknown"), 23);
        assert_eq!(from_number(1), index("plains"));
        assert_eq!(from_number(6), index("swamp"));
        assert_eq!(from_number(-1), index("plains"));
    }
}
