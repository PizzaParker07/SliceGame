//! Harita dışındaki sayfalar.

use gpui::{
    AnyElement, Context, Div, FontWeight, IntoElement, MouseButton, MouseDownEvent, SharedString,
    Stateful, Window, WindowControlArea, div, prelude::*, px,
};

use crate::{
    data::{self, BACKUPS, BANS, PLAYERS, REPORTS, TEAMS},
    map::grid_name,
    shell::{Field, LineKind, Page, Settings, Shell, Target},
    theme,
    widgets::{button, face, glyph, name, small, switch},
};

fn list(id: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .px(px(14.))
        .pb(px(14.))
}

fn row(id: impl Into<gpui::ElementId>) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(14.))
        .min_h(px(48.))
        .px(px(10.))
        .rounded(px(6.))
        .hover(|s| s.bg(theme::hover()))
}

fn head(columns: Vec<(&'static str, Option<f32>)>) -> Div {
    div()
        .flex()
        .flex_none()
        .gap(px(14.))
        .mx(px(14.))
        .px(px(10.))
        .pb(px(8.))
        .border_b_1()
        .border_color(theme::line())
        .children(columns.into_iter().map(|(label, width)| match width {
            Some(width) => small(label).w(px(width)).flex_none(),
            None => small(label).flex_1(),
        }))
}

fn cell(text: impl Into<SharedString>, width: f32) -> Div {
    div()
        .w(px(width))
        .flex_none()
        .text_size(px(13.))
        .text_color(theme::soft())
        .truncate()
        .child(text.into())
}

fn step(value: u32, up: bool, by: u32, min: u32, max: u32) -> u32 {
    if up {
        value + by
    } else {
        value.saturating_sub(by)
    }
    .clamp(min, max)
}

impl Shell {
    /// Sayfaların ortak iskeleti: üst satır, başlık ve içerik.
    pub fn list_page(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let (title, about, action, body) = match self.page {
            Page::Players => self.players(cx),
            Page::Chat => self.chat_page(),
            Page::Reports => self.reports(cx),
            Page::Bans => self.bans(),
            Page::Console => self.console(window, cx),
            Page::Plugins => self.plugin_page(cx),
            Page::Backups => self.backups(cx),
            Page::Settings | Page::Map => self.settings_page(cx),
        };
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(
                div()
                    .id("page-bar")
                    .window_control_area(WindowControlArea::Drag)
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move())
                    .flex()
                    .flex_none()
                    .gap(px(8.))
                    .p(px(14.))
                    .when(!self.open, |d| d.child(self.fold(cx).size(px(34.))))
                    .child(self.server_button(cx))
                    .child(div().flex_1())
                    .child(self.corner(window, cx)),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .px(px(24.))
                    .pt(px(8.))
                    .pb(px(18.))
                    .child(
                        div()
                            .flex_1()
                            .child(
                                div()
                                    .text_size(px(22.))
                                    .line_height(px(30.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(title),
                            )
                            .child(small(about)),
                    )
                    .children(action),
            )
            .child(body)
            .into_any_element()
    }

    fn act(
        &self,
        id: &'static str,
        label: &'static str,
        act: fn(&mut Shell),
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let button = button(id, label, true).on_click(cx.listener(move |this, _, _, cx| {
            act(this);
            cx.notify();
        }));
        Some(button.into_any_element())
    }

    fn players(&self, cx: &mut Context<Self>) -> Part {
        let found = self.matching();
        let total = self.online().len();
        let rows = found.into_iter().map(|i| {
            let menu = cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                this.menu = Some((e.position, Target::Player(i)));
                cx.stop_propagation();
                cx.notify();
            });
            row(("player", i))
                .cursor_pointer()
                .on_mouse_down(MouseButton::Right, menu)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.show_on_map(i);
                    cx.notify();
                }))
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .min_w_0()
                        .items_center()
                        .gap(px(11.))
                        .child(face(&self.faces[i], 30.))
                        .child(
                            div()
                                .min_w_0()
                                .child(name(PLAYERS[i]))
                                .child(small(data::steam_id(i))),
                        ),
                )
                .child(cell(TEAMS[i % TEAMS.len()], 130.))
                .child(cell(grid_name(self.world.players[i].at), 60.))
                .child(cell(
                    format!("{} sa {} dk", data::minutes(i) / 60, data::minutes(i) % 60),
                    90.,
                ))
                .child(cell(format!("{} ms", data::ping(i)), 70.))
        });
        let body = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(head(vec![
                ("Oyuncu", None),
                ("Takım", Some(130.)),
                ("Konum", Some(60.)),
                ("Süre", Some(90.)),
                ("Gecikme", Some(70.)),
            ]))
            .child(list("players").pt(px(6.)).children(rows));
        let about = format!(
            "{total}/{} oyunda. Sağ tıkla işlem yap, tıkla haritada gör.",
            self.server().slots
        );
        ("Oyuncular", about, None, body.into_any_element())
    }

    fn chat_page(&self) -> Part {
        let rows = self
            .chat
            .iter()
            .rev()
            .enumerate()
            .map(|(n, (who, time, text))| {
                row(("chat", n))
                    .child(match who {
                        Some(i) => face(&self.faces[*i], 30.).into_any_element(),
                        None => div()
                            .size(px(30.))
                            .flex_none()
                            .rounded_full()
                            .bg(theme::orange())
                            .into_any_element(),
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(name(who.map_or("Sunucu", |i| PLAYERS[i])))
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .text_color(theme::soft())
                                    .child(text.clone()),
                            ),
                    )
                    .child(small(time.clone()))
            });
        (
            "Sohbet",
            format!("Son {} mesaj", self.chat.len()),
            None,
            list("chat").children(rows).into_any_element(),
        )
    }

    fn reports(&self, cx: &mut Context<Self>) -> Part {
        let rows = REPORTS
            .iter()
            .enumerate()
            .map(|(n, &(who, by, why, when))| {
                let gone = self.gone.contains(&who);
                row(("report", n))
                    .child(face(&self.faces[who], 30.))
                    .child(
                        div().flex_1().min_w_0().child(name(PLAYERS[who])).child(
                            div()
                                .text_size(px(13.))
                                .text_color(theme::soft())
                                .child(why),
                        ),
                    )
                    .child(cell(format!("{} bildirdi", PLAYERS[by]), 150.))
                    .child(cell(when, 90.))
                    .child(if gone {
                        small("Sunucuda değil").w(px(124.)).into_any_element()
                    } else {
                        div()
                            .w(px(124.))
                            .child(button(("watch", n), "Haritada izle", false).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.show_on_map(who);
                                    cx.notify();
                                }),
                            ))
                            .into_any_element()
                    })
            });
        (
            "Raporlar",
            format!("{} açık rapor", REPORTS.len()),
            None,
            list("reports").children(rows).into_any_element(),
        )
    }

    fn bans(&self) -> Part {
        let rows = BANS.iter().enumerate().map(|(n, &(who, why, until))| {
            row(("ban", n))
                .child(name(who).flex_1())
                .child(cell(why, 200.))
                .child(cell(until, 120.))
        });
        let body = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(head(vec![
                ("Oyuncu", None),
                ("Neden", Some(200.)),
                ("Süre", Some(120.)),
            ]))
            .child(list("bans").pt(px(6.)).children(rows));
        (
            "Yasaklar",
            format!("{} oyuncu giremiyor", BANS.len()),
            None,
            body.into_any_element(),
        )
    }

    fn console(&self, window: &Window, cx: &mut Context<Self>) -> Part {
        let lines = self.log.iter().rev().enumerate().map(|(i, line)| {
            let color = match line.kind {
                LineKind::Info => theme::soft(),
                LineKind::Chat => theme::text(),
                LineKind::Warn => theme::orange(),
                LineKind::Command => theme::green(),
            };
            div()
                .id(("line", i))
                .flex()
                .flex_none()
                .gap(px(14.))
                .child(
                    div()
                        .flex_none()
                        .text_color(theme::dim())
                        .child(line.time.clone()),
                )
                .child(div().min_w_0().text_color(color).child(line.text.clone()))
        });
        let body = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .mx(px(24.))
            .mb(px(24.))
            .rounded(px(8.))
            .bg(theme::field())
            .font_family("Geist Mono")
            .text_size(px(13.))
            .child(
                // Son satır hep altta dursun diye ters sıra.
                div()
                    .flex()
                    .flex_col_reverse()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .p(px(14.))
                    .gap(px(3.))
                    .children(lines),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(10.))
                    .h(px(42.))
                    .px(px(14.))
                    .border_t_1()
                    .border_color(theme::line())
                    .child(div().text_color(theme::green()).child(">"))
                    .child(self.input(
                        Field::Command,
                        "Komut yaz, örneğin: say merhaba",
                        window,
                        cx,
                    )),
            );
        let save = self.act("save", "Dünyayı kaydet", |s| s.run_command("save"), cx);
        (
            "Konsol",
            self.server().address.into(),
            save,
            body.into_any_element(),
        )
    }

    fn plugin_page(&self, cx: &mut Context<Self>) -> Part {
        let on = self.plugins.iter().filter(|p| p.on).count();
        let rows = self.plugins.iter().enumerate().map(|(i, plugin)| {
            row(("plugin", i))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(name(plugin.name))
                        .child(small(plugin.about)),
                )
                .child(cell(plugin.version, 70.))
                .child(
                    switch(("plugin-switch", i), plugin.on).on_click(cx.listener(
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
                    )),
                )
        });
        let about = format!("Carbon, {} eklentinin {on} tanesi açık", self.plugins.len());
        (
            "Eklentiler",
            about,
            None,
            list("plugins").children(rows).into_any_element(),
        )
    }

    fn backups(&self, cx: &mut Context<Self>) -> Part {
        let now = self.act(
            "backup",
            "Şimdi yedekle",
            |s| s.say("Yedek alındı, 413 MB", LineKind::Info),
            cx,
        );
        let rows = BACKUPS.iter().enumerate().map(|(i, &(when, why, size))| {
            row(("backup", i))
                .child(name(when).flex_1())
                .child(cell(why, 170.))
                .child(cell(size, 80.))
                .child(
                    button(("restore", i), "Geri yükle", false).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.say(format!("{when} yedeği geri yüklendi"), LineKind::Info);
                            cx.notify();
                        },
                    )),
                )
        });
        let about = "6 saatte bir, ayrıca wipe ve güncelleme öncesi".to_string();
        (
            "Yedekler",
            about,
            now,
            list("backups").children(rows).into_any_element(),
        )
    }

    fn settings_page(&self, cx: &mut Context<Self>) -> Part {
        let line = |title: &'static str, about: &'static str| {
            row(title).child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(name(title))
                    .child(small(about)),
            )
        };
        let stepper = |id: &'static str,
                       text: String,
                       change: fn(&mut Settings, bool),
                       cx: &mut Context<Self>| {
            let press = |up: bool, icon, label, cx: &mut Context<Self>| {
                glyph((id, up as usize), icon, label, theme::soft()).on_click(cx.listener(
                    move |this, _, _, cx| {
                        change(&mut this.settings, up);
                        cx.notify();
                    },
                ))
            };
            div()
                .flex()
                .flex_none()
                .items_center()
                .p(px(3.))
                .rounded(px(6.))
                .bg(theme::field())
                .child(press(false, "minus", "Azalt", cx))
                .child(
                    div()
                        .w(px(70.))
                        .text_center()
                        .text_size(px(13.))
                        .child(text),
                )
                .child(press(true, "plus", "Artır", cx))
        };
        let toggle =
            |id: &'static str, on: bool, flip: fn(&mut Settings), cx: &mut Context<Self>| {
                switch(id, on).on_click(cx.listener(move |this, _, _, cx| {
                    flip(&mut this.settings);
                    cx.notify();
                }))
            };
        let s = &self.settings;
        let body = list("settings")
            .child(
                line("Oyuncu sınırı", "Aynı anda bağlanabilecek en fazla kişi").child(stepper(
                    "slots",
                    s.slots.to_string(),
                    |s, up| s.slots = step(s.slots, up, 10, 10, 500),
                    cx,
                )),
            )
            .child(
                line("Harita boyutu", "Yeni boyut bir sonraki wipe ile gelir").child(stepper(
                    "world",
                    format!("{} m", s.world),
                    |s, up| s.world = step(s.world, up, 250, 1000, 6000),
                    cx,
                )),
            )
            .child(
                line("Toplama hızı", "Odun, taş ve metal kaç kat gelsin").child(stepper(
                    "gather",
                    format!("{}x", s.gather),
                    |s, up| s.gather = step(s.gather, up, 1, 1, 10),
                    cx,
                )),
            )
            .child(
                line("PvP", "Oyuncular birbirine hasar verebilir").child(toggle(
                    "pvp",
                    s.pvp,
                    |s| s.pvp ^= true,
                    cx,
                )),
            )
            .child(
                line(
                    "Otomatik güncelleme",
                    "Oyun güncellenince yedek alır ve günceller",
                )
                .child(toggle(
                    "update",
                    s.auto_update,
                    |s| s.auto_update ^= true,
                    cx,
                )),
            )
            .child(
                line(
                    "Çökünce yeniden başlat",
                    "Sunucu beklenmedik kapanırsa tekrar açar",
                )
                .child(toggle(
                    "crash",
                    s.auto_restart,
                    |s| s.auto_restart ^= true,
                    cx,
                )),
            );
        let save = self.act(
            "save-settings",
            "Kaydet",
            |s| s.say("Ayarlar kaydedildi", LineKind::Info),
            cx,
        );
        (
            "Ayarlar",
            self.server().name.to_string(),
            save,
            body.into_any_element(),
        )
    }
}

/// Başlık, açıklama, sağdaki düğme ve gövde.
type Part = (&'static str, String, Option<AnyElement>, AnyElement);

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
