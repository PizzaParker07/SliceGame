//! Oyuncular ekranı: solda oyundakiler, sağda seçilenin kimliği, durumu ve envanteri.

use gpui::{
    AnyElement, Context, Div, FontWeight, IntoElement, MouseButton, MouseDownEvent, ObjectFit,
    Stateful, Window, div, img, prelude::*, px, relative,
};
use slice_proto::Ask;

use crate::{
    data::{MODES, Person},
    icons::icon,
    live::{Wait, older},
    motion::{TIGHT, filled, rise},
    pages::{SILENT, span},
    shell::{Grab, Shell},
    sound::{self, Sound, Taps},
    ui::{LIME, RED, bold, c, head, pill, round, soft, tip, white},
};

/// Canı, suyu ve açlığı gösteren sürgülerin izi `tracks`'te buradan başlar.
pub const VITALS: usize = 6;

/// Bir durum: adı, simgesi, rengi, en çoğu.
#[derive(Clone, Copy)]
pub struct Vital {
    pub name: &'static str,
    pub glyph: &'static str,
    pub color: u32,
    pub most: f32,
}

const RUST: [Vital; 3] = [
    Vital {
        name: "Can",
        glyph: "heartbeat",
        color: 0x8CC152,
        most: 100.0,
    },
    Vital {
        name: "Su",
        glyph: "drop",
        color: 0x4AA3DF,
        most: 250.0,
    },
    Vital {
        name: "Kalori",
        glyph: "fork-knife",
        color: 0xE58A3C,
        most: 500.0,
    },
];
const MINECRAFT: [Vital; 2] = [
    Vital {
        name: "Can",
        glyph: "heartbeat",
        color: 0xF0493E,
        most: 20.0,
    },
    Vital {
        name: "Açlık",
        glyph: "fork-knife",
        color: 0xD98B3A,
        most: 20.0,
    },
];

pub fn vitals(rust: bool) -> &'static [Vital] {
    if rust { &RUST } else { &MINECRAFT }
}

impl Person {
    /// `vitals` sırasıyla.
    pub fn vital(&self, rust: bool, which: usize) -> Option<f32> {
        match (rust, which) {
            (_, 0) => self.health,
            (true, 1) => self.water.map(|w| w as f32),
            _ => self.kcal.map(|f| f as f32),
        }
    }

    fn set_vital(&mut self, rust: bool, which: usize, value: f32) {
        match (rust, which) {
            (_, 0) => self.health = Some(value),
            (true, 1) => self.water = Some(value as u32),
            _ => self.kcal = Some(value as u32),
        }
    }
}

/// Sürgüdeki yer → değer. Can sıfıra indirilmez: oyuncuyu öldürmek ayrı bir iştir.
fn picked(vital: &Vital, which: usize, part: f32) -> f32 {
    let least = if which == 0 { 1.0 } else { 0.0 };
    (part * vital.most).round().clamp(least, vital.most)
}

impl Shell {
    /// Sürgü bırakılınca.
    pub fn send_vital(&mut self) {
        let (Some((which, part)), Some(i)) = (self.vital.take(), self.person_shown()) else {
            return;
        };
        let rust = self.on_rust();
        let Some(vital) = vitals(rust).get(which) else {
            return;
        };
        let value = picked(vital, which, part);
        let Some(player) = self.player_id(i) else {
            return;
        };
        self.people[i].set_vital(rust, which, value);
        sound::play(Sound::Tap);
        let food = which == if rust { 2 } else { 1 };
        self.bag_order(|server| Ask::SetVitals {
            server,
            player,
            health: (which == 0).then_some(value),
            food: food.then_some(value as u32),
            water: (rust && which == 1).then_some(value as u32),
        });
    }

    /// Ekranda kimin ayrıntısı açık?
    pub fn person_shown(&self) -> Option<usize> {
        let here = |i: &usize| !self.gone.contains(i);
        self.selected.filter(here).or(self.longest())
    }

