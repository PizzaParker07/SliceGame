//! Rust oyuncusunun 3B'deki kıyafeti: giydiği eşyalardan. Ne giydiği henüz okunmadıysa ada göre
//! sade bir kıyafet. Renkler eşyanın görünüşüne yakındır, oyunun dokusu değildir.

use slice_3d::Wear;

use crate::{data::Person, live::seed};

type Color = [u8; 3];

const CLOTH: Color = [150, 130, 96];
const HIDE: Color = [122, 88, 58];
const STEEL: Color = [134, 128, 118];
const RUSTY: Color = [128, 92, 68];
const WOOD: Color = [140, 104, 66];
const BLACK: Color = [44, 44, 46];
const LEATHER: Color = [66, 50, 38];

/// Baştan sona tek parça tulum.
fn suit(name: &str) -> Option<Color> {
    let color = match name {
        "hazmatsuit" => [206, 160, 44],
        "hazmatsuit_scientist" => [52, 92, 138],
        "hazmatsuit_scientist_peacekeeper" => [104, 128, 84],
        "hazmatsuit_scientist_naval" => [62, 78, 92],
        "hazmatsuit.spacesuit" => [206, 204, 198],
        "hazmatsuit.nomadsuit" | "hazmatsuit.frontier" => [142, 112, 78],
        "hazmatsuit.lumberjack" => [134, 56, 46],
        "hazmat.plague" | "attire.ninja.suit" | "scientistsuit_heavy" => BLACK,
        _ if name.contains("arctic") => [212, 214, 214],
        _ if name.starts_with("hazmat") => [206, 160, 44],
        _ => return None,
    };
    Some(color)
}

/// Tulumlu ama başı açık olanlar.
fn overall(name: &str) -> Option<Color> {
    let color = match name {
        "jumpsuit.suit" => [176, 96, 44],
        "jumpsuit.suit.blue" => [60, 92, 140],
        "diving.wetsuit" => [38, 44, 52],
        "paintballoveralls.suit" => [92, 100, 78],
        "attire.banditguard" => [72, 72, 66],
        "bone.armor.suit" => [198, 188, 160],
        "halloween.surgeonsuit" => [92, 146, 138],
        _ => return None,
    };
    Some(color)
}

fn skin_and_hair(who: usize) -> (Color, Color) {
    const SKIN: [Color; 6] = [
        [222, 176, 142],
        [196, 146, 110],
        [150, 104, 74],
        [104, 70, 50],
        [234, 194, 166],
        [174, 124, 90],
    ];
    const HAIR: [Color; 5] = [
        [58, 42, 32],
        [32, 29, 29],
        [140, 98, 56],
        [98, 56, 38],
        [112, 106, 100],
    ];
    (SKIN[who % SKIN.len()], HAIR[(who / 7) % HAIR.len()])
}

/// Yalnız iç çamaşırıyla.
fn bare(who: usize) -> Wear {
    let (skin, hair) = skin_and_hair(who);
    let beard = if (who / 3).is_multiple_of(2) {
        Wear::BEARD
    } else {
        0
    };
    Wear {
        skin,
        hair,
        top: CLOTH,
        legs: CLOTH,
        head: STEEL,
        boots: LEATHER,
        pack: [94, 92, 66],
        plate: STEEL,
        gear: Wear::HAIR | Wear::BARE_TOP | Wear::BARE_LEGS | Wear::BAREFOOT | beard,
    }
}

/// Giydiği okunmamış olanın kıyafeti.
fn guessed(who: usize) -> Wear {
    const TOPS: [Color; 5] = [
        [84, 92, 74],
        [104, 78, 60],
        [70, 84, 104],
        [120, 104, 78],
        [92, 88, 84],
    ];
    const LEGS: [Color; 3] = [[74, 76, 82], [96, 84, 62], [66, 68, 58]];
    let mut wear = bare(who);
    wear.top = TOPS[(who / 5) % TOPS.len()];
    wear.legs = LEGS[(who / 11) % LEGS.len()];
    wear.gear &= !(Wear::BARE_TOP | Wear::BARE_LEGS | Wear::BAREFOOT);
    wear
}

pub fn of(person: &Person) -> Wear {
    let who = seed(person.steam.as_deref().unwrap_or(&person.name));
    if !person.searched {
        return guessed(who);
    }
    let worn = person.pack.range(100..110);
    dressed(who, worn.map(|(_, stack)| stack.id.as_ref()))
}

fn dressed<'a>(who: usize, worn: impl Iterator<Item = &'a str>) -> Wear {
    let mut wear = bare(who);
    for name in worn {
        put_on(&mut wear, name);
    }
    wear
}

