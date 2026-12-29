//! 2D haritanın verisi: görüntü, yerler ve üstünde yürüyen sahte oyuncular.
//!
//! Konumlar 0..1 arasıdır; (0, 0) haritanın sol üst köşesi.

use std::{collections::VecDeque, sync::Arc};

use gpui::RenderImage;

pub type Spot = (f32, f32);

/// Haritanın bir kenarındaki kare sayısı.
pub const CELLS: usize = 26;

pub fn picture(bytes: &[u8]) -> Arc<RenderImage> {
    let mut pixels = image::load_from_memory(bytes)
        .expect("gömülü görsel geçerli")
        .into_rgba8();
    // GPUI mavi önce bekliyor.
    for p in pixels.pixels_mut() {
        p.0.swap(0, 2);
    }
    Arc::new(RenderImage::new([image::Frame::new(pixels)]))
}

/// Oyundaki gibi kare adı: soldan sağa harf, yukarıdan aşağı sayı.
pub fn grid_name(at: Spot) -> String {
    let cell = |v: f32| ((v * CELLS as f32) as usize).min(CELLS - 1);
    format!("{}{}", (b'A' + cell(at.0) as u8) as char, cell(at.1))
}

pub fn distance(a: Spot, b: Spot) -> f32 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

/// Küçük, tekrarlanabilir rastgele sayı üreteci.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    pub fn unit(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }
    pub fn range(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.unit()
    }
    pub fn below(&mut self, n: usize) -> usize {
        ((self.unit() * n as f32) as usize).min(n - 1)
    }
}

pub struct Walker {
    pub at: Spot,
    /// Geçtiği yerler, eskiden yeniye.
    pub trail: VecDeque<Spot>,
    heading: f32,
    speed: f32,
    goal: Spot,
}

pub struct World {
    pub monuments: Vec<(&'static str, Spot)>,
    pub bases: Vec<Spot>,
    pub players: Vec<Walker>,
    pub sleepers: Vec<Spot>,
    walkable: image::GrayImage,
    rng: Rng,
    time: f32,
}

impl World {
    pub fn new(players: usize, sleepers: usize) -> Self {
        let walkable = image::load_from_memory(include_bytes!("../assets/map/yurunur.png"))
            .expect("gömülü görsel geçerli")
            .into_luma8();
        let (mut monuments, mut bases) = (Vec::new(), Vec::new());
        for line in include_str!("../assets/map/yerler.txt").lines() {
            let mut part = line.split(';');
            let kind = part.next();
            let mut number = || {
                part.next()
                    .and_then(|v| v.parse().ok())
                    .expect("yerler.txt sayısı")
            };
            let at = (number(), number());
            match kind {
                Some("anit") => monuments.push((part.next().expect("anıt adı"), at)),
                _ => bases.push(at),
            }
        }
        let mut world = Self {
            monuments,
            bases,
            players: Vec::new(),
            sleepers: Vec::new(),
            walkable,
            rng: Rng::new(41),
            time: 0.0,
        };
        for i in 0..players {
            // Üçte biri kendi üssünün çevresinde takılır.
            let at = if i % 3 == 1 {
                let base = world.bases[world.rng.below(world.bases.len())];
                if world.dry(base) { base } else { world.land() }
            } else {
                world.land()
            };
            let walker = Walker {
                at,
                trail: VecDeque::new(),
                heading: world.rng.range(0.0, std::f32::consts::TAU),
                speed: world.rng.range(0.0009, 0.0016),
                goal: at,
            };
            world.players.push(walker);
        }
        for _ in 0..sleepers {
            let base = world.bases[world.rng.below(world.bases.len())];
            world.sleepers.push(base);
        }
        // İzler açılışta boş görünmesin.
        for _ in 0..900 {
            world.step(0.12);
        }
        world
    }

    fn dry(&self, at: Spot) -> bool {
        let side = self.walkable.width() as f32;
        if !(0.0..1.0).contains(&at.0) || !(0.0..1.0).contains(&at.1) {
            return false;
        }
        self.walkable
            .get_pixel((at.0 * side) as u32, (at.1 * side) as u32)
            .0[0]
            > 0
    }

    fn land(&mut self) -> Spot {
        loop {
            let at = (self.rng.range(0.1, 0.9), self.rng.range(0.2, 0.85));
            if self.dry(at) {
                return at;
            }
        }
    }

    pub fn at_base(&self, at: Spot) -> bool {
        self.bases.iter().any(|b| distance(*b, at) < 0.012)
    }

    /// Haritada dolaşan helikopter ve kargo gemisi.
    pub fn events(&self) -> [(&'static str, &'static str, Spot); 2] {
        let heli = self.time * 0.05;
        let ship = self.time * 0.006 + 0.9;
        [
            (
                "airplane-tilt",
                "Helikopter",
                (0.52 + heli.cos() * 0.17, 0.50 + heli.sin() * 0.14),
            ),
            (
                "boat",
                "Kargo gemisi",
                (0.5 + ship.cos() * 0.475, 0.5 + ship.sin() * 0.475),
            ),
        ]
    }

