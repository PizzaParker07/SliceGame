//! Renkler tek bir vurgu renginden türer. Her sunucunun kendi vurgusu vardır.

use gpui::{Hsla, Rgba, hsla};

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Theme {
    pub hue: f32,
    pub sat: f32,
    pub light: f32,
}

pub const ICE: Theme = Theme {
    hue: 0.545,
    sat: 0.74,
    light: 0.74,
};
pub const SAND: Theme = Theme {
    hue: 0.088,
    sat: 0.82,
    light: 0.71,
};
pub const MOSS: Theme = Theme {
    hue: 0.262,
    sat: 0.46,
    light: 0.69,
};

impl Theme {
    fn shade(self, sat: f32, light: f32) -> Hsla {
        hsla(self.hue, sat, light, 1.0)
    }
    /// Pencerenin zemini, neredeyse siyah.
    pub fn ground(self) -> Hsla {
        self.shade(0.34, 0.020)
    }
    /// Ortadaki içerik yüzeyi. Harita bu renkte erir.
    pub fn card(self) -> Hsla {
        self.shade(0.36, 0.034)
    }
    pub fn head(self) -> Hsla {
        self.shade(0.34, 0.062)
    }
    pub fn text(self) -> Hsla {
        self.shade(0.14, 0.965)
    }
    pub fn dim(self) -> Hsla {
        self.shade(0.07, 0.62)
    }
    pub fn accent(self) -> Hsla {
        self.shade(self.sat, self.light)
    }
    pub fn on_accent(self) -> Hsla {
        self.shade(0.60, 0.07)
    }
    pub fn wash(self, alpha: f32) -> Hsla {
        self.accent().opacity(alpha)
    }
    pub fn line(self) -> Hsla {
        self.wash(0.11)
    }

    /// Sunucu değişince renk sıçramasın: hedefe bir adım yaklaşır.
    pub fn toward(self, goal: Self) -> Self {
        let near = |a: f32, b: f32| {
            if (b - a).abs() < 0.002 {
                b
            } else {
                a + (b - a) * 0.22
            }
        };
        Self {
            hue: near(self.hue, goal.hue),
            sat: near(self.sat, goal.sat),
            light: near(self.light, goal.light),
        }
    }
}

pub fn srgb(color: Hsla) -> [f32; 3] {
    let c = Rgba::from(color);
    [c.r, c.g, c.b]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_theme_change_settles_on_the_goal() {
        let mut theme = ICE;
        for _ in 0..60 {
            theme = theme.toward(SAND);
        }
        assert_eq!(theme, SAND);
    }

    #[test]
    fn dim_text_stays_readable() {
        let lum = |c: Hsla| {
            let [r, g, b] = srgb(c).map(|v| v.powf(2.2));
            0.2126 * r + 0.7152 * g + 0.0722 * b
        };
        for theme in [ICE, SAND, MOSS] {
            let ratio = (lum(theme.dim()) + 0.05) / (lum(theme.head()) + 0.05);
            assert!(ratio > 4.5, "kontrast {ratio}");
        }
    }
}
