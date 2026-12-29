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
    pub lit: bool,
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
            "lit" => (self.unlit, self.lit) = (value == "false", value == "true"),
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

pub const LAVA: [u8; 3] = hex(0xd9601a);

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
    let (space, name) = name.split_once(':').unwrap_or(("minecraft", name));
    let mut style = plain(space, name, props);
    if props.unlit || (name.ends_with("candle") && !props.lit) {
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

/// 3B'de kendi yüzleri hep aydınlık olan bloklar. 2B'deki sıcak parıltıdan geniştir: soluk ya da
/// başka renkte yananlar da vardır.
pub fn glows(name: &str, props: Props) -> bool {
    let name = name.rsplit_once(':').map_or(name, |(_, name)| name);
    let ends = |end: &str| name.ends_with(end);
    // Yanması özelliğine bağlı olup varsayılanı sönük olanlar.
    if ends("furnace") || ends("smoker") || ends("candle") || ends("candle_cake") {
        return props.lit;
    }
    if ends("copper_bulb") || ends("redstone_ore") || name == "redstone_lamp" {
        return props.lit;
    }
    let burning = ends("torch")
        || ends("lantern")
        || ends("campfire")
        || ends("froglight")
        || matches!(name, "lava" | "lava_cauldron" | "fire" | "soul_fire");
    !props.unlit && (burning || style(name, props).glow)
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

fn plain(space: &str, name: &str, props: Props) -> Style {
    let name = name.strip_prefix("waxed_").unwrap_or(name);
    let name = name.strip_prefix("infested_").unwrap_or(name);
    if let Some(plant) = name.strip_prefix("potted_") {
        let plant = plain(space, plant, props);
        let texture = match plant.layer {
            Layer::Over => plant.texture,
            _ => Texture::Post,
        };
        return Style {
            texture,
            layer: Layer::Over,
            ..plant
        };
    }
    if let Some(style) = exact(name, props) {
        return style;
    }
    if let Some(style) = dyed(name) {
        return style;
    }
    if let Some(style) = wooden(name, props) {
        return style;
    }
    if let Some(style) = shaped(space, name, props) {
        return style;
    }
    guess(space, name)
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
        "dirt_path" | "grass_path" => solid(0xa88d58, Rough),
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
        "stone" | "smooth_stone" => solid(0x868686, Rough),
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
        "nether_brick_fence" => over(0x33191d, Post),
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
        "torch" | "wall_torch" | "lantern" | "campfire" => glowing(over(0xffe9a8, Torch)),
        // Mumun varsayılanı sönüktür ve 26.3 varsayılanı yazmaz.
        "candle" => Style {
            glow: props.lit,
            ..over(0xffe9a8, Torch)
        },
        "soul_torch" | "soul_wall_torch" | "soul_lantern" | "soul_campfire" => {
            over(0x8ff0ee, Torch)
        }
        "redstone_torch" | "redstone_wall_torch" => over(0xe03a20, Torch),
        "sea_lantern" => glowing(solid(0xbfd6cc, Smooth)),
        // 26.3 varsayılan özellikleri yazmaz: lambanın varsayılanı sönüktür.
        "redstone_lamp" if !props.lit => solid(0x5f3a20, Bricks),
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

fn shaped(space: &str, name: &str, props: Props) -> Option<Style> {
    let (shape, base) = SHAPES
        .iter()
        .find_map(|shape| Some((*shape, name.strip_suffix(shape)?)))?;
    // "stone_brick_stairs" → "stone_bricks", "purpur_slab" → "purpur_block".
    let bricks = base.ends_with("brick") || base.ends_with("tile");
    let style = if bricks {
        plain(space, &format!("{base}s"), props)
    } else {
        exact(base, props)
            .or_else(|| exact(&format!("{base}_block"), props))
            .or_else(|| wooden(base, props))
            .or_else(|| dyed(base))
            .unwrap_or_else(|| guess(space, base))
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

/// Adındaki kelimelerden rengi çıkan malzemeler. Önce yazılan kazanır: "exposed_copper" bakır değil
/// kararmış bakırdır, "copper_ore" ise önce cevher olarak ele alınır.
const MATERIALS: [(&str, u32); 128] = [
    ("exposed", 0xa17e68),
    ("weathered", 0x6c9a6e),
    ("oxidized", 0x52a284),
    ("copper", 0xc06b4f),
    ("deepslate", 0x4f4f54),
    ("blackstone", 0x2d272e),
    ("netherrack", 0x7a2b2b),
    ("nether", 0x7a2b2b),
    ("basalt", 0x514f54),
    ("tuff", 0x6c6e66),
    ("resin", 0xe0641c),
    ("cinnabar", 0xa53a30),
    ("sulfur", 0xd6c244),
    ("soulshale", 0x54443a),
    ("soul", 0x54443a),
    ("quartz", 0xece6df),
    ("purpur", 0xaa7eaa),
    ("prismarine", 0x639c92),
    ("calcite", 0xdee0dc),
    ("sandstone", 0xdacb98),
    ("sand", 0xdacb98),
    ("snow", 0xf0f5f8),
    ("ice", 0x8db1ea),
    ("moss", 0x5c7030),
    ("mud", 0x6e5646),
    ("dirt", 0x866043),
    ("terracotta", 0x985e44),
    // Metaller
    ("rose_gold", 0xe0a08a),
    ("iron", 0xdcdcdc),
    ("gold", 0xf4d03c),
    ("netherite", 0x433e42),
    ("tin", 0xb9c4c9),
    ("lead", 0x545a72),
    ("silver", 0xc9d3dc),
    ("steel", 0x8e979e),
    ("brass", 0xd0a24a),
    ("bronze", 0xb27a3c),
    ("zinc", 0xa9bcb0),
    ("nickel", 0xb6b493),
    ("aluminum", 0xcfd4d8),
    ("aluminium", 0xcfd4d8),
    ("titanium", 0xa7abb8),
    ("tungsten", 0x4c5257),
    ("platinum", 0xd2dfe4),
    ("cobalt", 0x2f5fb4),
    ("uranium", 0x7f9a4a),
    ("osmium", 0x9fb3c4),
    ("invar", 0xadb3ac),
    ("electrum", 0xe6d376),
    ("constantan", 0xb98552),
    ("rust", 0x9a5230),
    ("metal", 0x92989c),
    // Taşlar ve mücevherler
    ("coal", 0x2a2a2d),
    ("diamond", 0x64e0d8),
    ("emerald", 0x2fc75a),
    ("lapis", 0x24478f),
    ("redstone", 0xb01c0a),
    ("amethyst", 0x8763c0),
    ("ruby", 0xb8263c),
    ("sapphire", 0x2f55c0),
    ("topaz", 0xe0a02e),
    ("peridot", 0x7fae3c),
    ("jade", 0x4f9a70),
    ("amber", 0xd98c22),
    ("obsidian", 0x1b1428),
    ("onyx", 0x24222a),
    ("marble", 0xe4e2de),
    ("limestone", 0xcfc6ad),
    ("chalk", 0xe8e6de),
    ("travertine", 0xd8c4a4),
    ("slate", 0x525a62),
    ("shale", 0x5d6066),
    ("gneiss", 0x9a938c),
    ("schist", 0x6f7470),
    ("gabbro", 0x57595a),
    ("scoria", 0x4d3632),
    ("scorchia", 0x37323a),
    ("granite", 0x966a58),
    ("diorite", 0xbebebf),
    ("andesite", 0x888a88),
    ("salt", 0xe8dcd8),
    ("ash", 0x6a6764),
    ("peat", 0x43301f),
    ("silt", 0x9a8a70),
    ("clay", 0xa0a6b3),
    ("gravel", 0x857f7c),
    ("soil", 0x745238),
    ("rock", 0x868686),
    ("cobblestone", 0x808080),
    ("stone", 0x868686),
    // İşlenmiş
    ("asphalt", 0x3c3d40),
    ("concrete", 0xa4a5a2),
    ("cement", 0xa4a5a2),
    ("plaster", 0xe6e0d2),
    ("porcelain", 0xeeeae4),
    ("thatch", 0xb99a4e),
    ("straw", 0xcfae4a),
    ("compost", 0x5a4029),
    ("manure", 0x5a4029),
    ("canvas", 0xd8cba8),
    ("rope", 0xb39a66),
    ("hay", 0xc6a22c),
    ("wicker", 0xb08a52),
    ("leather", 0x8a5632),
    ("paper", 0xe8e0c8),
    ("cardboard", 0xb08c5c),
    ("rubber", 0x35332f),
    ("plastic", 0xd5d5d0),
    ("wool", 0xe6e8e8),
    ("cloth", 0xd9d4c8),
    ("bone", 0xdcd8c0),
    ("wax", 0xe6c46c),
    ("honey", 0xe59a2c),
    ("cheese", 0xf0c44e),
    ("chocolate", 0x5a341f),
    ("sugar", 0xf0eeea),
    ("flesh", 0xa8504c),
    ("slime", 0x70bd5c),
    ("coral", 0xe07a70),
    ("mushroom", 0x9c7553),
    ("bamboo", 0xc4ad53),
    ("brick", 0x97604f),
    ("oil", 0x1c1a1c),
    ("lava", 0xd9601a),
    ("plank", 0xa9804c),
    ("wood", 0x8a6a40),
    ("wooden", 0xa9804c),
    ("log", 0x6b5230),
];

/// Modların sık eklediği ağaçlar: tahta, kabuk.
const MOD_WOODS: [(&str, u32, u32); 20] = [
    ("maple", 0xb98552, 0x6f5a44),
    ("pine", 0xc49a5e, 0x5c4430),
    ("fir", 0xb08a5c, 0x54402e),
    ("cedar", 0xb06a42, 0x6e4a36),
    ("redwood", 0x9c4a34, 0x6a3626),
    ("willow", 0xa39a62, 0x5a5640),
    ("palm", 0xc89a58, 0x8a7350),
    ("mahogany", 0x7e3a2a, 0x54342a),
    ("walnut", 0x6e4c34, 0x4a3828),
    ("ebony", 0x3a302e, 0x2a2422),
    ("teak", 0xa8783e, 0x6e5a40),
    ("cypress", 0xc0a070, 0x6a5444),
    ("aspen", 0xd8c69a, 0xcfcabb),
    ("elm", 0xb4905c, 0x64523e),
    ("beech", 0xd0ac7a, 0x9a948a),
    ("hazel", 0xb58e60, 0x7a6a56),
    ("chestnut", 0x9a6a42, 0x5e4a3a),
    ("baobab", 0xb08a60, 0x86705a),
    ("eucalyptus", 0xc28a6a, 0xb4a690),
    ("jacaranda", 0xcab09a, 0x7a6a62),
];

/// Yiyecek ve ekinler: sandık, çuval ya da balyada malzemeden önce gelir.
const FOODS: [(&str, u32); 58] = [
    ("sweet_potato", 0xb8623a),
    ("sweet_berry", 0xb0242c),
    ("glow_berry", 0xf0a83a),
    ("golden_apple", 0xf4d03c),
    ("rice", 0xe2d6a8),
    ("carrot", 0xe8862a),
    ("tomato", 0xcf3a26),
    ("potato", 0xc9a35a),
    ("beetroot", 0x8c2a3c),
    ("beet", 0x8c2a3c),
    ("cabbage", 0x8fb84e),
    ("lettuce", 0x86b83e),
    ("spinach", 0x3f7a30),
    ("kale", 0x4a7a3c),
    ("broccoli", 0x4f8a3a),
    ("cauliflower", 0xe6e0c8),
    ("onion", 0xc98a4a),
    ("garlic", 0xe8e0d0),
    ("leek", 0x9ab86a),
    ("radish", 0xc83c5a),
    ("turnip", 0xd2b0c0),
    ("cucumber", 0x4f8a3a),
    ("zucchini", 0x4a7a34),
    ("eggplant", 0x4a2a52),
    ("aubergine", 0x4a2a52),
    ("chili", 0xc42a1e),
    ("pepper", 0xc8402a),
    ("corn", 0xecc23c),
    ("maize", 0xecc23c),
    ("wheat", 0xd2b03c),
    ("oat", 0xd6bc7a),
    ("rye", 0xb89a5c),
    ("flax", 0xb0a468),
    ("soybean", 0xc6b46a),
    ("bean", 0x8a5a38),
    ("pea", 0x74a83a),
    ("peanut", 0xc49a5c),
    ("cotton", 0xeeece4),
    ("hop", 0x86a84a),
    ("pumpkin", 0xcb7a1c),
    ("melon", 0x6f9222),
    ("apple", 0xc4302a),
    ("pear", 0xb8bc48),
    ("lemon", 0xf2d83c),
    ("banana", 0xf0d048),
    ("peach", 0xf0a678),
    ("plum", 0x6a2e58),
    ("grape", 0x6a3a7c),
    ("mango", 0xf0a030),
    ("pineapple", 0xdca832),
    ("coconut", 0x6e4c34),
    ("strawberry", 0xcf2c36),
    ("blueberry", 0x46589c),
    ("raspberry", 0xb82a4c),
    ("cranberry", 0xa02030),
    ("coffee", 0x4c3020),
    ("cocoa", 0x7a4a28),
    ("tea", 0x5c8a3c),
];

/// İçindekinin rengini gösteren ahşap kaplar.
const WOODEN: [&str; 12] = [
    "crate",
    "barrel",
    "cabinet",
    "basket",
    "drawer",
    "shelf",
    "bookshelf",
    "cupboard",
    "chest",
    "table",
    "bench",
    "workbench",
];
const PILES: [&str; 6] = ["bale", "bag", "sack", "box", "block", "pile"];

const PLANTS: [&str; 22] = [
    "sapling",
    "vine",
    "bush",
    "shrub",
    "grass",
    "fern",
    "clover",
    "sprout",
    "reed",
    "cattail",
    "root",
    "weed",
    "plant",
    "berry",
    "barley",
    "herb",
    "ivy",
    "lichen",
    "stalk",
    "sedge",
    "moss_carpet",
    "propagule",
];
const FLOWERS: [&str; 14] = [
    "flower", "tulip", "mushroom", "rose", "lily", "daisy", "orchid", "lavender", "iris", "violet",
    "petal", "blossom", "bloom", "fungus",
];
const THIN: [&str; 24] = [
    "fence", "gate", "bar", "chain", "sign", "head", "skull", "door", "pot", "rod", "pipe",
    "cable", "wire", "conduit", "duct", "lever", "post", "pole", "statue", "banner", "railing",
    "ladder", "shaft", "cogwheel",
];

/// Ad, `_`, `/`, `.` ve `-` ile ayrılmış kelimelerdir; "device" içinde "ice" aranmaz.
struct Words<'a>(Vec<&'a str>);

impl Words<'_> {
    /// `word` "rose_gold" gibi birden çok kelime olabilir. İngilizce çoğul ekleri yok sayılır.
    fn has(&self, word: &str) -> bool {
        let count = word.split('_').count();
        // "carrots", "tomatoes", "berries"
        let same = |a: &str, b: &str| {
            a == b
                || a.strip_suffix('s') == Some(b)
                || a.strip_suffix("es") == Some(b)
                || (a
                    .strip_suffix("ies")
                    .is_some_and(|a| b.strip_suffix('y') == Some(a)))
        };
        let mut groups = self.0.windows(count);
        groups.any(|group| group.iter().zip(word.split('_')).all(|(a, b)| same(a, b)))
    }

    fn ends(&self, words: &[&str]) -> bool {
        let last = Words(self.0.last().copied().into_iter().collect());
        words.iter().any(|word| last.has(word))
    }

    fn find<'t, T>(&self, table: &'t [T], name: impl Fn(&T) -> &str) -> Option<&'t T> {
        table.iter().find(|row| self.has(name(row)))
    }
}

fn blend(a: [u8; 3], b: [u8; 3], percent: u32) -> [u8; 3] {
    std::array::from_fn(|i| ((a[i] as u32 * (100 - percent) + b[i] as u32 * percent) / 100) as u8)
}

/// Tablodan sonra eklenen ya da mod blokları için ada bakan son çare.
fn guess(space: &str, name: &str) -> Style {
    use Texture::*;
    let words = Words(
        name.split(['_', '/', '.', '-'])
            .filter(|w| !w.is_empty())
            .collect(),
    );
    let paint = |rgb: [u8; 3], style: Style| Style { rgb, ..style };
    // "light_blue", "blue"dan önce denenmeli.
    let dye = DYES
        .iter()
        .filter(|(dye, _)| words.has(dye))
        .max_by_key(|(dye, _)| dye.len())
        .map(|(_, rgb)| hex(*rgb));
    if words.ends(&["air"]) {
        return AIR;
    }

    // Bitkiler
    if words.ends(&["leaves", "leaf", "foliage"]) {
        return match dye {
            // Sonbahar ve çiçekli ağaçlar; yeşil olan biyoma uyar.
            Some(rgb) if !words.has("green") => {
                paint(blend(rgb, hex(0x5a7a30), 25), solid(0, Leaves))
            }
            _ => tinted(solid(0x3f7d2a, Leaves), Tint::Foliage),
        };
    }
    if name.ends_with("grass_block") {
        return tinted(solid(0x6ea83c, Grass), Tint::Grass);
    }
    if words.ends(&["crop"]) {
        return over(0x5b9a34, Crop);
    }
    if words.ends(&FLOWERS) {
        let purple = ["lavender", "violet", "iris"]
            .iter()
            .any(|word| words.has(word));
        let rgb = if purple { 0x9a7ad8 } else { 0xd98f3a };
        return paint(dye.unwrap_or(hex(rgb)), over(0, Flower));
    }
    if words.ends(&PLANTS) {
        return paint(dye.unwrap_or(hex(0x4c8a30)), over(0, Tuft));
    }

    // İnce ya da saydam şeyler
    if words.ends(&["torch", "lantern", "candle", "lamp"]) || name.ends_with("candle_cake") {
        let style = if words.ends(&["lamp"]) {
            solid(0xe0c890, Bricks)
        } else {
            over(0xffe9a8, Torch)
        };
        return glowing(style);
    }
    if words.ends(&["carpet", "rug", "mat"]) {
        return paint(dye.unwrap_or(hex(0xb0a890)), over(0, Cover));
    }
    if words.has("glass") || words.ends(&["pane", "window"]) {
        return paint(dye.unwrap_or(hex(0xcfe6ea)), over(0, Glass));
    }
    if words.ends(&["rail", "track"]) {
        return over(0x9a8f80, Rail);
    }
    if words.has("amethyst") && words.ends(&["cluster", "bud"]) {
        return over(0xa98ae0, Tuft);
    }
    if words.ends(&["icicle", "crystal", "spike", "dripstone", "stalactite"]) {
        let cold = words.has("ice") || words.has("icicle");
        let rgb = if cold {
            hex(0xa9c8f4)
        } else {
            dye.unwrap_or(hex(0x9c8a60))
        };
        return paint(rgb, over(0, Torch));
    }
    if words.has("coral") {
        let rgb = [
            ("dead", 0x847c78),
            ("tube", 0x3258cc),
            ("brain", 0xcc5a9c),
            ("bubble", 0xa31aa0),
            ("fire", 0xa8252e),
            ("horn", 0xd6c644),
        ];
        let rgb = words.find(&rgb, |c| c.0).map(|c| hex(c.1));
        let rgb = rgb.or(dye).unwrap_or(hex(0xe07a70));
        let block = words.ends(&["block"]);
        return paint(
            rgb,
            if block {
                solid(0, Rough)
            } else {
                over(0, Tuft)
            },
        );
    }

    let food = words.find(&FOODS, |f| f.0).map(|f| hex(f.1));
    let boxed = words.ends(&WOODEN);
    if let Some(food) = food {
        if words.ends(&["bale"]) {
            return paint(food, solid(0, Crop));
        }
        if boxed {
            return paint(blend(food, hex(0x9c7140), 25), solid(0, Planks));
        }
        if words.ends(&PILES) {
            return paint(food, solid(0, Rough));
        }
        // Tek başına ekin ya da tabaktaki yemek: altındaki blok da görünür.
        let last = FOODS
            .iter()
            .any(|(food, _)| words.ends(&food.rsplit('_').take(1).collect::<Vec<_>>()));
        return paint(food, over(0, if last { Crop } else { Cover }));
    }

    // Kaynağa göre renk: önce bilinen ağaç, sonra malzeme, sonra boya.
    let own = tone(space, name);
    let wood = words.find(&MOD_WOODS, |w| w.0).map(|w| (w.1, w.2));
    let wood = wood.or(words.find(&WOODS, |w| w.0).map(|w| (w.1, w.2)));
    let bark = words.ends(&["log", "wood", "stem", "bark", "trunk"]);
    let known = words.find(&MATERIALS, |m| m.0).map(|m| hex(m.1));
    let rgb = if let Some((planks, log)) = wood {
        // Dik kütüğün üstünden iç rengi görünür.
        let inside = !bark || words.has("stripped") || words.ends(&["log", "stem"]);
        Some(hex(if inside { planks } else { log }))
    } else if words.ends(&["planks", "plank"]) || bark {
        // Tanınmayan ağaç: tahtaya benzesin ama öbürlerinden ayrılsın.
        Some(blend(hex(if bark { 0x6b5230 } else { 0xa9804c }), own, 22))
    } else {
        // Boş kap: malzemesi yazmıyorsa ahşap.
        known.or(boxed.then_some(hex(0x9c7140)))
    };
    let rgb = match (rgb, dye) {
        // "red_marble": boyanmış malzeme.
        (Some(rgb), Some(dye)) => Some(blend(rgb, dye, 65)),
        (rgb, dye) => rgb.or(dye.map(|dye| blend(dye, hex(0x868686), 15))),
    };

    if words.ends(&["ore"]) {
        let host = [
            ("deepslate", 0x4f4f54),
            ("netherrack", 0x7a2b2b),
            ("nether", 0x7a2b2b),
            ("end", 0xe0dfa6),
        ];
        let host = words.find(&host, |h| h.0).map_or(0x868686, |h| h.1);
        return paint(blend(hex(host), rgb.unwrap_or(own), 25), solid(0, Rough));
    }
    if words.ends(&THIN) {
        return paint(rgb.unwrap_or(hex(0x8d8272)), over(0, Post));
    }

    let any = |list: &[&str]| list.iter().any(|word| words.has(word));
    let texture = if any(&[
        "brick",
        "tile",
        "cobble",
        "cobbled",
        "cobblestone",
        "chiseled",
        "pillar",
    ]) {
        Bricks
    } else if words.ends(&["log", "stem", "trunk"]) {
        LogTop
    } else if wood.is_some()
        || (boxed && known.is_none())
        || any(&["planks", "plank", "wood", "wooden"])
    {
        Planks
    } else if words.ends(&["wool", "concrete", "block", "casing", "metal"])
        || any(&["polished", "smooth", "cut"])
    {
        Smooth
    } else {
        Rough
    };
    match rgb {
        Some(rgb) => paint(rgb, solid(0, texture)),
        None if space == "minecraft" => UNKNOWN,
        None => paint(own, solid(0, texture)),
    }
}

/// Hiç tanınmayan mod bloğu: griye yakın, her modun kendi soluk tonunda. Belirli bir malzeme sanılmaz
/// ama aynı modun yapıları birlikte durur, komşu blokların tonu da biraz ayrılır.
fn tone(space: &str, name: &str) -> [u8; 3] {
    let hash = |text: &str| {
        let bytes = text.bytes();
        let hash = bytes.fold(0x811c_9dc5u32, |h, b| {
            (h ^ b as u32).wrapping_mul(0x0100_0193)
        });
        hash ^ hash >> 15
    };
    let hue = (hash(space) % 360) as f32;
    let light = 118.0 + (hash(name) % 36) as f32;
    [0.0, 120.0, 240.0].map(|angle: f32| {
        let wave = (hue - angle).to_radians().cos();
        (light * (1.0 + 0.08 * wave)) as u8
    })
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
        // Tanınmayan: griye yakın, modun kendi tonu, tekrarlanabilir.
        let zorp = of("mod:zorp");
        assert_eq!(zorp, of("mod:zorp"));
        assert_ne!(zorp.rgb, of("other:zorp").rgb);
        let [low, high] = [zorp.rgb.iter().min(), zorp.rgb.iter().max()].map(|v| *v.unwrap());
        assert!(high - low < 45 && low > 85 && high < 180, "{zorp:?}");
        assert_eq!(of("minecraft:zorp"), UNKNOWN);
        assert_eq!(of(""), UNKNOWN);
    }

    #[test]
    fn mod_blocks_look_like_their_names() {
        let near = |name: &str, rgb: u32, limit: i32| {
            let style = of(name);
            let far = |i: usize| (style.rgb[i] as i32 - hex(rgb)[i] as i32).abs();
            assert!((0..3).all(|i| far(i) <= limit), "{name}: {style:?}");
        };
        near("create:zinc_block", 0xa9bcb0, 0);
        near("quark:limestone_brick_stairs", 0xcfc6ad, 0);
        near("mod:marble_slab", 0xe4e2de, 0);
        near("mod:silver_ore", 0x868686, 30);
        near("mod:deepslate_tin_ore", 0x4f4f54, 32);
        near("mod:stripped_maple_log", 0xb98552, 0);
        near("mod:maple_wood", 0x6f5a44, 0);
        near("mod:dark_oak_crate", 0x4f331b, 0);
        assert_eq!(of("mod:limestone_bricks").texture, Texture::Bricks);
        assert_eq!(of("mod:maple_slab").texture, Texture::Planks);
        let red = of("mod:red_marble").rgb;
        assert!(red[0] > red[1] + 50 && red[0] > red[2] + 50);
        assert_eq!(of("mod:light_blue_stained_glass").rgb, hex(0x4aaed8));
        assert_eq!(of("mod:light_blue_glass").rgb, hex(0x4aaed8));
        assert_eq!(of("mod:light_blue_glass").layer, Layer::Over);
        assert_eq!(of("mod:orange_maple_leaves").tint, Tint::None);
        assert_eq!(of("mod:alpine_grass_block").tint, Tint::Grass);
        assert_eq!(of("mod:copper_pipe").layer, Layer::Over);
        assert_ne!(of("mod:purple_heart_planks").rgb, of("mod:zorp_planks").rgb);
        // Farmer's Delight: gerçek dünyada gri kalmışlardı.
        near("farmersdelight:rice_bale", 0xe2d6a8, 0);
        near("farmersdelight:carrot_crate", 0xe8862a, 24);
        near("farmersdelight:tomato_crate", 0xcf3a26, 24);
        near("farmersdelight:organic_compost", 0x5a4029, 0);
        near("farmersdelight:straw_bale", 0xcfae4a, 0);
        near("farmersdelight:oak_cabinet", 0xa9804c, 0);
        near("farmersdelight:basket", 0x9c7140, 0);
        near("mod:blueberries_crate", 0x46589c, 30);
        near("mod:sweet_potato_sack", 0xb8623a, 0);
        near("mod:steel_barrel", 0x8e979e, 0);
        assert_eq!(of("farmersdelight:tomatoes").texture, Texture::Crop);
        assert_eq!(of("farmersdelight:tomatoes").layer, Layer::Over);
        assert_eq!(of("farmersdelight:apple_pie").texture, Texture::Cover);
        assert_eq!(of("mod:wild_carrots").layer, Layer::Over);
        for metal in
            "tin silver lead steel brass bronze zinc aluminum uranium ruby sapphire".split(' ')
        {
            let name = format!("mod:{metal}_block");
            assert_ne!(
                of(&name).rgb,
                tone("mod", &format!("{metal}_block")),
                "{metal}"
            );
        }
        // Kelime içinde geçen parça sayılmaz.
        assert_eq!(of("mod:device").rgb, tone("mod", "device"));
        assert_eq!(of("mod:sandwich_maker").rgb, tone("mod", "sandwich_maker"));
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
        assert!(!of("red_candle").glow && !glows("furnace", Props::default()));
        let mut lit = Props::default();
        lit.set("lit", "true");
        for name in [
            "furnace",
            "red_candle",
            "minecraft:redstone_lamp",
            "campfire",
        ] {
            assert!(glows(name, lit), "{name}");
        }
        for name in [
            "lava",
            "soul_wall_torch",
            "sea_lantern",
            "shroomlight",
            "campfire",
        ] {
            assert!(glows(name, Props::default()), "{name}");
        }
        assert!(!glows("campfire", props) && !glows("stone", lit));
    }
}