    pub fn step(&mut self, dt: f32) {
        self.time += dt;
        for i in 0..self.players.len() {
            let (at, goal, heading, speed) = {
                let p = &self.players[i];
                (p.at, p.goal, p.heading, p.speed)
            };
            // Hedefe yumuşakça döner, iz kıvrımlı olur.
            let want = (goal.1 - at.1).atan2(goal.0 - at.0);
            let mut turn = (want - heading) % std::f32::consts::TAU;
            if turn > std::f32::consts::PI {
                turn -= std::f32::consts::TAU;
            } else if turn < -std::f32::consts::PI {
                turn += std::f32::consts::TAU;
            }
            // Dümdüz yürüyen oyuncu olmaz.
            let sway = (self.time * 0.23 + i as f32 * 1.7).sin() * 0.30;
            let heading = heading + (turn.clamp(-0.45, 0.45) + sway) * dt;
            let next = (
                at.0 + heading.cos() * speed * dt,
                at.1 + heading.sin() * speed * dt,
            );
            let blocked = !self.dry(next);
            if blocked || distance(at, goal) < 0.006 {
                let reach = if i % 3 == 1 { 0.02 } else { 0.05 };
                let goal = (
                    at.0 + self.rng.range(-reach, reach),
                    at.1 + self.rng.range(-reach, reach),
                );
                if self.dry(goal) {
                    self.players[i].goal = goal;
                }
            }
            let p = &mut self.players[i];
            if blocked {
                p.heading += 2.4;
                continue;
            }
            p.heading = heading;
            p.at = next;
            if p.trail
                .back()
                .is_none_or(|last| distance(*last, next) > 0.0016)
            {
                p.trail.push_back(next);
                if p.trail.len() > 64 {
                    p.trail.pop_front();
                }
            }
        }
    }
}

/// Haritanın ekrandaki hâli.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    /// Ekranın ortasına gelen nokta.
    pub center: Spot,
    /// Bütün haritanın ekrandaki kenarı, piksel.
    pub side: f32,
}

impl View {
    pub const MIN: f32 = 620.0;
    pub const MAX: f32 = 13_000.0;

    /// Noktanın, `size` boyutlu alanın sol üstüne göre pikseli.
    pub fn place(&self, at: Spot, size: (f32, f32)) -> (f32, f32) {
        (
            (at.0 - self.center.0) * self.side + size.0 * 0.5,
            (at.1 - self.center.1) * self.side + size.1 * 0.5,
        )
    }

    pub fn spot(&self, px: (f32, f32), size: (f32, f32)) -> Spot {
        (
            (px.0 - size.0 * 0.5) / self.side + self.center.0,
            (px.1 - size.1 * 0.5) / self.side + self.center.1,
        )
    }

    pub fn pan(&mut self, dx: f32, dy: f32) {
        self.center.0 = (self.center.0 - dx / self.side).clamp(0.0, 1.0);
        self.center.1 = (self.center.1 - dy / self.side).clamp(0.0, 1.0);
    }

    /// `px` altındaki nokta yerinde kalacak şekilde yakınlaşır.
    pub fn zoom_at(&mut self, amount: f32, px: (f32, f32), size: (f32, f32)) {
        let before = self.spot(px, size);
        self.side = (self.side * amount.exp()).clamp(Self::MIN, Self::MAX);
        let after = self.spot(px, size);
        self.center.0 = (self.center.0 + before.0 - after.0).clamp(0.0, 1.0);
        self.center.1 = (self.center.1 + before.1 - after.1).clamp(0.0, 1.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placing_and_reading_a_spot_agree() {
        let view = View {
            center: (0.4, 0.6),
            side: 3000.0,
        };
        let size = (1200.0, 800.0);
        let back = view.spot(view.place((0.31, 0.72), size), size);
        assert!(distance(back, (0.31, 0.72)) < 1e-5);
    }

    #[test]
    fn zoom_keeps_the_spot_under_the_cursor() {
        let mut view = View {
            center: (0.5, 0.5),
            side: 3000.0,
        };
        let (px, size) = ((900.0, 200.0), (1200.0, 800.0));
        let before = view.spot(px, size);
        view.zoom_at(0.5, px, size);
        assert!(distance(before, view.spot(px, size)) < 1e-4);
        view.zoom_at(50.0, px, size);
        assert_eq!(view.side, View::MAX);
    }

    #[test]
    fn grid_names_match_the_corners() {
        assert_eq!(grid_name((0.0, 0.0)), "A0");
        assert_eq!(grid_name((1.0, 1.0)), "Z25");
    }

    #[test]
    fn players_stay_on_land_and_leave_trails() {
        let mut world = World::new(12, 3);
        for _ in 0..2000 {
            world.step(0.1);
        }
        assert!(world.players.iter().all(|p| world.dry(p.at)));
        assert!(world.players.iter().all(|p| p.trail.len() > 8));
        assert_eq!(world.monuments.len(), 15);
        assert!(world.bases.len() > 40);
    }
}
