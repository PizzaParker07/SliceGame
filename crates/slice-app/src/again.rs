//! Planlı yeniden başlatma: günler, saatler ve duyuru.

use gpui::{Context, Div, FontWeight, SharedString, Stateful, div, prelude::*, px};
use jiff::tz::TimeZone;
use slice_proto::{Ask, RestartPlan, Server};

use crate::{
    shell::Shell,
    sound::Taps,
    ui::{LIME, bold, c, ink, soft, switch, white},
    wipe::when,
};

/// Günde kaç kez; hepsi gün boyunca eşit aralıklıdır.
const OFTEN: [(usize, &str); 4] = [
    (1, "Günde 1"),
    (2, "Günde 2"),
    (3, "Günde 3"),
    (4, "Günde 4"),
];
const DAYS: [&str; 7] = ["Pt", "Sa", "Ça", "Pe", "Cu", "Ct", "Pz"];

/// İlk açılışta önerilen: her gün sabaha karşı, oyuncuların en az olduğu saatte.
fn usual() -> RestartPlan {
    RestartPlan {
        days: Vec::new(),
        times: vec![(5, 0)],
        warn: vec![10, 5, 1],
        message: String::new(),
    }
}

/// İlk saatten başlayıp günü eşit bölen saatler.
fn spread(first: (u8, u8), count: usize) -> Vec<(u8, u8)> {
    let start = usize::from(first.0) * 60 + usize::from(first.1);
    let mut times: Vec<_> = (0..count.max(1))
        .map(|i| (start + i * 1440 / count.max(1)) % 1440)
        .map(|m| ((m / 60) as u8, (m % 60) as u8))
        .collect();
    // Kullanıcının seçtiği saat başta kalır.
    times[1..].sort_unstable();
    times
}

/// Yarım saatlik adım.
fn shift(plan: &mut RestartPlan, steps: i32) {
    let (hour, minute) = plan.times.first().copied().unwrap_or((5, 0));
    let now = i32::from(hour) * 2 + i32::from(minute) / 30;
    let next = (now + steps).rem_euclid(48);
    let first = ((next / 2) as u8, (next % 2 * 30) as u8);
    plan.times = spread(first, plan.times.len());
}

/// Boş liste her gün demektir; hiçbir gün seçilmemiş plan olmaz.
fn flip(plan: &mut RestartPlan, day: u8) {
    if plan.days.is_empty() {
        plan.days = (1..=7).collect();
    }
    match plan.days.iter().position(|d| *d == day) {
        Some(_) if plan.days.len() == 1 => {}
        Some(at) => {
            plan.days.remove(at);
        }
        None => plan.days.push(day),
    }
    plan.days.sort_unstable();
    if plan.days.len() == 7 {
        plan.days.clear();
    }
}

impl Shell {
    fn plan_restarts(&mut self, change: impl FnOnce(&mut RestartPlan)) {
        let server = self.live.as_ref().and_then(|l| l.server());
        let mut plan = server
            .and_then(|s| s.restarts.clone())
            .unwrap_or_else(usual);
        change(&mut plan);
        self.order(|server| Ask::PlanRestarts {
            server,
            plan: Some(plan),
        });
    }

