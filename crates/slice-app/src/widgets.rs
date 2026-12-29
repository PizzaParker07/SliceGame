//! Sayfaların paylaştığı küçük parçalar.

use std::sync::Arc;

use gpui::{
    AnyView, App, Context, Div, ElementId, FontWeight, IntoElement, ObjectFit, Pixels, Render,
    RenderImage, SharedString, Stateful, Window, bounds, canvas, div, fill, img, point, prelude::*,
    px, size,
};

use crate::{icons::icon, theme::Theme};

struct Tip(SharedString, Theme);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(9.))
            .py(px(4.))
            .rounded(px(7.))
            .bg(self.1.head())
            .border_1()
            .border_color(self.1.wash(0.2))
            .font_family("Geist")
            .text_size(px(12.))
            .text_color(self.1.text())
            .child(self.0.clone())
    }
}

fn tip(label: &'static str, t: Theme) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    move |_, cx| cx.new(|_| Tip(label.into(), t)).into()
}

pub fn small(text: impl Into<SharedString>, t: Theme) -> Div {
    div()
        .text_size(px(12.))
        .line_height(px(16.))
        .text_color(t.dim())
        .child(text.into())
}

pub fn strong(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(14.))
        .font_weight(FontWeight::MEDIUM)
        .child(text.into())
}

/// Tek ana eylem: dolu vurgu rengi.
pub fn primary(
    id: &'static str,
    glyph: &'static str,
    label: impl Into<SharedString>,
    t: Theme,
) -> Stateful<Div> {
    div()
        .id(id)
        .occlude()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(8.))
        .h(px(32.))
        .px(px(14.))
        .rounded(px(9.))
        .bg(t.accent())
        .hover(|s| s.opacity(0.88))
        .active(|s| s.opacity(0.7))
        .cursor_pointer()
        .text_size(px(14.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(t.on_accent())
        .child(icon(glyph, px(15.)).text_color(t.on_accent()))
        .child(label.into())
}

/// İnce çerçeveli simge düğmesi; ana eylemin yanına.
pub fn outlined(
    id: impl Into<ElementId>,
    glyph: &'static str,
    label: &'static str,
    on: bool,
    t: Theme,
) -> Stateful<Div> {
    plain(id, glyph, label, on, t)
        .w(px(38.))
        .border_1()
        .border_color(t.wash(if on { 0.30 } else { 0.16 }))
}

/// Çerçevesiz simge düğmesi.
pub fn plain(
    id: impl Into<ElementId>,
    glyph: &'static str,
    label: &'static str,
    on: bool,
    t: Theme,
) -> Stateful<Div> {
    div()
        .id(id)
        .occlude()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(32.))
        .rounded(px(9.))
        .when(on, |d| d.bg(t.wash(0.16)))
        .hover(|s| s.bg(t.wash(0.12)))
        .active(|s| s.opacity(0.7))
        .cursor_pointer()
        .tooltip(tip(label, t))
        .child(icon(glyph, px(16.)).text_color(if on { t.accent() } else { t.text() }))
}

pub fn switch(id: impl Into<ElementId>, on: bool, t: Theme) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .w(px(38.))
        .h(px(22.))
        .p(px(3.))
        .rounded_full()
        .cursor_pointer()
        .bg(if on { t.accent() } else { t.wash(0.16) })
        .when(on, |d| d.justify_end())
        .child(
            div()
                .size(px(16.))
                .rounded_full()
                .bg(if on { t.on_accent() } else { t.dim() }),
        )
}

pub fn bar(fraction: f32, t: Theme) -> Div {
    div()
        .h(px(3.))
        .w_full()
        .rounded_full()
        .bg(t.wash(0.15))
        .child(
            div()
                .h_full()
                .rounded_full()
                .bg(t.accent())
                .w(gpui::relative(fraction.clamp(0.0, 1.0))),
        )
}

/// Sunucunun küçük görseli: kendi adasının havadan görünüşü.
pub fn cover(image: Option<&Arc<RenderImage>>, side: Pixels, radius: Pixels, t: Theme) -> Div {
    div()
        .flex_none()
        .size(side)
        .rounded(radius)
        .bg(t.head())
        .children(image.map(|i| {
            img(i.clone())
                .size(side)
                .rounded(radius)
                .object_fit(ObjectFit::Cover)
        }))
}

/// İsimden üretilen simetrik piksel desen.
fn pattern(name: &str) -> [[u8; 5]; 5] {
    let mut h = name.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
        (h ^ b as u64).wrapping_mul(0x0100_0000_01b3)
    });
    h ^= h >> 29;
    let mut out = [[0; 5]; 5];
    for (y, row) in out.iter_mut().enumerate() {
        for x in 0..3 {
            let v = (h >> ((y * 3 + x) * 3)) & 7;
            let shade = match v {
                0..=2 => 0,
                3..=5 => 1,
                _ => 2,
            };
            row[x] = shade;
            row[4 - x] = shade;
        }
    }
    out
}

/// Desenin kendisi; `inset` kenardan boşluk oranı.
fn pixels(name: &'static str, inset: f32, t: Theme) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |area, _, window, _| {
            let inset = area.size.width * inset;
            let cell = (area.size.width - inset * 2.) / 5.;
            for (y, row) in pattern(name).iter().enumerate() {
                for (x, shade) in row.iter().enumerate().filter(|(_, s)| **s > 0) {
                    let at = point(
                        area.origin.x + inset + cell * x as f32,
                        area.origin.y + inset + cell * y as f32,
                    );
                    let color = t.wash(if *shade == 2 { 0.95 } else { 0.42 });
                    window.paint_quad(fill(bounds(at, size(cell, cell)), color));
                }
            }
        },
    )
    .size_full()
}

pub fn avatar(name: &'static str, side: Pixels, t: Theme) -> Div {
    div()
        .flex_none()
        .size(side)
        .rounded(px(7.))
        .bg(t.wash(0.13))
        .child(pixels(name, 0.17, t))
}

/// Haritadaki yuvarlak avatar. `on` seçili ya da takip edilen oyuncu.
pub fn marker(name: &'static str, side: Pixels, on: bool, t: Theme) -> Div {
    div()
        .flex_none()
        .size(side)
        .rounded_full()
        .bg(t.head())
        .border(px(if on { 2. } else { 1.5 }))
        .border_color(if on { t.accent() } else { t.wash(0.55) })
        .child(pixels(name, 0.24, t))
}

#[cfg(test)]
mod tests {
    use super::pattern;

    #[test]
    fn avatars_are_symmetric_and_differ() {
        let a = pattern("Baran");
        assert!(a.iter().all(|r| r[0] == r[4] && r[1] == r[3]));
        assert_ne!(a, pattern("Mira"));
        assert!(
            crate::data::PLAYERS
                .iter()
                .all(|n| pattern(n).iter().flatten().any(|s| *s > 0))
        );
    }
}
