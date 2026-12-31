//! Rust sunucusunu sıfırlama: yeni harita, istenirse öğrenilen planlar da.

use gpui::{Context, Div, SharedString, Stateful, Window, div, prelude::*, px};
use jiff::{Zoned, tz::TimeZone};
use slice_proto::{Ask, Server, WipeEvery, WipePlan, WipeSeed};

use crate::{
    motion::thumb,
    shell::{Field, Shell},
    sound::Taps,
    ui::{AMBER, LIME, RED, bar, bold, c, ink, pill, soft, switch, white},
};

/// Onay bekleyen sıfırlama.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Draft {
    /// 0: rastgele harita, 1: aynı harita, 2: yazılan tohum.
    pub map: usize,
    pub plans: bool,
    /// Kullanıcı düğmeye bir kez bastı.
    pub sure: bool,
}

/// `None`: aynı harita, boş yazı: rastgele (sözleşmedeki anlamıyla).
fn chosen(map: usize, typed: &str) -> Result<Option<String>, &'static str> {
    let typed = typed.trim();
    match map {
        0 => Ok(Some(String::new())),
        1 => Ok(None),
        _ if typed.parse::<u32>().is_ok_and(|n| n <= i32::MAX as u32) => Ok(Some(typed.into())),
        _ => Err("Tohum 0 ile 2147483647 arasında bir sayı olmalı"),
    }
}

const DAYS: [&str; 7] = [
    "Pazartesi",
    "Salı",
    "Çarşamba",
    "Perşembe",
    "Cuma",
    "Cumartesi",
    "Pazar",
];
const MONTHS: [&str; 12] = [
    "Ocak", "Şubat", "Mart", "Nisan", "Mayıs", "Haziran", "Temmuz", "Ağustos", "Eylül", "Ekim",
    "Kasım", "Aralık",
];

/// Takvim ilk açılınca: her perşembe akşamı, yeni harita, planlar durur.
fn usual() -> WipePlan {
    WipePlan {
        every: WipeEvery::Weekly,
        day: 4,
        hour: 20,
        minute: 0,
        seed: WipeSeed::Random,
        blueprints_every: None,
    }
}

/// Yarım saatlik adım; gece yarısını aşınca aynı günün öbür ucuna geçer.
fn shift(plan: &mut WipePlan, steps: i32) {
    let now = i32::from(plan.hour) * 2 + i32::from(plan.minute) / 30;
    let next = (now + steps).rem_euclid(48);
    (plan.hour, plan.minute) = ((next / 2) as u8, (next % 2 * 30) as u8);
}

/// "7 Ocak Perşembe, 20.00"
pub fn when(at: &Zoned) -> String {
    let day = DAYS[at.weekday().to_monday_zero_offset() as usize];
    let month = MONTHS[at.month() as usize - 1];
    format!(
        "{} {month} {day}, {:02}.{:02}",
        at.day(),
        at.hour(),
        at.minute()
    )
}

impl Shell {
    fn plan_wipe(&mut self, change: impl FnOnce(&mut WipePlan)) {
        let live = self.live.as_mut();
        let now = live.and_then(|l| l.server()).and_then(|s| s.wipe.clone());
        let mut plan = now.unwrap_or_else(usual);
        change(&mut plan);
        self.order(|server| Ask::PlanWipe {
            server,
            plan: Some(plan),
        });
    }

