use gpui::{Hsla, rgb};

/// Haritanın eridiği zemin; `slice_map::View::background` ile aynı olmalı.
pub const GROUND: u32 = 0x111213;
pub const PANEL: u32 = 0x1A1B1D;
pub const RAISED: u32 = 0x25272A;
pub const LINE: u32 = 0x2E3034;
pub const TEXT: u32 = 0xF2F0EB;
pub const DIM: u32 = 0xA3A4A6;
pub const ACCENT: u32 = 0xFF5A36;
pub const GOOD: u32 = 0x5CCBB0;
pub const WARN: u32 = 0xF2C14E;

pub fn c(hex: u32) -> Hsla {
    rgb(hex).into()
}

pub fn a(hex: u32, alpha: f32) -> Hsla {
    c(hex).opacity(alpha)
}
