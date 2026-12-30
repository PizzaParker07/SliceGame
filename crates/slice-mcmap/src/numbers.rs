//! 1.12.2 ve öncesi: sayısal blok kimliği + 4 bit veri → bugünkü ad ve özellikler.
//!
//! Tablo kimliklerin olgusal listesidir. Mod bloklarının numarası dünyaya göre değişir; adları
//! `level.dat` içindeki Forge kaydından gelir.

use std::collections::HashMap;
use std::io::Read;
use std::path::Path;
use std::sync::{LazyLock, PoisonError, RwLock};

use crate::nbt::{COMPOUND, INT, LIST, Reader, Result, STRING};

/// Bugünkü biçime çevrilmiş blok durumu.
#[derive(Debug, Default, PartialEq)]
pub struct State {
    pub name: String,
    pub props: Vec<(String, String)>,
}

/// Mod bloklarının bu dünyadaki numaraları.
#[derive(Debug, Default, PartialEq)]
pub struct Registry {
    names: HashMap<u16, String>,
}

static KNOWN: LazyLock<RwLock<HashMap<u32, &'static State>>> = LazyLock::new(RwLock::default);
static UNKNOWN: &str = "eski:bilinmeyen";

/// `other`: kapı ve uzun bitkinin öbür yarısının verisi. 256 ve üstü kimlik burada yoktur.
pub fn vanilla(id: u16, data: u8, other: u8) -> Option<&'static State> {
    if id > 255 {
        return None;
    }
    let key = (id as u32) << 8 | (data as u32 & 15) << 4 | (other as u32 & 15);
    let known = KNOWN.read().unwrap_or_else(PoisonError::into_inner);
    if let Some(state) = known.get(&key) {
        return Some(state);
    }
    drop(known);
    let text = describe(id, data & 15, other & 15)?;
    let (name, props) = text.split_once('[').unwrap_or((&text, ""));
    let props = props.trim_end_matches(']').split(',');
    let state = State {
        name: format!("minecraft:{name}"),
        props: props
            .filter_map(|p| p.split_once('='))
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect(),
    };
    let mut known = KNOWN.write().unwrap_or_else(PoisonError::into_inner);
    // En çok 65 536 olası anahtar var; program boyunca yaşamaları sorun değil.
    Some(
        known
            .entry(key)
            .or_insert_with(|| Box::leak(Box::new(state))),
    )
}

/// Öbür yarısına da bakılması gereken bloklar: kapılar ve iki blokluk bitkiler.
pub fn has_halves(id: u16) -> bool {
    matches!(id, 64 | 71 | 175 | 193..=197)
}

impl Registry {
    pub fn name(&self, id: u16) -> &str {
        self.names.get(&id).map_or(UNKNOWN, String::as_str)
    }

    /// Dünya klasöründeki `level.dat`. Forge kaydı yoksa ya da okunamazsa boş.
    pub fn open(world: &Path) -> Self {
        const PACKED: u64 = 16 << 20;
        const UNPACKED: u64 = 64 << 20;
        let mut names = HashMap::new();
        let mut packed = Vec::new();
        let mut bytes = Vec::new();
        let read = std::fs::File::open(world.join("level.dat")).and_then(|file| {
            file.take(PACKED).read_to_end(&mut packed)?;
            let zip = flate2::bufread::GzDecoder::new(&packed[..]);
            zip.take(UNPACKED).read_to_end(&mut bytes)
        });
        if read.is_ok() {
            // Yarıda bozulan kaydın okunan kısmı da işe yarar.
            let _ = forge(&bytes, &mut names);
        }
        Self { names }
    }
}

/// Kökteki `FML`: 1.8 – 1.12 `Registries/minecraft:blocks/ids`, 1.7 `ItemData` (başında `\u{1}`
/// olan blok), öncesi `ItemData` içinde yalnızca mod adı ve numara.
fn forge(bytes: &[u8], names: &mut HashMap<u16, String>) -> Result<()> {
    Reader::root(bytes)?.compound(|r, tag, name| {
        if (name, tag) != ("FML", COMPOUND) {
            return r.skip(tag);
        }
        r.compound(|r, tag, name| match (name, tag) {
            ("Registries", COMPOUND) => r.compound(|r, tag, name| {
                if tag != COMPOUND || !name.ends_with(":blocks") {
                    return r.skip(tag);
                }
                r.compound(|r, tag, name| match (name, tag) {
                    ("ids", LIST) => entries(r, names, false),
                    _ => r.skip(tag),
                })
            }),
            ("ItemData", LIST) => entries(r, names, true),
            _ => r.skip(tag),
        })
    })
}

