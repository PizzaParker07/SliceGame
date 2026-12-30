//! Gerçek sunucunun yedekleri: o anki dünyanın resmi, geri dönüş ve otomatik plan.

use std::collections::HashMap;

use gpui::{
    AnyElement, Context, Div, FontWeight, IntoElement, SharedString, Stateful, div, prelude::*, px,
};
use jiff::{Zoned, civil::Weekday};
use slice_proto::{Ask, Backup, BackupPlan, BackupReason, State, Work};

use crate::{
    art::Picture,
    icons::icon,
    shell::Shell,
    sound::Taps,
    tiles::VOID,
    ui::{RED, bar, bold, c, crop, pill, round, shade, soft, tip, white},
};

#[derive(Clone, Copy, PartialEq)]
pub enum Doubt {
    Restore,
    Delete,
}

#[derive(Default)]
pub struct Backups {
    /// Yeniden eskiye. `None`: servis henüz söylemedi.
    pub list: Option<Vec<Backup>>,
    pub plan: Option<BackupPlan>,
    pub work: Option<Work>,
    /// `None` değer: istendi ama resim yok ya da henüz gelmedi.
    pub shots: HashMap<String, Option<Picture>>,
    pub picked: Option<String>,
    /// Süren iş geri dönüşse yedeğin kimliği.
    returning: Option<String>,
    doubt: Option<Doubt>,
}

impl Backups {
    /// Yeni listeyi alır, silinen yedeklerin resimlerini döner.
    pub fn fill(&mut self, mut list: Vec<Backup>, plan: BackupPlan) -> Vec<Picture> {
        list.sort_by_key(|b| std::cmp::Reverse(b.made_ms));
        let gone = |id: &String| !list.iter().any(|b| b.id == *id);
        if self.picked.as_ref().is_some_and(gone) {
            self.picked = None;
            self.doubt = None;
        }
        let old: Vec<_> = self.shots.keys().filter(|id| gone(id)).cloned().collect();
        self.list = Some(list);
        self.plan = Some(plan);
        old.iter().filter_map(|id| self.shots.remove(id)?).collect()
    }

    /// İşin yeni durumu. Geri dönüş başarıyla bittiyse `true`.
    pub fn progress(&mut self, work: Option<Work>, failed: bool) -> bool {
        self.work = work;
        if self.work.is_some() {
            return false;
        }
        let Some(id) = self.returning.take() else {
            return false;
        };
        // En yeni yedek artık "dönüş öncesi" olandır; seçim dönülende kalsın.
        self.picked = Some(id);
        !failed
    }

    fn chosen(&self) -> Option<&Backup> {
        let list = self.list.as_ref()?;
        let picked = list.iter().find(|b| Some(&b.id) == self.picked.as_ref());
        picked.or(list.first())
    }

    /// Resmi hiç istenmemiş yedekler.
    pub fn unseen(&mut self) -> Vec<String> {
        let ids = self.list.iter().flatten().map(|b| b.id.clone());
        let new: Vec<_> = ids.filter(|id| !self.shots.contains_key(id)).collect();
        self.shots.extend(new.iter().map(|id| (id.clone(), None)));
        new
    }
}

/// "Bugün 09.00", "Dün 21.14", "Cmt 20.58", "3 Ara 15.00"
pub fn moment(at: &Zoned, now: &Zoned) -> String {
    const MONTHS: [&str; 12] = [
        "Oca", "Şub", "Mar", "Nis", "May", "Haz", "Tem", "Ağu", "Eyl", "Eki", "Kas", "Ara",
    ];
    let days = (now.date() - at.date()).get_days();
    let day = match days {
        0 => "Bugün".into(),
        1 => "Dün".into(),
        2..=6 => match at.weekday() {
            Weekday::Monday => "Pzt",
            Weekday::Tuesday => "Sal",
            Weekday::Wednesday => "Çar",
            Weekday::Thursday => "Per",
            Weekday::Friday => "Cum",
            Weekday::Saturday => "Cmt",
            Weekday::Sunday => "Paz",
        }
        .into(),
        _ => format!("{} {}", at.day(), MONTHS[at.month() as usize - 1]),
    };
    format!("{day} {:02}.{:02}", at.hour(), at.minute())
}

pub fn when(made_ms: u64) -> String {
    let at = jiff::Timestamp::from_millisecond(made_ms as i64).unwrap_or_default();
    moment(&at.to_zoned(jiff::tz::TimeZone::system()), &Zoned::now())
}

fn why(reason: BackupReason) -> &'static str {
    match reason {
        BackupReason::Manual => "Elle alındı",
        BackupReason::Scheduled => "Otomatik",
        BackupReason::BeforeUpdate => "Güncelleme öncesi",
        BackupReason::BeforeRestore => "Geri dönüş öncesi",
        BackupReason::BeforeWipe => "Sıfırlama öncesi",
    }
}

