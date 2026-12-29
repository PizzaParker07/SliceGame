//! Kamera: uçma, bir noktanın çevresinde dönme, takip ve 2B haritayla arasındaki iniş.
//!
//! Tek bir duruş vardır: bir nokta (`pivot`), bakış açıları ve noktaya uzaklık. Uzaklık sıfırsa
//! kamera noktanın kendisindedir, yani uçar. Böylece kipler arasında görüntü hiç zıplamaz.

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use glam::{DVec2, DVec3, Mat4, Vec3, Vec4};

/// Olağan görüş açısı (dikey, radyan).
pub const FOV: f64 = 0.96;
/// Haritadan ayrılırken: neredeyse düz (perspektifsiz) görünsün.
const FLAT_FOV: f64 = 0.16;
/// Yaklaşırken zemine bu kadar kala durulur, blok.
const NEAREST: f64 = 4.0;
const FARTHEST: f64 = 520.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub pivot: DVec3,
    /// 0 kuzeye (-z) bakar, artınca sola (batıya) döner.
    pub yaw: f64,
    /// Aşağı bakış: 0 ufuk, π/2 tam tepeden.
    pub pitch: f64,
    pub distance: f64,
    pub fov: f64,
}

impl Default for Pose {
    fn default() -> Self {
        Self {
            pivot: DVec3::new(0.0, 70.0, 0.0),
            yaw: 0.6,
            pitch: 0.62,
            distance: 150.0,
            fov: FOV,
        }
    }
}

impl Pose {
    pub fn forward(&self) -> DVec3 {
        let flat = self.pitch.cos();
        DVec3::new(
            -self.yaw.sin() * flat,
            -self.pitch.sin(),
            -self.yaw.cos() * flat,
        )
    }

    pub fn right(&self) -> DVec3 {
        DVec3::new(self.yaw.cos(), 0.0, -self.yaw.sin())
    }

    pub fn eye(&self) -> DVec3 {
        self.pivot - self.forward() * self.distance
    }

    /// Tepeden bakışta ekranın bir pikseli `per_pixel` blok etsin.
    fn over(center: DVec3, per_pixel: f64, height: f64) -> Self {
        Self {
            pivot: center,
            yaw: 0.0,
            pitch: FRAC_PI_2,
            distance: per_pixel * height * 0.5 / (FLAT_FOV * 0.5).tan(),
            fov: FLAT_FOV,
        }
    }

    fn mix(&self, to: &Self, t: f64) -> Self {
        let mix = |a: f64, b: f64| a + (b - a) * t;
        // Görüş açısı değişirken görünen alan düzgün daralsın: uzaklık yerine alan karışır.
        let span = |p: &Self| (p.distance.max(1.0) * (p.fov * 0.5).tan()).ln();
        let fov = mix(self.fov, to.fov);
        let reach = mix(span(self), span(to)).exp() / (fov * 0.5).tan();
        Self {
            pivot: self.pivot.lerp(to.pivot, t),
            yaw: self.yaw + turn(self.yaw, to.yaw) * t,
            pitch: mix(self.pitch, to.pitch),
            distance: if to.distance == 0.0 {
                reach * (1.0 - t)
            } else {
                reach
            },
            fov,
        }
    }
}

/// `from` açısından `to` açısına kısa yol.
fn turn(from: f64, to: f64) -> f64 {
    (to - from + PI).rem_euclid(TAU) - PI
}

/// Uzaklaştıkça bakış haritaya doğru kalkar: bu uzaklıkta izin verilen en yatık bakış.
fn flattest(distance: f64) -> f64 {
    0.05 + 0.85 * ease(((distance - 25.0) / 420.0).max(0.0).sqrt())
}

fn ease(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

/// Basılı tuşlar: her eksen -1..1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Steer {
    pub forward: f32,
    pub right: f32,
    pub up: f32,
    /// Koşma tuşu: üç kat hız.
    pub fast: bool,
}

/// Hedefe aşmadan varan yay (kritik sönüm). Kare hızından bağımsızdır.
#[derive(Clone, Copy, Debug, Default)]
struct Spring(f64);

