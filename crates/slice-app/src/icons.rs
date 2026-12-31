//! Phosphor simgeleri (MIT lisansı, assets/icons/LICENSE). `bear` ve `slash` kendi çizimimiz.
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
    "arrow-left",
    "arrow-right",
    "arrow-square-out",
    "arrow-up",
    "arrows-out",
    "backpack",
    "balloon",
    "bear",
    "baseball-cap",
    "bell-ringing",
    "bird",
    "boat",
    "bomb",
    "broadcast",
    "car",
    "caret-down",
    "caret-up",
    "cat",
    "chart-line-up",
    "chat-circle-dots",
    "clock-counter-clockwise",
    "cow",
    "crosshair-simple",
    "crown",
    "cube",
    "discord-logo",
    "dog",
    "drop",
    "eye",
    "fan",
    "fast-forward",
    "file",
    "file-plus",
    "file-text",
    "file-zip",
    "fire",
    "fish",
    "floppy-disk",
    "fork-knife",
    "folder",
    "folder-plus",
    "game-controller",
    "gas-pump",
    "gavel",
    "gear-six",
    "gift",
    "globe-hemisphere-west",
    "hand-coins",
    "heartbeat",
    "horse",
    "hoodie",
    "house-line",
    "identification-card",
    "hourglass-medium",
    "lighthouse",
    "lightning",
    "lock",
    "lock-key-open",
    "magnifying-glass",
    "map-pin",
    "map-trifold",
    "megaphone",
    "minus",
    "moon",
    "moped",
    "navigation-arrow",
    "package",
    "pants",
    "pause",
    "pencil-simple",
    "paw-print",
    "plant",
    "play",
    "plus",
    "power",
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
    "slash",
    "sneaker-move",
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
    "timer",
    "toolbox",
    "train-simple",
    "trash",
    "treasure-chest",
    "truck",
    "upload-simple",
    "users",
    "wall",
    "wifi-high",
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
