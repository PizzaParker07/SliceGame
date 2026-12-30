//! 1.12.2 ve öncesinin doku ve dosya adları.
//!
//! - 1.8 – 1.12: model JSON'ları var ama bazı blokların dosyası eski adıyladır.
//! - 1.6 – 1.7: yalnızca `textures/blocks`; blok modeli oyunun kodundadır.
//! - 1.5: `textures/blocks` jar'ın kökünde ve adlar bambaşkadır.

/// Bugünkü ad → 1.8 – 1.12 `blockstates` dosyası.
pub fn old_state(name: &str) -> Option<String> {
    let fixed = match name {
        "grass_block" => "grass",
        "short_grass" => "tall_grass",
        "tall_grass" => "double_grass",
        "large_fern" => "double_fern",
        "rose_bush" => "double_rose",
        "lilac" => "syringa",
        "peony" => "paeonia",
        "azure_bluet" => "houstonia",
        "bricks" => "brick_block",
        "note_block" => "noteblock",
        "powered_rail" => "golden_rail",
        "cobweb" => "web",
        "snow" => "snow_layer",
        "snow_block" => "snow",
        "sugar_cane" => "reeds",
        "lily_pad" => "waterlily",
        "melon" => "melon_block",
        "carved_pumpkin" => "pumpkin",
        "jack_o_lantern" => "lit_pumpkin",
        "nether_portal" => "portal",
        "nether_bricks" => "nether_brick",
        "red_nether_bricks" => "red_nether_brick",
        "nether_quartz_ore" => "quartz_ore",
        "quartz_pillar" => "quartz_column",
        "slime_block" => "slime",
        "terracotta" => "hardened_clay",
        "end_stone_bricks" => "end_bricks",
        "dirt_path" => "grass_path",
        "magma_block" => "magma",
        "stone_bricks" => "stonebrick",
        "mossy_stone_bricks" => "mossy_stonebrick",
        "cracked_stone_bricks" => "cracked_stonebrick",
        "chiseled_stone_bricks" => "chiseled_stonebrick",
        "polished_granite" => "smooth_granite",
        "polished_diorite" => "smooth_diorite",
        "polished_andesite" => "smooth_andesite",
        "cut_sandstone" => "smooth_sandstone",
        "cut_red_sandstone" => "smooth_red_sandstone",
        "smooth_stone_slab" => "stone_slab",
        "petrified_oak_slab" => "wood_old_slab",
        "smooth_stone" => "stone_double_slab",
        "spawner" => "mob_spawner",
        "oak_fence" => "fence",
        "oak_fence_gate" => "fence_gate",
        "oak_door" => "wooden_door",
        "oak_trapdoor" => "trapdoor",
        "oak_button" => "wooden_button",
        "oak_pressure_plate" => "wooden_pressure_plate",
        "red_bed" => "bed",
        "infested_stone" => "stone",
        "infested_cobblestone" => "cobblestone",
        "infested_stone_bricks" => "stonebrick",
        _ => "",
    };
    if !fixed.is_empty() {
        return Some(fixed.to_owned());
    }
    // Açık gri o zaman "silver", boyalı kil "stained_hardened_clay" idi.
    let gray = name.replacen("light_gray_", "silver_", 1);
    let clay = !gray.contains("glazed") && gray.ends_with("_terracotta");
    let new = if clay {
        gray.replace("_terracotta", "_stained_hardened_clay")
    } else {
        gray
    };
    (new != name).then_some(new)
}

