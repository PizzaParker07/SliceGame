//! Harita dışındaki sayfalar.

use gpui::{AnyElement, Context, Div, FontWeight, IntoElement, Stateful, div, prelude::*, px};
use slice_map::world::{World, grid_name};

use crate::{
    data::{BACKUPS, PLAYERS, TEAMS},
    map_view::vitals,
    shell::{LineKind, Settings, Shell},
    theme::{self, c},
    widgets::{bar, button, dim, dot, heading, panel, switch},
};

fn scroll(id: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .gap(px(14.))
}

/// Solda açıklama, sağda kontrol olan satır.
fn setting(title: &'static str, about: &'static str, control: impl IntoElement) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(20.))
        .px(px(20.))
        .py(px(14.))
        .border_b_1()
        .border_color(c(theme::LINE))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .text_size(px(15.))
                        .font_weight(FontWeight::MEDIUM)
                        .child(title),
                )
                .child(dim(about)),
        )
        .child(control)
}

impl Shell {
    pub fn players_page(&self, cx: &mut Context<Self>) -> AnyElement {
        if !self.running() {
            return panel()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .child(dim("Sunucu kapalıyken bağlı oyuncu olmaz."))
                .into_any_element();
        }
        let cell = |text: String, width: f32| {
            div()
                .w(px(width))
                .flex_none()
                .text_size(px(14.))
                .text_color(c(theme::DIM))
                .child(text)
        };
        let head = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(16.))
            .h(px(42.))
            .px(px(20.))
            .border_b_1()
            .border_color(c(theme::LINE))
            .child(dim("Oyuncu").flex_1())
            .child(cell("Takım".into(), 130.))
            .child(cell("Konum".into(), 64.))
            .child(cell("Can".into(), 110.))
            .child(cell("Süre".into(), 84.))
            .child(cell("Gecikme".into(), 70.))
            .child(div().w(px(76.)).flex_none());
        let rows = (0..PLAYERS.len())
            .filter(|i| self.current == 0 && self.is_online(*i))
            .map(|i| {
                let grid = self
                    .frame
                    .as_ref()
                    .map(|f| grid_name(f.players[i]))
                    .unwrap_or_default();
                div()
                    .id(("row", i))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(16.))
                    .h(px(50.))
                    .px(px(20.))
                    .hover(|s| s.bg(c(theme::RAISED)))
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap(px(11.))
                            .child(dot(World::team_color(i)))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(15.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(PLAYERS[i]),
                            ),
                    )
                    .child(cell(TEAMS[i % TEAMS.len()].into(), 130.))
                    .child(cell(grid, 64.))
                    .child(
                        div()
                            .w(px(110.))
                            .flex_none()
                            .child(bar(vitals(i).0, theme::ACCENT)),
                    )
                    .child(cell(
                        format!("{} sa {} dk", (i * 7) % 5, (i * 23 + 11) % 60),
                        84.,
                    ))
                    .child(cell(format!("{} ms", 18 + (i * 29) % 90), 70.))
                    .child(
                        div()
                            .w(px(76.))
                            .flex_none()
                            .flex()
                            .justify_end()
                            .gap(px(4.))
                            .child(tool_at("see", i, "map").on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.focus_player(i);
                                    cx.notify();
                                },
                            )))
                            .child(
                                tool_at("kick", i, "exit")
                                    .on_click(cx.listener(move |this, _, _, cx| this.kick(i, cx))),
                            ),
                    )
            });
        panel()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .child(head)
            .child(
                div()
                    .id("rows")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(rows),
            )
            .into_any_element()
    }

    pub fn plugins_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let on = self.plugins.iter().filter(|p| p.on).count();
        let cards = self.plugins.iter().enumerate().map(|(i, plugin)| {
            panel()
                .flex()
                .items_center()
                .gap(px(16.))
                .p(px(18.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(heading(plugin.name))
                        .child(dim(plugin.about))
                        .child(dim(format!("Sürüm {}", plugin.version))),
                )
                .child(switch(("plugin", i), plugin.on).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.plugins[i].on ^= true;
                        let what = if this.plugins[i].on {
                            "yüklendi"
                        } else {
                            "kaldırıldı"
                        };
                        this.say(format!("{} {what}", this.plugins[i].name), LineKind::Info);
                        cx.notify();
                    },
                )))
        });
        scroll("plugins")
            .child(
                panel()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(16.))
                    .p(px(18.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(heading("Carbon"))
                            .child(dim(format!(
                                "{on} eklenti açık. Değişiklikler sunucu kapanmadan uygulanır."
                            ))),
                    )
                    .child(button("add-plugin", "plus", "Eklenti ekle", true).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.say("Eklenti mağazası bu örnekte yok", LineKind::Warn);
                            cx.notify();
                        }),
                    )),
            )
            .child(div().grid().grid_cols(2).gap(px(14.)).children(cards))
            .into_any_element()
    }

    pub fn settings_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let stepper = |id: &'static str,
                       text: String,
                       change: fn(&mut Settings, bool),
                       cx: &mut Context<Self>| {
            let step = |up: bool, glyph, cx: &mut Context<Self>| {
                tool_at(id, up as usize, glyph).on_click(cx.listener(move |this, _, _, cx| {
                    change(&mut this.settings, up);
                    cx.notify();
                }))
            };
            div()
                .flex()
                .flex_none()
                .items_center()
                .p(px(3.))
                .rounded(px(11.))
                .bg(c(theme::GROUND))
                .child(step(false, "minus", cx))
                .child(
                    div()
                        .w(px(74.))
                        .text_center()
                        .text_size(px(14.))
                        .font_weight(FontWeight::MEDIUM)
                        .child(text),
                )
                .child(step(true, "plus", cx))
        };
        let toggle =
            |id: &'static str, on: bool, flip: fn(&mut Settings), cx: &mut Context<Self>| {
                switch(id, on).on_click(cx.listener(move |this, _, _, cx| {
                    flip(&mut this.settings);
                    cx.notify();
                }))
            };
        let s = &self.settings;
        scroll("settings")
            .child(
                panel()
                    .flex_none()
                    .overflow_hidden()
                    .child(setting(
                        "Oyuncu sınırı",
                        "Aynı anda bağlanabilecek en fazla kişi",
                        stepper(
                            "slots",
                            s.slots.to_string(),
                            |s, up| s.slots = step(s.slots, up, 10, 10, 500),
                            cx,
                        ),
                    ))
                    .child(setting(
                        "Harita boyutu",
                        "Yeni boyut bir sonraki wipe ile gelir",
                        stepper(
                            "world",
                            format!("{} m", s.world),
                            |s, up| s.world = step(s.world, up, 250, 1000, 6000),
                            cx,
                        ),
                    ))
                    .child(setting(
                        "Toplama hızı",
                        "Odun, taş ve metal kaç kat gelsin",
                        stepper(
                            "gather",
                            format!("{}x", s.gather),
                            |s, up| s.gather = step(s.gather, up, 1, 1, 10),
                            cx,
                        ),
                    ))
                    .child(setting(
                        "PvP",
                        "Oyuncular birbirine hasar verebilir",
                        toggle("pvp", s.pvp, |s| s.pvp ^= true, cx),
                    )),
            )
            .child(
                panel()
                    .flex_none()
                    .overflow_hidden()
                    .child(setting(
                        "Otomatik güncelleme",
                        "Oyun güncellenince oyuncuları uyarır, yedek alır ve günceller",
                        toggle("update", s.auto_update, |s| s.auto_update ^= true, cx),
                    ))
                    .child(setting(
                        "Çökünce yeniden başlat",
                        "Sunucu beklenmedik şekilde kapanırsa tekrar açar",
                        toggle("crash", s.auto_restart, |s| s.auto_restart ^= true, cx),
                    )),
            )
            .into_any_element()
    }

    pub fn backups_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let days = ["Pzt", "Sal", "Çar", "Per", "Cum", "Cmt", "Paz"];
        let week = days.iter().enumerate().map(|(i, day)| {
            // Perşembe harita, ayın ilk perşembesi tam wipe.
            let wipe = i == 3;
            div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(3.))
                .py(px(13.))
                .rounded(px(11.))
                .bg(c(if wipe { theme::ACCENT } else { theme::RAISED }))
                .text_color(c(if wipe { 0x1C0B06 } else { theme::TEXT }))
                .child(
                    div()
                        .text_size(px(15.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(*day),
                )
                .child(
                    div()
                        .text_size(px(13.))
                        .child(if wipe { "20.00" } else { "Yok" }),
                )
        });
        let rows = BACKUPS.iter().enumerate().map(|(i, backup)| {
            div()
                .flex()
                .items_center()
                .gap(px(16.))
                .h(px(58.))
                .px(px(20.))
                .border_b_1()
                .border_color(c(theme::LINE))
                .child(
                    div()
                        .flex_1()
                        .text_size(px(15.))
                        .font_weight(FontWeight::MEDIUM)
                        .child(backup.when),
                )
                .child(dim(backup.why).w(px(160.)))
                .child(dim(backup.size).w(px(80.)))
                .child(
                    button(("restore", i), "restart", "Geri yükle", false).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.say(
                                format!("{} yedeği geri yüklendi", BACKUPS[i].when),
                                LineKind::Info,
                            );
                            cx.notify();
                        },
                    )),
                )
        });
        scroll("backups")
            .child(
                panel()
                    .flex_none()
                    .p(px(20.))
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .child(
                        div()
                            .child(heading("Haftalık wipe"))
                            .child(dim("Her perşembe harita sıfırlanır. Ayın ilk perşembesi blueprint'ler de silinir.")),
                    )
                    .child(div().flex().gap(px(8.)).children(week)),
            )
            .child(
                panel()
                    .flex_none()
                    .overflow_hidden()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .px(px(20.))
                            .py(px(14.))
                            .border_b_1()
                            .border_color(c(theme::LINE))
                            .child(heading("Yedekler"))
                            .child(button("backup-now", "archive", "Şimdi yedekle", true).on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.say("Yedek alındı, 413 MB", LineKind::Info);
                                    cx.notify();
                                },
                            ))),
                    )
                    .children(rows),
            )
            .into_any_element()
    }
}

fn step(value: u32, up: bool, by: u32, min: u32, max: u32) -> u32 {
    if up {
        value + by
    } else {
        value.saturating_sub(by)
    }
    .clamp(min, max)
}

fn tool_at(name: &'static str, i: usize, glyph: &'static str) -> Stateful<Div> {
    crate::widgets::icon_button((name, i), glyph, false)
}

#[cfg(test)]
mod tests {
    use super::step;

    #[test]
    fn steps_stay_in_range() {
        assert_eq!(step(100, true, 10, 10, 500), 110);
        assert_eq!(step(500, true, 10, 10, 500), 500);
        assert_eq!(step(10, false, 10, 10, 500), 10);
    }
}