fn entries(r: &mut Reader, names: &mut HashMap<u16, String>, mixed: bool) -> Result<()> {
    r.list(|r, tag| {
        if tag != COMPOUND {
            return r.skip(tag);
        }
        let (mut key, mut owner, mut id) = ("", "", None);
        r.compound(|r, tag, name| {
            match (name, tag) {
                ("K", STRING) => key = r.string()?,
                ("ModId", STRING) => owner = r.string()?,
                ("V" | "ItemId", INT) => id = Some(r.integer(tag)?),
                _ => r.skip(tag)?,
            }
            Ok(())
        })?;
        let block = key.strip_prefix('\u{1}');
        let name = match (mixed, block) {
            (false, _) => key.to_owned(),
            (true, Some(name)) => name.to_owned(),
            // 1.6 ve öncesi blok adı yazmaz; en azından aynı modun blokları aynı tonda olsun.
            (true, None) if key.is_empty() && !owner.is_empty() => {
                format!("{}:blok", owner.to_ascii_lowercase())
            }
            _ => return Ok(()),
        };
        // Blok numarası 12 bittir; üstü eşyadır.
        if let Some(id @ 1..4096) = id
            && !name.is_empty()
            && name.len() <= 200
        {
            names.insert(id as u16, name.to_ascii_lowercase());
        }
        Ok(())
    })
}

const DYES: [&str; 16] = [
    "white",
    "orange",
    "magenta",
    "light_blue",
    "yellow",
    "lime",
    "pink",
    "gray",
    "light_gray",
    "cyan",
    "purple",
    "blue",
    "brown",
    "green",
    "red",
    "black",
];
const WOODS: [&str; 6] = ["oak", "spruce", "birch", "jungle", "acacia", "dark_oak"];
/// Altı yön; fırın, sandık, merdiven ve benzerlerinde.
const SIX: [&str; 8] = [
    "down", "up", "north", "south", "west", "east", "north", "north",
];
/// Yatak, balkabağı ve çit kapısında.
const FOUR: [&str; 4] = ["south", "west", "north", "east"];
const RAILS: [&str; 10] = [
    "north_south",
    "east_west",
    "ascending_east",
    "ascending_west",
    "ascending_north",
    "ascending_south",
    "south_east",
    "south_west",
    "north_west",
    "north_east",
];