/// Modeli olmayan sürümlerde bloğun üst, yan ve alt dokusu (1.6 – 1.7 adlarıyla).
pub fn faces(name: &str, prop: impl Fn(&str) -> String) -> Option<[String; 3]> {
    let same = |texture: &str| Some([texture, texture, texture].map(str::to_owned));
    let three = |top: &str, side: &str, low: &str| Some([top, side, low].map(str::to_owned));
    let species = |wood: &str| {
        if wood == "dark_oak" {
            "big_oak".into()
        } else {
            wood.to_owned()
        }
    };
    let woods = ["dark_oak", "oak", "spruce", "birch", "jungle", "acacia"];
    if let Some((wood, kind)) = woods
        .iter()
        .find_map(|wood| Some((species(wood), name.strip_prefix(wood)?.strip_prefix('_')?)))
    {
        return match kind {
            "log" => {
                let (side, end) = (format!("log_{wood}"), format!("log_{wood}_top"));
                three(&end, &side, &end)
            }
            "wood" => same(&format!("log_{wood}")),
            "leaves" => same(&format!("leaves_{wood}")),
            "sapling" if wood == "big_oak" => same("sapling_roofed_oak"),
            "sapling" => same(&format!("sapling_{wood}")),
            "door" if prop("half") == "upper" => same("door_wood_upper"),
            "door" => same("door_wood_lower"),
            "trapdoor" => same("trapdoor"),
            _ => same(&format!("planks_{wood}")),
        };
    }
    let dyes = [
        "white",
        "orange",
        "magenta",
        "light_blue",
        "yellow",
        "lime",
        "pink",
        "light_gray",
        "gray",
        "cyan",
        "purple",
        "blue",
        "brown",
        "green",
        "red",
        "black",
    ];
    if let Some((dye, kind)) = dyes
        .iter()
        .find_map(|dye| Some((*dye, name.strip_prefix(dye)?.strip_prefix('_')?)))
    {
        let dye = if dye == "light_gray" { "silver" } else { dye };
        let found = match kind {
            "wool" | "carpet" => same(&format!("wool_colored_{dye}")),
            "terracotta" => same(&format!("hardened_clay_stained_{dye}")),
            "stained_glass" | "stained_glass_pane" => same(&format!("glass_{dye}")),
            "bed" => return three("bed_feet_top", "bed_feet_side", "planks_oak"),
            _ => None,
        };
        if found.is_some() {
            return found;
        }
    }
    // Biçimler asıl bloğunun dokusunu taşır.
    for end in [
        "_stairs",
        "_slab",
        "_wall",
        "_pressure_plate",
        "_button",
        "_fence",
    ] {
        if let Some(base) = name.strip_suffix(end) {
            let bricks = base.ends_with("brick");
            let base = if bricks {
                format!("{base}s")
            } else {
                base.to_owned()
            };
            let base = match &*base {
                "purpur" | "quartz" => format!("{base}_block"),
                "light_weighted" => "gold_block".into(),
                "heavy_weighted" => "iron_block".into(),
                "petrified_oak" => "oak_planks".into(),
                _ => base,
            };
            return faces(&base, prop);
        }
    }
    let age = prop("age").parse::<usize>().unwrap_or(0);
    let lit = prop("lit") == "true";
    match name {
        "grass_block" => three("grass_top", "grass_side", "dirt"),
        "podzol" => three("dirt_podzol_top", "dirt_podzol_side", "dirt"),
        "mycelium" => three("mycelium_top", "mycelium_side", "dirt"),
        "farmland" if prop("moisture") == "0" => three("farmland_dry", "dirt", "dirt"),
        "farmland" => three("farmland_wet", "dirt", "dirt"),
        "sandstone" => three("sandstone_top", "sandstone_normal", "sandstone_bottom"),
        "chiseled_sandstone" => three("sandstone_top", "sandstone_carved", "sandstone_top"),
        "cut_sandstone" | "smooth_sandstone" => {
            three("sandstone_top", "sandstone_smooth", "sandstone_top")
        }
        "smooth_stone" => three("stone_slab_top", "stone_slab_side", "stone_slab_top"),
        "bricks" => same("brick"),
        "stone_bricks" | "infested_stone_bricks" => same("stonebrick"),
        "mossy_stone_bricks" | "infested_mossy_stone_bricks" => same("stonebrick_mossy"),
        "cracked_stone_bricks" | "infested_cracked_stone_bricks" => same("stonebrick_cracked"),
        "chiseled_stone_bricks" | "infested_chiseled_stone_bricks" => same("stonebrick_carved"),
        "infested_stone" => same("stone"),
        "infested_cobblestone" => same("cobblestone"),
        "mossy_cobblestone" => same("cobblestone_mossy"),
        "nether_bricks" => same("nether_brick"),
        "nether_quartz_ore" => same("quartz_ore"),
        "quartz_block" => three(
            "quartz_block_top",
            "quartz_block_side",
            "quartz_block_bottom",
        ),
        "chiseled_quartz_block" => {
            let end = "quartz_block_chiseled_top";
            three(end, "quartz_block_chiseled", end)
        }
        "quartz_pillar" => {
            let end = "quartz_block_lines_top";
            three(end, "quartz_block_lines", end)
        }
        "terracotta" => same("hardened_clay"),
        "snow_block" => same("snow"),
        "packed_ice" => same("ice_packed"),
        "cactus" => three("cactus_top", "cactus_side", "cactus_bottom"),
        "melon" => three("melon_top", "melon_side", "melon_top"),
        "pumpkin" | "carved_pumpkin" | "jack_o_lantern" => {
            three("pumpkin_top", "pumpkin_side", "pumpkin_top")
        }
        "hay_block" => three("hay_block_top", "hay_block_side", "hay_block_top"),
        "bookshelf" => three("planks_oak", "bookshelf", "planks_oak"),
        "crafting_table" => three("crafting_table_top", "crafting_table_side", "planks_oak"),
        "furnace" => three("furnace_top", "furnace_side", "furnace_top"),
        "dispenser" | "dropper" => three("furnace_top", "furnace_side", "furnace_top"),
        "tnt" => three("tnt_top", "tnt_side", "tnt_bottom"),
        "jukebox" => three("jukebox_top", "jukebox_side", "jukebox_side"),
        "note_block" => same("noteblock"),
        "spawner" => same("mob_spawner"),
        "piston" | "piston_head" => three("piston_top_normal", "piston_side", "piston_bottom"),
        "sticky_piston" => three("piston_top_sticky", "piston_side", "piston_bottom"),
        "enchanting_table" => three(
            "enchanting_table_top",
            "enchanting_table_side",
            "enchanting_table_bottom",
        ),
        "end_portal_frame" => three("endframe_top", "endframe_side", "end_stone"),
        "cake" => three("cake_top", "cake_side", "cake_bottom"),
        "cauldron" | "water_cauldron" => three("cauldron_top", "cauldron_side", "cauldron_bottom"),
        "daylight_detector" => {
            let side = "daylight_detector_side";
            three("daylight_detector_top", side, side)
        }
        "chest" | "trapped_chest" => same("planks_oak"),
        "anvil" | "chipped_anvil" | "damaged_anvil" => {
            three("anvil_top_damaged_0", "anvil_base", "anvil_base")
        }
        "redstone_lamp" if lit => same("redstone_lamp_on"),
        "redstone_lamp" => same("redstone_lamp_off"),
        "mushroom_stem" => same("mushroom_block_skin_stem"),
        "brown_mushroom_block" => same("mushroom_block_skin_brown"),
        "red_mushroom_block" => same("mushroom_block_skin_red"),
        // Bitkiler ve levhalar
        "short_grass" => same("tallgrass"),
        "dead_bush" => same("deadbush"),
        "cobweb" => same("web"),
        "sugar_cane" => same("reeds"),
        "lily_pad" => same("waterlily"),
        "dandelion" => same("flower_dandelion"),
        "poppy" => same("flower_rose"),
        "azure_bluet" => same("flower_houstonia"),
        "blue_orchid" | "allium" | "oxeye_daisy" => same(&format!("flower_{name}")),
        "red_tulip" | "orange_tulip" | "white_tulip" | "pink_tulip" => {
            same(&format!("flower_tulip_{}", name.trim_end_matches("_tulip")))
        }
        "brown_mushroom" => same("mushroom_brown"),
        "red_mushroom" => same("mushroom_red"),
        "sunflower" | "lilac" | "tall_grass" | "large_fern" | "rose_bush" | "peony" => {
            let old = match name {
                "lilac" => "syringa",
                "tall_grass" => "grass",
                "large_fern" => "fern",
                "rose_bush" => "rose",
                "peony" => "paeonia",
                _ => name,
            };
            let half = if prop("half") == "upper" {
                "top"
            } else {
                "bottom"
            };
            same(&format!("double_plant_{old}_{half}"))
        }
        "wheat" => same(&format!("wheat_stage_{}", age.min(7))),
        "carrots" | "potatoes" => {
            let stage = [0, 0, 1, 1, 2, 2, 2, 3][age.min(7)];
            same(&format!("{name}_stage_{stage}"))
        }
        "nether_wart" => same(&format!("nether_wart_stage_{}", [0, 1, 1, 2][age.min(3)])),
        "pumpkin_stem" => same("pumpkin_stem_disconnected"),
        "melon_stem" => same("melon_stem_disconnected"),
        "rail" if prop("shape").contains("north_e") || prop("shape").contains("h_west") => {
            same("rail_normal_turned")
        }
        "rail" => same("rail_normal"),
        "powered_rail" => same("rail_golden"),
        "detector_rail" => same("rail_detector"),
        "activator_rail" => same("rail_activator"),
        "torch" | "wall_torch" => same("torch_on"),
        "redstone_torch" | "redstone_wall_torch" if prop("lit") == "false" => {
            same("redstone_torch_off")
        }
        "redstone_torch" | "redstone_wall_torch" => same("redstone_torch_on"),
        "redstone_wire" => same("redstone_dust_cross"),
        "repeater" => same("repeater_off"),
        "comparator" => same("comparator_off"),
        "fire" => same("fire_layer_0"),
        "nether_portal" => same("portal"),
        "iron_door" if prop("half") == "upper" => same("door_iron_upper"),
        "iron_door" => same("door_iron_lower"),
        "glass_pane" => same("glass"),
        "tripwire_hook" => same("trip_wire_source"),
        // Adı değişmeyenler: taş, toprak, kum, cevherler...
        _ => same(name),
    }
}