    /// Durum çubukları; sürüklenince değişir. `tall`: haritadaki küçük kartta ince.
    pub fn vital_bars(&self, i: usize, tall: f32, cx: &mut Context<Self>) -> Div {
        let rust = self.on_rust();
        let live = self.live.is_some();
        let bars = vitals(rust).iter().enumerate().map(|(n, vital)| {
            let real = self.people[i].vital(rust, n);
            let drag = self.vital.filter(|(of, _)| *of == n);
            let value = drag.map_or(real, |(_, part)| Some(picked(vital, n, part)));
            let part = value.map_or(0.0, |v| v / vital.most);
            let text = value.map_or("–".into(), |v| format!("{v:.0}"));
            div()
                .id(("vital", n))
                .relative()
                .flex()
                .items_center()
                .h(px(tall))
                .rounded(px(tall * 0.36))
                .overflow_hidden()
                .bg(white(0.12))
                .when(value.is_none(), |d| d.opacity(0.5))
                .when(live && value.is_some(), |d| {
                    d.cursor_ew_resize()
                        .tooltip(tip(format!("{}: sürükleyip değiştir", vital.name)))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                                this.grab = Some(Grab::Vital(n));
                                this.drag(e.position, cx);
                                cx.stop_propagation();
                            }),
                        )
                })
                .child(self.track(VITALS + n))
                .child(filled(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .rounded(px(tall * 0.36))
                        .bg(c(vital.color)),
                    ("vital-fill", n),
                    part,
                    TIGHT,
                ))
                .child(
                    div()
                        .relative()
                        .flex()
                        .flex_1()
                        .items_center()
                        .gap(px(8.))
                        .px(px(11.))
                        .child(icon(vital.glyph, tall * 0.52, gpui::white()))
                        .child(bold(tall * 0.46, vital.name).flex_1().min_w_0().truncate())
                        .child(bold(tall * 0.5, text)),
                )
        });
        let bars: Vec<_> = bars.collect();
        div()
            .relative()
            .flex()
            .flex_col()
            .gap(px(6.))
            .children(bars)
    }

    /// Solda oyundakiler.
    fn roster(&self, shown: usize, online: &[usize], cx: &mut Context<Self>) -> Div {
        let rust = self.on_rust();
        let rows = online.iter().map(|&p| {
            let person = &self.people[p];
            let on = p == shown;
            let most = vitals(rust)[0].most;
            let health = person.health.map(|h| (h / most).clamp(0.0, 1.0));
            let tone = match health {
                Some(h) if h < 0.3 => c(RED),
                Some(h) if h < 0.6 => c(0xF2B134),
                _ => c(0x8CC152),
            };
            let about = match person.mode {
                Some(mode) if !rust => format!("{}, {}", MODES[mode], span(person.minutes)),
                _ => span(person.minutes),
            };
            div()
                .id(("row", p))
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(13.))
                .p(px(11.))
                .rounded(px(19.))
                .cursor_pointer()
                .taps()
                .when(on, |d| d.bg(white(0.18)))
                .when(!on, |d| d.hover(|s| s.bg(white(0.09))))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.selected != Some(p) {
                        (this.carry, this.aim, this.vital) = (None, None, None);
                    }
                    this.selected = Some(p);
                    cx.notify();
                }))
                .child(self.portrait(p, 48.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .flex()
                                .justify_between()
                                .gap(px(8.))
                                .child(bold(16.5, person.name.clone()).truncate())
                                .child(soft(14., self.whereabouts(p)).flex_none()),
                        )
                        .child(soft(13.5, about).truncate())
                        .children(health.map(|h| {
                            div()
                                .mt(px(6.))
                                .h(px(4.))
                                .rounded_full()
                                .bg(white(0.16))
                                .child(div().h_full().w(relative(h)).rounded_full().bg(tone))
                        })),
                )
        });
        let rows: Vec<_> = rows.collect();
        self.glass(26.)
            .relative()
            .w(px(312.))
            .flex_none()
            .h_full()
            .p(px(11.))
            .flex()
            .flex_col()
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_between()
                    .px(px(11.))
                    .pt(px(8.))
                    .pb(px(11.))
                    .child(bold(18., "Oyunda"))
                    .child(
                        div()
                            .px(px(11.))
                            .py(px(3.))
                            .rounded_full()
                            .bg(self.accent())
                            .text_color(c(0x10200A))
                            .child(bold(14., online.len().to_string())),
                    ),
            )
            .child(
                div()
                    .id("people")
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .overflow_y_scroll()
                    .children(rows),
            )
    }

    /// Minecraft'ta kare yüz, Rust'ta yuvarlak profil resmi.
    pub fn portrait(&self, i: usize, side: f32) -> AnyElement {
        if !self.on_rust() {
            return head(&self.art.faces[i], side).into_any_element();
        }
        img(self.art.faces[i].clone())
            .size(px(side))
            .flex_none()
            .rounded_full()
            .object_fit(ObjectFit::Cover)
            .into_any_element()
    }

    /// Adı altındaki küçük bilgiler.
    fn facts(&self, i: usize, cx: &mut Context<Self>) -> Div {
        let person = &self.people[i];
        let fact = |glyph: &'static str, text: String| {
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(icon(glyph, 15., white(0.62)))
                .child(soft(14.5, text).whitespace_nowrap())
        };
        let place = self.whereabouts(i);
        let steam = person.steam.clone().map(|id| {
            let copy = id.clone();
            div()
                .id("steam")
                .flex()
                .items_center()
                .gap(px(6.))
                .cursor_pointer()
                .taps()
                .hover(|s| s.opacity(0.7))
                .tooltip(tip(format!("SteamID: {id}. Tıkla, kopyala")))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let text = gpui::ClipboardItem::new_string(copy.clone());
                    cx.write_to_clipboard(text);
                    this.tell("SteamID kopyalandı");
                    cx.notify();
                }))
                .child(icon("identification-card", 16., white(0.62)))
                .child(soft(14.5, "SteamID"))
        });
        div()
            .flex()
            .flex_wrap()
            .gap_x(px(15.))
            .gap_y(px(4.))
            .mt(px(8.))
            .when(!place.is_empty(), |d| d.child(fact("map-pin", place)))
            .child(fact("hourglass-medium", span(person.minutes)))
            .children(person.ping.map(|p| fact("wifi-high", format!("{p} ms"))))
            .children(
                person
                    .level
                    .map(|l| fact("lightning", format!("Seviye {l}"))),
            )
            .children(steam)
    }

    /// Üst kart: kim, nasıl, ne yapılabilir.
    fn hero(&self, i: usize, mute: bool, cx: &mut Context<Self>) -> Div {
        let person = &self.people[i];
        let wide = self.area.0 > 1250.0;
        let see = (!mute && person.placed).then(|| {
            let go = cx.listener(move |this, _: &gpui::ClickEvent, _, cx| {
                this.show(i);
                cx.notify();
            });
            if wide {
                pill("see", "Haritada gör", self.accent(), c(0x10200A)).on_click(go)
            } else {
                round("see", "map-trifold", "Haritada gör", white(0.18)).on_click(go)
            }
        });
        self.glass(28.)
            .relative()
            .flex_none()
            .p(px(20.))
            .flex()
            .items_center()
            .gap(px(20.))
            .child(self.portrait(i, 96.))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w(px(170.))
                    .child(
                        div()
                            .text_size(px(36.))
                            .line_height(px(40.))
                            .font_weight(FontWeight::BOLD)
                            .truncate()
                            .child(person.name.clone()),
                    )
                    .child(self.facts(i, cx)),
            )
            .when(!mute, |d| {
                d.child(self.vital_bars(i, 28., cx).w(px(250.)).flex_none())
            })
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(9.))
                    .children(see)
                    .child(self.person_buttons(i, cx)),
            )
    }

    pub fn players_page(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let mut online: Vec<_> = self.online().collect();
        let Some(i) = self.person_shown().filter(|_| !online.is_empty()) else {
            return self.nobody_here(cx);
        };
        online.sort_by_key(|i| std::cmp::Reverse(self.people[*i].minutes));
        let server = self.live.as_ref().and_then(|l| l.server());
        let mute = !self.on_rust() && server.is_some_and(|s| older(&s.minecraft, 13));
        let roster = self.roster(i, &online, cx);
        let hero = self.hero(i, mute, cx);
        let small = self.small_desk(i, cx);
        let gifts = self.gift_desk(i, window, cx);
        let body = if mute {
            self.glass(28.)
                .relative()
                .p(px(26.))
                .child(soft(17., SILENT).relative())
                .into_any_element()
        } else if let Some(gifts) = gifts {
            let card = self.glass(28.).relative().flex_1().min_h_0().p(px(22.));
            card.flex()
                .flex_col()
                .child(gifts.mt_0())
                .into_any_element()
        } else {
            self.bag_page(i, window, cx)
        };
        let name = self.people[i].name.clone();
        let right = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(rise(
                hero,
                gpui::ElementId::Name(format!("hero-{name}").into()),
                0,
            ))
            .children(small)
            .child(body);
        div()
            .absolute()
            .top(px(108.))
            .bottom(px(142.))
            .left_0()
            .right_0()
            .px(px(32.))
            .flex()
            .justify_center()
            .child(
                div()
                    .w_full()
                    .max_w(px(1500.))
                    .h_full()
                    .flex()
                    .gap(px(14.))
                    .child(roster)
                    .child(right),
            )
            .into_any_element()
    }

    /// Kimse yokken de bir iş yaptırır.
    fn nobody_here(&self, cx: &mut Context<Self>) -> AnyElement {
        let open = self.live.is_some();
        let invite: Option<Stateful<Div>> = open.then(|| {
            pill("nobody-invite", "Arkadaşını çağır", c(LIME), c(0x10200A)).on_click(cx.listener(
                |this, _, _, cx| {
                    this.open_invite();
                    cx.notify();
                },
            ))
        });
        div()
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(13.))
            .child(icon("users", 54., white(0.5)))
            .child(
                div()
                    .text_size(px(36.))
                    .font_weight(FontWeight::BOLD)
                    .child("Şu an kimse yok"),
            )
            .child(soft(17., "Biri girince burada görünür"))
            .children(invite.map(|b| b.mt(px(8.))))
            .into_any_element()
    }
}

/// Bekleyen istek var mı; canlı değer araya girip sürgüyü geri çekmesin.
pub fn is_setting(waits: &std::collections::HashMap<u64, Wait>) -> bool {
    waits.values().any(|w| matches!(w, Wait::BagSet))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slider_never_kills() {
        assert_eq!(picked(&RUST[0], 0, 0.0), 1.0);
        assert_eq!(picked(&RUST[1], 1, 0.0), 0.0);
        assert_eq!(picked(&RUST[2], 2, 0.5), 250.0);
        assert_eq!(picked(&MINECRAFT[0], 0, 1.4), 20.0);
    }

    #[test]
    fn each_bar_reads_its_own_number() {
        let mut person = Person::stranger("Ada");
        for (which, value) in [(0, 60.0), (1, 120.0), (2, 400.0)] {
            person.set_vital(true, which, value);
            assert_eq!(person.vital(true, which), Some(value));
        }
        person.set_vital(false, 1, 14.0);
        assert_eq!((person.kcal, person.water), (Some(14), Some(120)));
    }
}
