//! Lucide simgeleri (ISC lisansı, assets/icons/LICENSE).
use std::borrow::Cow;

use gpui::{AssetSource, Pixels, SharedString, Svg, prelude::*, svg};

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
    "map",
    "square-terminal",
    "users",
    "puzzle",
    "sliders-horizontal",
    "archive",
    "plus",
    "minus",
    "rotate-cw",
    "square",
    "play",
    "pause",
    "house",
    "flag",
    "moon",
    "sun",
    "locate-fixed",
    "package",
    "volume-x",
    "log-out",
    "x",
    "paw-print",
    "panel-left",
    "panel-right",
    "chevron-left",
    "chevron-right",
    "chevrons-up-down",
    "search",
    "save",
    "copy",
    "maximize",
    "minimize",
    "palette",
    "cpu",
    "memory-stick",
    "crosshair",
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

pub fn icon(name: &'static str, size: Pixels) -> Svg {
    svg().path(format!("icons/{name}")).size(size).flex_none()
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
