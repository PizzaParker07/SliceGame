//! Phosphor simgeleri (MIT lisansı, assets/icons/LICENSE).
use std::borrow::Cow;

use gpui::{AssetSource, Hsla, SharedString, Svg, prelude::*, px, svg};

pub struct Icons;

macro_rules! icons {
    ($($name:literal),* $(,)?) => {
        fn body(name: &str) -> Option<&'static [u8]> {
            match name {
                $($name => Some(include_bytes!(concat!("../assets/icons/", $name, ".svg"))),)*
                _ => None,
            }
        }
        #[cfg(test)]
        const NAMES: &[&str] = &[$($name),*];
    };
}

icons!(
    "users",
    "chat-circle-dots",
    "shield-warning",
    "map-trifold",
    "lock",
    "terminal-window",
    "puzzle-piece",
    "archive",
    "gear-six",
    "sidebar-simple",
    "grid-four",
    "moon",
    "footprints",
    "user-focus",
    "backpack",
    "speaker-slash",
    "sign-out",
    "package",
    "paw-print",
    "navigation-arrow",
    "airplane-tilt",
    "boat",
    "stop",
    "play",
    "check",
    "floppy-disk",
    "magnifying-glass",
    "caret-down",
    "text-t",
    "minus",
    "plus",
    "crosshair-simple",
    "x",
    "square",
    "arrow-clockwise",
);

impl AssetSource for Icons {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        Ok(path
            .strip_prefix("icons/")
            .and_then(body)
            .map(Cow::Borrowed))
    }

    fn list(&self, _: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

pub fn icon(name: &'static str, side: f32, color: Hsla) -> Svg {
    svg()
        .path(format!("icons/{name}"))
        .size(px(side))
        .flex_none()
        .text_color(color)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_loads() {
        for name in NAMES {
            assert!(Icons.load(&format!("icons/{name}")).unwrap().is_some());
        }
        assert!(Icons.load("icons/yok").unwrap().is_none());
    }
}