impl Spring {
    fn step(&mut self, now: &mut f64, gap: f64, stiff: f64, dt: f64) {
        let decay = (-stiff * dt).exp();
        let push = (self.0 - stiff * gap) * dt;
        *now += gap - (gap - push) * decay;
        self.0 = (self.0 - stiff * push) * decay;
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Springs {
    pivot: [Spring; 3],
    yaw: Spring,
    pitch: Spring,
    distance: Spring,
    fov: Spring,
}

#[derive(Clone, Copy, Debug)]
struct Glide {
    from: Pose,
    to: Pose,
    at: f64,
    seconds: f64,
}

/// Kameranın hedefi ve şu anki yeri.
#[derive(Clone, Debug, Default)]
pub struct Mover {
    pub now: Pose,
    goal: Pose,
    springs: Springs,
    steer: Steer,
    speed: DVec3,
    glide: Option<Glide>,
    follow: Option<DVec3>,
}

impl Mover {
    pub fn jump(&mut self, pose: Pose) {
        *self = Self {
            now: pose,
            goal: pose,
            steer: self.steer,
            follow: self.follow,
            ..Self::default()
        };
    }

    pub fn flying(&self) -> bool {
        self.goal.distance == 0.0
    }

    pub fn gliding(&self) -> bool {
        self.glide.is_some()
    }

    /// Kullanıcı elini sürünce geçiş olduğu yerde biter.
    fn grab(&mut self) {
        if self.glide.take().is_some() {
            self.goal = self.now;
            self.goal.fov = FOV;
            self.goal.pitch = self.goal.pitch.min(1.54);
            self.springs = Springs::default();
        }
    }

    pub fn glide(&mut self, to: Pose, seconds: f64) {
        self.follow = None;
        self.speed = DVec3::ZERO;
        self.glide = Some(Glide {
            from: self.now,
            to,
            at: 0.0,
            seconds: seconds.max(0.01),
        });
    }

    /// 2B haritadan iniş: ilk kare haritayla aynı yeri aynı ölçekte gösterir.
    pub fn land(&mut self, center: DVec3, per_pixel: f64, height: f64) {
        self.jump(Pose::over(center, per_pixel, height));
        let to = Pose {
            pivot: center,
            distance: (per_pixel * height * 0.55).clamp(70.0, 230.0),
            ..Pose::default()
        };
        self.glide(to, 1.7);
    }

    /// 2B haritaya dönüş: son kare haritayla örtüşür.
    pub fn lift(&mut self, center: DVec3, per_pixel: f64, height: f64) {
        self.glide(Pose::over(center, per_pixel, height), 1.3);
    }

    pub fn fly(&mut self) {
        self.grab();
        self.follow = None;
        for pose in [&mut self.now, &mut self.goal] {
            pose.pivot = pose.eye();
            pose.distance = 0.0;
        }
        self.springs = Springs::default();
    }

    /// `ahead`: bakılan yerin kameraya uzaklığı.
    pub fn orbit(&mut self, ahead: f64) {
        self.grab();
        if self.flying() {
            let ahead = ahead.clamp(NEAREST, FARTHEST);
            for pose in [&mut self.now, &mut self.goal] {
                pose.pivot += pose.forward() * ahead;
                pose.distance = ahead;
            }
            self.goal.pitch = self.goal.pitch.max(0.08);
            self.speed = DVec3::ZERO;
        }
    }

    pub fn follow(&mut self, point: Option<DVec3>) {
        if let Some(point) = point {
            if self.follow.is_none() {
                self.orbit(24.0);
                if self.goal.distance > 60.0 {
                    self.goal.distance = 32.0;
                }
            }
            self.goal.pivot = point;
        }
        self.follow = point;
    }

    pub fn steer(&mut self, steer: Steer) {
        if steer != Steer::default() {
            self.grab();
        }
        self.steer = steer;
    }

    /// Fare sürükleme, piksel.
    pub fn look(&mut self, delta: DVec2) {
        self.grab();
        let flying = self.flying();
        let (rate, low) = if flying {
            (0.0028, -1.5)
        } else {
            (0.0055, 0.05)
        };
        self.goal.yaw -= delta.x * rate;
        let low = if flying {
            low
        } else {
            flattest(self.goal.distance)
        };
        self.goal.pitch = (self.goal.pitch + delta.y * rate * 0.85).clamp(low, 1.54);
    }

    /// Zemini tutup çeker: imlecin altındaki yer imleçle gelir. `reach`: zemine uzaklık.
    pub fn pan(&mut self, delta: DVec2, height: f64, reach: f64) {
        self.grab();
        self.follow = None;
        let step = 2.0 * reach * (self.now.fov * 0.5).tan() / height.max(1.0);
        let ahead = DVec3::new(-self.goal.yaw.sin(), 0.0, -self.goal.yaw.cos());
        self.goal.pivot -= self.goal.right() * delta.x * step;
        self.goal.pivot += ahead * delta.y * step / self.goal.pitch.sin().abs().max(0.35);
    }

    /// Artı yaklaştırır. `toward`: imlecin altındaki yer; ona `NEAREST` kala durulur.
    pub fn zoom(&mut self, amount: f64, toward: Option<DVec3>, reach: f64) {
        self.grab();
        if self.flying() {
            let way = toward.map_or(self.goal.forward(), |p| {
                (p - self.goal.pivot).normalize_or(self.goal.forward())
            });
            let away = toward.map_or(reach, |p| (p - self.goal.pivot).length());
            let step = away.clamp(NEAREST, 300.0) * (1.0 - (-amount).exp());
            self.goal.pivot += way * step.min((away - NEAREST).max(0.0));
            return;
        }
        let before = self.goal.distance;
        let mut ratio = (-amount).exp();
        // Uzaklaşırken yalnızca geri çekilir; yatık bakışta nokta tepelerin içine kaymasın.
        if let (Some(point), None, true) = (toward, self.follow, amount > 0.0) {
            let away = (point - self.goal.eye()).length().max(0.01);
            ratio = ratio
                .max((NEAREST / away).min(1.0))
                .max((NEAREST / before).min(1.0));
            self.goal.pivot += (point - self.goal.pivot) * (1.0 - ratio);
        }
        self.goal.distance = (before * ratio).clamp(NEAREST, FARTHEST);
        self.goal.pitch = self.goal.pitch.max(flattest(self.goal.distance));
    }

    /// Dönülen nokta yerin altında kalmasın: bir adımda `rise` kadar yükseltir.
    pub fn raise(&mut self, rise: f64) {
        self.now.pivot.y += rise;
        self.goal.pivot.y += rise;
        if let Some(glide) = &mut self.glide {
            glide.to.pivot.y += rise;
        }
    }

    /// Uçarken bir engele değince kamerayı orada tutar.
    pub fn hold(&mut self, eye: DVec3) {
        for axis in 0..3 {
            if (self.now.pivot[axis] - eye[axis]).abs() > 1e-9 {
                self.speed[axis] = 0.0;
                self.goal.pivot[axis] = eye[axis];
                self.springs.pivot[axis] = Spring::default();
            }
        }
        self.now.pivot = eye;
    }

    pub fn following(&self) -> bool {
        self.follow.is_some()
    }

    /// Bir adım ilerler. `clearance`: kameranın altındaki zeminden yüksekliği.
    /// Bir şey kıpırdadıysa `true`.
    pub fn step(&mut self, dt: f64, clearance: f64) -> bool {
        if let Some(glide) = &mut self.glide {
            glide.at += dt / glide.seconds;
            self.now = glide.from.mix(&glide.to, ease(glide.at));
            if glide.at >= 1.0 {
                self.now = glide.to;
                self.glide = None;
            }
            self.goal = self.now;
            self.springs = Springs::default();
            return true;
        }
        let before = self.now;
        self.drive(dt, clearance);
        let (now, goal) = (&mut self.now, &self.goal);
        let springs = &mut self.springs;
        // Uçarken yeri hız zaten yumuşatır; yay yalnızca tekerleğin atılımını yumuşatır.
        let pull = if self.follow.is_some() { 7.0 } else { 14.0 };
        for axis in 0..3 {
            let gap = goal.pivot[axis] - now.pivot[axis];
            springs.pivot[axis].step(&mut now.pivot[axis], gap, pull, dt);
        }
        let gap = goal.yaw - now.yaw;
        springs.yaw.step(&mut now.yaw, gap, 24.0, dt);
        let gap = goal.pitch - now.pitch;
        springs.pitch.step(&mut now.pitch, gap, 24.0, dt);
        let gap = goal.distance - now.distance;
        springs.distance.step(&mut now.distance, gap, 13.0, dt);
        let gap = goal.fov - now.fov;
        springs.fov.step(&mut now.fov, gap, 8.0, dt);

        let still = (now.eye() - goal.eye()).length() < 0.004 + goal.distance * 2e-5
            && (now.pivot - before.pivot).length() < 0.002
            && (goal.yaw - now.yaw).abs() < 2e-4
            && (goal.pitch - now.pitch).abs() < 2e-4
            && (goal.fov - now.fov).abs() < 2e-4
            && self.speed == DVec3::ZERO;
        if still {
            self.now = self.goal;
            self.springs = Springs::default();
        }
        self.now != before
    }

    fn drive(&mut self, dt: f64, clearance: f64) {
        let s = self.steer;
        let pushed = (s.forward, s.right, s.up) != (0.0, 0.0, 0.0);
        if !pushed && self.speed == DVec3::ZERO {
            return;
        }
        let flying = self.flying();
        let ahead = if flying {
            self.goal.forward()
        } else {
            DVec3::new(-self.goal.yaw.sin(), 0.0, -self.goal.yaw.cos())
        };
        let way = ahead * f64::from(s.forward)
            + self.goal.right() * f64::from(s.right)
            + DVec3::Y * f64::from(s.up);
        // Yüksekten uçarken hızlı, yere yakınken yavaş.
        let pace = if flying {
            10.0 + clearance.clamp(0.0, 240.0) * 0.7
        } else {
            8.0 + self.goal.distance * 0.75
        };
        let pace = if s.fast { pace * 3.0 } else { pace };
        let want = way.clamp_length_max(1.0) * pace;
        let rate = if pushed { 6.0 } else { 8.0 };
        self.speed += (want - self.speed) * (1.0 - (-rate * dt).exp());
        if !pushed && self.speed.length() < 0.05 {
            self.speed = DVec3::ZERO;
        }
        if pushed {
            self.follow = None;
        }
        let move_by = self.speed * dt;
        self.goal.pivot += move_by;
        self.now.pivot += move_by;
    }
}

/// Bir karenin bakışı. Etiketler ve imleç hep ekrandaki kareyle örtüşsün diye kareyle taşınır.
#[derive(Clone, Copy, Debug)]
pub struct View {
    pub eye: DVec3,
    pub forward: DVec3,
    pub up: DVec3,
    pub fov: f64,
    pub aspect: f64,
    pub near: f64,
}

impl View {
    /// `pose` engelleri aşmış son duruştur; `lift` kalan yükseltme.
    pub fn new(pose: &Pose, lift: f64, aspect: f64) -> Self {
        let forward = pose.forward();
        Self {
            eye: pose.eye() + DVec3::Y * lift,
            forward,
            up: pose.right().cross(forward).normalize(),
            fov: pose.fov,
            aspect: aspect.max(0.05),
            near: (pose.distance * 0.01).clamp(0.08, 1.0),
        }
    }

    /// `anchor` noktasına göre bakış: uzak koordinatlarda duyarlık kaybolmasın.
    pub fn matrix(&self, anchor: DVec3) -> Mat4 {
        let eye = (self.eye - anchor).as_vec3();
        // Derinlik terstir: yakın 1, sonsuz 0.
        Mat4::perspective_infinite_reverse_rh(self.fov as f32, self.aspect as f32, self.near as f32)
            * Mat4::look_to_rh(eye, self.forward.as_vec3(), self.up.as_vec3())
    }

    /// Noktanın görünüm içindeki yeri (0..1) ve ileri doğru uzaklığı; arkadaysa `None`.
    pub fn project(&self, point: DVec3) -> Option<(DVec2, f64)> {
        let to = point - self.eye;
        let deep = to.dot(self.forward);
        if deep <= self.near {
            return None;
        }
        let half = (self.fov * 0.5).tan() * deep;
        let right = self.forward.cross(self.up);
        let at = DVec2::new(
            0.5 + 0.5 * to.dot(right) / (half * self.aspect),
            0.5 - 0.5 * to.dot(self.up) / half,
        );
        Some((at, deep))
    }

    /// Görünümdeki bir noktadan (0..1) dünyaya giden yön.
    pub fn ray(&self, at: DVec2) -> DVec3 {
        let half = (self.fov * 0.5).tan();
        let right = self.forward.cross(self.up);
        (self.forward
            + right * (at.x * 2.0 - 1.0) * half * self.aspect
            + self.up * (1.0 - at.y * 2.0) * half)
            .normalize()
    }

    /// Görüş alanının yan düzlemleri, göze göre: `dot(n, p) >= 0` içeridedir.
    pub fn planes(&self) -> [Vec4; 5] {
        let corner = |x, y| self.ray(DVec2::new(x, y));
        let (a, b, c, d) = (
            corner(0.0, 0.0),
            corner(1.0, 0.0),
            corner(1.0, 1.0),
            corner(0.0, 1.0),
        );
        let side = |p: DVec3, q: DVec3| {
            let n = p.cross(q);
            let n = if n.dot(self.forward) < 0.0 { -n } else { n };
            n.normalize().as_vec3().extend(0.0)
        };
        let ahead: Vec3 = self.forward.as_vec3();
        [
            side(a, b),
            side(b, c),
            side(c, d),
            side(d, a),
            ahead.extend(0.0),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settle(mover: &mut Mover) -> usize {
        for i in 0..2000 {
            if !mover.step(1.0 / 60.0, 50.0) {
                return i;
            }
        }
        panic!("kamera durmadı");
    }

    #[test]
    fn projection_and_ray_agree_far_from_the_origin() {
        let mut pose = Pose {
            pivot: DVec3::new(20_000_000.0, 70.0, -9_000_000.0),
            ..Default::default()
        };
        for pitch in [0.1, 0.8, FRAC_PI_2] {
            pose.pitch = pitch;
            let view = View::new(&pose, 0.0, 1.6);
            let (middle, _) = view.project(pose.pivot).unwrap();
            assert!((middle - DVec2::splat(0.5)).length() < 1e-6);
            let point = pose.pivot + DVec3::new(9.0, 3.0, -14.0);
            let (at, _) = view.project(point).unwrap();
            let miss = (point - view.eye).cross(view.ray(at)).length();
            assert!(miss < 1e-4, "{miss}");
            // Ekran kartına giden dizey de aynı yeri göstersin.
            let anchor = (pose.pivot / 32.0).floor() * 32.0;
            let clip = view.matrix(anchor) * (point - anchor).as_vec3().extend(1.0);
            assert!((f64::from(clip.x / clip.w) * 0.5 + 0.5 - at.x).abs() < 1e-4);
            assert!((0.5 - f64::from(clip.y / clip.w) * 0.5 - at.y).abs() < 1e-4);
        }
    }

    #[test]
    fn landing_starts_exactly_on_the_flat_map() {
        let mut mover = Mover::default();
        let center = DVec3::new(100.0, 64.0, -40.0);
        mover.land(center, 0.5, 800.0);
        let view = View::new(&mover.now, 0.0, 1.5);
        // 200 piksel doğu ve 100 piksel güney, haritada 100 ve 50 blok.
        let (at, _) = view.project(center + DVec3::new(100.0, 0.0, 50.0)).unwrap();
        assert!((at.x * 1200.0 - 800.0).abs() < 0.01, "{at}");
        assert!((at.y * 800.0 - 500.0).abs() < 0.01, "{at}");
        settle(&mut mover);
        assert!(!mover.gliding());
        assert!(mover.now.pitch < 0.8 && mover.now.fov == FOV);
    }

    #[test]
    fn switching_modes_keeps_the_picture() {
        let mut mover = Mover::default();
        let eye = mover.now.eye();
        mover.fly();
        assert!((mover.now.eye() - eye).length() < 1e-9 && mover.flying());
        mover.orbit(80.0);
        assert!((mover.now.eye() - eye).length() < 1e-9 && !mover.flying());
    }

    #[test]
    fn motion_is_the_same_at_any_frame_rate() {
        let run = |hz: usize| {
            let mut mover = Mover::default();
            mover.look(DVec2::new(300.0, 40.0));
            mover.zoom(0.8, None, 100.0);
            for _ in 0..hz / 4 {
                mover.step(1.0 / hz as f64, 50.0);
            }
            mover.now
        };
        let (slow, fast) = (run(20), run(240));
        assert!((slow.yaw - fast.yaw).abs() < 1e-9);
        assert!((slow.distance - fast.distance).abs() < 1e-6);
    }

    #[test]
    fn keys_accelerate_and_then_coast_to_a_stop() {
        let mut mover = Mover::default();
        mover.fly();
        let start = mover.now.pivot;
        mover.steer(Steer {
            forward: 1.0,
            ..Default::default()
        });
        mover.step(0.016, 50.0);
        let first = (mover.now.pivot - start).length();
        for _ in 0..60 {
            mover.step(0.016, 50.0);
        }
        let mid = mover.now.pivot;
        mover.step(0.016, 50.0);
        assert!((mover.now.pivot - mid).length() > first * 4.0);
        mover.steer(Steer::default());
        assert!(settle(&mut mover) > 5);
    }

    #[test]
    fn follows_a_moving_player() {
        let mut mover = Mover::default();
        let mut player = DVec3::new(40.0, 65.0, 0.0);
        for _ in 0..240 {
            player.x += 0.07;
            mover.follow(Some(player));
            mover.step(1.0 / 60.0, 50.0);
        }
        assert!((mover.now.pivot - player).length() < 1.5);
    }

    #[test]
    fn dragging_the_ground_keeps_it_under_the_cursor() {
        let mut mover = Mover::default();
        let ground = mover.now.pivot;
        let reach = mover.now.distance;
        mover.pan(DVec2::new(120.0, 0.0), 800.0, reach);
        settle(&mut mover);
        let (at, _) = View::new(&mover.now, 0.0, 1.5).project(ground).unwrap();
        assert!((at.x * 1200.0 - 720.0).abs() < 2.0, "{at}");
    }
}
