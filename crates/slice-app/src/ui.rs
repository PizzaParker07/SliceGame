//! Ekranların paylaştığı parçalar.

use gpui::{
    AnimationExt, AnyView, App, Bounds, Context, Corners, Div, ElementId, FontWeight, Hsla,
    IntoElement, ObjectFit, Pixels, Render, SharedString, SpringAnimation, Stateful, Window,
    bounds, canvas, div, fill, img, point, prelude::*, px, rgb, rgba, size,
};

use crate::{
    art::{Art, Icon, Picture},
    data::Stack,
    icons::icon,
    map::Spot,
    motion::{CALM, LIVELY, filled, shown},
    sound::Taps,
};

pub fn c(hex: u32) -> Hsla {
    rgb(hex).into()
}
pub const LIME: u32 = 0x7DDB4F;
pub const AMBER: u32 = 0xFFB03A;
pub const RED: u32 = 0xFF4B3A;
pub fn white(alpha: f32) -> Hsla {
    gpui::white().opacity(alpha)
}
pub fn ink() -> Hsla {
    c(0x14180F)
}

struct Tip(SharedString);
impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(11.))
            .py(px(4.))
            .rounded(px(11.))
            .bg(rgba(0x10140EF2))
            .font_family("Geist")
            .text_size(px(13.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(gpui::white())
            .child(self.0.clone())
    }
}
pub fn tip(label: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let label = label.into();
    move |_, cx| cx.new(|_| Tip(label.clone())).into()
}

pub fn text(size: f32, weight: FontWeight, value: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(size))
        .line_height(px(size * 1.25))
        .font_weight(weight)
        .child(value.into())
}
pub fn bold(size: f32, value: impl Into<SharedString>) -> Div {
    text(size, FontWeight::SEMIBOLD, value)
}
pub fn soft(size: f32, value: impl Into<SharedString>) -> Div {
    text(size, FontWeight::MEDIUM, value).text_color(white(0.75))
}

/// Yuvarlatılmış hap düğme.
pub fn pill(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    color: Hsla,
    ink: Hsla,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(9.))
        .h(px(50.))
        .px(px(22.))
        .rounded(px(17.))
        .bg(color)
        .text_color(ink)
        .text_size(px(16.))
        .font_weight(FontWeight::SEMIBOLD)
        .whitespace_nowrap()
        .cursor_pointer()
        .taps()
        .hover(|s| s.opacity(0.86))
        .active(|s| s.opacity(0.7))
        .child(label.into())
}
pub fn round(
    id: impl Into<ElementId>,
    glyph: &'static str,
    label: &'static str,
    color: Hsla,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(50.))
        .rounded(px(17.))
        .bg(color)
        .cursor_pointer()
        .taps()
        .hover(|s| s.opacity(0.86))
        .tooltip(tip(label))
        .child(icon(glyph, 20., gpui::white()))
}
pub fn switch(id: impl Into<ElementId>, on: bool, accent: Hsla) -> Stateful<Div> {
    let knob = SpringAnimation::new(LIVELY).to(if on { 1.0 } else { 0.0 });
    div()
        .id(id)
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .w(px(58.))
        .h(px(34.))
        .p(px(3.))
        .rounded_full()
        .cursor_pointer()
        .taps()
        .bg(white(0.2))
        .child(shown(
            div().absolute().inset_0().rounded_full().bg(accent),
            "on",
            on,
        ))
        .child(
            div()
                .relative()
                .size(px(28.))
                .rounded_full()
                .bg(gpui::white())
                .with_spring("knob", knob, |d, at| d.left(px(24.0 * at))),
        )
}
/// `id` aynı ekrandaki öteki çubuklardan ayırır.
pub fn bar(id: impl Into<ElementId>, part: f32, height: f32, color: Hsla) -> Div {
    div()
        .h(px(height))
        .w_full()
        .rounded_full()
        .bg(white(0.18))
        .child(filled(
            div().h_full().rounded_full().bg(color),
            id,
            part,
            CALM,
        ))
}

