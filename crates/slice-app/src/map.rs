//! Haritadaki yerler ve üstünde yürüyen sahte oyuncular. Birim: blok.

use std::{collections::VecDeque, time::Instant};

use image::RgbaImage;
use slice_3d::Track;

use crate::art::hash;

pub type Spot = (f32, f32);

/// Örnek haritaların boyutu.
pub const SIZE: Spot = (300.0, 190.0);

pub fn distance(a: Spot, b: Spot) -> f32 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

pub struct Walker {
    pub at: Spot,
    pub trail: VecDeque<Spot>,
    home: Spot,
    goal: Spot,
    turn: i32,
    /// Son bakışta kıpırdıyordu; ekran yalnızca bunlar için çizilir.
    pub moving: bool,
    leaps: Option<(Instant, u32)>,
}

impl Walker {
    pub fn new(at: Spot) -> Self {
        Self {
            at,
            trail: VecDeque::new(),
            home: at,
            goal: at,
            turn: 0,
            moving: true,
            leaps: None,
        }
    }

    /// Evinin çevresinde dolaşır; `dry` olmayan yere girmez.
    pub fn step(&mut self, id: usize, dt: f32, dry: impl Fn(Spot) -> bool) {
        let left = distance(self.at, self.goal);
        if left < 0.4 {
            self.turn += 1;
            let spin = hash(id as i32, self.turn, 11) * std::f32::consts::TAU;
            let far = 4.0 + hash(id as i32, self.turn, 12) * 13.0;
            let goal = (
                self.home.0 + spin.cos() * far,
                self.home.1 + spin.sin() * far,
            );
            if dry(goal) {
                self.goal = goal;
            }
            return;
        }
        let pace = (1.6 * dt / left).min(1.0);
        let next = (
            self.at.0 + (self.goal.0 - self.at.0) * pace,
            self.at.1 + (self.goal.1 - self.at.1) * pace,
        );
        if !dry(next) {
            self.goal = self.at;
            return;
        }
        self.at = next;
        self.mark(next);
    }

    /// Gerçek oyuncu: yolun o anki yerine geçer, yüksekliği döner. Işınlanınca iz silinir.
    pub fn follow(&mut self, track: &Track, now: Instant) -> f32 {
        let moment = track.at(now);
        let next = (moment.at[0] as f32, moment.at[2] as f32);
        if self.leaps != Some(track.leaps()) {
            self.leaps = Some(track.leaps());
            self.trail.clear();
        }
        self.moving = !moment.still || next != self.at;
        self.at = next;
        self.mark(next);
        moment.at[1] as f32
    }

    fn mark(&mut self, next: Spot) {
        if self
            .trail
            .back()
            .is_none_or(|last| distance(*last, next) > 0.7)
        {
            self.trail.push_back(next);
            if self.trail.len() > 46 {
                self.trail.pop_front();
            }
        }
    }
}

/// Su ve boşluk: haritanın renginden okunur.
pub fn is_dry(map: &RgbaImage, at: Spot) -> bool {
    let scale = map.width() as f32 / SIZE.0;
    let (x, y) = ((at.0 * scale) as i64, (at.1 * scale) as i64);
    if x < 0 || y < 0 || x >= map.width() as i64 || y >= map.height() as i64 {
        return false;
    }
    let [r, g, b, _] = map.get_pixel(x as u32, y as u32).0.map(i32::from);
    let water = b > r + 50 && b > g + 30;
    let empty = r + g + b < 70;
    let lava = r > 190 && g > 60 && b < 60;
    !(water || empty || lava)
}

/// Blok sınırları: `[x0, z0, x1, z1]`.
pub type Room = [f32; 4];
pub const SAMPLE: Room = [0.0, 0.0, SIZE.0, SIZE.1];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub center: Spot,
    /// Bir bloğun ekrandaki kenarı, piksel.
    pub scale: f32,
    pub room: Room,
    /// Gerçek dünyada kenarın dışı da görülebilir; örnek harita pencereyi hep doldurur.
    pub loose: bool,
    /// En yakın bakışta bir bloğun kenarı, piksel. Bundan yakını yalnızca bulanık olurdu.
    pub near: f32,
}

impl View {
    /// Pencereyi dolduracak kadar yakınlaşmış kopyası.
    pub fn filling(mut self, area: Spot) -> Self {
        self.fit(area);
        self
    }

    pub fn place(&self, at: Spot, area: Spot) -> Spot {
        (
            (at.0 - self.center.0) * self.scale + area.0 * 0.5,
            (at.1 - self.center.1) * self.scale + area.1 * 0.5,
        )
    }

