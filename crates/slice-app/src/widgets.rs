//! Paylaşılan küçük parçalar.

use std::sync::Arc;

use gpui::{
    AnyView, App, Context, Div, ElementId, FontWeight, Hsla, IntoElement, ObjectFit, Render,
    RenderImage, SharedString, Stateful, Window, div, img, prelude::*, px,
};

use crate::{icons::icon, theme};

struct Tip(SharedString);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(8.))
            .py(px(3.))
            .rounded(px(5.))
            .bg(theme::active())
            .font_family("Inter")
            .text_size(px(12.))
            .text_color(theme::text())
            .child(self.0.clone())
    }
}

pub fn tip(label: &'static str) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    move |_, cx| cx.new(|_| Tip(label.into())).into()
}

pub fn small(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(12.))
        .line_height(px(16.))
        .text_color(theme::dim())
        .child(text.into())
}

pub fn name(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(13.))
        .line_height(px(18.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme::text())
        .child(text.into())
}

pub fn face(image: &Arc<RenderImage>, side: f32) -> gpui::Img {
    img(image.clone())
        .size(px(side))
        .flex_none()
        .rounded_full()
        .object_fit(ObjectFit::Cover)
}

/// Simge düğmesi. Kapalı katmanlar soluk durur.
pub fn glyph(
    id: impl Into<ElementId>,
    icon_name: &'static str,
    label: &'static str,
    color: Hsla,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(26.))
        .rounded(px(5.))
        .cursor_pointer()
        .hover(|s| s.bg(theme::float_hover()))
        .tooltip(tip(label))
        .child(icon(icon_name, 15., color))
}

pub fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    main: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .h(px(30.))
        .px(px(12.))
        .rounded(px(6.))
        .cursor_pointer()
        .bg(if main { theme::text() } else { theme::active() })
        .text_color(if main { theme::field() } else { theme::text() })
        .hover(|s| s.opacity(0.85))
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .child(label.into())
}

pub fn switch(id: impl Into<ElementId>, on: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .w(px(34.))
        .h(px(20.))
        .p(px(2.))
        .rounded_full()
        .cursor_pointer()
        .bg(if on { theme::green() } else { theme::active() })
        .when(on, |d| d.justify_end())
        .child(div().size(px(16.)).rounded_full().bg(if on {
            theme::field()
        } else {
            theme::dim()
        }))
}
