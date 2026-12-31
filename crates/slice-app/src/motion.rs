//! Ortak hareketler. Sistemde "hareketi azalt" açıksa GPUI bunları kendisi durdurur.

use std::time::Duration;

use gpui::{
    Animation, AnimationExt, Div, ElementId, IntoElement, SpringAnimation, SpringConfig, div,
    prelude::*, px,
};

/// Düğme, kaydırmalı seçim, dock.
pub const LIVELY: SpringConfig = SpringConfig::new(420.0, 30.0, 1.0);
/// Sürgü dolusu: fareyi geride bırakmayacak kadar hızlı.
pub const TIGHT: SpringConfig = SpringConfig::new(900.0, 52.0, 1.0);
/// İlerleme çubuğu.
pub const CALM: SpringConfig = SpringConfig::new(60.0, 15.0, 1.0);

/// Belirirken aşağıdan hafifçe yükselir. `order` sırası gelen kart biraz sonra başlar.
/// Kimlik değişince baştan oynar. Kutu `relative` olmalı.
pub fn rise<E>(element: E, id: impl Into<ElementId>, order: usize) -> impl IntoElement
where
    E: IntoElement + gpui::Styled + 'static,
{
    let (delay, length) = (order as f32 * 34.0, 340.0);
    let whole = delay + length;
    let motion = Animation::new(Duration::from_millis(whole as u64)).with_easing(move |t| {
        let t = ((t * whole - delay) / length).clamp(0.0, 1.0);
        1.0 - (1.0 - t).powi(4)
    });
    element.with_animation(id, motion, |e, t| {
        e.opacity(t.clamp(0.0, 1.0)).top(px(18.0 * (1.0 - t)))
    })
}

/// Yandan kayarak gelir: `way` 1 sağdan, -1 soldan. Kimlik değişince baştan oynar.
pub fn slide<E>(element: E, id: impl Into<ElementId>, way: f32) -> impl IntoElement
where
    E: IntoElement + gpui::Styled + 'static,
{
    let ease = |t: f32| 1.0 - (1.0 - t).powi(4);
    let motion = Animation::new(Duration::from_millis(320)).with_easing(ease);
    element.with_animation(id, motion, move |e, t| {
        e.opacity(t.clamp(0.0, 1.0))
            .left(px(46.0 * way * (1.0 - t)))
    })
}

/// Yan yana `count` seçenekten `index`'in arkasındaki kayan zemin. İlk çocuk olmalı.
pub fn thumb(
    id: impl Into<ElementId>,
    index: usize,
    count: usize,
    color: gpui::Hsla,
    radius: f32,
) -> impl IntoElement {
    let wide = 1.0 / count as f32;
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .w(gpui::relative(wide))
        .rounded(px(radius))
        .bg(color)
        .with_spring(
            id,
            SpringAnimation::new(LIVELY).to(index as f32),
            move |d, at| d.left(gpui::relative(at * wide)),
        )
}

/// Yatay dolu kısım.
pub fn filled(
    d: Div,
    id: impl Into<ElementId>,
    part: f32,
    spring: SpringConfig,
) -> impl IntoElement {
    d.with_spring(
        id,
        SpringAnimation::new(spring)
            .to(part.clamp(0.0, 1.0))
            .with_epsilon(0.001),
        |d, part| d.w(gpui::relative(part.clamp(0.0, 1.0))),
    )
}

/// Aşağıdan yukarı dolu kısım.
pub fn raised(d: Div, id: impl Into<ElementId>, part: f32) -> impl IntoElement {
    d.with_spring(
        id,
        SpringAnimation::new(TIGHT)
            .to(part.clamp(0.0, 1.0))
            .with_epsilon(0.001),
        |d, part| d.h(gpui::relative(part.clamp(0.0, 1.0))),
    )
}

/// 0 ile 1 arasında yumuşakça belirip kaybolan katman.
pub fn shown(d: Div, id: impl Into<ElementId>, on: bool) -> impl IntoElement {
    d.with_spring(
        id,
        SpringAnimation::new(LIVELY)
            .to(if on { 1.0 } else { 0.0 })
            .with_epsilon(0.004),
        |d, v| d.opacity(v.clamp(0.0, 1.0)),
    )
}
