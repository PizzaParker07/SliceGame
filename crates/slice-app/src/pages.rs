//! Harita dışındaki sayfalar: üstte büyük başlık, altında ince çizgili liste.

use gpui::{
    AnyElement, Context, Div, FontWeight, IntoElement, SharedString, Stateful, Window, div,
    linear_color_stop, linear_gradient, prelude::*, px,
};

use crate::{
    data::{BACKUPS, PLAYERS, State, TEAMS},
    icons::icon,
    shell::{Column, LineKind, Settings, Shell, minutes, ping, vitals},
    widgets::{avatar, bar, cover, outlined, plain, primary, small, strong, switch},
};

fn list(id: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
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
    /// Sayfa başlığı: sunucunun görseli, büyük ad ve eylemler.
    fn hero(&self, title: &'static str, about: String, actions: Vec<AnyElement>) -> Div {
        let t = self.theme;
        div()
            .flex()
            .flex_none()
            .items_end()
            .gap(px(20.))
            .px(px(24.))
            .pt(px(24.))
            .pb(px(20.))
            .rounded_t(px(11.))
            .bg(linear_gradient(
                180.,
                linear_color_stop(t.wash(0.13), 0.),
                linear_color_stop(t.wash(0.0), 1.),
            ))
            .child(cover(self.covers.get(&self.current), px(136.), px(12.), t))
            .child(
                div()
                    .min_w_0()
                    .child(small(self.server().name, t).font_weight(FontWeight::MEDIUM))
                    .child(
                        div()
                            .text_size(px(34.))
                            .line_height(px(44.))
                            .font_weight(FontWeight::BOLD)
                            .child(title),
                    )
                    .child(div().text_size(px(13.)).text_color(t.dim()).child(about))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .mt(px(14.))
                            .h(px(32.))
                            .children(actions),
                    ),
            )
    }

    fn table_head(&self) -> Div {
        let t = self.theme;
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(16.))
            .h(px(34.))
            .px(px(24.))
            .bg(t.head())
            .border_b_1()
            .border_color(t.line())
            .text_size(px(13.))
            .text_color(t.dim())
    }

    /// Solda ad ve açıklama, sağda kontrol olan satır.
    fn entry(&self, title: impl Into<SharedString>, about: impl Into<SharedString>) -> Div {
        let t = self.theme;
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(16.))
            .min_h(px(58.))
            .px(px(24.))
            .border_b_1()
            .border_color(t.line())
            .hover(|s| s.bg(t.wash(0.05)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(strong(title))
                    .child(small(about, t)),
            )
    }

    pub fn console_page(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let save =
            primary("save", "save", "Dünyayı kaydet", t).on_click(cx.listener(|this, _, _, cx| {
                this.run_command("save");
                cx.notify();
            }));
        let clear = outlined("clear", "x", "Konsolu temizle", false, t).on_click(cx.listener(
            |this, _, _, cx| {
                this.log.clear();
                cx.notify();
            },
        ));
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(self.hero(
                "Konsol",
                format!(
                    "{} satır, help yazarak komutları görebilirsin",
                    self.log.len()
                ),
                vec![save.into_any_element(), clear.into_any_element()],
            ))
            .child(
                self.console(window, cx)
                    .flex_1()
                    .min_h_0()
                    .border_t_1()
                    .border_color(t.line()),
            )
            .into_any_element()
    }

    pub fn players_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let mut online = self.online();
        let (column, reverse) = self.sort;
        online.sort_by(|a, b| {
            let order = match column {
                Column::Name => PLAYERS[*a].to_lowercase().cmp(&PLAYERS[*b].to_lowercase()),
                Column::Health => vitals(*a).0.total_cmp(&vitals(*b).0),
                Column::Time => minutes(*a).cmp(&minutes(*b)),
                Column::Ping => ping(*a).cmp(&ping(*b)),
            };
            if reverse { order.reverse() } else { order }
        });
        let sorter = |label: &'static str, by: Column, cx: &mut Context<Self>| {
            let on = column == by;
            div()
                .id(label)
                .flex()
                .items_center()
                .gap(px(5.))
                .cursor_pointer()
                .when(on, |d| d.text_color(t.text()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let same = this.sort.0 == by;
                    this.sort = (
                        by,
                        if same {
                            !this.sort.1
                        } else {
                            by != Column::Name
                        },
                    );
                    cx.notify();
                }))
                .child(label)
                .child(icon("chevrons-up-down", px(12.)).text_color(if on {
                    t.accent()
                } else {
                    t.dim()
                }))
        };
        let head = self
            .table_head()
            .child(div().w(px(22.)).child("#"))
            .child(sorter("Oyuncu", Column::Name, cx).flex_1())
            .child(div().w(px(70.)).child("Konum"))
            .child(sorter("Can", Column::Health, cx).w(px(110.)))
            .child(sorter("Süre", Column::Time, cx).w(px(90.)))
            .child(sorter("Gecikme", Column::Ping, cx).w(px(84.)))
            .child(div().w(px(68.)));
        let count = online.len();
        let rows = online.into_iter().enumerate().map(|(place, i)| {
            let picked = self.selected == Some(i);
            let (grid, _) = self.whereabouts(i);
            let text = |v: String, w: f32| {
                div()
                    .w(px(w))
                    .text_size(px(13.))
                    .text_color(t.dim())
                    .child(v)
            };
            div()
                .id(("row", i))
                .flex()
                .flex_none()
                .items_center()
                .gap(px(16.))
                .h(px(54.))
                .px(px(24.))
                .border_b_1()
                .border_color(t.line())
                .cursor_pointer()
                .when(picked, |d| d.bg(t.wash(0.15)))
                .when(!picked, |d| d.hover(|s| s.bg(t.wash(0.05))))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.select(i);
                    cx.notify();
                }))
                .child(text((place + 1).to_string(), 22.))
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .min_w_0()
                        .items_center()
                        .gap(px(12.))
                        .child(avatar(PLAYERS[i], px(34.), t))
                        .child(
                            div()
                                .min_w_0()
                                .child(strong(PLAYERS[i]).truncate())
                                .child(small(TEAMS[i % TEAMS.len()], t)),
                        ),
                )
                .child(text(grid.to_string(), 70.))
                .child(div().w(px(110.)).child(bar(vitals(i).0, t)))
                .child(text(
                    format!("{} sa {} dk", minutes(i) / 60, minutes(i) % 60),
                    90.,
                ))
                .child(text(format!("{} ms", ping(i)), 84.))
                .child(
                    div()
                        .w(px(68.))
                        .flex()
                        .gap(px(4.))
                        .child(
                            plain(("see", i), "map", "Haritada göster", false, t).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.focus_player(i);
                                    cx.notify();
                                }),
                            ),
                        )
                        .child(
                            plain(("kick", i), "log-out", "Sunucudan at", false, t).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.kick(i, cx);
                                }),
                            ),
                        ),
                )
        });
        let hello = primary("hello", "users", "Herkese duyuru", t).on_click(cx.listener(
            |this, _, _, cx| {
                this.run_command("say Sunucu 10 dakika sonra yeniden başlayacak");
                cx.notify();
            },
        ));
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(self.hero(
                "Oyuncular",
                format!("{count} oyunda, {} kişilik yer", self.server().slots),
                vec![hello.into_any_element()],
            ))
            .child(head)
            .when(count == 0, |d| {
                let text = if self.server().state == State::Running {
                    "Sunucuda henüz kimse yok."
                } else {
                    "Sunucu kapalı. Başlatınca oyuncular burada görünür."
                };
                d.child(small(text, t).p(px(24.)))
            })
            .child(list("rows").children(rows))
            .into_any_element()
    }

    pub fn plugins_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let on = self.plugins.iter().filter(|p| p.on).count();
        let rows = self.plugins.iter().enumerate().map(|(i, plugin)| {
            self.entry(plugin.name, plugin.about)
                .child(small(plugin.version, t).w(px(60.)))
                .child(switch(("plugin", i), plugin.on, t).on_click(cx.listener(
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
        let add = primary("add-plugin", "plus", "Eklenti ekle", t).on_click(cx.listener(
            |this, _, _, cx| {
                this.say("Eklenti mağazası bu örnekte yok", LineKind::Warn);
                cx.notify();
            },
        ));
        let reload = outlined("reload", "rotate-cw", "Hepsini yeniden yükle", false, t).on_click(
            cx.listener(|this, _, _, cx| {
                this.say("Eklentiler yeniden yüklendi", LineKind::Info);
                cx.notify();
            }),
        );
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(self.hero(
                "Eklentiler",
                format!("Carbon, {} eklentinin {on} tanesi açık", self.plugins.len()),
                vec![add.into_any_element(), reload.into_any_element()],
            ))
            .child(
                self.table_head()
                    .child(div().flex_1().child("Ad"))
                    .child(div().w(px(60.)).child("Sürüm"))
                    .child(div().w(px(38.)).child("Açık")),
            )
            .child(list("plugins").children(rows))
            .into_any_element()
    }

    pub fn settings_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let stepper = |id: &'static str,
                       text: String,
                       change: fn(&mut Settings, bool),
                       cx: &mut Context<Self>| {
            let press = |up: bool, glyph, label, cx: &mut Context<Self>| {
                outlined((id, up as usize), glyph, label, false, t).on_click(cx.listener(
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
                .child(press(false, "minus", "Azalt", cx))
                .child(
                    div()
                        .w(px(82.))
                        .text_center()
                        .text_size(px(14.))
                        .font_weight(FontWeight::MEDIUM)
                        .child(text),
                )
                .child(press(true, "plus", "Artır", cx))
        };
        let toggle =
            |id: &'static str, on: bool, flip: fn(&mut Settings), cx: &mut Context<Self>| {
                switch(id, on, t).on_click(cx.listener(move |this, _, _, cx| {
                    flip(&mut this.settings);
                    cx.notify();
                }))
            };
        let s = &self.settings;
        let save = primary("save-settings", "save", "Kaydet", t).on_click(cx.listener(
            |this, _, _, cx| {
                this.say("Ayarlar kaydedildi", LineKind::Info);
                cx.notify();
            },
        ));
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(self.hero(
                "Ayarlar",
                self.server().address.into(),
                vec![save.into_any_element()],
            ))
            .child(
                list("settings")
                    .border_t_1()
                    .border_color(t.line())
                    .child(
                        self.entry("Oyuncu sınırı", "Aynı anda bağlanabilecek en fazla kişi")
                            .child(stepper(
                                "slots",
                                s.slots.to_string(),
                                |s, up| s.slots = step(s.slots, up, 10, 10, 500),
                                cx,
                            )),
                    )
                    .child(
                        self.entry("Harita boyutu", "Yeni boyut bir sonraki wipe ile gelir")
                            .child(stepper(
                                "world",
                                format!("{} m", s.world),
                                |s, up| s.world = step(s.world, up, 250, 1000, 6000),
                                cx,
                            )),
                    )
                    .child(
                        self.entry("Toplama hızı", "Odun, taş ve metal kaç kat gelsin")
                            .child(stepper(
                                "gather",
                                format!("{}x", s.gather),
                                |s, up| s.gather = step(s.gather, up, 1, 1, 10),
                                cx,
                            )),
                    )
                    .child(
                        self.entry("PvP", "Oyuncular birbirine hasar verebilir")
                            .child(toggle("pvp", s.pvp, |s| s.pvp ^= true, cx)),
                    )
                    .child(
                        self.entry(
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
                        self.entry(
                            "Çökünce yeniden başlat",
                            "Sunucu beklenmedik kapanırsa tekrar açar",
                        )
                        .child(toggle(
                            "crash",
                            s.auto_restart,
                            |s| s.auto_restart ^= true,
                            cx,
                        )),
                    ),
            )
            .into_any_element()
    }

    pub fn backups_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let rows = BACKUPS.iter().enumerate().map(|(i, backup)| {
            self.entry(backup.when, backup.why)
                .child(small(backup.size, t).w(px(70.)))
                .child(
                    outlined(("restore", i), "rotate-cw", "Bu yedeğe dön", false, t).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.say(
                                format!("{} yedeği geri yüklendi", BACKUPS[i].when),
                                LineKind::Info,
                            );
                            cx.notify();
                        }),
                    ),
                )
        });
        let now = primary("backup-now", "archive", "Şimdi yedekle", t).on_click(cx.listener(
            |this, _, _, cx| {
                this.say("Yedek alındı, 413 MB", LineKind::Info);
                cx.notify();
            },
        ));
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(self.hero(
                "Yedekler",
                "Her 6 saatte bir otomatik, wipe ve güncelleme öncesi ayrıca".into(),
                vec![now.into_any_element()],
            ))
            .child(
                self.table_head()
                    .child(div().flex_1().child("Zaman"))
                    .child(div().w(px(70.)).child("Boyut"))
                    .child(div().w(px(38.))),
            )
            .child(list("backups").children(rows))
            .into_any_element()
    }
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
