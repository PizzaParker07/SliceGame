//! Blok kimliği → görünüş.
//!
//! Renkler taslaktaki paletten yola çıkılarak elle seçildi; oyunun dosyalarından alınmadı.

/// Blok içindeki 4×4 pikselin deseni.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Texture {
    Rough,
    Smooth,
    Grass,
    Leaves,
    Planks,
    Bricks,
    LogTop,
    Crop,
    Lava,
    Ice,
    // Altındaki zeminin üstüne çizilenler:
    Flower,
    Tuft,
    Torch,
    Post,
    Rail,
    Pad,
    Cover,
    Glass,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tint {
    None,
    Grass,
    Foliage,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    /// Görünmez: hava, bariyer, ışık.
    Air,
    /// İnce ya da saydam: altındaki blok da görünür.
    Over,
    Water,
    Solid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Style {
    pub rgb: [u8; 3],
    pub texture: Texture,
    pub tint: Tint,
    pub layer: Layer,
    /// Çevresine sıcak ışık yayar.
    pub glow: bool,
    /// Merdivenin yüksek yanı: 0 yok, 1 kuzey, 2 güney, 3 batı, 4 doğu.
    pub high: u8,
}

/// Çizimi etkileyen blok özellikleri. Bilinmeyen değer `Default` olur.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Props {
    pub waterlogged: bool,
    /// `lit=false`; özelliği olmayan ışıklar yanıyor sayılır.
    pub unlit: bool,
    pub age: u8,
    /// Gövde yan yatıyor (`axis=x|z`).
    pub lying: bool,
    pub facing: u8,
    pub upside_down: bool,
}

impl Props {
    pub fn set(&mut self, name: &str, value: &str) {
        match name {
            "waterlogged" => self.waterlogged = value == "true",
            "lit" => self.unlit = value == "false",
            "age" => self.age = value.parse().unwrap_or(0),
            "axis" => self.lying = value != "y",
            "half" => self.upside_down = value == "top",
            "facing" => {
                self.facing = match value {
                    "north" => 1,
                    "south" => 2,
                    "west" => 3,
                    "east" => 4,
                    _ => 0,
                }
            }
            _ => {}
        }
    }
}

