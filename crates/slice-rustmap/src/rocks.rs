//! Haritadaki kaya, uçurum ve buz prefab'ları.
//!
//! Yerleri, yönleri ve ölçekleri dosyadan gelir. Oyunun modeli okunmaz: buradaki boylar kabacadır,
//! çizilen de modelin kendisi değil simgesidir.

use std::collections::HashMap;

use crate::file::{Prefab, prefab_id};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stone {
    Grey,
    Sand,
    /// Üstü karlı.
    Snowy,
    Ice,
}

#[derive(Clone, Copy, Debug)]
pub struct Rock {
    /// Doğu ve kuzey, metre.
    pub at: [f32; 2],
    /// Yarı boyları, metre.
    pub long: f32,
    pub wide: f32,
    /// Uzun kenarının yönü (doğu, güney), birim.
    pub way: [f32; 2],
    pub stone: Stone,
    /// Tabanının yüksekliği, metre.
    pub base: f32,
    /// Bir yanı yamaca gömülü uçurum. Dosyadaki uçurumların önü (z ekseni) hep yokuş aşağıdır.
    pub cliff: bool,
}

/// Klasör, ad, sonundaki harf ya da sayılar, yarı boylar, taş.
type Kind = (&'static str, &'static str, &'static str, [f32; 2], Stone);

const KINDS: &[Kind] = &[
    (
        "cliff_coastal",
        "cliff_tall_",
        "abcd",
        [13.0, 7.0],
        Stone::Grey,
    ),
    (
        "cliff_coastal",
        "cliff_tall_slope_l_",
        "ab",
        [12.0, 6.0],
        Stone::Grey,
    ),
    (
        "cliff_coastal",
        "cliff_tall_slope_r_",
        "ab",
        [12.0, 6.0],
        Stone::Grey,
    ),
    (
        "cliff_hills",
        "cliff_hills_large_",
        "abcdef",
        [12.0, 6.0],
        Stone::Grey,
    ),
    (
        "cliff_hills",
        "cliff_hills_mid_",
        "abcd",
        [8.0, 4.0],
        Stone::Grey,
    ),
    (
        "cliff_jutting",
        "cliff_jutting_",
        "abcd",
        [11.0, 7.0],
        Stone::Grey,
    ),
    (
        "cliff_jutting_arctic",
        "cliff_jutting_",
        "abcd",
        [11.0, 7.0],
        Stone::Snowy,
    ),
    (
        "coastal_rocks",
        "coastal_rocks_",
        "abcde",
        [4.0, 3.0],
        Stone::Grey,
    ),
    (
        "coastal_rocks_large",
        "coastal_rocks_large_",
        "abcde",
        [9.0, 6.0],
        Stone::Grey,
    ),
    (
        "coastal_rocks_large_arctic",
        "coastal_rocks_large_",
        "abcde",
        [9.0, 6.0],
        Stone::Snowy,
    ),
    (
        "hill_cliffs_small",
        "rock_formation_medium_",
        "bcd",
        [4.5, 3.0],
        Stone::Grey,
    ),
    (
        "hill_cliffs_small",
        "rock_formation_small_",
        "abcd",
        [2.4, 1.8],
        Stone::Grey,
    ),
    ("iceberg", "iceberg_", "12345", [20.0, 15.0], Stone::Ice),
    (
        "v3_arid_rock_formations",
        "formation_large_arid_",
        "ab",
        [11.0, 8.0],
        Stone::Sand,
    ),
    (
        "v3_arid_rock_formations",
        "formation_medium_arid_",
        "abcd",
        [6.0, 4.5],
        Stone::Sand,
    ),
    (
        "v3_ice_sheets",
        "ice_sheet_large_",
        "123",
        [18.0, 14.0],
        Stone::Ice,
    ),
    (
        "v3_ice_sheets",
        "ice_sheet_med_",
        "12",
        [10.0, 8.0],
        Stone::Ice,
    ),
    (
        "v3_ice_sheets",
        "ice_sheet_small_",
        "1234",
        [5.0, 4.0],
        Stone::Ice,
    ),
    (
        "v3_rock_formations",
        "rock_formation_medium_",
        "abcde",
        [5.0, 3.8],
        Stone::Grey,
    ),
    (
        "v3_rock_formations_large",
        "rock_formation_",
        "abcdefghij",
        [10.0, 7.5],
        Stone::Grey,
    ),
    (
        "v3_rock_formations_river",
        "rock_formation_medium_",
        "abcde",
        [4.5, 3.4],
        Stone::Grey,
    ),
    (
        "v3_rock_formations_small",
        "rock_formation_small_",
        "abcd",
        [2.2, 1.7],
        Stone::Grey,
    ),
    ("v3_shore_ice", "shore_ice_", "abc", [7.0, 5.0], Stone::Ice),
];

pub fn find(prefabs: &[Prefab]) -> Vec<Rock> {
    let mut known = HashMap::new();
    for (folder, name, ends, size, stone) in KINDS {
        for end in ends.chars() {
            let path =
                format!("assets/bundled/prefabs/autospawn/decor/{folder}/{name}{end}.prefab");
            known.insert(
                prefab_id(&path),
                (*size, *stone, folder.starts_with("cliff")),
            );
        }
    }
    let rocks = prefabs.iter().filter_map(|prefab| {
        let ([long, wide], stone, cliff) = *known.get(&prefab.id)?;
        // Açı kuzeyden saat yönündedir; x ekseni o kadar döner.
        let (sin, cos) = prefab.turn[1].to_radians().sin_cos();
        // Bozuk ölçek koca bir leke çizmesin.
        let scale = |axis: usize| prefab.scale[axis].abs().clamp(0.1, 4.0);
        Some(Rock {
            at: [prefab.at[0], prefab.at[2]],
            long: long * scale(0),
            wide: wide * scale(2),
            way: [cos, sin],
            stone,
            base: prefab.at[1],
            cliff,
        })
    });
    let mut rocks: Vec<Rock> = rocks.collect();
    rocks.sort_by(|a, b| b.long.total_cmp(&a.long));
    rocks
}