pub fn head(face: &Picture, side: f32) -> gpui::Img {
    img(face.clone())
        .size(px(side))
        .flex_none()
        .rounded(px(side * 0.2))
        .object_fit(ObjectFit::Cover)
}
/// On kalp ya da on but.
pub fn meter(full: &Picture, empty: &Picture, value: Option<usize>, side: f32) -> Div {
    let Some(value) = value else { return div() };
    div()
        .flex()
        .flex_none()
        .gap(px(side * 0.17))
        .children((0..10).map(|i| {
            img(if i < value {
                full.clone()
            } else {
                empty.clone()
            })
            .size(px(side))
        }))
}
pub fn tally(count: u32) -> Div {
    div()
        .absolute()
        .right(px(6.))
        .bottom(px(2.))
        .child(bold(13., count.to_string()).whitespace_nowrap())
}
pub fn slot(art: &Art, item: Option<&Stack>, side: f32, tone: f32) -> Div {
    div()
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(side))
        .rounded(px(side * 0.18))
        .bg(white(tone))
        .when_some(item, |d, item| {
            let count = item.count;
            match art.icon(&item.key) {
                Icon::Ready(real) => {
                    let real = img(real)
                        .size(px(side * 0.74))
                        .object_fit(ObjectFit::Contain);
                    return d
                        .child(real)
                        .when(count > 1 && side > 45.0, |d| d.child(tally(count)));
                }
                // Birazdan gelir; o arada ad yazıp sonra değiştirmek göz yorar.
                Icon::Waiting => {
                    return d.when(count > 1 && side > 45.0, |d| d.child(tally(count)));
                }
                Icon::Missing => {}
            }
            match item.thing {
                Some(thing) => d.child(
                    img(art.thing(thing).clone())
                        .size(px(side * 0.6))
                        .object_fit(ObjectFit::Contain),
                ),
                // Resmi olmayan eşya: adı, dar yuvada adının başı.
                None if side > 45.0 => d.child(
                    bold(11., item.name.clone())
                        .w_full()
                        .px(px(4.))
                        .text_center()
                        .line_height(px(13.)),
                ),
                None => {
                    let short: String = item.name.chars().take(3).collect();
                    d.child(bold(11., short))
                }
            }
            .when(count > 1 && side > 45.0, |d| d.child(tally(count)))
        })
}

/// Üst üste duran iki resim; ikisi de yoksa boş kutu.
pub fn crops(
    (pictures, middle, wide): ([Option<Picture>; 2], Spot, f32),
    radius: f32,
) -> Vec<impl IntoElement> {
    let mut all: Vec<_> = pictures.into_iter().flatten().map(Some).collect();
    if all.is_empty() {
        all.push(None);
    }
    all.into_iter()
        .map(|p| crop(p, middle, wide, radius))
        .collect()
}

/// Haritanın bir parçası: `middle` (0..1) kutunun ortasına gelir, `wide` bütün haritanın eni.
pub fn crop(picture: Option<Picture>, middle: Spot, wide: f32, radius: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |area: Bounds<Pixels>, _, window, _| {
            let Some(picture) = picture else {
                window.paint_quad(fill(area, white(0.06)).corner_radii(px(radius)));
                return;
            };
            let real = picture.size(0);
            let whole = size(
                px(wide),
                px(wide * real.height.0 as f32 / real.width.0 as f32),
            );
            let at = |a: Pixels, room: Pixels, whole: Pixels, part: f32| {
                a + (room * 0.5 - whole * part).clamp(room.min(whole) - whole, px(0.))
            };
            let origin = point(
                at(area.origin.x, area.size.width, whole.width, middle.0),
                at(area.origin.y, area.size.height, whole.height, middle.1),
            );
            let _ = window.paint_image(
                area,
                bounds(origin, whole),
                Corners::all(px(radius)),
                picture,
                0,
                false,
            );
        },
    )
    .absolute()
    .size_full()
}

/// Resmin altını yazı için karartır.
pub fn shade(radius: f32) -> impl IntoElement {
    div()
        .absolute()
        .inset_0()
        .rounded(px(radius))
        .bg(gpui::linear_gradient(
            180.,
            gpui::linear_color_stop(gpui::black().opacity(0.0), 0.3),
            gpui::linear_color_stop(gpui::black().opacity(0.9), 0.85),
        ))
}