/// 1.6 – 1.7 doku adı → 1.5 doku adı.
pub fn older(texture: &str) -> Option<String> {
    let dyes = [
        "white",
        "orange",
        "magenta",
        "light_blue",
        "yellow",
        "lime",
        "pink",
        "gray",
        "silver",
        "cyan",
        "purple",
        "blue",
        "brown",
        "green",
        "red",
        "black",
    ];
    if let Some(dye) = texture.strip_prefix("wool_colored_") {
        let index = dyes.iter().position(|d| *d == dye)?;
        return Some(format!("cloth_{index}"));
    }
    if let Some(stage) = texture.strip_prefix("wheat_stage_") {
        return Some(format!("crops_{stage}"));
    }
    if let Some(stage) = texture.strip_prefix("nether_wart_stage_") {
        return Some(format!("netherStalk_{stage}"));
    }
    if let Some((crop, stage)) = texture.split_once("_stage_") {
        return Some(format!("{crop}_{stage}"));
    }
    if let Some(part) = texture.strip_prefix("quartz_block") {
        return Some(format!("quartzblock{part}"));
    }
    if let Some(part) = texture.strip_prefix("mushroom_block_") {
        return Some(format!("mushroom_{part}"));
    }
    Some(
        match texture {
            "planks_oak" => "wood",
            "planks_spruce" => "wood_spruce",
            "planks_birch" => "wood_birch",
            "planks_jungle" => "wood_jungle",
            "log_oak" => "tree_side",
            "log_spruce" => "tree_spruce",
            "log_birch" => "tree_birch",
            "log_jungle" => "tree_jungle",
            "log_oak_top" | "log_spruce_top" | "log_birch_top" | "log_jungle_top" => "tree_top",
            // Huş, meşeyle aynı dokuyu başka renkle boyardı.
            "leaves_oak" | "leaves_birch" => "leaves",
            "sapling_oak" => "sapling",
            "cobblestone" => "stonebrick",
            "cobblestone_mossy" => "stoneMoss",
            "stonebrick" => "stonebricksmooth",
            "stonebrick_mossy" => "stonebricksmooth_mossy",
            "stonebrick_cracked" => "stonebricksmooth_cracked",
            "stonebrick_carved" => "stonebricksmooth_carved",
            "stone_slab_top" => "stoneslab_top",
            "stone_slab_side" => "stoneslab_side",
            "sandstone_normal" => "sandstone_side",
            "mycelium_top" => "mycel_top",
            "mycelium_side" => "mycel_side",
            "netherrack" => "hellrock",
            "soul_sand" => "hellsand",
            "glowstone" => "lightgem",
            "nether_brick" => "netherBrick",
            "quartz_ore" => "netherquartz",
            "end_stone" => "whiteStone",
            "iron_block" => "blockIron",
            "gold_block" => "blockGold",
            "diamond_block" => "blockDiamond",
            "emerald_block" => "blockEmerald",
            "lapis_block" => "blockLapis",
            "redstone_block" => "blockRedstone",
            "coal_ore" => "oreCoal",
            "iron_ore" => "oreIron",
            "gold_ore" => "oreGold",
            "diamond_ore" => "oreDiamond",
            "emerald_ore" => "oreEmerald",
            "lapis_ore" => "oreLapis",
            "redstone_ore" => "oreRedstone",
            "noteblock" => "musicBlock",
            "mob_spawner" => "mobSpawner",
            "crafting_table_top" => "workbench_top",
            "crafting_table_side" => "workbench_side",
            "enchanting_table_top" => "enchantment_top",
            "enchanting_table_side" => "enchantment_side",
            "enchanting_table_bottom" => "enchantment_bottom",
            "daylight_detector_top" => "daylightDetector_top",
            "daylight_detector_side" => "daylightDetector_side",
            "piston_top_normal" => "piston_top",
            "anvil_top_damaged_0" => "anvil_top",
            "redstone_lamp_on" => "redstoneLight_lit",
            "redstone_lamp_off" => "redstoneLight",
            "flower_dandelion" => "flower",
            "flower_rose" => "rose",
            "rail_normal" => "rail",
            "rail_normal_turned" => "rail_turn",
            "rail_golden" => "goldenRail",
            "rail_detector" => "detectorRail",
            "rail_activator" => "activatorRail",
            "torch_on" => "torch",
            "redstone_torch_on" => "redtorch_lit",
            "redstone_torch_off" => "redtorch",
            "redstone_dust_cross" => "redstoneDust_cross",
            "repeater_off" => "repeater",
            "comparator_off" => "comparator",
            "fire_layer_0" => "fire_0",
            "door_wood_upper" => "doorWood_upper",
            "door_wood_lower" => "doorWood_lower",
            "door_iron_upper" => "doorIron_upper",
            "door_iron_lower" => "doorIron_lower",
            "iron_bars" => "fenceIron",
            "dragon_egg" => "dragonEgg",
            "command_block" => "commandBlock",
            "brewing_stand" => "brewingStand",
            "trip_wire_source" => "tripWireSource",
            "pumpkin_stem_disconnected" | "melon_stem_disconnected" => "stem_straight",
            "water_still" => "water",
            "lava_still" => "lava",
            _ => return None,
        }
        .to_owned(),
    )
}
