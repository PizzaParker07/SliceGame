//! Kademeli gölge haritasının basamakları. Her basamak görüş alanının bir dilimini saran küredir;
//! küre paylıdır ve gölge pikseline oturur, böylece kamera kıpırdarken gölgeler titremez ve harita
//! her karede yeniden çizilmez.

use glam::{DVec2, DVec3, Mat4, Vec3};

use crate::{camera::View, detail::Detail};

/// Işığa doğru bu kadar uzaktaki engel de gölge düşürür.
const REACH: f64 = 520.0;
const MARGIN: f64 = 1.16;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cascade {
    pub center: DVec3,
    pub radius: f64,
    pub light: Vec3,
    /// Bir gölge pikselinin blok boyu.
    pub texel: f64,
}

fn axes(light: Vec3) -> (DVec3, DVec3, DVec3) {
    let way = light.as_dvec3().normalize();
    let right = way.cross(DVec3::Z).normalize_or(DVec3::X);
    (right, right.cross(way), way)
}

impl Cascade {
    fn new(center: DVec3, radius: f64, light: Vec3, size: u32) -> Self {
        let texel = radius * 2.0 / f64::from(size);
        let (right, up, way) = axes(light);
        let snap = |n: f64| (n / texel).round() * texel;
        Self {
            center: right * snap(center.dot(right))
                + up * snap(center.dot(up))
                + way * center.dot(way),
            radius,
            light,
            texel,
        }
    }

    pub fn matrix(&self, anchor: DVec3) -> Mat4 {
        let (_, up, way) = axes(self.light);
        let center = self.center - anchor;
        let eye = center + way * (REACH + self.radius);
        let r = self.radius as f32;
        Mat4::orthographic_rh(-r, r, -r, r, 0.0, (REACH + self.radius * 3.0) as f32)
            * Mat4::look_to_rh(eye.as_vec3(), -way.as_vec3(), up.as_vec3())
    }

    /// Kutu bu basamağın içine gölge düşürebilir mi.
    pub fn touches(&self, low: DVec3, high: DVec3) -> bool {
        let (right, up, _) = axes(self.light);
        let middle = (low + high) * 0.5 - self.center;
        let half = (high - low) * 0.5;
        [right, up]
            .iter()
            .all(|axis| middle.dot(*axis).abs() <= self.radius + half.dot(axis.abs()))
    }

    fn holds(&self, center: DVec3, radius: f64, light: Vec3) -> bool {
        self.light == light
            && self.radius <= radius * MARGIN * 1.3
            && (center - self.center).length() + radius <= self.radius
    }
}

/// Bakışa göre basamakları yeniler; yeniden çizilmesi gerekenlerin bitleri döner.
/// `top`: görünen en yüksek blok; ondan yukarıda gölge aranmaz.
pub fn fit(have: &mut Vec<Cascade>, view: &View, light: Vec3, detail: &Detail, top: f64) -> u32 {
    let mut redraw = 0;
    if have.len() != detail.cascades {
        have.clear();
    }
    // Tepeden bakarken ilk blok uzaktadır; basamakları boşluğa harcama.
    let lowest = (0..4)
        .map(|i| view.ray(DVec2::new(f64::from(i % 2), f64::from(i / 2))))
        .map(|ray| ray.y / ray.dot(view.forward))
        .fold(f64::INFINITY, f64::min);
    let gap = view.eye.y - top;
    let start = if gap > 0.0 && lowest < 0.0 {
        gap / -lowest
    } else {
        0.0
    };
    // Kademeli değişsin ki basamaklar her karede yenilenmesin.
    let start = 1.25_f64.powf(start.max(1.0).log(1.25).floor());
    let far = start * 1.6 + detail.shadow_far;
    let count = detail.cascades;
    let split = |i: usize| {
        let t = i as f64 / count as f64;
        let near = start.max(6.0);
        let log = near * (far / near).powf(t);
        let even = near + (far - near) * t;
        if i == 0 {
            start
        } else {
            log * 0.72 + even * 0.28
        }
    };
    let corner = view.ray(DVec2::ZERO);
    let spread = (1.0 / corner.dot(view.forward).powi(2) - 1.0).sqrt();
    for i in 0..count {
        let (near, far) = (split(i), split(i + 1));
        // İki ucun köşelerine eşit uzaklıktaki merkez en küçük küreyi verir.
        let wide = 1.0 + spread * spread;
        let at = (0.5 * (near + far) * wide).min(far);
        let radius = ((far - at).powi(2) + (far * spread).powi(2)).sqrt();
        let center = view.eye + view.forward * at;
        if have.get(i).is_some_and(|c| c.holds(center, radius, light)) {
            continue;
        }
        let fresh = Cascade::new(center, radius * MARGIN, light, detail.shadow_size);
        if i < have.len() {
            have[i] = fresh;
        } else {
            have.push(fresh);
        }
        redraw |= 1 << i;
    }
    redraw
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        camera::Pose,
        detail::{Quality, Tuner},
    };

    #[test]
    fn cascades_hold_the_view_and_survive_small_moves() {
        let mut tuner = Tuner::new(false);
        tuner.ask(Quality::High);
        let detail = tuner.detail();
        let light = Vec3::new(0.5, 0.7, 0.3).normalize();
        let mut pose = Pose {
            pivot: DVec3::new(1.0e6, 64.0, -3.0e6),
            ..Default::default()
        };
        let mut have = Vec::new();
        let view = View::new(&pose, 0.0, 1.6);
        assert_eq!(fit(&mut have, &view, light, detail, 90.0), 0b111);
        assert_eq!(fit(&mut have, &view, light, detail, 90.0), 0);
        pose.pivot.x += 1.0;
        pose.yaw += 0.01;
        let view = View::new(&pose, 0.0, 1.6);
        assert_eq!(fit(&mut have, &view, light, detail, 90.0), 0);
        // Bakılan yer bir basamağın içinde ve derinliği 0..1 arasında.
        let anchor = (pose.pivot / 32.0).floor() * 32.0;
        let point = (pose.pivot - anchor).as_vec3();
        assert!(have.iter().any(|c| {
            let p = c.matrix(anchor).project_point3(point);
            p.x.abs() < 0.9 && p.y.abs() < 0.9 && (0.0..1.0).contains(&p.z)
        }));
        let other = Vec3::new(-0.5, 0.7, 0.3).normalize();
        assert_eq!(fit(&mut have, &view, other, detail, 90.0), 0b111);
    }

    #[test]
    fn far_casters_are_kept_only_when_they_line_up() {
        let c = Cascade::new(DVec3::ZERO, 50.0, Vec3::Y, 1024);
        let boxed = |x: f64, y: f64| {
            let low = DVec3::new(x, y, 0.0);
            c.touches(low, low + DVec3::splat(32.0))
        };
        assert!(boxed(0.0, 300.0) && boxed(-80.0, 0.0));
        assert!(!boxed(60.0, 0.0));
    }
}
