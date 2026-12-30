//! Ağaçların yerleri. 2B karo ve 3B parça aynı listeyi okur.
//!
//! Oyunun ağaçları dosyada yoktur, sunucu açılınca dikilir: burada orman zeminine bizim
//! dağıttığımız ağaçlar vardır. Tek tek yerleri gerçek değildir, ormanın yeri gerçektir.

use crate::file::{biome, splat};
use crate::noise;
use crate::terrain::{BIOMES, FOREST, Ground, Terrain};

/// Ağaçların ortalama aralığı, metre.
const APART: f64 = 5.2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Species {
    Pine,
    Leafy,
    Birch,
    /// Yağmur ormanının geniş tepeli ağacı.
    Tall,
    Palm,
    Cactus,
    Bush,
}

#[derive(Clone, Copy)]
pub struct Tree {
    /// Doğu ve GÜNEY, metre.
    pub x: f64,
    pub z: f64,
    /// Tepesinin yarıçapı, metre.
    pub size: f32,
    pub species: Species,
    /// Çevresi de orman: uzaktan yalnızca üstü görünür.
    pub inner: bool,
    /// Üstündeki karın payı.
    pub snow: f32,
    pub cell: Ground,
    /// Ağaca özgü, tekrarlanabilir rastgelelik.
    place: (i32, i32),
}

impl Tree {
    pub fn chance(&self, salt: u32) -> f32 {
        noise::hash(self.place.0, self.place.1, salt)
    }
}

/// Köşesi `corner`, kenarı `long` metre olan karedeki ağaçlar; `over` metre taşanlarla birlikte.
pub fn trees(
    terrain: &Terrain,
    corner: [f64; 2],
    long: f64,
    over: f64,
) -> impl Iterator<Item = Tree> {
    let span = move |corner: f64| {
        let low = ((corner - over) / APART).floor() as i32;
        low..=((corner + long + over) / APART).ceil() as i32
    };
    let rows = span(corner[1]).flat_map(move |gz| span(corner[0]).map(move |gx| (gx, gz)));
    rows.filter_map(move |place| {
        let chance = |salt| noise::hash(place.0, place.1, salt);
        let spot = |g: i32, salt| (f64::from(g) + 0.1 + 0.8 * f64::from(chance(salt))) * APART;
        let (x, z) = (spot(place.0, 31), spot(place.1, 32));
        let near = |v: f64, corner: f64| v >= corner - over && v < corner + long + over;
        if !near(x, corner[0]) || !near(z, corner[1]) {
            return None;
        }
        let cell = terrain.cell(x, z);
        let wood = f32::from(cell[FOREST]) / 255.0;
        if wood < 0.12 || chance(33) > wood * 1.25 {
            return None;
        }
        let size = 1.7 + 2.3 * chance(34) * chance(38).max(0.4);
        let ways = [(-9.0, 0.0), (9.0, 0.0), (0.0, -9.0), (0.0, 9.0)];
        let deep = |(dx, dz)| terrain.cell(x + dx, z + dz)[FOREST] > 90;
        Some(Tree {
            x,
            z,
            size,
            species: species(&cell, size, chance(39)),
            inner: ways.into_iter().all(deep),
            snow: f32::from(cell[splat::SNOW]) / 255.0,
            cell,
            place,
        })
    })
}

/// O biyomda ne yetişir. `chance` 0..1.
fn species(cell: &Ground, size: f32, chance: f32) -> Species {
    // Biyomların payına göre biri seçilir: sınırda türler karışır.
    // Küpü: çamın yanında palmiye ancak tam sınırda biter.
    let shares: Vec<f32> = cell[BIOMES..BIOMES + 5]
        .iter()
        .map(|s| f32::from(*s).powi(3))
        .collect();
    let sum: f32 = shares.iter().sum();
    let mut left = (chance * 7.0).fract() * sum.max(1.0);
    let mut climate = biome::TEMPERATE;
    for (i, share) in shares.iter().enumerate() {
        left -= share;
        if left < 0.0 {
            climate = i;
            break;
        }
    }
    let small = size < 2.05;
    match climate {
        biome::ARID => match chance {
            _ if small => Species::Bush,
            c if c < 0.62 => Species::Palm,
            c if c < 0.80 => Species::Cactus,
            _ => Species::Bush,
        },
        biome::ARCTIC => Species::Pine,
        biome::TUNDRA => match chance {
            c if c < 0.72 => Species::Pine,
            _ => Species::Birch,
        },
        biome::JUNGLE => match chance {
            _ if small => Species::Bush,
            c if c < 0.18 => Species::Palm,
            _ => Species::Tall,
        },
        _ => match chance {
            _ if small => Species::Bush,
            c if c < 0.22 => Species::Pine,
            c if c < 0.48 => Species::Birch,
            _ => Species::Leafy,
        },
    }
}
