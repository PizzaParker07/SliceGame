//! Haritadan sunucuyu kapatmak ve yeniden başlatmak.

use gpui::{AnyElement, Context, Div, IntoElement, div, prelude::*, px};
use slice_proto::{Ask, State};

use crate::{
    icons::icon,
    live::now_ms,
    motion::rise,
    shell::Shell,
    ui::{AMBER, LIME, RED, bold, c, pill, round, soft, white},
};

/// Onay bekleyen iş.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Power {
    Stop,
    Restart,
}

/// Bundan uzaktaki planlı yeniden başlatma haritada söylenmez.
const SOON_MS: u64 = 2 * 60 * 60 * 1000;

/// "3 dk", "45 sn".
fn left(ms: u64) -> String {
    match ms / 1000 {
        s @ 0..=90 => format!("{s} sn"),
        s => format!("{} dk", s.div_ceil(60)),
    }
}

impl Shell {
    pub fn server_open(&self) -> bool {
        let server = self.live.as_ref().and_then(|l| l.server());
        server.is_some_and(|s| matches!(s.state, State::Running { .. }))
    }

    fn do_power(&mut self, power: Power) {
        self.power = None;
        self.order(|server| match power {
            Power::Stop => Ask::Stop { server },
            Power::Restart => Ask::Restart { server },
        });
    }

    /// Sol alttaki kartın sonundaki iki düğme; yalnız sunucu açıkken.
    pub fn power_buttons(&self, cx: &mut Context<Self>) -> Option<Div> {
        if !self.server_open() {
            return None;
        }
        let one = |id: &'static str, glyph, label, power| {
            let on = self.power == Some(power);
            round(id, glyph, label, white(if on { 0.32 } else { 0.14 }))
                .size(px(48.))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.power = (this.power != Some(power)).then_some(power);
                    this.pulse = None;
                    cx.notify();
                }))
        };
        Some(
            div()
                .relative()
                .flex()
                .gap(px(8.))
                .child(one(
                    "map-restart",
                    "arrow-clockwise",
                    "Yeniden başlat",
                    Power::Restart,
                ))
                .child(one("map-stop", "power", "Sunucuyu kapat", Power::Stop)),
        )
    }

    /// Kartın üstünde açılan onay ya da geri sayım.
    pub fn power_card(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.server_open() {
            return None;
        }
        let body = match self.power {
            Some(power) => self.power_ask(power, cx),
            None if self.pulse.is_some() => return None,
            None => self.countdown(cx)?,
        };
        let place = div()
            .absolute()
            .left(px(28.))
            .bottom(px(self.low() + 98.))
            .child(rise(body, "power-card", 0));
        Some(place.into_any_element())
    }

    fn power_ask(&self, power: Power, cx: &mut Context<Self>) -> Div {
        let count = self.online().count();
        let (title, about, yes) = match power {
            Power::Stop => ("Sunucu kapatılsın mı?", "Dünya kaydedilir.", "Kapat"),
            Power::Restart => (
                "Yeniden başlatılsın mı?",
                "Dünya kaydedilir, sunucu hemen geri açılır.",
                "Yeniden başlat",
            ),
        };
        let about = match count {
            0 => format!("Şu an oyunda kimse yok. {about}"),
            n => format!("{n} kişi oyunda, bağlantıları kopar. {about}"),
        };
        let (color, ink) = match power {
            Power::Stop => (c(RED), gpui::white()),
            Power::Restart => (c(LIME), c(0x10200A)),
        };
        let later = (power == Power::Restart && count > 0).then(|| {
            pill(
                "power-later",
                "5 dk sonra, duyurarak",
                white(0.16),
                gpui::white(),
            )
            .h(px(46.))
            .on_click(cx.listener(|this, _, _, cx| {
                this.power = None;
                this.order(|server| Ask::RestartIn { server, minutes: 5 });
                cx.notify();
            }))
        });
        self.glass(26.)
            .relative()
            .w(px(400.))
            .p(px(22.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(bold(20., title).relative())
            .child(soft(15., about).relative())
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_wrap()
                    .gap(px(9.))
                    .child(
                        pill("power-yes", yes, color, ink)
                            .h(px(46.))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.do_power(power);
                                cx.notify();
                            })),
                    )
                    .children(later)
                    .child(
                        pill("power-no", "Vazgeç", white(0.16), gpui::white())
                            .h(px(46.))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.power = None;
                                cx.notify();
                            })),
                    ),
            )
    }

    /// Yaklaşan yeniden başlatma.
    fn countdown(&self, cx: &mut Context<Self>) -> Option<Div> {
        let at = self.live.as_ref()?.server()?.restart_at_ms?;
        let text = match at.checked_sub(now_ms()) {
            Some(ms) if ms >= SOON_MS => return None,
            Some(ms) => format!("{} sonra yeniden başlar", left(ms)),
            // Yedek ya da kurulum sürüyor; servis bitmesini bekliyor.
            None => "Süren iş bitince yeniden başlar".into(),
        };
        Some(
            self.glass(22.)
                .relative()
                .flex()
                .items_center()
                .gap(px(14.))
                .pl(px(18.))
                .pr(px(9.))
                .py(px(9.))
                .child(div().relative().child(icon("timer", 22., c(AMBER))))
                .child(bold(16., text).relative())
                .child(
                    pill("restart-cancel", "Vazgeç", white(0.16), gpui::white())
                        .relative()
                        .h(px(42.))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.order(|server| Ask::CancelRestart { server });
                            cx.notify();
                        })),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_left_is_short() {
        assert_eq!(left(45_000), "45 sn");
        assert_eq!(left(90_999), "90 sn");
        assert_eq!(left(91_000), "2 dk");
        assert_eq!(left(300_000), "5 dk");
    }
}