fn put_on(wear: &mut Wear, name: &str) {
    let covers = |wear: &mut Wear| {
        wear.gear &= !(Wear::BARE_TOP | Wear::BARE_LEGS | Wear::BAREFOOT | Wear::SHORT_SLEEVES);
        wear.gear |= Wear::GLOVES;
    };
    if let Some(color) = suit(name) {
        covers(wear);
        (wear.top, wear.legs, wear.boots) = (color, color, BLACK);
        // Kapüşon başı örter; altındaki başlık ve sakal görünmez.
        wear.gear |= Wear::HOOD;
        wear.gear &= !(Wear::HAIR | Wear::BEARD | Wear::HELMET | Wear::MASK);
        return;
    }
    if let Some(color) = overall(name) {
        covers(wear);
        (wear.top, wear.legs, wear.boots) = (color, color, BLACK);
        return;
    }
    let hooded = wear.gear & Wear::HOOD != 0;
    let helmet = |wear: &mut Wear, color| {
        if !hooded {
            wear.head = color;
            wear.gear |= Wear::HELMET;
            wear.gear &= !Wear::HAIR;
        }
    };
    let mask = |wear: &mut Wear, color| {
        if !hooded {
            wear.head = color;
            wear.gear |= Wear::MASK;
            wear.gear &= !Wear::BEARD;
        }
    };
    let top = |wear: &mut Wear, color, short: bool| {
        wear.top = color;
        wear.gear &= !(Wear::BARE_TOP | Wear::SHORT_SLEEVES);
        wear.gear |= if short { Wear::SHORT_SLEEVES } else { 0 };
    };
    let plate = |wear: &mut Wear, color| {
        wear.plate = color;
        wear.gear |= Wear::PLATE;
    };
    let legs = |wear: &mut Wear, color| {
        wear.legs = color;
        wear.gear &= !Wear::BARE_LEGS;
    };
    let boots = |wear: &mut Wear, color| {
        wear.boots = color;
        wear.gear &= !Wear::BAREFOOT;
    };
    match name {
        "largebackpack" | "smallbackpack" | "kriegbackpack" | "parachute" | "diving.tank"
        | "diving.tank.double" => wear.gear |= Wear::PACK,
        "hoodie" => top(wear, [86, 90, 78], false),
        "jacket" => top(wear, [112, 96, 70], false),
        "jacket.snow" => top(wear, [168, 60, 48], false),
        "bdu.shirt" => top(wear, [88, 94, 70], false),
        "shirt.collared" | "tshirt.long" => top(wear, [118, 122, 126], false),
        "tshirt" | "shirt.tanktop" => top(wear, [128, 126, 120], true),
        "burlap.shirt" => top(wear, CLOTH, true),
        "attire.hide.vest" | "attire.hide.poncho" | "attire.hide.helterneck" => {
            top(wear, HIDE, true);
        }
        "metal.plate.torso"
        | "heavy.plate.jacket"
        | "ballistic.vest"
        | "hab.armor"
        | "knighttorso.armour"
        | "cocoknight.armor.torso"
        | "vest.metal.cobalt" => {
            plate(wear, STEEL);
        }
        "metal.plate.torso.icevest" => plate(wear, [150, 190, 204]),
        "roadsign.jacket" => plate(wear, [168, 146, 70]),
        "wood.armor.jacket" => plate(wear, WOOD),
        "pants" => legs(wear, [82, 78, 70]),
        "bdu.pants" => legs(wear, [84, 90, 68]),
        "pants.shorts" => legs(wear, [96, 88, 70]),
        "burlap.trousers" => legs(wear, CLOTH),
        "attire.hide.pants" | "attire.hide.skirt" => legs(wear, HIDE),
        "roadsign.kilt"
        | "wood.armor.pants"
        | "heavy.plate.pants"
        | "ballistic.legarmor"
        | "knightsarmour.skirt"
        | "cocoknight.armor.pants" => wear.gear |= Wear::KILT,
        "shoes.boots" => boots(wear, LEATHER),
        "attire.hide.boots" => boots(wear, HIDE),
        "burlap.shoes" => boots(wear, CLOTH),
        "boots.frog" | "diving.fins" => boots(wear, BLACK),
        "metal.facemask"
        | "metal.facemask.hockey"
        | "mask.balaclava"
        | "hat.gas.mask"
        | "mask.bandana"
        | "diving.mask"
        | "deer.skull.mask" => mask(
            wear,
            match name {
                "metal.facemask" => RUSTY,
                "metal.facemask.hockey" => [206, 202, 190],
                "deer.skull.mask" => [196, 186, 158],
                "mask.bandana" => [120, 48, 44],
                _ => BLACK,
            },
        ),
        "metal.facemask.icemask" => mask(wear, [150, 190, 204]),
        "coffeecan.helmet"
        | "heavy.plate.helmet"
        | "bucket.helmet"
        | "clatter.helmet"
        | "knightsarmour.helmet"
        | "cocoknight.armor.helmet" => helmet(wear, STEEL),
        "riot.helmet" | "ballistic.helmet" => helmet(wear, BLACK),
        "wood.armor.helmet" => helmet(wear, WOOD),
        "hat.wolf" => helmet(wear, [116, 108, 98]),
        "burlap.headwrap" => helmet(wear, CLOTH),
        "santahat" => helmet(wear, [170, 44, 40]),
        _ if name.contains("gloves") => wear.gear |= Wear::GLOVES,
        _ if name.starts_with("hat.") => helmet(wear, [92, 84, 66]),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_worn_items_dress_the_body() {
        let has = |wear: &Wear, gear| wear.gear & gear == gear;
        let none = dressed(3, [].into_iter());
        assert!(has(
            &none,
            Wear::BARE_TOP | Wear::BARE_LEGS | Wear::BAREFOOT | Wear::HAIR
        ));

        let kit = [
            "metal.facemask",
            "metal.plate.torso",
            "hoodie",
            "pants",
            "roadsign.kilt",
            "shoes.boots",
            "tactical.gloves",
        ];
        let kit = dressed(3, kit.into_iter());
        assert!(has(
            &kit,
            Wear::MASK | Wear::PLATE | Wear::KILT | Wear::GLOVES | Wear::HAIR
        ));
        assert!(kit.gear & (Wear::BARE_TOP | Wear::BARE_LEGS | Wear::BAREFOOT | Wear::BEARD) == 0);
        assert_eq!((kit.head, kit.boots), (RUSTY, LEATHER));

        // Sıra ne olursa olsun tulumun kapüşonu üsttedir.
        for worn in [["hazmatsuit", "hat.cap"], ["hat.cap", "hazmatsuit"]] {
            let wear = dressed(1, worn.into_iter());
            assert!(has(&wear, Wear::HOOD) && wear.gear & (Wear::HELMET | Wear::HAIR) == 0);
        }
    }
}