pub fn weight(bytes: u64) -> String {
    let mb = bytes as f64 / 1e6;
    let text = if mb < 1000.0 {
        format!("{:.0} MB", mb.max(1.0))
    } else {
        format!("{:.1} GB", mb / 1000.0)
    };
    text.replace('.', ",")
}

impl Shell {
    fn on_backup(
        &self,
        button: Stateful<Div>,
        act: impl Fn(&mut Shell) + 'static,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        button.on_click(cx.listener(move |this, _, _, cx| {
            act(this);
            cx.notify();
        }))
    }

    pub fn real_backups_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(live) = &self.live else {
            return div().into_any_element();
        };
        let backups = &live.backups;
        let accent = self.accent();
        let state = live.server().map(|s| &s.state);
        let closed = matches!(
            state,
            Some(State::Stopped | State::Crashed { .. } | State::Failed { .. })
        );
        let running = matches!(state, Some(State::Running { .. }));
        let busy = backups.work.is_some();
        let back_up = |this: &mut Shell| this.order(|server| Ask::BackUp { server });
        let ask_plan = |this: &mut Shell, plan: BackupPlan| {
            this.order(|server| Ask::PlanBackups { server, plan });
        };
        let doubt = |this: &mut Shell, doubt| {
            if let Some(live) = &mut this.live {
                live.backups.doubt = doubt;
            }
        };

        let hero = div().relative().flex_1().min_h_0().rounded(px(26.));
        let hero = match backups.chosen() {
            None => hero.child(
                self.glass(26.)
                    .absolute()
                    .inset_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(14.))
                    .child(headline(
                        44.,
                        if backups.list.is_some() {
                            "Henüz yedek yok"
                        } else {
                            "Yedekler okunuyor"
                        },
                    ))
                    .when(backups.list.is_some(), |d| {
                        d.child(soft(18., "İlk yedeği al, dünyan güvende olsun").relative())
                    })
                    .when(
                        backups.list.is_some() && !busy && (closed || running),
                        |d| {
                            let button =
                                pill("first", "Şimdi yedekle", accent, c(0x10200A)).relative();
                            d.child(self.on_backup(button, back_up, cx))
                        },
                    ),
            ),
            Some(chosen) => {
                let shot = backups.shots.get(&chosen.id).cloned().flatten();
                let id = chosen.id.clone();
                let people = if chosen.players == 0 {
                    "kimse yoktu".into()
                } else {
                    format!("{} kişi oyundaydı", chosen.players)
                };
                let about = format!(
                    "{}, {people}, {}, {}",
                    why(chosen.reason),
                    weight(chosen.bytes),
                    chosen.version
                );
                let buttons: Vec<AnyElement> = match backups.doubt.filter(|_| !busy) {
                    Some(question) => {
                        let (yes, color, ink) = match question {
                            Doubt::Restore => ("Evet, bu ana dön", accent, c(0x10200A)),
                            Doubt::Delete => ("Evet, kalıcı olarak sil", c(RED), gpui::white()),
                        };
                        let no = pill("no", "Vazgeç", white(0.2), gpui::white());
                        let sure = self.on_backup(
                            pill("yes", yes, color, ink),
                            move |this| {
                                doubt(this, None);
                                let backup = id.clone();
                                if let (Doubt::Restore, Some(live)) = (question, &mut this.live) {
                                    live.backups.returning = Some(backup.clone());
                                }

                                this.order(|server| match question {
                                    Doubt::Restore => Ask::Restore { server, backup },
                                    Doubt::Delete => Ask::DeleteBackup { server, backup },
                                });
                            },
                            cx,
                        );
                        vec![
                            self.on_backup(no, move |this| doubt(this, None), cx)
                                .into_any_element(),
                            sure.into_any_element(),
                        ]
                    }
                    None if busy => Vec::new(),
                    None => {
                        let bin = round("bin", "trash", "Yedeği sil", white(0.2));
                        let bin =
                            self.on_backup(bin, move |this| doubt(this, Some(Doubt::Delete)), cx);
                        let main = if closed {
                            let button = pill("restore", "Bu ana dön", accent, c(0x10200A));
                            Some(self.on_backup(
                                button,
                                move |this| doubt(this, Some(Doubt::Restore)),
                                cx,
                            ))
                        } else if running {
                            let button =
                                pill("halt", "Dönmek için sunucuyu kapat", c(RED), gpui::white());
                            Some(self.on_backup(
                                button,
                                |this| this.order(|server| Ask::Stop { server }),
                                cx,
                            ))
                        } else {
                            None
                        };
                        std::iter::once(bin)
                            .chain(main)
                            .map(|b| b.into_any_element())
                            .collect()
                    }
                };
                let note = match backups.doubt.filter(|_| !busy) {
                    Some(Doubt::Restore) => {
                        "Şimdiki dünya önce yedeklenir, sonra bu ana dönülür.".into()
                    }
                    Some(Doubt::Delete) => "Bu yedek silinince geri gelmez.".into(),
                    None => about,
                };
                hero.bg(c(VOID[0]))
                    .child(crop(shot, (0.5, 0.5), 1090., 26.))
                    .child(shade(26.))
                    .child(
                        div()
                            .absolute()
                            .left(px(34.))
                            .right(px(34.))
                            .bottom(px(30.))
                            .flex()
                            .items_end()
                            .justify_between()
                            .gap(px(20.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(headline(58., when(chosen.made_ms)))
                                    .child(soft(17., note).mt(px(8.))),
                            )
                            .child(div().flex().flex_none().gap(px(10.)).children(buttons)),
                    )
            }
        };
        let hero = hero.when_some(backups.work.as_ref(), |d, work| {
            d.child(
                self.glass(22.)
                    .absolute()
                    .top(px(22.))
                    .left(px(22.))
                    .right(px(22.))
                    .px(px(22.))
                    .py(px(16.))
                    .child(
                        div()
                            .relative()
                            .flex()
                            .justify_between()
                            .mb(px(10.))
                            .child(bold(16., work.step.clone()))
                            .child(bold(16., format!("%{:.0}", work.done * 100.0))),
                    )
                    .child(bar(("backup-bar", 1_usize), work.done, 9., accent).relative())
                    .child(
                        self.on_backup(
                            pill("drop", "Vazgeç", white(0.16), gpui::white())
                                .relative()
                                .mt(px(12.))
                                .h(px(40.)),
                            |this| this.order(|server| Ask::CancelBackup { server }),
                            cx,
                        ),
                    ),
            )
        });

        let chosen = backups.chosen().map(|b| b.id.clone());
        let strip = backups
            .list
            .iter()
            .flatten()
            .enumerate()
            .map(|(i, backup)| {
                let id = backup.id.clone();
                let card = div()
                    .id(("backup", i))
                    .relative()
                    .flex_none()
                    .w(px(178.))
                    .h(px(124.))
                    .rounded(px(25.))
                    .cursor_pointer()
                    .taps()
                    .hover(|s| s.opacity(0.88))
                    .child(crop(
                        backups.shots.get(&id).cloned().flatten(),
                        (0.5, 0.5),
                        260.,
                        25.,
                    ))
                    .child(shade(25.))
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .rounded(px(25.))
                            .when(chosen.as_ref() == Some(&id), |d| {
                                d.border_4().border_color(accent)
                            }),
                    )
                    .child(
                        div()
                            .absolute()
                            .left(px(16.))
                            .bottom(px(12.))
                            .child(bold(17., when(backup.made_ms)))
                            .child(soft(14., why(backup.reason))),
                    );
                self.on_backup(
                    card,
                    move |this| {
                        if let Some(live) = &mut this.live {
                            live.backups.picked = Some(id.clone());
                            live.backups.doubt = None;
                        }
                    },
                    cx,
                )
            });
        let strip: Vec<_> = strip.collect();
        let can = !busy && (closed || running);
        let new = self
            .glass(25.)
            .id("backup-now")
            .relative()
            .flex()
            .flex_none()
            .flex_col()
            .items_center()
            .justify_center()
            .w(px(132.))
            .h(px(124.))
            .gap(px(8.))
            .cursor_pointer()
            .taps()
            .when(!can, |d| d.opacity(0.5))
            .child(div().relative().child(icon("plus", 30., gpui::white())))
            .child(bold(16., "Şimdi yedekle").relative());
        let new = if can {
            self.on_backup(new, back_up, cx)
        } else {
            new
        };

        let plan = backups.plan.map(|plan| {
            let choices = [
                (None, "Kapalı"),
                (Some(3), "3 saatte bir"),
                (Some(6), "6 saatte bir"),
                (Some(24), "Günde bir"),
            ];
            let choices = choices.map(|(every_hours, label)| {
                let on = plan.every_hours == every_hours;
                let part = div()
                    .id(label)
                    .px(px(17.))
                    .py(px(9.))
                    .rounded(px(14.))
                    .cursor_pointer()
                    .taps()
                    .when(on, |d| d.bg(gpui::white()).text_color(crate::ui::ink()))
                    .child(bold(15., label));
                self.on_backup(
                    part,
                    move |this| {
                        ask_plan(
                            this,
                            BackupPlan {
                                every_hours,
                                ..plan
                            },
                        )
                    },
                    cx,
                )
            });
            let step = |id: &'static str, label, keep: u32, cx: &mut Context<Self>| {
                let part = div()
                    .id(id)
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(38.))
                    .rounded(px(13.))
                    .bg(white(0.14))
                    .cursor_pointer()
                    .taps()
                    .hover(|s| s.bg(white(0.24)))
                    .tooltip(tip(label))
                    .child(icon(id, 17., gpui::white()));
                self.on_backup(
                    part,
                    move |this| ask_plan(this, BackupPlan { keep, ..plan }),
                    cx,
                )
            };
            self.glass(24.)
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(16.))
                .h(px(64.))
                .pl(px(22.))
                .pr(px(14.))
                .child(bold(16., "Otomatik yedek").relative())
                .child(
                    div()
                        .relative()
                        .flex()
                        .p(px(4.))
                        .rounded(px(18.))
                        .bg(white(0.11))
                        .children(choices),
                )
                .child(div().flex_1())
                .when(plan.every_hours.is_some(), |d| {
                    d.child(soft(15., "Son").relative())
                        .child(
                            div()
                                .relative()
                                .flex()
                                .items_center()
                                .gap(px(10.))
                                .child(step(
                                    "minus",
                                    "Daha az sakla",
                                    plan.keep.saturating_sub(1).max(1),
                                    cx,
                                ))
                                .child(bold(17., plan.keep.to_string()).w(px(26.)).text_center())
                                .child(step("plus", "Daha çok sakla", (plan.keep + 1).min(50), cx)),
                        )
                        .child(soft(15., "tanesi saklanır").relative())
                })
        });
        div()
            .absolute()
            .top(px(112.))
            .bottom(px(146.))
            .left_0()
            .right_0()
            .px(px(36.))
            .flex()
            .justify_center()
            .child(
                div()
                    .w_full()
                    .max_w(px(1080.))
                    .h_full()
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .child(hero)
                    .child(
                        div().flex().flex_none().gap(px(14.)).child(new).child(
                            div()
                                .id("strip")
                                .flex()
                                .flex_1()
                                .min_w_0()
                                .gap(px(14.))
                                .overflow_x_scroll()
                                .children(strip),
                        ),
                    )
                    .children(plan),
            )
            .into_any_element()
    }
}