    pub fn spot(&self, px: Spot, area: Spot) -> Spot {
        (
            (px.0 - area.0 * 0.5) / self.scale + self.center.0,
            (px.1 - area.1 * 0.5) / self.scale + self.center.1,
        )
    }

    /// Harita pencereden kaçmasın.
    pub fn fit(&mut self, area: Spot) {
        let [x0, z0, x1, z1] = self.room;
        let (wide, tall) = ((x1 - x0).max(1.0), (z1 - z0).max(1.0));
        if self.loose {
            let least = (area.0 / wide).min(area.1 / tall) * 0.7;
            self.scale = self.scale.clamp(least.clamp(0.02, 4.0), self.near);
            self.center.0 = self.center.0.clamp(x0, x0 + wide);
            self.center.1 = self.center.1.clamp(z0, z0 + tall);
            return;
        }
        self.scale = self
            .scale
            .clamp((area.0 / wide).max(area.1 / tall), self.near);
        let half = (area.0 * 0.5 / self.scale, area.1 * 0.5 / self.scale);
        self.center.0 = self
            .center
            .0
            .clamp(x0 + half.0, (x1 - half.0).max(x0 + half.0));
        self.center.1 = self
            .center
            .1
            .clamp(z0 + half.1, (z1 - half.1).max(z0 + half.1));
    }

    pub fn pan(&mut self, dx: f32, dy: f32, area: Spot) {
        self.center = (
            self.center.0 - dx / self.scale,
            self.center.1 - dy / self.scale,
        );
        self.fit(area);
    }

    /// `px` altındaki blok yerinde kalacak şekilde yakınlaşır.
    pub fn zoom(&mut self, amount: f32, px: Spot, area: Spot) {
        let before = self.spot(px, area);
        self.scale *= amount.exp();
        self.fit(area);
        let after = self.spot(px, area);
        self.center = (
            self.center.0 + before.0 - after.0,
            self.center.1 + before.1 - after.1,
        );
        self.fit(area);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Spot = (1440.0, 900.0);

    #[test]
    fn zoom_keeps_the_block_under_the_cursor() {
        let mut view = View {
            center: (150.0, 95.0),
            scale: 9.6,
            room: SAMPLE,
            loose: false,
            near: 40.0,
        };
        let before = view.spot((900.0, 300.0), AREA);
        view.zoom(0.4, (900.0, 300.0), AREA);
        assert!(distance(before, view.spot((900.0, 300.0), AREA)) < 0.01);
    }

    #[test]
    fn the_map_always_covers_the_window() {
        let mut view = View {
            center: (0.0, 0.0),
            scale: 0.1,
            room: SAMPLE,
            loose: false,
            near: 40.0,
        };
        view.fit(AREA);
        view.pan(5000.0, -9000.0, AREA);
        let (a, b) = (view.place((0.0, 0.0), AREA), view.place(SIZE, AREA));
        assert!(a.0 <= 0.01 && a.1 <= 0.01 && b.0 >= AREA.0 - 0.01 && b.1 >= AREA.1 - 0.01);
    }

    #[test]
    fn faces_follow_the_same_path_as_bodies() {
        use std::time::Duration;
        let start = Instant::now();
        let mut track = Track::new([0.0, 64.0, 5.0], None, start);
        let mut walker = Walker::new((0.0, 5.0));
        let mut now = start;
        for i in 1..=20 {
            now += Duration::from_millis(100);
            track.go([f64::from(i) * 0.5, 64.0, 5.0], None, now);
            let later = now + Duration::from_millis(40);
            assert_eq!(walker.follow(&track, later), 64.0);
            assert_eq!(walker.at.0, track.at(later).at[0] as f32);
        }
        assert!(walker.moving && walker.trail.len() > 5);
        now += Duration::from_secs(3);
        walker.follow(&track, now);
        walker.follow(&track, now);
        assert_eq!((walker.at, walker.moving), ((10.0, 5.0), false));
        track.go([900.0, 64.0, 5.0], None, now);
        walker.follow(&track, now);
        assert_eq!((walker.at, walker.trail.len()), ((900.0, 5.0), 1));
        assert!(walker.moving, "yeni yeri bir kez çizilsin");
    }

    #[test]
    fn walkers_stay_out_of_the_water() {
        let bytes = include_bytes!("../assets/maps/dunya.png");
        let map = image::load_from_memory(bytes).unwrap().into_rgba8();
        let mut walker = Walker::new((128.0, 88.0));
        for _ in 0..5000 {
            walker.step(1, 0.1, |at| is_dry(&map, at));
            assert!(is_dry(&map, walker.at));
        }
        assert!(walker.trail.len() > 10);
    }
}
