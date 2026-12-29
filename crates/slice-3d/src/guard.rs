//! Kamera yerin içine girmesin: engelin üstüne kalkar, mağarada önüne gelir, uçarken duvara
//! yaslanıp kayar. Yer altına ancak açık bir ağızdan uçarak ya da oyuncuyu izleyerek inilir.

use glam::DVec3;

use crate::{
    camera::{Mover, Pose},
    scene::Loaded,
};

/// Kameranın bloklara en az uzaklığı.
const SKIN: f64 = 0.45;
/// Dönülen noktanın hemen yanındaki engeller (ağaç, duvar) bakışı kaldırmaz.
const NEAR_PART: f64 = 0.35;

#[derive(Debug, Default)]
pub struct Guard {
    /// Bakışa eklenen açı ve uzaklığın kısalma oranı, yumuşatılmış.
    tilt: f64,
    pull: f64,
    /// Dönülen nokta zemine çıkıyor; varana kadar sürer, yarıda kalmaz.
    rising: bool,
    /// Uçarak yer altına inildi.
    cave: bool,
    /// Uçarken önceki adımda göz neredeydi ve altındaki sütun biliniyor muydu.
    last: Option<(DVec3, bool)>,
}

/// Bir adımın sonucu.
pub struct Safe {
    pub pose: Pose,
    pub lift: f64,
    /// Kameranın zeminden yüksekliği.
    pub clearance: f64,
    pub busy: bool,
}

impl Guard {
    /// Kamera başka yere atladı.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// `open`: kesit açık, yer altı zaten görünüyor.
    pub fn step(&mut self, mover: &mut Mover, loaded: &Loaded, open: bool, dt: f64) -> Safe {
        if mover.flying() && !mover.gliding() {
            self.fly(mover, loaded)
        } else {
            self.last = None;
            self.orbit(mover, loaded, open, dt)
        }
    }

    fn fly(&mut self, mover: &mut Mover, loaded: &Loaded) -> Safe {
        (self.tilt, self.pull) = (0.0, 0.0);
        let mut eye = mover.now.pivot;
        if let Some((from, _)) = self.last {
            eye = slide(loaded, from, eye);
        }
        let top = loaded.top(eye.x, eye.z).map(f64::from);
        if let Some(top) = top {
            let known = self.last.is_some_and(|(_, known)| known);
            if eye.y >= top {
                self.cave = false;
            } else if known && !loaded.solid(eye) {
                self.cave = true;
            } else if !self.cave || loaded.solid(eye) {
                // Parça kameranın üstüne geldi.
                eye.y = top + 1.8;
            }
        }
        if eye != mover.now.pivot {
            mover.hold(eye);
        }
        self.last = Some((eye, top.is_some()));
        Safe {
            pose: mover.now,
            lift: 0.0,
            clearance: top.map_or(60.0, |top| (eye.y - top).abs()),
            busy: false,
        }
    }

