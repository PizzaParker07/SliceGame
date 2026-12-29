//! Gün saati ve boyuta göre ışık, gök ve sis renkleri.

use std::f32::consts::TAU;

use glam::Vec3;

/// Hangi dünyanın havası.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum World {
    #[default]
    Overworld,
    Nether,
    End,
}

/// Minecraft'ın gün sayacı (`/time query daytime`, 0 sabah 06.00) için gün saati.
pub fn hour_from_ticks(ticks: i64) -> f32 {
    (ticks + 6000).rem_euclid(24000) as f32 / 24000.0
}

/// Bütün renkler doğrusal ışık.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sky {
    /// Gölge düşüren ışığa (güneş ya da ay) doğru.
    pub light: Vec3,
    /// 0: gölge yok, gölge haritası çizilmez.
    pub shadow: f32,
    pub light_color: Vec3,
    /// Gökteki güneşin yönü; ufkun altında da olabilir.
    pub sun: Vec3,
    pub zenith: Vec3,
    pub horizon: Vec3,
    /// Gün doğumu ve batımında güneş yönündeki kızıllık.
    pub glow: Vec3,
    pub ambient: Vec3,
    /// Hiç ışık almayan yerin rengi.
    pub base: Vec3,
    pub stars: f32,
    pub clouds: f32,
    /// Sisin blok başına yoğunluğu.
    pub haze: f32,
    pub exposure: f32,
    /// Meşale ışığının gücü: gündüz göze az, gece çok görünür.
    pub lamp: f32,
    /// Gece gözü: karanlıkta renkler solar, maviye kayar.
    pub night: f32,
}

fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl Sky {
    /// `hour`: 0 gece yarısı, 0,25 gün doğumu, 0,5 öğle, 0,75 gün batımı.
    pub fn new(world: World, hour: f32) -> Self {
        match world {
            World::Overworld => Self::day(hour),
            World::Nether => Self {
                light: Vec3::Y,
                shadow: 0.0,
                light_color: Vec3::ZERO,
                sun: Vec3::NEG_Y,
                zenith: Vec3::new(0.075, 0.020, 0.018),
                horizon: Vec3::new(0.20, 0.060, 0.042),
                glow: Vec3::ZERO,
                ambient: Vec3::ZERO,
                base: Vec3::new(1.25, 0.92, 0.86),
                stars: 0.0,
                clouds: 0.0,
                haze: 0.0036,
                exposure: 1.15,
                lamp: 1.7,
                night: 0.0,
            },
            World::End => Self {
                light: Vec3::new(-0.42, 0.80, 0.43).normalize(),
                shadow: 0.85,
                light_color: Vec3::new(0.78, 0.66, 1.0) * 1.15,
                sun: Vec3::NEG_Y,
                zenith: Vec3::new(0.010, 0.006, 0.020),
                horizon: Vec3::new(0.062, 0.036, 0.098),
                glow: Vec3::ZERO,
                ambient: Vec3::new(0.10, 0.08, 0.15),
                base: Vec3::new(0.36, 0.31, 0.46),
                stars: 1.0,
                clouds: 0.0,
                haze: 0.0014,
                exposure: 1.1,
                lamp: 1.6,
                night: 0.0,
            },
        }
    }

    fn day(hour: f32) -> Self {
        let turn = (hour.rem_euclid(1.0) - 0.25) * TAU;
        // Güneş doğudan (+x) doğar, öğlen bile hafifçe güneydedir ki gölge olsun.
        let sun = Vec3::new(turn.cos(), turn.sin(), 0.42).normalize();
        let day = smooth(-0.10, 0.22, sun.y);
        let low = smooth(-0.22, 0.02, sun.y) * (1.0 - smooth(0.05, 0.42, sun.y));
        let night = 1.0 - day;

        let up = sun.y >= 0.0;
        // Ufukta ışık söner ki güneşten aya geçerken gölgeler zıplamasın.
        let shadow = smooth(0.0, 0.10, sun.y.abs());
        let light = if up {
            sun
        } else {
            Vec3::new(-sun.x, -sun.y, sun.z)
        };
        let warm = smooth(0.02, 0.42, sun.y);
        let light_color = if up {
            Vec3::new(3.6, 1.55, 0.58).lerp(Vec3::new(2.75, 2.42, 1.96), warm)
        } else {
            Vec3::new(0.26, 0.38, 0.70)
        };
        let mix = |night_color: Vec3, day_color: Vec3| night_color.lerp(day_color, day);
        Self {
            light,
            shadow,
            light_color: light_color * shadow,
            sun,
            zenith: mix(
                Vec3::new(0.0035, 0.0065, 0.020),
                Vec3::new(0.115, 0.285, 0.72),
            )
            .lerp(Vec3::new(0.10, 0.13, 0.33), low * 0.6),
            horizon: mix(Vec3::new(0.014, 0.024, 0.055), Vec3::new(0.60, 0.80, 1.02))
                .lerp(Vec3::new(0.62, 0.40, 0.38), low * 0.75),
            glow: Vec3::new(1.9, 0.62, 0.16) * low + Vec3::new(0.30, 0.26, 0.18) * day,
            ambient: mix(Vec3::new(0.075, 0.115, 0.23), Vec3::new(0.50, 0.66, 0.92))
                .lerp(Vec3::new(0.40, 0.36, 0.50), low * 0.6),
            base: Vec3::new(0.016, 0.017, 0.022),
            stars: smooth(0.35, 0.95, night),
            clouds: 0.35 + 0.65 * day,
            haze: 0.00105 + 0.0006 * low,
            exposure: 1.0 + 0.30 * night,
            lamp: 0.55 + 0.95 * night,
            night,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_day_turns_smoothly() {
        let mut last = Sky::new(World::Overworld, 0.0);
        for i in 1..=2000 {
            let now = Sky::new(World::Overworld, i as f32 / 2000.0);
            for (a, b) in [
                (last.light_color, now.light_color),
                (last.ambient, now.ambient),
                (last.horizon, now.horizon),
            ] {
                assert!((a - b).length() < 0.35, "{i}: {a} {b}");
            }
            assert!(now.light.y >= 0.0);
            last = now;
        }
    }

    #[test]
    fn ticks_become_hours() {
        assert_eq!(hour_from_ticks(0), 0.25);
        assert_eq!(hour_from_ticks(6000), 0.5);
        assert_eq!(hour_from_ticks(18000), 0.0);
        assert!(Sky::new(World::Overworld, 0.5).light.y > 0.9);
        assert!(Sky::new(World::Overworld, 0.0).stars > 0.99);
    }
}
