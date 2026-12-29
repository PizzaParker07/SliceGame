use glam::{Mat4, Vec2, Vec3};

/// Bir noktanın etrafında dönen harita kamerası.
#[derive(Clone, Copy, Debug)]
pub struct Camera {
    pub target: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            target: Vec3::new(4.0, 0.0, 30.0),
            yaw: 0.62,
            pitch: 0.74,
            distance: 475.0,
        }
    }
}

impl Camera {
    pub const MIN_DISTANCE: f32 = 24.0;
    pub const MAX_DISTANCE: f32 = 640.0;

    pub fn eye(&self) -> Vec3 {
        let flat = self.pitch.cos();
        self.target
            + Vec3::new(
                self.yaw.sin() * flat,
                self.pitch.sin(),
                self.yaw.cos() * flat,
            ) * self.distance
    }

    pub fn view_proj(&self, aspect: f32) -> Mat4 {
        let view = Mat4::look_at_rh(self.eye(), self.target, Vec3::Y);
        let near = (self.distance * 0.05).max(0.5);
        Mat4::perspective_rh(0.62, aspect.max(0.1), near, self.distance + 900.0) * view
    }

    pub fn orbit(&mut self, delta: Vec2) {
        self.yaw -= delta.x * 0.006;
        self.pitch = (self.pitch + delta.y * 0.005).clamp(0.16, 1.5);
    }

    /// `delta` ekran pikseli, `height` görünüm yüksekliği.
    pub fn pan(&mut self, delta: Vec2, height: f32) {
        let step = self.distance * 0.64 / height.max(1.0);
        let right = Vec3::new(self.yaw.cos(), 0.0, -self.yaw.sin());
        let forward = Vec3::new(-self.yaw.sin(), 0.0, -self.yaw.cos());
        self.target -= right * delta.x * step;
        self.target += forward * delta.y * step / self.pitch.sin().max(0.35);
        self.target = self.target.clamp(
            Vec3::new(-190.0, 0.0, -190.0),
            Vec3::new(190.0, 40.0, 190.0),
        );
    }

    pub fn zoom(&mut self, amount: f32) {
        self.distance =
            (self.distance * (-amount).exp()).clamp(Self::MIN_DISTANCE, Self::MAX_DISTANCE);
    }

    /// Dünya noktasının görünüm içindeki yeri (0..1). Kameranın arkasındaysa `None`.
    pub fn project(&self, world: Vec3, aspect: f32) -> Option<Vec2> {
        let clip = self.view_proj(aspect) * world.extend(1.0);
        if clip.w <= 0.0 {
            return None;
        }
        let ndc = clip.truncate() / clip.w;
        Some(Vec2::new(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5))
    }

    /// Görünümdeki bir noktadan (0..1) dünyaya giden ışın: başlangıç ve yön.
    pub fn ray(&self, at: Vec2, aspect: f32) -> (Vec3, Vec3) {
        let inverse = self.view_proj(aspect).inverse();
        let ndc = Vec2::new(at.x * 2.0 - 1.0, 1.0 - at.y * 2.0);
        let near = inverse.project_point3(ndc.extend(0.0));
        let far = inverse.project_point3(ndc.extend(0.9));
        (near, (far - near).normalize())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_projects_to_the_center() {
        let camera = Camera::default();
        let p = camera.project(camera.target, 1.6).unwrap();
        assert!((p - Vec2::splat(0.5)).length() < 1e-3);
    }

    #[test]
    fn zoom_stays_in_range() {
        let mut camera = Camera::default();
        camera.zoom(100.0);
        assert_eq!(camera.distance, Camera::MIN_DISTANCE);
        camera.zoom(-100.0);
        assert_eq!(camera.distance, Camera::MAX_DISTANCE);
    }

    #[test]
    fn dragging_right_moves_the_ground_right() {
        let mut camera = Camera::default();
        let ground = camera.target;
        camera.pan(Vec2::new(80.0, 0.0), 800.0);
        assert!(camera.project(ground, 1.6).unwrap().x > 0.55);
    }

    #[test]
    fn ray_goes_through_the_projected_point() {
        let camera = Camera::default();
        let point = Vec3::new(30.0, 4.0, -20.0);
        let (origin, dir) = camera.ray(camera.project(point, 1.6).unwrap(), 1.6);
        let miss = (point - origin).cross(dir).length();
        assert!(miss < 0.1, "ışın {miss} birim uzaktan geçti");
    }
}