    pub fn restart_plan_card(&self, server: &Server, cx: &mut Context<Self>) -> Div {
        let chip = |id: (&'static str, usize), label: SharedString, on: bool| -> Stateful<Div> {
            div()
                .id(id)
                .relative()
                .flex()
                .flex_1()
                .justify_center()
                .py(px(9.))
                .px(px(6.))
                .rounded(px(14.))
                .bg(if on { gpui::white() } else { white(0.12) })
                .when(on, |d| d.text_color(ink()))
                .cursor_pointer()
                .taps()
                .when(!on, |d| d.hover(|s| s.bg(white(0.2))))
                .child(bold(14.5, label).whitespace_nowrap())
        };
        let on = server.restarts.is_some();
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
                            .font_weight(FontWeight::BOLD)
                            .child("Yeniden başlatma"),
                    )
                    .child(switch("restarts-on", on, c(LIME)).on_click(cx.listener(
                        move |this, _, _, cx| {
                            if on {
                                this.order(|server| Ask::PlanRestarts { server, plan: None });
                            } else {
                                this.plan_restarts(|_| ());
                            }
                            cx.notify();
                        },
                    ))),
            );
        let Some(plan) = &server.restarts else {
            return card.child(soft(
                15.5,
                "Kapalı. Açarsan sunucu seçtiğin saatte kaydedip yeniden başlar; oyunculara 10, 5 ve 1 dakika kala duyurulur.",
            ));
        };
        let next = server.restart_at_ms.map(|at| {
            let at = jiff::Timestamp::from_millisecond(at as i64).unwrap_or_default();
            when(&at.to_zoned(TimeZone::system()))
        });
        let often = OFTEN.iter().map(|&(count, label)| {
            let on = plan.times.len() == count;
            chip(("restarts-often", count), label.into(), on).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.plan_restarts(|plan| {
                        let first = plan.times.first().copied().unwrap_or((5, 0));
                        plan.times = spread(first, count);
                    });
                    cx.notify();
                },
            ))
        });
        let often: Vec<_> = often.collect();
        let days = DAYS.iter().enumerate().map(|(i, label)| {
            let day = i as u8 + 1;
            let on = plan.days.is_empty() || plan.days.contains(&day);
            chip(("restarts-day", i), (*label).into(), on).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.plan_restarts(|plan| flip(plan, day));
                    cx.notify();
                },
            ))
        });
        let days: Vec<_> = days.collect();
        let step = |id: &'static str, label: &'static str, by: i32| {
            chip((id, 0), label.into(), false)
                .flex_none()
                .w(px(46.))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.plan_restarts(|plan| shift(plan, by));
                    cx.notify();
                }))
        };
        let (less, more) = (
            step("restarts-less", "−", -1),
            step("restarts-more", "+", 1),
        );
        let clock = |(hour, minute): &(u8, u8)| format!("{hour:02}.{minute:02}");
        let first = plan.times.first().map(clock).unwrap_or_default();
        let rest: Vec<_> = plan.times.iter().skip(1).map(clock).collect();
        let row = || div().relative().flex().gap(px(6.));
        card.children(next.map(|next| {
            div()
                .relative()
                .child(bold(16., format!("Sıradaki: {next}")).text_color(c(LIME)))
                .child(soft(
                    14.,
                    "Sunucu ya da SliceGame o saatte kapalıysa atlanır.",
                ))
        }))
        .child(row().children(often))
        .child(row().children(days))
        .child(
            div()
                .relative()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(
                    div()
                        .flex_1()
                        .child(bold(16., "Saat"))
                        .when(!rest.is_empty(), |d| {
                            d.child(soft(14., format!("Sonra {}", rest.join(", "))))
                        }),
                )
                .child(less)
                .child(bold(20., first).w(px(64.)).text_center())
                .child(more),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_split_the_day_evenly() {
        assert_eq!(spread((5, 0), 1), [(5, 0)]);
        assert_eq!(spread((5, 30), 2), [(5, 30), (17, 30)]);
        assert_eq!(spread((20, 0), 3), [(20, 0), (4, 0), (12, 0)]);
        let mut plan = usual();
        plan.times = spread((23, 30), 2);
        shift(&mut plan, 1);
        assert_eq!(plan.times, [(0, 0), (12, 0)]);
    }

    #[test]
    fn at_least_one_day_stays() {
        let mut plan = usual();
        flip(&mut plan, 7);
        assert_eq!(plan.days, [1, 2, 3, 4, 5, 6]);
        flip(&mut plan, 7);
        assert!(plan.days.is_empty());
        for day in 1..=7 {
            flip(&mut plan, day);
        }
        assert_eq!(plan.days, [7]);
    }
}
