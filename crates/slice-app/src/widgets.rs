//! Sayfaların paylaştığı küçük parçalar.

use gpui::{
    App, Div, ElementId, FontWeight, IntoElement, PathBuilder, SharedString, Stateful, Window,
    canvas, div, point, prelude::*, px,
};

use crate::{
    icons::icon,
    theme::{self, a, c},
};

pub fn panel() -> Div {
    div()
        .bg(c(theme::PANEL))
        .rounded(px(14.))
        .border_1()
        .border_color(c(theme::LINE))
}

pub fn heading(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(15.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(text.into())
}

pub fn dim(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(13.))
        .text_color(c(theme::DIM))
        .child(text.into())
}

/// Simgeli düğme. `strong` tek ana eylem içindir.
pub fn button(
    id: impl Into<ElementId>,
    glyph: &'static str,
    label: impl Into<SharedString>,
    strong: bool,
) -> Stateful<Div> {
    let (bg, hover, text) = if strong {
        (c(theme::ACCENT), c(0xFF734F), c(0x1C0B06))
    } else {
        (c(theme::RAISED), c(0x33363A), c(theme::TEXT))
    };
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(7.))
        .h(px(36.))
        .px(px(13.))
        .rounded(px(9.))
        .bg(bg)
        .hover(move |s| s.bg(hover))
        .active(|s| s.opacity(0.8))
        .cursor_pointer()
        .text_size(px(14.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(text)
        .child(icon(glyph, px(16.)).text_color(text))
        .child(label.into())
}

pub fn icon_button(id: impl Into<ElementId>, glyph: &'static str, on: bool) -> Stateful<Div> {
    let color = if on { c(theme::TEXT) } else { c(theme::DIM) };
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(34.))
        .rounded(px(9.))
        .when(on, |d| d.bg(c(0x33363A)))
        .hover(|s| s.bg(c(theme::RAISED)))
        .cursor_pointer()
        .child(icon(glyph, px(18.)).text_color(color))
}

pub fn switch(id: impl Into<ElementId>, on: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .w(px(44.))
        .h(px(26.))
        .p(px(3.))
        .rounded_full()
        .cursor_pointer()
        .when(on, |d| d.justify_end().bg(c(theme::ACCENT)))
        .when(!on, |d| d.bg(c(0x3A3D42)))
        .child(
            div()
                .size(px(20.))
                .rounded_full()
                .bg(c(if on { 0xFFFFFF } else { 0xB9BABC })),
        )
}

pub fn bar(fraction: f32, color: u32) -> Div {
    div()
        .h(px(5.))
        .w_full()
        .rounded_full()
        .bg(c(0x33363A))
        .child(
            div()
                .h_full()
                .rounded_full()
                .bg(c(color))
                .w(gpui::relative(fraction.clamp(0.0, 1.0))),
        )
}

pub fn dot(color: u32) -> Div {
    div().size(px(8.)).flex_none().rounded_full().bg(c(color))
}

/// Altı dolu çizgi grafik. Değerler 0..1.
pub fn sparkline(values: Vec<f32>, color: u32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window: &mut Window, _: &mut App| {
            if values.len() < 2 {
                return;
            }
            let at = |i: usize| {
                let x = i as f32 / (values.len() - 1) as f32;
                let y = 1.0 - values[i].clamp(0.0, 1.0);
                point(
                    bounds.origin.x + bounds.size.width * x,
                    bounds.origin.y + px(1.) + (bounds.size.height - px(2.)) * y,
                )
            };
            let mut line = PathBuilder::stroke(px(1.75));
            let mut area = PathBuilder::fill();
            area.move_to(bounds.bottom_left());
            line.move_to(at(0));
            area.line_to(at(0));
            for i in 1..values.len() {
                line.line_to(at(i));
                area.line_to(at(i));
            }
            area.line_to(bounds.bottom_right());
            area.close();
            if let Ok(path) = area.build() {
                window.paint_path(path, a(color, 0.16));
            }
            if let Ok(path) = line.build() {
                window.paint_path(path, c(color));
            }
        },
    )
    .size_full()
}