    fn orbit(&mut self, mover: &mut Mover, loaded: &Loaded, open: bool, dt: f64) -> Safe {
        let mut busy = false;
        let pivot = mover.now.pivot;
        let floor = loaded.floor(pivot.x, pivot.z).map(f64::from);
        let below = floor.is_some_and(|floor| pivot.y < floor - 1.5);
        self.cave &= below;
        let inside = below && (self.cave || mover.following());
        self.rising = (self.rising || below) && !inside && !open;
        if let (Some(floor), true) = (floor, self.rising) {
            let gap = floor + 0.5 - pivot.y;
            let last = gap < 0.02;
            self.rising = !last;
            mover.raise(gap.max(0.0) * if last { 1.0 } else { 1.0 - (-9.0 * dt).exp() });
            busy = true;
        }

        let pose = mover.now;
        let (mut tilt, mut pull) = (0.0, 0.0);
        if open {
        } else if inside {
            let away = pose.distance.max(0.01);
            // Noktanın kendisi bloğa değiyor olabilir; oyuncunun başı hizasından bakılır.
            let head = pose.pivot + DVec3::Y * 0.6;
            let hit = loaded.cast(head, -pose.forward(), away + SKIN, false, None);
            pull = hit.map_or(0.0, |h| {
                1.0 - ((h.distance - SKIN).max(0.3) / away).min(1.0)
            });
        } else {
            tilt = (clear_pitch(&pose, loaded) - pose.pitch).max(0.0);
        }
        for (now, want) in [(&mut self.tilt, tilt), (&mut self.pull, pull)] {
            let gap = want - *now;
            if gap.abs() < 1e-3 {
                *now = want;
                continue;
            }
            // Engelden hızlı kaçar, geri dönüşte acele etmez.
            let rate = if gap > 0.0 { 14.0 } else { 4.0 };
            *now += gap * (1.0 - (-rate * dt).exp());
            busy = true;
        }

        let mut safe = pose;
        safe.pitch = (pose.pitch + self.tilt).min(std::f64::consts::FRAC_PI_2);
        safe.distance = pose.distance * (1.0 - self.pull);
        let eye = safe.eye();
        let top = loaded.top(eye.x, eye.z).map(f64::from);
        // Yumuşatma yetişemese de göz hiçbir karede yerin altında kalmaz.
        let lift = match top {
            Some(top) if !open && !inside => (top + 1.0 - eye.y).max(0.0),
            _ => 0.0,
        };
        Safe {
            pose: safe,
            lift,
            clearance: top.map_or(60.0, |top| (eye.y - top).abs()),
            busy,
        }
    }
}

/// Noktadan kameraya giden çizginin araziyi aştığı en yatık bakış.
fn clear_pitch(pose: &Pose, loaded: &Loaded) -> f64 {
    let back = -pose.forward();
    let flat = DVec3::new(back.x, 0.0, back.z).length() * pose.distance;
    if flat < 0.5 {
        return pose.pitch;
    }
    let way = DVec3::new(back.x, 0.0, back.z).normalize();
    let side = pose.right();
    // Kameranın biraz arkası da sayılır; geri çekilirken tepe önceden görülsün.
    let (from, to) = (flat * NEAR_PART, flat + 3.0);
    let steps = ((to - from) / 1.5).ceil().clamp(2.0, 200.0);
    let mut steepest = pose.pitch;
    for i in 0..=steps as i32 {
        let far = from + (to - from) * f64::from(i) / steps;
        for aside in [-1.0, 0.0, 1.0] {
            let at = pose.pivot + way * far + side * aside;
            if let Some(top) = loaded.top(at.x, at.z) {
                let need = (f64::from(top) + 1.8 - pose.pivot.y).atan2(far);
                steepest = steepest.max(need);
            }
        }
    }
    steepest
}

