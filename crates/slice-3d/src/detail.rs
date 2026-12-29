//! Kalite basamakları ve yavaş makinede kendiliğinden düşme.

/// Görüntü kalitesi. `Auto` makineye göre kendisi seçer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Quality {
    #[default]
    Auto,
    Low,
    Medium,
    High,
    Ultra,
}

/// Bir basamağın değerleri.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Detail {
    pub level: Quality,
    /// Çizim boyutunun ekrana oranı.
    pub scale: f32,
    pub samples: u32,
    pub cascades: usize,
    pub shadow_size: u32,
    pub shadow_far: f64,
    /// Su yansımasında ışın adımı; 0 yalnızca gök.
    pub steps: u32,
    pub bloom: bool,
    /// Görüş yarıçapı, parça.
    pub radius: i32,
    /// Kaba parçalarla uzak görüş yarıçapı, 128 blokluk parça.
    pub far: i32,
}

pub(crate) const LEVELS: [Detail; 5] = [
    // Ekran kartı olmayan makine: yalnızca `Auto` buraya iner.
    Detail {
        level: Quality::Low,
        scale: 0.5,
        samples: 1,
        cascades: 1,
        shadow_size: 1024,
        shadow_far: 110.0,
        steps: 0,
        bloom: false,
        radius: 6,
        far: 3,
    },
    Detail {
        level: Quality::Low,
        scale: 0.75,
        samples: 1,
        cascades: 2,
        shadow_size: 1024,
        shadow_far: 170.0,
        steps: 0,
        bloom: false,
        radius: 8,
        far: 5,
    },
    Detail {
        level: Quality::Medium,
        scale: 1.0,
        samples: 1,
        cascades: 3,
        shadow_size: 1536,
        shadow_far: 280.0,
        steps: 14,
        bloom: true,
        radius: 10,
        far: 7,
    },
    Detail {
        level: Quality::High,
        scale: 1.0,
        samples: 4,
        cascades: 3,
        shadow_size: 2048,
        shadow_far: 360.0,
        steps: 24,
        bloom: true,
        radius: 12,
        far: 8,
    },
    Detail {
        level: Quality::Ultra,
        scale: 1.0,
        samples: 4,
        cascades: 4,
        shadow_size: 3072,
        shadow_far: 480.0,
        steps: 40,
        bloom: true,
        radius: 16,
        far: 10,
    },
];

/// Bu kadar ardışık kare ölçülmeden karar verilmez.
const WINDOW: usize = 24;
const SLOW_MS: f32 = 24.0;
const QUICK_MS: f32 = 5.0;

/// Kare sürelerine bakıp basamağı seçer.
#[derive(Debug)]
pub struct Tuner {
    asked: Quality,
    at: usize,
    /// Bir kez ağır gelen basamağa bir daha çıkılmaz; görüntü gidip gelmesin.
    limit: usize,
    times: Vec<f32>,
}

impl Tuner {
    /// `software`: ekran kartı yok, işlemci çiziyor.
    pub fn new(software: bool) -> Self {
        Self {
            asked: Quality::Auto,
            at: if software { 0 } else { 3 },
            limit: if software { 0 } else { 4 },
            times: Vec::new(),
        }
    }

    pub fn detail(&self) -> &'static Detail {
        let at = match self.asked {
            Quality::Auto => self.at,
            Quality::Low => 1,
            Quality::Medium => 2,
            Quality::High => 3,
            Quality::Ultra => 4,
        };
        &LEVELS[at]
    }

    pub fn ask(&mut self, quality: Quality) {
        self.asked = quality;
        self.times.clear();
    }

    /// Ölçülen kare süresi. Basamak değiştiyse `true`.
    pub fn note(&mut self, ms: f32) -> bool {
        if self.asked != Quality::Auto {
            return false;
        }
        self.times.push(ms);
        if self.times.len() < WINDOW {
            return false;
        }
        // Ortanca: tek tük takılma (parça yükleme, başka program) kararı bozmasın.
        self.times.sort_unstable_by(f32::total_cmp);
        let middle = self.times[WINDOW / 2];
        self.times.clear();
        if middle > SLOW_MS && self.at > 0 {
            self.at -= 1;
            self.limit = self.at;
            return true;
        }
        if middle < QUICK_MS && self.at < self.limit {
            self.at += 1;
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(tuner: &mut Tuner, ms: f32) -> Quality {
        for _ in 0..WINDOW {
            tuner.note(ms);
        }
        tuner.detail().level
    }

    #[test]
    fn slow_machines_step_down_and_stay_there() {
        let mut tuner = Tuner::new(false);
        assert_eq!(tuner.detail().level, Quality::High);
        assert_eq!(run(&mut tuner, 40.0), Quality::Medium);
        assert_eq!(run(&mut tuner, 40.0), Quality::Low);
        assert_eq!(run(&mut tuner, 90.0), Quality::Low);
        assert_eq!(tuner.detail().scale, 0.5);
        assert_eq!(run(&mut tuner, 2.0), Quality::Low);
    }

    #[test]
    fn quick_machines_step_up_and_a_choice_is_kept() {
        let mut tuner = Tuner::new(false);
        assert_eq!(run(&mut tuner, 3.0), Quality::Ultra);
        tuner.ask(Quality::Medium);
        assert_eq!(run(&mut tuner, 90.0), Quality::Medium);
    }

    #[test]
    fn a_few_hiccups_do_not_matter() {
        let mut tuner = Tuner::new(false);
        for i in 0..WINDOW * 4 {
            assert!(!tuner.note(if i % 5 == 0 { 200.0 } else { 12.0 }));
        }
    }
}
