//! Tohum ve sürümden dünya: biyom, yaklaşık yüzey ve yapıların yeri.
//!
//! Oyun sunucusuna dokunmaz; yalnız kural dosyalarını okur (bkz. `docs/tohum.md`).

mod climate;
mod graph;
mod modern;
mod noise;
mod places;
mod random;
mod rules;

use std::sync::atomic::AtomicBool;

pub use random::parse_seed;
pub use rules::{Error, Result, Rules};
pub use slice_proto::World as Dimension;

use modern::Modern;
use places::{Land, Places};
use slice_proto::Place;

/// Yayın sürümü. `1.21` ile `1.21.0` aynıdır.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(pub u16, pub u16, pub u16);

impl Version {
    /// `26.4-snapshot-3` ve `1.20.1-rc1` gibi adların baştaki sayılarına bakar.
    pub fn parse(text: &str) -> Option<Self> {
        let end = text.find(|c: char| !c.is_ascii_digit() && c != '.');
        let mut parts = text[..end.unwrap_or(text.len())].split('.');
        let mut next = || parts.next().filter(|p| !p.is_empty()).map(str::parse);
        let (major, minor) = (next()?.ok()?, next()?.ok()?);
        let patch = next().and_then(|p| p.ok()).unwrap_or(0);
        Some(Self(major, minor, patch))
    }
}

/// Dünya türü (`server.properties` içindeki `level-type`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Preset {
    #[default]
    Normal,
    LargeBiomes,
    Amplified,
}

/// Haritanın bir noktası.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sample {
    /// [`World::biomes`] içindeki yeri.
    pub biome: u16,
    /// En üstteki katı bloğun yaklaşık yüksekliği. End'in boşluğunda [`Sample::NO_GROUND`],
    /// Nether'da ise hep lav denizinin yüksekliğidir.
    pub height: i16,
    /// Üstü deniz ya da ırmak suyuyla mı kaplı?
    pub water: bool,
}

impl Sample {
    pub const NO_GROUND: i16 = i16::MIN;
}

/// Tek boyutun hesaplayıcısı. İş parçacıkları aynı anda kullanabilir.
pub struct World {
    land: Modern,
    places: Places,
}

impl World {
    /// `rules`, 1.18 ve sonrasında gereklidir.
    pub fn new(
        version: &str,
        seed: i64,
        dimension: Dimension,
        preset: Preset,
        rules: Option<&Rules>,
    ) -> Result<Self> {
        let parsed = Version::parse(version)
            .ok_or_else(|| Error::new(format!("{version}: sürüm anlaşılmadı")))?;
        if parsed < Version(1, 18, 0) {
            return Err(Error::new(format!(
                "{version}: bu sürüm henüz hesaplanmıyor"
            )));
        }
        let rules = rules.ok_or_else(|| Error::new("kural dosyaları gerekli"))?;
        let land = Modern::new(parsed, seed, dimension, preset, rules)?;
        let places = Places::new(rules, seed, land.biomes(), parsed >= Version(1, 19, 3));
        Ok(Self { land, places })
    }

    /// Bu boyutta çıkabilecek biyomların adları.
    pub fn biomes(&self) -> &[String] {
        self.land.biomes()
    }

    /// Bloğun içinde olduğu dört blokluk hücrenin biyomu; dünya dosyasında yazan değerdir.
    pub fn biome(&self, x: i32, y: i32, z: i32) -> &str {
        &self.land.biomes()[usize::from(self.land.biome(x, y, z))]
    }

    /// `(x0, z0)`dan başlayan `n`×`n` örnek, `step` blok aralıkla ve satır satır (önce x artar).
    /// `stop` yakılırsa yarıda bırakır ve `None` döner.
    pub fn surface(
        &self,
        x0: i32,
        z0: i32,
        step: i32,
        n: usize,
        stop: &AtomicBool,
    ) -> Option<Vec<Sample>> {
        self.land.surface([x0, z0], step.max(1), n, stop)
    }
}

impl World {
    /// `[x0, z0, x1, z1)` bloklarındaki yapılar. `dense`, maden ocağı ve gömülü hazine gibi çok
    /// sık çıkanları da ister. `stop` yakılırsa `None` döner. Kalelerin yeri ilk çağrıda bir kez
    /// hesaplanır.
    pub fn places(&self, area: [i32; 4], dense: bool, stop: &AtomicBool) -> Option<Vec<Place>> {
        self.places.find(&self.land, area, dense, stop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_ordered() {
        assert_eq!(Version::parse("1.21"), Some(Version(1, 21, 0)));
        assert_eq!(Version::parse("26.4-snapshot-3"), Some(Version(26, 4, 0)));
        assert_eq!(Version::parse("1.20.1-rc1"), Some(Version(1, 20, 1)));
        assert_eq!(Version::parse("b1.7.3"), None);
        assert!(Version(26, 1, 2) > Version(1, 21, 11));
    }
}