    /// Kendiliğinden sıfırlama. Değişiklik hemen servise gider, ekran servisin dediğini gösterir.
    pub fn wipe_plan_card(&self, server: &Server, cx: &mut Context<Self>) -> Div {
        type Act = fn(&mut WipePlan, usize);
        let chip = |id: (&'static str, usize), label: SharedString, on: bool| -> Stateful<Div> {
            div()
                .id(id)
                .relative()
                .flex()
                .flex_1()
                .justify_center()
                .py(px(9.))
                .px(px(8.))
                .rounded(px(14.))
                .bg(if on { gpui::white() } else { white(0.12) })
                .when(on, |d| d.text_color(ink()))
                .cursor_pointer()
                .taps()
                .when(!on, |d| d.hover(|s| s.bg(white(0.2))))
                .child(bold(14.5, label).whitespace_nowrap())
        };
        let on = server.wipe.is_some();
        let card = self
            .glass(30.)
            .relative()
            .p(px(28.))
            .flex()
            .flex_col()
            .gap(px(13.))
            .child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(25.))
                            .font_weight(gpui::FontWeight::BOLD)
                            .child("Wipe takvimi"),
                    )
                    .child(switch("wipe-planned", on, c(LIME)).on_click(cx.listener(
                        move |this, _, _, cx| {
                            if on {
                                this.order(|server| Ask::PlanWipe { server, plan: None });
                            } else {
                                this.plan_wipe(|_| ());
                            }
                            cx.notify();
                        },
                    ))),
            );
        let Some(plan) = &server.wipe else {
            return card.child(soft(
                15.5,
                "Kapalı. Açarsan sunucu seçtiğin günlerde kendiliğinden sıfırlanır; oyunculara 24 saat, 1 saat, 10 dakika ve 1 dakika kala duyurulur.",
            ));
        };
        let row = |id: &'static str, labels: &[&'static str], now: Option<usize>, act: Act| {
            let chips = labels.iter().enumerate().map(|(i, label)| {
                chip((id, i), (*label).into(), now == Some(i)).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.plan_wipe(|plan| act(plan, i));
                        cx.notify();
                    },
                ))
            });
            let chips: Vec<_> = chips.collect();
            div().relative().flex().gap(px(6.)).children(chips)
        };
        const EVERY: [WipeEvery; 4] = [
            WipeEvery::Weekly,
            WipeEvery::Biweekly,
            WipeEvery::Monthly,
            WipeEvery::Forced,
        ];
        let forced = plan.every == WipeEvery::Forced;
        let step = |id: &'static str, label: &'static str, by: i32| {
            chip((id, 0), label.into(), false)
                .flex_none()
                .w(px(46.))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.plan_wipe(|plan| shift(plan, by));
                    cx.notify();
                }))
        };
        let next = server.wipe_at_ms.map(|at| {
            let at = jiff::Timestamp::from_millisecond(at as i64).unwrap_or_default();
            when(&at.to_zoned(TimeZone::system()))
        });
        card.children(next.map(|next| {
            div()
                .relative()
                .child(bold(16., format!("Sıradaki: {next}")).text_color(c(LIME)))
                .child(soft(
                    14.,
                    "SliceGame'in servisi o saatte kapalıysa açılınca yapılır.",
                ))
        }))
        .child(row(
            "wipe-every",
            &["Haftalık", "2 haftada", "Aylık", "Oyunun günü"],
            EVERY.iter().position(|e| *e == plan.every),
            |plan, i| plan.every = EVERY[i],
        ))
        .when(!forced, |d| {
            d.child(row(
                "wipe-day",
                &["Pt", "Sa", "Ça", "Pe", "Cu", "Ct", "Pz"],
                Some(usize::from(plan.day).wrapping_sub(1)),
                |plan, i| plan.day = i as u8 + 1,
            ))
            .child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(bold(16., "Saat").flex_1())
                    .child(step("earlier", "−", -1))
                    .child(
                        bold(18., format!("{:02}.{:02}", plan.hour, plan.minute))
                            .w(px(64.))
                            .text_center(),
                    )
                    .child(step("later", "+", 1)),
            )
        })
        .when(forced, |d| {
            d.child(soft(
                15.,
                "Ayın ilk perşembesi, Rust'ın zorunlu güncellemesi çıkınca. Önce oyun güncellenir; öteki Rust sunucuların kapalı olmalı.",
            ))
        })
        .child(row(
            "wipe-seed",
            &["Yeni harita", "Aynı harita"],
            match plan.seed {
                WipeSeed::Random => Some(0),
                WipeSeed::Same => Some(1),
                WipeSeed::List { .. } => None,
            },
            |plan, i| plan.seed = [WipeSeed::Random, WipeSeed::Same][i].clone(),
        ))
        .child(row(
            "wipe-plans-every",
            &["Planlar durur", "Hep silinir", "4 wipe'ta bir"],
            match plan.blueprints_every {
                None => Some(0),
                Some(1) => Some(1),
                Some(4) => Some(2),
                Some(_) => None,
            },
            |plan, i| plan.blueprints_every = [None, Some(1), Some(4)][i],
        ))
    }

    fn wipe_server(&mut self) {
        let draft = self.wipe_draft;
        let seed = match chosen(draft.map, self.text(Field::Seed)) {
            Ok(seed) => seed,
            Err(why) => {
                self.tell(why);
                return;
            }
        };
        self.take_text(Field::Seed);
        self.wipe_draft = Draft::default();
        self.order(|server| Ask::Wipe {
            server,
            blueprints: draft.plans,
            seed,
            world_size: None,
        });
    }

    pub fn wipe_card(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let draft = self.wipe_draft;
        let work = self.live.as_ref().and_then(|l| l.backups.work.as_ref());
        let maps = ["Yeni harita", "Aynı harita", "Tohum yaz"];
        let parts = maps.into_iter().enumerate().map(|(i, label)| {
            div()
                .id(label)
                .relative()
                .flex_1()
                .flex()
                .justify_center()
                .py(px(11.))
                .rounded(px(15.))
                .cursor_pointer()
                .taps()
                .when(draft.map == i, |d| d.text_color(ink()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.wipe_draft.map = i;
                    this.wipe_draft.sure = false;
                    cx.notify();
                }))
                .child(bold(15., label))
        });
        let goes = if draft.plans {
            "Silinir: harita, evler, eşyalar, ölümler, tabela resimleri ve öğrenilen planlar."
        } else {
            "Silinir: harita, evler, eşyalar, ölümler ve tabela resimleri."
        };
        let card = self
            .glass(30.)
            .relative()
            .p(px(30.))
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(
                div()
                    .relative()
                    .text_size(px(25.))
                    .font_weight(gpui::FontWeight::BOLD)
                    .child("Wipe"),
            );
        if let Some(work) = work {
            return card
                .child(soft(16., work.step.clone()))
                .child(bar(("wipe-bar", 1_usize), work.done, 12., c(LIME)).relative());
        }
        card.child(
            div()
                .relative()
                .p(px(5.))
                .rounded(px(19.))
                .bg(white(0.12))
                .child(
                    div()
                        .relative()
                        .flex()
                        .child(thumb("wipe-map", draft.map, 3, gpui::white(), 15.))
                        .children(parts),
                ),
        )
        .when(draft.map == 2, |d| {
            d.child(
                div()
                    .relative()
                    .h(px(50.))
                    .px(px(18.))
                    .rounded(px(16.))
                    .bg(white(0.13))
                    .text_size(px(16.))
                    .child(self.input(Field::Seed, "Haritanın tohumu", window, cx)),
            )
        })
        .child(
            div()
                .relative()
                .flex()
                .items_center()
                .justify_between()
                .child(bold(16., "Öğrenilen planlar da silinsin"))
                .child(
                    switch("wipe-plans", draft.plans, c(LIME)).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.wipe_draft.plans ^= true;
                            this.wipe_draft.sure = false;
                            cx.notify();
                        },
                    )),
                ),
        )
        .child(soft(15., goes))
        .child(soft(15., "Durur: klanlar, yasaklar ve sunucu ayarları."))
        .when(draft.sure, |d| {
            d.child(
                bold(
                    15.5,
                    "Önce yedek alınır. Sunucu açıksa oyunculara duyurulur, kapanıp yeni dünyayla açılır.",
                )
                .text_color(c(AMBER)),
            )
        })
        .child(
            pill(
                "wipe",
                if draft.sure {
                    "Eminim, sıfırla"
                } else {
                    "Sunucuyu sıfırla"
                },
                if draft.sure { c(RED) } else { white(0.16) },
                gpui::white(),
            )
            .relative()
            .on_click(cx.listener(|this, _, _, cx| {
                if this.wipe_draft.sure {
                    this.wipe_server();
                } else {
                    this.wipe_draft.sure = true;
                }
                cx.notify();
            })),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hour_walks_around_the_clock() {
        let mut plan = usual();
        shift(&mut plan, 1);
        assert_eq!((plan.hour, plan.minute), (20, 30));
        shift(&mut plan, 7);
        assert_eq!((plan.hour, plan.minute), (0, 0));
        shift(&mut plan, -1);
        assert_eq!((plan.hour, plan.minute), (23, 30));
        assert_eq!(plan.day, 4);
    }

    #[test]
    fn the_next_wipe_reads_like_a_date() {
        let at: Zoned = "2027-01-07T20:00[Europe/Istanbul]".parse().unwrap();
        assert_eq!(when(&at), "7 Ocak Perşembe, 20.00");
    }

    #[test]
    fn a_wrong_seed_never_wipes() {
        assert_eq!(chosen(0, "çöp"), Ok(Some(String::new())));
        assert_eq!(chosen(1, "777"), Ok(None));
        assert_eq!(chosen(2, " 777 "), Ok(Some("777".into())));
        for bad in ["", "abc", "-1", "2147483648"] {
            assert!(chosen(2, bad).is_err(), "{bad}");
        }
    }
}