const fn hex(rgb: u32) -> [u8; 3] {
    [(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8]
}

const fn solid(rgb: u32, texture: Texture) -> Style {
    Style {
        rgb: hex(rgb),
        texture,
        tint: Tint::None,
        layer: Layer::Solid,
        glow: false,
        high: 0,
    }
}

const fn over(rgb: u32, texture: Texture) -> Style {
    Style {
        layer: Layer::Over,
        ..solid(rgb, texture)
    }
}

const fn glowing(style: Style) -> Style {
    Style {
        glow: true,
        ..style
    }
}

const fn tinted(style: Style, tint: Tint) -> Style {
    Style { tint, ..style }
}

pub const AIR: Style = Style {
    layer: Layer::Air,
    ..solid(0, Texture::Smooth)
};
pub const WATER: Style = Style {
    layer: Layer::Water,
    ..solid(0x3c6fd0, Texture::Smooth)
};
const UNKNOWN: Style = solid(0x8c8c8c, Texture::Rough);

const DYES: [(&str, u32); 16] = [
    ("white", 0xe6e8e8),
    ("light_gray", 0x9d9d97),
    ("gray", 0x4a4f53),
    ("black", 0x1e1f24),
    ("brown", 0x78502f),
    ("red", 0xa8302a),
    ("orange", 0xe07a22),
    ("yellow", 0xf0c338),
    ("lime", 0x74b82a),
    ("green", 0x577326),
    ("cyan", 0x1f8a94),
    ("light_blue", 0x4aaed8),
    ("blue", 0x3a459e),
    ("purple", 0x7b35a8),
    ("magenta", 0xbb4eb2),
    ("pink", 0xe890ac),
];

/// Ağaç türü, tahta, kabuk, yaprak (0 ise biyom rengi).
const WOODS: [(&str, u32, u32, u32); 13] = [
    ("dark_oak", 0x4f331b, 0x3d2d1a, 0),
    ("pale_oak", 0xe0d6d2, 0x5a4f4b, 0x7d8674),
    ("oak", 0xa9804c, 0x6b5230, 0),
    ("spruce", 0x7d5a34, 0x3f2a16, 0x3d6240),
    ("birch", 0xcbb877, 0xd6d3c8, 0x7fa34e),
    ("jungle", 0xa67550, 0x57461d, 0),
    ("acacia", 0xb05f35, 0x67605a, 0),
    ("mangrove", 0x7b3a34, 0x55422c, 0),
    ("cherry", 0xe2b0a8, 0x3a2130, 0xeeb0cd),
    ("poplar", 0xc2a56b, 0x8b8370, 0xd9a63a),
    ("bamboo", 0xc4ad53, 0x8b9440, 0x5f8f2c),
    ("crimson", 0x6b3248, 0x5f1f2b, 0xb81f2b),
    ("warped", 0x2d6d68, 0x2f4a55, 0x2aa9a4),
];

/// Kendi rengi olmayan, asıl bloğundan kesilmiş biçimler.
const SHAPES: [&str; 5] = ["_stairs", "_slab", "_wall", "_pressure_plate", "_button"];

/// `name` için görünüş. `minecraft:` öneki olabilir; başka ad alanlarında ad üzerinden tahmin edilir.
pub fn style(name: &str, props: Props) -> Style {
    let name = name.rsplit_once(':').map_or(name, |(_, name)| name);
    let mut style = plain(name, props);
    if props.unlit {
        style.glow = false;
    }
    if name.ends_with("_stairs") && !props.upside_down {
        style.high = props.facing;
    }
    // Su altındaki ince şeyler (mercan, deniz turşusu) suyu delmesin.
    if props.waterlogged && style.layer == Layer::Over {
        return WATER;
    }
    style
}

/// "minecraft:oak_stairs[facing=east,half=bottom]" yazılışından görünüş. Köşeli kısım olmayabilir.
pub fn parse(state: &str) -> Style {
    let (name, list) = state.split_once('[').unwrap_or((state, ""));
    let mut props = Props::default();
    for prop in list.trim_end_matches(']').split(',') {
        if let Some((key, value)) = prop.split_once('=') {
            props.set(key.trim(), value.trim());
        }
    }
    style(name.trim(), props)
}

fn plain(name: &str, props: Props) -> Style {
    let name = name.strip_prefix("waxed_").unwrap_or(name);
    if let Some(style) = exact(name, props) {
        return style;
    }
    if let Some(style) = dyed(name) {
        return style;
    }
    if let Some(style) = wooden(name, props) {
        return style;
    }
    if let Some(style) = shaped(name, props) {
        return style;
    }
    guess(name)
}

fn exact(name: &str, props: Props) -> Option<Style> {
    use Texture::*;
    Some(match name {
        "air" | "cave_air" | "void_air" | "barrier" | "light" | "structure_void" | "tripwire" => {
            AIR
        }
        "water" | "bubble_column" | "seagrass" | "tall_seagrass" | "kelp" | "kelp_plant" => WATER,
        "lava" => solid(0xd9601a, Lava),

        // Yüzey
        "grass_block" => tinted(solid(0x6ea83c, Grass), Tint::Grass),
        "dirt" => solid(0x866043, Rough),
        "coarse_dirt" => solid(0x77553b, Rough),
        "rooted_dirt" => solid(0x8f674d, Rough),
        "podzol" => solid(0x6a4a22, Rough),
        "mycelium" => solid(0x786a70, Rough),
        "mud" | "muddy_mangrove_roots" => solid(0x3d393c, Rough),
        "packed_mud" => solid(0x8e6b50, Rough),
        "dirt_path" => solid(0xa88d58, Rough),
        "farmland" => solid(0x5f4128, Crop),
        "clay" => solid(0xa0a6b3, Smooth),
        "sand" => solid(0xdccf96, Smooth),
        "red_sand" => solid(0xbd6a28, Smooth),
        "gravel" => solid(0x857f7c, Rough),
        "suspicious_sand" => solid(0xd4c68e, Rough),
        "suspicious_gravel" => solid(0x7d7774, Rough),
        "snow" | "snow_block" | "powder_snow" | "snow_bricks" => solid(0xf0f5f8, Smooth),
        "ice" | "frosted_ice" | "brittle_ice" => solid(0x93b8f0, Ice),
        "packed_ice" | "chiseled_packed_ice" | "packed_ice_bricks" => solid(0x8db1ea, Ice),
        "blue_ice" => solid(0x74a5f2, Ice),
        "moss_block" => solid(0x5c7030, Rough),
        "pale_moss_block" => solid(0x6d7369, Rough),

        // Taşlar
        "stone" | "infested_stone" | "smooth_stone" => solid(0x868686, Rough),
        "granite" | "polished_granite" => solid(0x966a58, Rough),
        "diorite" | "polished_diorite" => solid(0xbebebf, Rough),
        "andesite" | "polished_andesite" => solid(0x888a88, Rough),
        "tuff" | "polished_tuff" | "chiseled_tuff" => solid(0x6c6e66, Rough),
        "calcite" | "polished_calcite" | "chiseled_calcite" => solid(0xdee0dc, Smooth),
        "dripstone_block" => solid(0x876c5d, Rough),
        "bedrock" | "reinforced_deepslate" => solid(0x505050, Rough),
        "obsidian" => solid(0x1b1428, Rough),
        "crying_obsidian" => solid(0x2c0e54, Rough),
        "cobblestone" | "furnace" | "smoker" | "blast_furnace" | "stonecutter" | "lodestone" => {
            solid(0x808080, Bricks)
        }
        "mossy_cobblestone" => solid(0x6e775f, Bricks),
        "mossy_stone_bricks" => solid(0x73795f, Bricks),
        "sandstone" | "smooth_sandstone" | "cut_sandstone" | "chiseled_sandstone" => {
            solid(0xdacb98, Smooth)
        }
        "red_sandstone"
        | "smooth_red_sandstone"
        | "cut_red_sandstone"
        | "chiseled_red_sandstone" => solid(0xb9631f, Smooth),
        "bricks" => solid(0x97604f, Bricks),
        "mud_bricks" => solid(0x8a6850, Bricks),
        "terracotta" => solid(0x985e44, Smooth),
        "prismarine" | "prismarine_bricks" => solid(0x639c92, Bricks),
        "dark_prismarine" => solid(0x345c4c, Bricks),
        "sulfur" => solid(0xd6c244, Rough),
        "potent_sulfur" => solid(0xe4b727, Rough),
        "cinnabar" => solid(0xa53a30, Rough),

        // Nether
        "netherrack" => solid(0x7a2b2b, Rough),
        "crimson_nylium" => solid(0x9c1f28, Rough),
        "warped_nylium" => solid(0x2b7466, Rough),
        "nether_wart_block" => solid(0x8a1512, Leaves),
        "warped_wart_block" => solid(0x178a88, Leaves),
        "soul_sand" | "soul_soil" => solid(0x54443a, Rough),
        "nether_bricks" | "cracked_nether_bricks" | "chiseled_nether_bricks" => {
            solid(0x33191d, Bricks)
        }
        "red_nether_bricks" => solid(0x4d0a0c, Bricks),
        "basalt" | "polished_basalt" | "smooth_basalt" => solid(0x514f54, Rough),
        "blackstone" | "gilded_blackstone" => solid(0x2d272e, Rough),
        "ancient_debris" => solid(0x63463c, Rough),
        "magma_block" => solid(0x9a3f1c, Lava),
        "glowstone" => glowing(solid(0xe0b264, Rough)),
        "shroomlight" => glowing(solid(0xf19a48, Rough)),
        "nether_portal" => glowing(over(0x7a34c8, Glass)),
        "crimson_roots" | "crimson_fungus" | "weeping_vines" | "weeping_vines_plant" => {
            over(0xb0252f, Tuft)
        }
        "warped_roots"
        | "warped_fungus"
        | "nether_sprouts"
        | "twisting_vines"
        | "twisting_vines_plant" => over(0x22a08f, Tuft),
        "nether_wart" => over(0x8a1c24, Crop),
        "fire" => glowing(over(0xffa22e, Torch)),
        "soul_fire" => glowing(over(0x5fe0e6, Torch)),

        // End
        "end_stone" => solid(0xe0dfa6, Rough),
        "end_stone_bricks" => solid(0xdbe0a4, Bricks),
        "purpur_block" | "purpur_pillar" => solid(0xaa7eaa, Bricks),
        "chorus_plant" => solid(0x6a4070, Leaves),
        "chorus_flower" => solid(0x9d7aa6, Leaves),
        "end_portal" | "end_gateway" => solid(0x0b1420, Rough),
        "end_portal_frame" => solid(0x5b7a62, Bricks),
        "end_rod" => glowing(over(0xf4e9dc, Torch)),
        "dragon_egg" => over(0x140a1c, Post),

        // Bitkiler
        "short_grass" | "grass" | "tall_grass" | "fern" | "large_fern" | "bush" => {
            tinted(over(0x5f9a34, Tuft), Tint::Grass)
        }
        "vine" => tinted(over(0x4c8030, Tuft), Tint::Foliage),
        "sugar_cane" => over(0x93bf62, Post),
        "dead_bush" | "short_dry_grass" | "tall_dry_grass" => over(0x9a7a42, Tuft),
        "red_shrub" => over(0xa8413a, Tuft),
        "sweet_berry_bush" | "firefly_bush" => over(0x3b7040, Tuft),
        "azalea_leaves" => solid(0x5f7a30, Leaves),
        "flowering_azalea_leaves" => solid(0x7a7450, Leaves),
        "azalea" | "flowering_azalea" => solid(0x657f33, Leaves),
        "lily_pad" => over(0x2f7d32, Pad),
        "big_dripleaf" => over(0x6f9134, Pad),
        "small_dripleaf" | "spore_blossom" | "hanging_roots" | "glow_lichen" => {
            over(0x5f7a34, Tuft)
        }
        "pink_petals" => over(0xf2a9cf, Tuft),
        "wildflowers" => over(0xf0cf45, Tuft),
        "leaf_litter" => over(0x9c6a34, Tuft),
        "cactus" => solid(0x57802d, LogTop),
        "cactus_flower" => over(0xe0508f, Flower),
        "bamboo" => over(0x5f8f2c, Post),
        "bamboo_sapling" => over(0x5f8f2c, Tuft),
        "poppy" | "red_tulip" | "rose_bush" => over(0xe24b3b, Flower),
        "dandelion" | "golden_dandelion" | "sunflower" => over(0xf2d23c, Flower),
        "oxeye_daisy" | "azure_bluet" | "white_tulip" | "lily_of_the_valley" => {
            over(0xf3f3f3, Flower)
        }
        "cornflower" | "blue_orchid" => over(0x5f8ff0, Flower),
        "allium" | "lilac" => over(0xc07be0, Flower),
        "pink_tulip" | "peony" => over(0xf0a6cc, Flower),
        "orange_tulip" | "torchflower" => over(0xf0893a, Flower),
        "open_eyeblossom" => over(0xf08a3c, Flower),
        "closed_eyeblossom" => over(0x9a9aa0, Flower),
        "wither_rose" => over(0x24201c, Flower),
        "pitcher_plant" => over(0x6d8fd8, Flower),
        "red_mushroom" => over(0xd8322a, Flower),
        "brown_mushroom" | "shelf_mushroom" => over(0x9c7553, Flower),
        "red_mushroom_block" => solid(0xc22a28, Leaves),
        "brown_mushroom_block" => solid(0x966f51, Leaves),
        "mushroom_stem" => solid(0xc9c0ad, Rough),

        // Tarla
        "wheat" => over(ripe(props, 7, 0x6f9a34, 0xd2b03c), Crop),
        "carrots" => over(ripe(props, 7, 0x4f9c34, 0x5b9a2c), Crop),
        "potatoes" => over(ripe(props, 7, 0x5a9c3a, 0x7fa83a), Crop),
        "beetroots" => over(ripe(props, 3, 0x4f9c34, 0x8a5038), Crop),
        "melon_stem" | "pumpkin_stem" | "attached_melon_stem" | "attached_pumpkin_stem" => {
            over(0x7f9a34, Tuft)
        }
        "torchflower_crop" | "pitcher_crop" => over(0x4f9c34, Crop),
        "cocoa" => over(0x8a5228, Flower),
        "melon" => solid(0x6f9222, Crop),
        "pumpkin" | "carved_pumpkin" => solid(0xcb7a1c, Crop),
        "jack_o_lantern" => glowing(solid(0xdd8f22, Crop)),
        "hay_block" => solid(0xc6a22c, Crop),

        // Işıklar
        "torch" | "wall_torch" | "lantern" | "campfire" | "candle" => {
            glowing(over(0xffe9a8, Torch))
        }
        "soul_torch" | "soul_wall_torch" | "soul_lantern" | "soul_campfire" => {
            over(0x8ff0ee, Torch)
        }
        "redstone_torch" | "redstone_wall_torch" => over(0xe03a20, Torch),
        "sea_lantern" => glowing(solid(0xbfd6cc, Smooth)),
        // `lit` özelliği yoksa da yanmıyor sayılmaz; oyun onu hep yazar.
        "redstone_lamp" if props.unlit => solid(0x5f3a20, Bricks),
        "redstone_lamp" => glowing(solid(0xe0a860, Bricks)),
        "ochre_froglight" => glowing(solid(0xf6e8ac, Smooth)),
        "verdant_froglight" => glowing(solid(0xdcf0d2, Smooth)),
        "pearlescent_froglight" => glowing(solid(0xf2e2ee, Smooth)),
        "beacon" => glowing(solid(0x8fe0dc, Smooth)),

        // Eşya
        "moss_carpet" => over(0x5c7030, Cover),
        "pale_moss_carpet" | "pale_hanging_moss" => over(0x6d7369, Cover),
        "rail" | "powered_rail" | "detector_rail" | "activator_rail" => over(0x9a8f80, Rail),
        "ladder" | "scaffolding" => over(0xb08d55, Post),
        "redstone_wire" => over(0xa01810, Rail),
        "repeater" | "comparator" => over(0xb0aaa6, Cover),
        "lever" | "tripwire_hook" => over(0x7d7466, Torch),
        "iron_bars" | "chain" | "iron_chain" => over(0x8b8d8c, Post),
        "cobweb" => over(0xe4e9ea, Glass),
        "glass" | "glass_pane" => over(0xcfe6ea, Glass),
        "tinted_glass" => over(0x2c2833, Glass),
        "crafting_table" | "cartography_table" | "fletching_table" | "loom" | "chest"
        | "trapped_chest" | "barrel" | "composter" | "lectern" | "note_block" | "jukebox"
        | "bookshelf" | "chiseled_bookshelf" | "beehive" | "bee_nest" => solid(0x9c7140, Planks),
        "smithing_table" => solid(0x3b3d48, Planks),
        "ender_chest" => solid(0x1d2c30, Bricks),
        "enchanting_table" => solid(0x8a2430, Bricks),
        "anvil"
        | "chipped_anvil"
        | "damaged_anvil"
        | "hopper"
        | "cauldron"
        | "water_cauldron"
        | "lava_cauldron"
        | "powder_snow_cauldron" => solid(0x474749, Smooth),
        "straw_bed" => solid(0xcfae4a, Crop),
        "piston" | "piston_head" | "sticky_piston" => solid(0xa88a5a, Planks),
        "dispenser" | "dropper" | "observer" | "crafter" => solid(0x7a7a7a, Bricks),
        "tnt" => solid(0xc23a26, Bricks),
        "slime_block" => solid(0x70bd5c, Ice),
        "honey_block" => solid(0xf0a43a, Ice),
        "honeycomb_block" => solid(0xe08f26, Bricks),
        "sponge" => solid(0xc6c24e, Rough),
        "wet_sponge" => solid(0xa8a83e, Rough),
        "dried_kelp_block" => solid(0x343d28, Bricks),
        "bone_block" => solid(0xdcd8c0, LogTop),
        "sculk"
        | "sculk_catalyst"
        | "sculk_sensor"
        | "calibrated_sculk_sensor"
        | "sculk_shrieker" => solid(0x0d2630, Rough),
        "sculk_vein" => over(0x0d3038, Tuft),
        "decorated_pot" | "flower_pot" => over(0x8a4a38, Post),
        "bell" => over(0xf0c33c, Post),

        // Madenler
        "iron_block" | "heavy_weighted_pressure_plate" | "iron_trapdoor" | "iron_door" => {
            solid(0xdcdcdc, Smooth)
        }
        "gold_block" | "light_weighted_pressure_plate" => solid(0xf4d03c, Smooth),
        "diamond_block" => solid(0x64e0d8, Smooth),
        "emerald_block" => solid(0x2fc75a, Smooth),
        "lapis_block" => solid(0x24478f, Smooth),
        "redstone_block" => solid(0xb01c0a, Smooth),
        "coal_block" => solid(0x17171a, Smooth),
        "netherite_block" => solid(0x433e42, Smooth),
        "raw_iron_block" => solid(0xa88a6c, Rough),
        "raw_gold_block" => solid(0xdca02e, Rough),
        "raw_copper_block" => solid(0x9c6a50, Rough),
        "quartz_block" | "smooth_quartz" | "quartz_pillar" | "chiseled_quartz_block" => {
            solid(0xece6df, Smooth)
        }
        "quartz_bricks" => solid(0xe8e2da, Bricks),
        "amethyst_block" | "budding_amethyst" => solid(0x8763c0, Rough),
        _ => return None,
    })
}

fn ripe(props: Props, full: u8, young: u32, old: u32) -> u32 {
    if props.age >= full { old } else { young }
}

fn dyed(name: &str) -> Option<Style> {
    let (rgb, kind) = DYES
        .iter()
        .find_map(|(dye, rgb)| Some((*rgb, name.strip_prefix(dye)?.strip_prefix('_')?)))?;
    let [r, g, b] = hex(rgb);
    let muted = |v: u8, earth: u32| (v as u32 * 55 + earth * 45) / 100;
    let earthy = muted(r, 0x90) << 16 | muted(g, 0x58) << 8 | muted(b, 0x40);
    use Texture::*;
    Some(match kind {
        "carpet" => over(rgb, Cover),
        "stained_glass" | "stained_glass_pane" => over(rgb, Glass),
        "candle" => glowing(over(0xffe9a8, Torch)),
        "banner" | "wall_banner" => over(rgb, Post),
        "terracotta" => solid(earthy, Smooth),
        "glazed_terracotta" => solid(rgb, Bricks),
        "concrete_powder" => solid(rgb, Rough),
        _ if kind.starts_with("wool") || kind.starts_with("concrete") => solid(rgb, Smooth),
        "bed" | "shulker_box" => solid(rgb, Smooth),
        // "red_nether_brick_stairs", "blue_ice_wall": renk değil, başka bloğun adı.
        _ => return None,
    })
}

fn wooden(name: &str, props: Props) -> Option<Style> {
    let stripped = name.strip_prefix("stripped_");
    let (wood, kind) = WOODS.iter().find_map(|wood| {
        let kind = stripped.unwrap_or(name).strip_prefix(wood.0)?;
        Some((wood, kind.strip_prefix('_')?))
    })?;
    let &(_, planks, bark, leaves) = wood;
    use Texture::*;
    Some(match kind {
        "log" | "stem" | "block" if !props.lying => solid(planks, LogTop),
        "log" | "wood" | "stem" | "hyphae" | "block" => {
            solid(if stripped.is_some() { planks } else { bark }, Planks)
        }
        "roots" => solid(bark, Rough),
        "leaves" if leaves == 0 => tinted(solid(0x3f7d2a, Leaves), Tint::Foliage),
        "leaves" => solid(leaves, Leaves),
        "sapling" | "propagule" => over(if leaves == 0 { 0x4c8a30 } else { leaves }, Tuft),
        "fence" | "fence_gate" | "door" | "sign" | "wall_sign" | "hanging_sign"
        | "wall_hanging_sign" | "shelf" => over(planks, Post),
        "button" => over(planks, Torch),
        "pressure_plate" => over(planks, Cover),
        "planks" | "stairs" | "slab" | "trapdoor" | "mosaic" | "mosaic_stairs" | "mosaic_slab" => {
            solid(planks, Planks)
        }
        _ => return None,
    })
}

fn shaped(name: &str, props: Props) -> Option<Style> {
    let (shape, base) = SHAPES
        .iter()
        .find_map(|shape| Some((*shape, name.strip_suffix(shape)?)))?;
    // "stone_brick_stairs" → "stone_bricks", "purpur_slab" → "purpur_block".
    let bricks = base.ends_with("brick") || base.ends_with("tile");
    let style = if bricks {
        plain(&format!("{base}s"), props)
    } else {
        exact(base, props)
            .or_else(|| exact(&format!("{base}_block"), props))
            .unwrap_or_else(|| guess(base))
    };
    Some(match shape {
        "_wall" => Style {
            layer: Layer::Over,
            texture: Texture::Post,
            ..style
        },
        "_button" => Style {
            layer: Layer::Over,
            texture: Texture::Torch,
            ..style
        },
        "_pressure_plate" => Style {
            layer: Layer::Over,
            texture: Texture::Cover,
            ..style
        },
        _ => style,
    })
}

/// Tablodan sonra eklenen ya da mod blokları için ada bakan son çare.
fn guess(name: &str) -> Style {
    use Texture::*;
    let has = |part: &str| name.contains(part);
    let ends = |part: &str| name.ends_with(part);
    if ends("_air") {
        return AIR;
    }
    if ends("_leaves") {
        return tinted(solid(0x3f7d2a, Leaves), Tint::Foliage);
    }
    if ends("_sapling") || ends("_vines") || ends("_vine") || ends("_bush") || ends("_grass") {
        return over(0x4c8a30, Tuft);
    }
    if ends("_flower") || ends("_tulip") || ends("_mushroom") || name.starts_with("potted_") {
        return over(0xd98f3a, Flower);
    }
    if ends("_torch") || ends("_lantern") || ends("_candle") || ends("candle_cake") {
        return glowing(over(0xffe9a8, Torch));
    }
    if ends("_fence") || ends("_fence_gate") || ends("_bars") || ends("_chain") || ends("_sign") {
        return over(0x7d6a50, Post);
    }
    if ends("_carpet") {
        return over(0xb0a890, Cover);
    }
    if has("glass") {
        return over(0xcfe6ea, Glass);
    }
    if ends("_rail") {
        return over(0x9a8f80, Rail);
    }
    if ends("_head") || ends("_skull") || ends("_door") || ends("_pot") || ends("lightning_rod") {
        return over(0x8d8272, Post);
    }
    if has("amethyst") {
        return over(0xa98ae0, Tuft);
    }
    if has("icicle") || has("ice_crystal") || has("dripstone") || ends("_spike") {
        return over(if has("ic") { 0xa9c8f4 } else { 0x9c8a60 }, Torch);
    }
    if has("coral") {
        let rgb = [
            ("dead", 0x847c78),
            ("tube", 0x3258cc),
            ("brain", 0xcc5a9c),
            ("bubble", 0xa31aa0),
            ("fire", 0xa8252e),
        ];
        let rgb = rgb
            .iter()
            .find(|c| name.starts_with(c.0))
            .map_or(0xd6c644, |c| c.1);
        return if ends("_block") {
            solid(rgb, Rough)
        } else {
            over(rgb, Tuft)
        };
    }

    let texture = if has("brick") || has("tile") || has("cobble") || has("chiseled") {
        Bricks
    } else if ends("_planks") || has("wood") {
        Planks
    } else if ends("_log") || ends("_stem") {
        LogTop
    } else if ends("_wool") || has("polished") || has("smooth") || ends("concrete") {
        Smooth
    } else {
        Rough
    };
    const PARTS: [(&str, u32); 30] = [
        ("exposed", 0xa17e68),
        ("weathered", 0x6c9a6e),
        ("oxidized", 0x52a284),
        ("copper", 0xc06b4f),
        ("deepslate", 0x4f4f54),
        ("nether", 0x7a2b2b),
        ("blackstone", 0x2d272e),
        ("basalt", 0x514f54),
        ("tuff", 0x6c6e66),
        ("resin", 0xe0641c),
        ("cinnabar", 0xa53a30),
        ("sulfur", 0xd6c244),
        ("soul", 0x54443a),
        ("quartz", 0xece6df),
        ("purpur", 0xaa7eaa),
        ("prismarine", 0x639c92),
        ("calcite", 0xdee0dc),
        ("red_sand", 0xb9631f),
        ("sand", 0xdacb98),
        ("snow", 0xf0f5f8),
        ("ice", 0x8db1ea),
        ("moss", 0x5c7030),
        ("mud", 0x6e5646),
        ("dirt", 0x866043),
        ("wool", 0xe6e8e8),
        ("planks", 0xa9804c),
        ("log", 0x6b5230),
        ("wood", 0x8a6a40),
        ("terracotta", 0x985e44),
        ("stone", 0x868686),
    ];
    match PARTS.iter().find(|(part, _)| has(part)) {
        Some((_, rgb)) => solid(*rgb, texture),
        None => UNKNOWN,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(name: &str) -> Style {
        style(name, Props::default())
    }

    #[test]
    fn shapes_take_the_colour_of_their_block() {
        assert_eq!(of("minecraft:oak_stairs").rgb, of("oak_planks").rgb);
        assert_eq!(of("dark_oak_slab").rgb, of("dark_oak_planks").rgb);
        assert_eq!(of("cobblestone_stairs").rgb, of("cobblestone").rgb);
        assert_eq!(of("red_nether_brick_wall").rgb, of("red_nether_bricks").rgb);
        assert_eq!(of("purpur_slab").rgb, of("purpur_block").rgb);
        assert_eq!(
            of("light_blue_concrete_stairs").rgb,
            of("light_blue_wool").rgb
        );
        assert_eq!(of("waxed_oxidized_cut_copper_stairs").rgb, hex(0x52a284));
        assert_ne!(of("polished_deepslate_slab"), UNKNOWN);
    }

    #[test]
    fn unknown_blocks_are_guessed_then_gray() {
        assert_eq!(of("mod:maple_planks").texture, Texture::Planks);
        assert_eq!(of("mod:maple_leaves").tint, Tint::Foliage);
        assert_eq!(of("mod:azure_wool").texture, Texture::Smooth);
        assert_eq!(of("mod:zorp"), UNKNOWN);
        assert_eq!(of(""), UNKNOWN);
    }

    #[test]
    fn written_states() {
        let mut props = Props::default();
        props.set("facing", "east");
        let stairs = style("oak_stairs", props);
        assert_eq!(
            parse("minecraft:oak_stairs[facing=east,half=bottom]"),
            stairs
        );
        assert_eq!(parse("oak_planks"), of("oak_planks"));
        assert_eq!(parse("oak_planks["), of("oak_planks"));
        assert_eq!(parse("[=,,]"), UNKNOWN);
    }

    #[test]
    fn properties_change_the_look() {
        let mut props = Props::default();
        props.set("age", "7");
        assert_ne!(style("wheat", props).rgb, of("wheat").rgb);
        props.set("waterlogged", "true");
        assert_eq!(style("tube_coral_fan", props), WATER);
        assert_eq!(style("stone_slab", props).layer, Layer::Solid);
        props.set("lit", "false");
        assert!(!style("redstone_lamp", props).glow);
        assert!(of("lantern").glow);
    }
}
