use gpui::{Hsla, rgb, rgba};

fn c(hex: u32) -> Hsla {
    rgb(hex).into()
}

pub fn side() -> Hsla {
    c(0x1B1B1B)
}
pub fn page() -> Hsla {
    c(0x151515)
}
pub fn field() -> Hsla {
    c(0x131313)
}
pub fn active() -> Hsla {
    c(0x2B2B2B)
}
pub fn hover() -> Hsla {
    c(0x242424)
}
pub fn line() -> Hsla {
    c(0x2A2A2A)
}
pub fn text() -> Hsla {
    c(0xEDEDED)
}
pub fn soft() -> Hsla {
    c(0xB6B6B6)
}
pub fn dim() -> Hsla {
    c(0x8C8C8C)
}
/// Haritanın üstünde duran çubuk ve kartlar.
pub fn float() -> Hsla {
    rgba(0x262724F2).into()
}
/// Açılır menüler; altındaki yazılar görünmesin diye tam örter.
pub fn panel() -> Hsla {
    c(0x262724)
}
pub fn float_hover() -> Hsla {
    c(0x363733)
}
pub fn green() -> Hsla {
    c(0x7CC142)
}
pub fn orange() -> Hsla {
    c(0xF28C28)
}
pub fn red() -> Hsla {
    c(0xE5533D)
}