fn describe(id: u16, data: u8, other: u8) -> Option<String> {
    let d = data as usize;
    let pick = |list: &[&str]| list[d % list.len()].to_owned();
    let bit = |mask: u8| data & mask != 0;
    let six = SIX[d & 7];
    let four = FOUR[d & 3];
    let side = if d & 7 < 2 { "north" } else { six };
    let slab = |name: &str| {
        format!(
            "{name}_slab[type={}]",
            if bit(8) { "top" } else { "bottom" }
        )
    };
    let stairs = |name: &str| {
        let facing = ["east", "west", "south", "north"][d & 3];
        let half = if bit(4) { "top" } else { "bottom" };
        format!("{name}_stairs[facing={facing},half={half}]")
    };
    let log = |woods: &[&str]| {
        let wood = woods[(d & 3) % woods.len()];
        match d >> 2 {
            3 => format!("{wood}_wood[axis=y]"),
            axis => format!("{wood}_log[axis={}]", ["y", "x", "z"][axis]),
        }
    };
    let door = |name: &str| {
        let (low, high) = if bit(8) { (other, data) } else { (data, other) };
        let facing = ["east", "south", "west", "north"][low as usize & 3];
        let half = if bit(8) { "upper" } else { "lower" };
        let hinge = if high & 1 != 0 { "right" } else { "left" };
        format!(
            "{name}_door[facing={facing},half={half},hinge={hinge},open={}]",
            low & 4 != 0
        )
    };
    let torch = |name: &str, extra: &str| match d & 7 {
        wall @ 1..=4 => {
            let facing = ["east", "west", "south", "north"][wall - 1];
            let extra = if extra.is_empty() {
                String::new()
            } else {
                format!(",{extra}")
            };
            let name = match name.strip_suffix("torch") {
                Some(kind) => format!("{kind}wall_torch"),
                None => name.to_owned(),
            };
            format!("{name}[facing={facing}{extra}]")
        }
        _ if extra.is_empty() => name.to_owned(),
        _ => format!("{name}[{extra}]"),
    };
    let button = |name: &str| {
        let (face, facing) = match d & 7 {
            0 => ("ceiling", "north"),
            wall @ 1..=4 => ("wall", ["east", "west", "south", "north"][wall - 1]),
            _ => ("floor", "north"),
        };
        format!("{name}[face={face},facing={facing}]")
    };
    let gate = |wood: &str| format!("{wood}_fence_gate[facing={four},open={}]", bit(4));
    let stone = [
        "smooth_stone",
        "sandstone",
        "petrified_oak",
        "cobblestone",
        "brick",
        "stone_brick",
        "nether_brick",
        "quartz",
    ];
    let wood = |list: &[&str]| list[(d & 7) % list.len()].to_owned();

    let plain = |name: &str| name.to_owned();
    Some(match id {
        0 => plain("air"),
        1 => pick(&[
            "stone",
            "granite",
            "polished_granite",
            "diorite",
            "polished_diorite",
            "andesite",
            "polished_andesite",
        ]),
        2 => plain("grass_block[snowy=false]"),
        3 => pick(&["dirt", "coarse_dirt", "podzol[snowy=false]"]),
        4 => plain("cobblestone"),
        5 => format!("{}_planks", wood(&WOODS)),
        6 => format!("{}_sapling", wood(&WOODS)),
        7 => plain("bedrock"),
        8 | 9 => format!("water[level={data}]"),
        10 | 11 => format!("lava[level={data}]"),
        12 => pick(&["sand", "red_sand"]),
        13 => plain("gravel"),
        14 => plain("gold_ore"),
        15 => plain("iron_ore"),
        16 => plain("coal_ore"),
        17 => log(&WOODS[..4]),
        18 => format!("{}_leaves", WOODS[d & 3]),
        19 => pick(&["sponge", "wet_sponge"]),
        20 => plain("glass"),
        21 => plain("lapis_ore"),
        22 => plain("lapis_block"),
        23 => format!("dispenser[facing={six}]"),
        24 => pick(&["sandstone", "chiseled_sandstone", "cut_sandstone"]),
        25 => plain("note_block"),
        26 => format!(
            "red_bed[facing={four},part={}]",
            if bit(8) { "head" } else { "foot" }
        ),
        27 | 28 | 157 => {
            let name = match id {
                27 => "powered_rail",
                28 => "detector_rail",
                _ => "activator_rail",
            };
            format!("{name}[powered={},shape={}]", bit(8), RAILS[(d & 7).min(5)])
        }
        29 => format!("sticky_piston[extended={},facing={six}]", bit(8)),
        30 => plain("cobweb"),
        31 => pick(&["dead_bush", "short_grass", "fern"]),
        32 => plain("dead_bush"),
        33 => format!("piston[extended={},facing={six}]", bit(8)),
        34 => format!(
            "piston_head[facing={six},short=false,type={}]",
            if bit(8) { "sticky" } else { "normal" }
        ),
        35 => format!("{}_wool", DYES[d]),
        36 => plain("moving_piston"),
        37 => plain("dandelion"),
        38 => pick(&[
            "poppy",
            "blue_orchid",
            "allium",
            "azure_bluet",
            "red_tulip",
            "orange_tulip",
            "white_tulip",
            "pink_tulip",
            "oxeye_daisy",
        ]),
        39 => plain("brown_mushroom"),
        40 => plain("red_mushroom"),
        41 => plain("gold_block"),
        42 => plain("iron_block"),
        43 => match d {
            8 => plain("smooth_stone"),
            9 => plain("smooth_sandstone"),
            15 => plain("smooth_quartz"),
            _ => format!("{}_slab[type=double]", stone[d & 7]),
        },
        44 => slab(stone[d & 7]),
        45 => plain("bricks"),
        46 => plain("tnt"),
        47 => plain("bookshelf"),
        48 => plain("mossy_cobblestone"),
        49 => plain("obsidian"),
        50 => torch("torch", ""),
        51 => format!("fire[age={data}]"),
        52 => plain("spawner"),
        53 => stairs("oak"),
        54 => format!("chest[facing={side}]"),
        55 => format!("redstone_wire[power={data}]"),
        56 => plain("diamond_ore"),
        57 => plain("diamond_block"),
        58 => plain("crafting_table"),
        59 => format!("wheat[age={}]", d & 7),
        60 => format!("farmland[moisture={}]", d & 7),
        61 | 62 => format!("furnace[facing={side},lit={}]", id == 62),
        63 => format!("oak_sign[rotation={data}]"),
        64 => door("oak"),
        65 => format!("ladder[facing={side}]"),
        66 => format!("rail[shape={}]", RAILS[d.min(9)]),
        67 => stairs("cobblestone"),
        68 => format!("oak_wall_sign[facing={side}]"),
        69 => button("lever"),
        70 => plain("stone_pressure_plate"),
        71 => door("iron"),
        72 => plain("oak_pressure_plate"),
        73 | 74 => format!("redstone_ore[lit={}]", id == 74),
        75 | 76 => torch(
            "redstone_torch",
            if id == 76 { "lit=true" } else { "lit=false" },
        ),
        77 => button("stone_button"),
        78 => format!("snow[layers={}]", (d & 7) + 1),
        79 => plain("ice"),
        80 => plain("snow_block"),
        81 => plain("cactus"),
        82 => plain("clay"),
        83 => plain("sugar_cane"),
        84 => plain("jukebox"),
        85 => plain("oak_fence"),
        86 => format!("carved_pumpkin[facing={four}]"),
        87 => plain("netherrack"),
        88 => plain("soul_sand"),
        89 => plain("glowstone"),
        90 => format!("nether_portal[axis={}]", if d == 2 { "z" } else { "x" }),
        91 => format!("jack_o_lantern[facing={four}]"),
        92 => format!("cake[bites={}]", d & 7),
        93 | 94 => {
            // Eski veride çıkışın, bugünkü adda girişin yönü yazar.
            let facing = ["south", "west", "north", "east"][d & 3];
            format!(
                "repeater[delay={},facing={facing},locked=false,powered={}]",
                (d >> 2) + 1,
                id == 94
            )
        }
        95 => format!("{}_stained_glass", DYES[d]),
        96 | 167 => {
            let name = if id == 96 { "oak" } else { "iron" };
            let facing = ["north", "south", "west", "east"][d & 3];
            let half = if bit(8) { "top" } else { "bottom" };
            format!(
                "{name}_trapdoor[facing={facing},half={half},open={}]",
                bit(4)
            )
        }
        97 => pick(&[
            "infested_stone",
            "infested_cobblestone",
            "infested_stone_bricks",
            "infested_mossy_stone_bricks",
            "infested_cracked_stone_bricks",
            "infested_chiseled_stone_bricks",
        ]),
        98 => pick(&[
            "stone_bricks",
            "mossy_stone_bricks",
            "cracked_stone_bricks",
            "chiseled_stone_bricks",
        ]),
        99 | 100 if matches!(d, 10 | 15) => plain("mushroom_stem"),
        99 => plain("brown_mushroom_block"),
        100 => plain("red_mushroom_block"),
        101 => plain("iron_bars"),
        102 => plain("glass_pane"),
        103 => plain("melon"),
        104 => format!("pumpkin_stem[age={}]", d & 7),
        105 => format!("melon_stem[age={}]", d & 7),
        106 => format!(
            "vine[east={},north={},south={},up={},west={}]",
            bit(8),
            bit(4),
            bit(1),
            d == 0,
            bit(2)
        ),
        107 => gate("oak"),
        108 => stairs("brick"),
        109 => stairs("stone_brick"),
        110 => plain("mycelium[snowy=false]"),
        111 => plain("lily_pad"),
        112 => plain("nether_bricks"),
        113 => plain("nether_brick_fence"),
        114 => stairs("nether_brick"),
        115 => format!("nether_wart[age={}]", d & 3),
        116 => plain("enchanting_table"),
        117 => plain("brewing_stand"),
        118 if d & 3 > 0 => format!("water_cauldron[level={}]", d & 3),
        118 => plain("cauldron"),
        119 => plain("end_portal"),
        120 => format!("end_portal_frame[eye={},facing={four}]", bit(4)),
        121 => plain("end_stone"),
        122 => plain("dragon_egg"),
        123 | 124 => format!("redstone_lamp[lit={}]", id == 124),
        125 => format!("{}_slab[type=double]", wood(&WOODS)),
        126 => slab(&wood(&WOODS)),
        127 => format!("cocoa[age={},facing={four}]", (d >> 2).min(2)),
        128 => stairs("sandstone"),
        129 => plain("emerald_ore"),
        130 => format!("ender_chest[facing={side}]"),
        131 => format!("tripwire_hook[facing={four}]"),
        132 => plain("tripwire"),
        133 => plain("emerald_block"),
        134 => stairs("spruce"),
        135 => stairs("birch"),
        136 => stairs("jungle"),
        137 => format!("command_block[facing={six}]"),
        138 => plain("beacon"),
        139 => pick(&[
            "cobblestone_wall[up=true]",
            "mossy_cobblestone_wall[up=true]",
        ]),
        140 => plain("flower_pot"),
        141 => format!("carrots[age={}]", d & 7),
        142 => format!("potatoes[age={}]", d & 7),
        143 => button("oak_button"),
        144 => plain("skeleton_skull"),
        145 => {
            let name = ["anvil", "chipped_anvil", "damaged_anvil"][(d >> 2).min(2)];
            format!(
                "{name}[facing={}]",
                ["south", "west", "north", "east"][d & 3]
            )
        }
        146 => format!("trapped_chest[facing={side}]"),
        147 => plain("light_weighted_pressure_plate"),
        148 => plain("heavy_weighted_pressure_plate"),
        149 | 150 => {
            let facing = ["south", "west", "north", "east"][d & 3];
            let mode = if bit(4) { "subtract" } else { "compare" };
            format!(
                "comparator[facing={facing},mode={mode},powered={}]",
                id == 150 || bit(8)
            )
        }
        151 | 178 => format!("daylight_detector[inverted={}]", id == 178),
        152 => plain("redstone_block"),
        153 => plain("nether_quartz_ore"),
        154 => format!("hopper[facing={}]", if d & 7 == 1 { "down" } else { six }),
        155 => pick(&[
            "quartz_block",
            "chiseled_quartz_block",
            "quartz_pillar[axis=y]",
            "quartz_pillar[axis=x]",
            "quartz_pillar[axis=z]",
        ]),
        156 => stairs("quartz"),
        158 => format!("dropper[facing={six}]"),
        159 => format!("{}_terracotta", DYES[d]),
        160 => format!("{}_stained_glass_pane", DYES[d]),
        161 => format!("{}_leaves", WOODS[4 + (d & 1)]),
        162 => log(&WOODS[4..]),
        163 => stairs("acacia"),
        164 => stairs("dark_oak"),
        165 => plain("slime_block"),
        166 => plain("barrier"),
        168 => pick(&["prismarine", "prismarine_bricks", "dark_prismarine"]),
        169 => plain("sea_lantern"),
        170 => format!("hay_block[axis={}]", ["y", "x", "z", "y"][d >> 2]),
        171 => format!("{}_carpet", DYES[d]),
        172 => plain("terracotta"),
        173 => plain("coal_block"),
        174 => plain("packed_ice"),
        175 => {
            let low = if bit(8) { other } else { data } as usize & 7;
            let name = [
                "sunflower",
                "lilac",
                "tall_grass",
                "large_fern",
                "rose_bush",
                "peony",
            ];
            let half = if bit(8) { "upper" } else { "lower" };
            format!("{}[half={half}]", name[low.min(5)])
        }
        176 => format!("white_banner[rotation={data}]"),
        177 => format!("white_wall_banner[facing={side}]"),
        179 => pick(&[
            "red_sandstone",
            "chiseled_red_sandstone",
            "cut_red_sandstone",
        ]),
        180 => stairs("red_sandstone"),
        181 => plain("red_sandstone_slab[type=double]"),
        182 => slab("red_sandstone"),
        183 => gate("spruce"),
        184 => gate("birch"),
        185 => gate("jungle"),
        186 => gate("dark_oak"),
        187 => gate("acacia"),
        188 => plain("spruce_fence"),
        189 => plain("birch_fence"),
        190 => plain("jungle_fence"),
        191 => plain("dark_oak_fence"),
        192 => plain("acacia_fence"),
        193 => door("spruce"),
        194 => door("birch"),
        195 => door("jungle"),
        196 => door("acacia"),
        197 => door("dark_oak"),
        198 => format!("end_rod[facing={six}]"),
        199 => plain("chorus_plant"),
        200 => format!("chorus_flower[age={}]", d.min(5)),
        201 => plain("purpur_block"),
        202 => format!("purpur_pillar[axis={}]", ["y", "x", "z", "y"][d >> 2]),
        203 => stairs("purpur"),
        204 => plain("purpur_slab[type=double]"),
        205 => slab("purpur"),
        206 => plain("end_stone_bricks"),
        207 => format!("beetroots[age={}]", d & 3),
        208 => plain("dirt_path"),
        209 => plain("end_gateway"),
        210 => format!("repeating_command_block[facing={six}]"),
        211 => format!("chain_command_block[facing={six}]"),
        212 => format!("frosted_ice[age={}]", d & 3),
        213 => plain("magma_block"),
        214 => plain("nether_wart_block"),
        215 => plain("red_nether_bricks"),
        216 => format!("bone_block[axis={}]", ["y", "x", "z", "y"][d >> 2]),
        217 => plain("structure_void"),
        218 => format!("observer[facing={six}]"),
        219..=234 => format!("{}_shulker_box[facing={six}]", DYES[id as usize - 219]),
        235..=250 => format!(
            "{}_glazed_terracotta[facing={four}]",
            DYES[id as usize - 235]
        ),
        251 => format!("{}_concrete", DYES[d]),
        252 => format!("{}_concrete_powder", DYES[d]),
        255 => plain("structure_block"),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(id: u16, data: u8, other: u8) -> String {
        describe(id, data, other).unwrap()
    }

    #[test]
    fn numbers_become_todays_names() {
        assert_eq!(text(1, 1, 0), "granite");
        assert_eq!(text(17, 4 | 1, 0), "spruce_log[axis=x]");
        assert_eq!(text(17, 14, 0), "birch_wood[axis=y]");
        assert_eq!(text(162, 8 | 1, 0), "dark_oak_log[axis=z]");
        assert_eq!(text(18, 8 | 3, 0), "jungle_leaves");
        assert_eq!(text(53, 4 | 2, 0), "oak_stairs[facing=south,half=top]");
        assert_eq!(text(44, 8 | 3, 0), "cobblestone_slab[type=top]");
        assert_eq!(text(35, 14, 0), "red_wool");
        assert_eq!(text(50, 3, 0), "wall_torch[facing=south]");
        assert_eq!(text(75, 5, 0), "redstone_torch[lit=false]");
        assert_eq!(text(76, 1, 0), "redstone_wall_torch[facing=east,lit=true]");
        assert_eq!(text(227, 1, 0), "light_gray_shulker_box[facing=up]");
        // Kapının iki yarısı birbirini tamamlar.
        assert_eq!(
            text(64, 4 | 1, 9),
            "oak_door[facing=south,half=lower,hinge=right,open=true]"
        );
        assert_eq!(
            text(64, 9, 4 | 1),
            "oak_door[facing=south,half=upper,hinge=right,open=true]"
        );
        assert_eq!(text(175, 8, 4), "rose_bush[half=upper]");
        assert_eq!(describe(253, 0, 0), None);
    }

    /// Her kimlik ve veri tanınan bir bloğa çıkar, hiçbiri panik ettirmez.
    #[test]
    fn every_number_is_known() {
        use crate::blocks;
        let gray = blocks::parse("minecraft:zorp");
        let mut unknown = Vec::new();
        for id in 0..=255u16 {
            for data in 0..16 {
                for other in [0, 5, 15] {
                    let Some(state) = vanilla(id, data, other) else {
                        assert!(matches!(id, 253 | 254), "{id}");
                        continue;
                    };
                    if blocks::parse(&state.name) == gray {
                        unknown.push(state.name.clone());
                    }
                }
            }
        }
        unknown.sort();
        unknown.dedup();
        // Rengi gerçekten taş grisi olan teknik bloklar.
        assert!(unknown.len() < 10, "{unknown:?}");
        assert_eq!(vanilla(256, 0, 0), None);
    }
}