/// `from`dan `to`ya giderken bloklara çarpınca o eksende durur, ötekilerde kayar.
fn slide(loaded: &Loaded, from: DVec3, to: DVec3) -> DVec3 {
    let mut at = from;
    for axis in [1, 0, 2] {
        let step = to[axis] - at[axis];
        if step == 0.0 {
            continue;
        }
        let mut way = DVec3::ZERO;
        way[axis] = step.signum();
        let hit = loaded.cast(at, way, step.abs() + SKIN, false, None);
        let free = hit.map_or(step.abs(), |h| (h.distance - SKIN).clamp(0.0, step.abs()));
        at[axis] += way[axis] * free;
    }
    at
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use glam::DVec2;
    use slice_proto::solid::{Piece, SIDE, UNIT, Vertex};

    use super::*;
    use crate::{camera::Steer, scene::Prepared};

    /// Yüksekliği sütuna göre değişen, yüzeyi örülmüş 5×5 parçalık arazi.
    fn land(height: impl Fn(i32, i32) -> i32) -> Loaded {
        let mut loaded = Loaded::default();
        for px in -2..=2 {
            for pz in -2..=2 {
                let mut piece = Piece::default();
                let mut face = |at: [[i32; 3]; 4], face: u8| {
                    piece.solid.extend(at.map(|p| Vertex {
                        at: p.map(|n| n as i16 * UNIT),
                        face,
                        light: 0xF0,
                        ..Default::default()
                    }));
                };
                for x in 0..SIDE {
                    for z in 0..SIDE {
                        let (wx, wz) = (px * SIDE + x, pz * SIDE + z);
                        let h = height(wx, wz);
                        face(
                            [[x, h, z], [x, h, z + 1], [x + 1, h, z + 1], [x + 1, h, z]],
                            3,
                        );
                        for (dx, dz, dir) in [(-1, 0, 0), (1, 0, 1), (0, -1, 4), (0, 1, 5)] {
                            let low = height(wx + dx, wz + dz);
                            if low < h {
                                let (a, b) = (x + i32::from(dx > 0), z + i32::from(dz > 0));
                                let (c, d) = (a + i32::from(dx == 0), b + i32::from(dz == 0));
                                face([[a, low, b], [a, h, b], [c, h, d], [c, low, d]], dir);
                            }
                        }
                    }
                }
                let cells = Arc::new(Prepared::new(&piece).cells);
                loaded.near.insert((px, pz), Some(cells));
            }
        }
        loaded
    }

    /// Güneyde (+z) dik bir tepe.
    fn hill(_: i32, z: i32) -> i32 {
        64 + (z - 6).clamp(0, 40)
    }

    fn run(mover: &mut Mover, guard: &mut Guard, land: &Loaded, steps: usize) -> DVec3 {
        let mut clearance = 50.0;
        let mut eye = DVec3::ZERO;
        for _ in 0..steps {
            mover.step(1.0 / 60.0, clearance);
            let safe = guard.step(mover, land, false, 1.0 / 60.0);
            clearance = safe.clearance;
            eye = safe.pose.eye() + DVec3::Y * safe.lift;
            if let Some(top) = land.top(eye.x, eye.z) {
                assert!(
                    eye.y >= f64::from(top) + 0.4,
                    "göz yerin altında: {eye} {top}"
                );
            }
        }
        eye
    }

    fn low_look() -> Mover {
        let mut mover = Mover::default();
        mover.jump(Pose {
            pivot: DVec3::new(0.0, 65.0, 0.0),
            yaw: 0.0,
            pitch: 0.06,
            distance: 8.0,
            ..Pose::default()
        });
        mover
    }

    #[test]
    fn zooming_out_from_the_horizon_rises_over_the_hill() {
        let land = land(hill);
        let (mut mover, mut guard) = (low_look(), Guard::default());
        for _ in 0..20 {
            mover.zoom(
                0.15_f64.copysign(-1.0),
                Some(DVec3::new(0.0, 64.0, -30.0)),
                30.0,
            );
            run(&mut mover, &mut guard, &land, 6);
        }
        let eye = run(&mut mover, &mut guard, &land, 120);
        assert!(eye.y > 104.0, "{eye}");
        // Nokta yerinde kaldı ve hâlâ görünüyor.
        assert!((mover.now.pivot.z).abs() < 1.0);
        let to = mover.now.pivot - eye;
        let hit = land.cast(eye, to.normalize(), to.length() - 2.0, false, None);
        assert!(hit.is_none(), "{hit:?}");
    }

    #[test]
    fn orbiting_and_panning_stay_above_ground() {
        let land = land(hill);
        let (mut mover, mut guard) = (low_look(), Guard::default());
        mover.zoom(-1.6, None, 30.0);
        for _ in 0..60 {
            mover.look(DVec2::new(25.0, -20.0));
            run(&mut mover, &mut guard, &land, 3);
        }
        // Tepeye doğru sürükleyince dönülen nokta da tepeye çıkar.
        for _ in 0..40 {
            mover.pan(DVec2::new(0.0, -8.0), 800.0, mover.now.distance);
            mover.look(DVec2::new(0.0, -10.0));
            run(&mut mover, &mut guard, &land, 4);
        }
        run(&mut mover, &mut guard, &land, 120);
        let pivot = mover.now.pivot;
        let floor = land.floor(pivot.x, pivot.z).unwrap();
        assert!(pivot.y >= f64::from(floor) - 1.6, "{pivot} {floor}");
    }

    #[test]
    fn a_sunken_point_rises_to_the_same_spot_at_any_frame_rate() {
        let land = land(|_, _| 64);
        let rest = |hz: f64| {
            let (mut mover, mut guard) = (low_look(), Guard::default());
            mover.jump(Pose {
                pivot: DVec3::new(0.0, 50.0, 0.0),
                ..Pose::default()
            });
            for _ in 0..(hz * 3.0) as i32 {
                mover.step(1.0 / hz, 50.0);
                guard.step(&mut mover, &land, false, 1.0 / hz);
            }
            mover.now.pivot.y
        };
        assert!((rest(10.0) - 64.5).abs() < 1e-6 && (rest(144.0) - 64.5).abs() < 1e-6);
    }

    #[test]
    fn flying_into_a_wall_slides_instead_of_entering() {
        let land = land(|_, z| if z < -10 { 90 } else { 64 });
        let (mut mover, mut guard) = (low_look(), Guard::default());
        mover.fly();
        mover.steer(Steer {
            forward: 1.0,
            right: 0.3,
            ..Default::default()
        });
        let eye = run(&mut mover, &mut guard, &land, 240);
        assert!(eye.z > -10.0 && eye.z < -9.0, "duvarda durmalı: {eye}");
        assert!(eye.x > 5.0, "duvar boyunca kaymalı: {eye}");
    }

    #[test]
    fn following_a_player_below_ground_stays_in_the_tunnel() {
        // Tünelin yalnızca arka duvarı örülü: oyuncunun 6 blok güneyinde.
        let mut land = land(|_, _| 80);
        let wall = [[0, 40, 6], [32, 40, 6], [32, 60, 6], [0, 60, 6]];
        let piece = Piece {
            solid: [[[0, 80, 0], [0, 80, 32], [32, 80, 32], [32, 80, 0]], wall]
                .iter()
                .zip([3, 4])
                .flat_map(|(at, face)| {
                    at.map(|p| Vertex {
                        at: p.map(|n: i16| n * UNIT),
                        face,
                        ..Default::default()
                    })
                })
                .collect(),
            clear: Vec::new(),
        };
        let cells = Arc::new(Prepared::new(&piece).cells);
        land.near.insert((0, 0), Some(cells));
        let (mut mover, mut guard) = (low_look(), Guard::default());
        mover.follow(Some(DVec3::new(16.0, 50.0, 0.5)));
        let mut eye = DVec3::ZERO;
        for _ in 0..240 {
            mover.step(1.0 / 60.0, 5.0);
            eye = guard.step(&mut mover, &land, false, 1.0 / 60.0).pose.eye();
        }
        assert!(eye.z < 6.0 && eye.y < 60.0, "{eye}");
    }

    #[test]
    fn zooming_in_stops_short_of_the_ground() {
        let land = land(|_, _| 64);
        for flying in [false, true] {
            let (mut mover, mut guard) = (low_look(), Guard::default());
            mover.jump(Pose {
                pivot: DVec3::new(0.0, 64.0, 0.0),
                pitch: 0.8,
                distance: 60.0,
                ..Pose::default()
            });
            if flying {
                mover.fly();
            }
            let point = DVec3::new(9.0, 64.0, 4.0);
            for _ in 0..80 {
                mover.zoom(0.15, Some(point), 60.0);
                run(&mut mover, &mut guard, &land, 3);
            }
            let away = (run(&mut mover, &mut guard, &land, 60) - point).length();
            assert!((3.9..5.5).contains(&away), "{flying}: {away}");
        }
    }
}
