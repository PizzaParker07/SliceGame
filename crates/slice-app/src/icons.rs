//! Uygulamanın kendi simgeleri: 24'lük kutuda 1,75 kalınlığında çizgiler.
use std::borrow::Cow;

use gpui::{AssetSource, Pixels, SharedString, Svg, prelude::*, svg};

pub struct Icons;

macro_rules! icons {
    ($($name:literal => $body:literal),* $(,)?) => {
        fn body(name: &str) -> Option<&'static str> {
            match name {
                $($name => Some(concat!(
                    r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round">"#,
                    $body, "</svg>")),)*
                _ => None,
            }
        }
        #[cfg(test)]
        const NAMES: &[&str] = &[$($name),*];
    };
}

icons! {
    "map" => r#"<path d="M3 6.5 9 4l6 2.5L21 4v13.5L15 20l-6-2.5L3 20z"/><path d="M9 4v13.5M15 6.5V20"/>"#,
    "terminal" => r#"<rect x="3" y="4" width="18" height="16" rx="3"/><path d="m7 9 3 3-3 3M13 15h4"/>"#,
    "users" => r#"<circle cx="9" cy="8" r="3.5"/><path d="M2.5 20c.6-3.7 3.2-5.5 6.500-5.500s5.900 1.800 6.500 5.500"/><path d="M16 4.800a3.500 3.500 0 0 1 0 6.400M18 14.900c2 .8 3.200 2.500 3.500 5.100"/>"#,
    "plug" => r#"<path d="M9 3v5M15 3v5M6 8h12v3a6 6 0 0 1-12 0zM12 17v4"/>"#,
    "sliders" => r#"<path d="M4 7h9M19 7h1M4 17h1M11 17h9"/><circle cx="16" cy="7" r="2.500"/><circle cx="8" cy="17" r="2.500"/>"#,
    "archive" => r#"<rect x="3" y="4" width="18" height="5" rx="1.500"/><path d="M5 9v9a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V9M10 13h4"/>"#,
    "plus" => r#"<path d="M12 5v14M5 12h14"/>"#,
    "minus" => r#"<path d="M5 12h14"/>"#,
    "restart" => r#"<path d="M20 12a8 8 0 1 1-2.500-5.800L20 8.500"/><path d="M20 3.500v5h-5"/>"#,
    "stop" => r#"<rect x="6" y="6" width="12" height="12" rx="2"/>"#,
    "play" => r#"<path d="M7 4.500v15l12-7.500z"/>"#,
    "home" => r#"<path d="M4 11 12 4l8 7v8a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1z"/><path d="M10 20v-6h4v6"/>"#,
    "flag" => r#"<path d="M5 21V4M5 4h12l-2.500 4L17 12H5"/>"#,
    "moon" => r#"<path d="M20 14.500A8 8 0 0 1 9.500 4a8 8 0 1 0 10.500 10.500z"/>"#,
    "target" => r#"<circle cx="12" cy="12" r="7"/><path d="M12 2v5M12 17v5M2 12h5M17 12h5"/>"#,
    "box" => r#"<path d="m12 3 8 4.500v9L12 21l-8-4.500v-9z"/><path d="m4 7.500 8 4.500 8-4.500M12 12v9"/>"#,
    "mute" => r#"<path d="M4 10v4h3l5 4V6L7 10zM16 10l5 5M21 10l-5 5"/>"#,
    "exit" => r#"<path d="M14 4H6a1 1 0 0 0-1 1v14a1 1 0 0 0 1 1h8M10 12h11M17.500 8.500 21 12l-3.500 3.500"/>"#,
    "close" => r#"<path d="m6 6 12 12M18 6 6 18"/>"#,
    "paw" => r#"<path d="M12 12c-3 0-5.500 3-5.500 5.300 0 1.700 1.300 2.700 2.800 2.700 1 0 1.700-.5 2.700-.5s1.700.5 2.700.5c1.500 0 2.800-1 2.800-2.700C17.500 15 15 12 12 12z"/><path d="M5 10.500v1M9 5.500v1.500M15 5.500V7M19 10.500v1" stroke-width="3"/>"#,
}

impl AssetSource for Icons {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        Ok(path
            .strip_prefix("icons/")
            .and_then(body)
            .map(|svg| Cow::Borrowed(svg.as_bytes())))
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
