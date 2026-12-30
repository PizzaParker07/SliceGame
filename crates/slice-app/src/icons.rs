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
    "airplane-tilt",
    "anchor",
    "archive",
    "arrow-clockwise",
    "arrow-up",
    "arrows-out",
    "backpack",
    "balloon",
    "boat",
    "bomb",
    "broadcast",
    "car",
    "caret-down",
    "chat-circle-dots",
    "crosshair-simple",
    "crown",
    "cube",
    "discord-logo",
    "drop",
    "eye",
    "fan",
    "fast-forward",
    "fire",
    "fish",
    "floppy-disk",
    "game-controller",
    "gas-pump",
    "gear-six",
    "gift",
    "globe-hemisphere-west",
    "hand-coins",
    "horse",
    "house-line",
    "lighthouse",
    "lightning",
    "lock",
    "magnifying-glass",
    "map-trifold",
    "megaphone",
    "minus",
    "moon",
    "moped",
    "navigation-arrow",
    "package",
    "pause",
    "plant",
    "play",
    "plus",
    "puzzle-piece",
    "radioactive",
    "rewind",
    "rocket-launch",
    "sailboat",
    "scroll",
    "shield",
    "shield-warning",
    "shovel",
    "sign-out",
    "skull",
    "snowflake",
    "speaker-high",
    "speaker-slash",
    "square",
    "steering-wheel",
    "storefront",
    "sun",
    "sun-horizon",
    "sword",
    "t-shirt",
    "terminal-window",
    "toolbox",
    "train-simple",
    "trash",
    "treasure-chest",
    "truck",
    "users",
    "wall",
    "x",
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