fn headline(size: f32, text: impl Into<SharedString>) -> Div {
    div()
        .relative()
        .text_size(px(size))
        .line_height(px(size * 1.05))
        .font_weight(FontWeight::BOLD)
        .child(text.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> Zoned {
        text.parse::<jiff::civil::DateTime>()
            .unwrap()
            .in_tz("Europe/Istanbul")
            .unwrap()
    }

    #[test]
    fn moments_read_like_speech() {
        let now = at("2026-12-29T00:30");
        assert_eq!(moment(&at("2026-12-29T00:05"), &now), "Bugün 00.05");
        assert_eq!(moment(&at("2026-12-28T23:59"), &now), "Dün 23.59");
        assert_eq!(moment(&at("2026-12-26T20:58"), &now), "Cmt 20.58");
        assert_eq!(moment(&at("2026-11-03T15:00"), &now), "3 Kas 15.00");
    }

    #[test]
    fn a_deleted_backup_leaves_no_trace() {
        let backup = |id: &str, made_ms| Backup {
            id: id.into(),
            made_ms,
            reason: BackupReason::Manual,
            bytes: 1,
            version: String::new(),
            players: 0,
        };
        let plan = BackupPlan {
            every_hours: Some(6),
            keep: 8,
        };
        let mut all = Backups::default();
        all.fill(vec![backup("a", 1), backup("b", 2)], plan);
        assert_eq!(all.chosen().unwrap().id, "b");
        assert_eq!(all.unseen(), ["b", "a"]);
        assert!(all.unseen().is_empty());
        all.picked = Some("a".into());
        all.doubt = Some(Doubt::Delete);
        all.fill(vec![backup("b", 2)], plan);
        assert_eq!(all.chosen().unwrap().id, "b");
        assert!(all.doubt.is_none() && !all.shots.contains_key("a"));
    }

    #[test]
    fn a_finished_return_keeps_its_backup_chosen() {
        let mut all = Backups {
            returning: Some("a".into()),
            ..Backups::default()
        };
        let work = Work {
            step: String::new(),
            done: 0.5,
        };
        assert!(!all.progress(Some(work), false));
        assert!(all.progress(None, false));
        assert_eq!(all.picked.as_deref(), Some("a"));
        assert!(!all.progress(None, false));
    }

    #[test]
    fn weights_are_short() {
        assert_eq!(
            (weight(48_300_000), weight(4_210_000_000)),
            ("48 MB".into(), "4,2 GB".into())
        );
    }
}
