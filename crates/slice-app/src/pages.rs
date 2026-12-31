//! Harita dışındaki ekranlar.

use gpui::{
    AnyElement, Context, Corners, Div, FontWeight, IntoElement, MouseButton, MouseDownEvent,
    SharedString, Window, bounds, canvas, div, fill, point, prelude::*, px, size,
};

use crate::{
    art::{RUIN, Thing},
    data::{BACKUPS, DIMS, MODES, Stack},
    icons::icon,
    live::MODE_WORDS,
    live::older,
    map::{SAMPLE, SIZE, Spot, View},
    shell::{Field, Grab, LineKind, Page, Shell},
    sound::Taps,
    ui::{
        RED, bar, bold, c, crop, crops, head, ink, meter, pill, shade, slot, soft, switch, white,
    },
};

/// Dock ile başlık arasında kalan alan.
fn on_stage(width: f32, children: Vec<AnyElement>) -> AnyElement {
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
                .max_w(px(width))
                .h_full()
                .flex()
                .gap(px(22.))
                .children(children),
        )
        .into_any_element()
}
fn big(size: f32, value: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(size))
        .line_height(px(size * 1.05))
        .font_weight(FontWeight::BOLD)
        .child(value.into())
}
fn span(minutes: u32) -> String {
    if minutes < 60 {
        format!("{minutes} dk")
    } else {
        format!("{} sa {} dk", minutes / 60, minutes % 60)
    }
}

const SILENT: &str = "Minecraft 1.12 ve öncesinde sunucu, oyuncunun yerini, canını \
                      ve eşyalarını bildirmiyor.";

impl Shell {
    pub fn players_page(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let mut online: Vec<_> = self.online().collect();
        if online.is_empty() {
            return div()
                .absolute()
                .inset_0()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(12.))
                .child(big(40., "Şu an kimse yok"))
                .child(soft(18., "Biri girince burada görünür"))
                .into_any_element();
        }
        online.sort_by_key(|i| std::cmp::Reverse(self.people[*i].minutes));
        let i = self
            .selected
            .filter(|i| online.contains(i))
            .or(self.longest())
            .unwrap_or(0);
        let buttons = self.person_buttons(i, cx);
        let small = self.small_desk(i, cx);
        let desk = self.gift_desk(i, window, cx);
        let rows = online.into_iter().map(|p| {
            let person = &self.people[p];
            div()
                .id(("row", p))
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(15.))
                .h(px(66.))
                .px(px(16.))
                .rounded(px(18.))
                .cursor_pointer()
                .taps()
                .when(p == i, |d| d.bg(white(0.15)))
                .hover(|s| s.bg(white(0.1)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.selected = Some(p);
                    cx.notify();
                }))
                .child(head(&self.art.faces[p], 46.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(bold(17., person.name.clone()))
                        .child(soft(
                            14.,
                            match (person.mode, person.ping) {
                                (Some(mode), _) => MODES[mode].to_string(),
                                (_, Some(ping)) => format!("{ping} ms"),
                                _ => String::new(),
                            },
                        )),
                )
                .child(soft(15., self.whereabouts(p)))
                .child(soft(15., span(person.minutes)).w(px(88.)).text_right())
        });
        let person = &self.people[i];
        let accent = self.accent();
        let modes = MODES.iter().enumerate().map(|(m, label)| {
            let on = person.mode == Some(m);
            div()
                .id(*label)
                .flex_1()
                .flex()
                .justify_center()
                .py(px(9.))
                .rounded(px(14.))
                .cursor_pointer()
                .taps()
                .when(on, |d| d.bg(gpui::white()).text_color(ink()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set_mode(i, m);
                    cx.notify();
                }))
                .child(bold(15.5, *label))
        });
        let armour = ["crown", "t-shirt", "shield", "navigation-arrow"]
            .iter()
            .zip(&person.armour);
        let armour = armour
            .take(if self.live.is_some() { 4 } else { 3 })
            .map(|(glyph, item)| {
                let worn = item.is_some() || self.live.is_none();
                slot(&self.art, item.as_ref(), 62., 0.11).when(item.is_none(), |d| {
                    d.child(icon(
                        glyph,
                        30.,
                        if worn { c(0x8FE8E2) } else { white(0.22) },
                    ))
                })
            });
        let line = |items: Vec<Option<Stack>>, tone: f32| {
            div().flex().justify_between().children(
                items
                    .into_iter()
                    .map(|item| slot(&self.art, item.as_ref(), 62., tone))
                    .collect::<Vec<_>>(),
            )
        };
        let list = self
            .glass(26.)
            .relative()
            .w(px(490.))
            .flex_none()
            .h_full()
            .p(px(12.))
            .child(
                div()
                    .id("people")
                    .relative()
                    .h_full()
                    .flex()
                    .flex_col()
                    .overflow_y_scroll()
                    .children(rows),
            );
        let mute = self
            .live
            .as_ref()
            .and_then(|l| l.server())
            .is_some_and(|s| older(&s.minecraft, 13));
        let detail = self
            .glass(26.)
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .p(px(28.))
            .flex()
            .flex_col()
            .child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .gap(px(24.))
                    .child(head(&self.art.faces[i], 104.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(big(48., person.name.clone()))
                            .child(
                                soft(
                                    17.,
                                    person.level.map_or(self.whereabouts(i), |l| {
                                        format!("Seviye {l}, {}", DIMS[person.dim])
                                    }),
                                )
                                .mt(px(6.)),
                            )
                            .when(self.bag_opens() && !mute, |d| {
                                let (heart, food) = (&self.art.heart, &self.art.food);
                                d.child(
                                    div()
                                        .flex()
                                        .gap(px(22.))
                                        .mt(px(9.))
                                        .child(meter(&heart[0], &heart[1], person.hearts, 15.))
                                        .child(meter(&food[0], &food[1], person.food, 15.)),
                                )
                            }),
                    )
                    .when(!mute && person.placed, |d| {
                        d.child(pill("see", "Haritada gör", accent, c(0x10200A)).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.show(i);
                                cx.notify();
                            }),
                        ))
                    })
                    .child(buttons),
            )
            .children(small);
        if let Some(desk) = desk {
            let detail = detail.child(desk);
            return on_stage(
                1368.,
                vec![list.into_any_element(), detail.into_any_element()],
            );
        }
        if self.on_rust() {
            let detail = detail.child(self.facts(i, cx));
            return on_stage(
                1368.,
                vec![list.into_any_element(), detail.into_any_element()],
            );
        }
        if self.bag_opens() && !mute {
            let detail = detail.child(self.bag_page(i, window, cx));
            return on_stage(
                1368.,
                vec![list.into_any_element(), detail.into_any_element()],
            );
        }
        let detail = detail
            .child(
                div()
                    .relative()
                    .flex()
                    .gap(px(32.))
                    .my(px(20.))
                    .child(meter(
                        &self.art.heart[0],
                        &self.art.heart[1],
                        person.hearts,
                        20.,
                    ))
                    .child(meter(
                        &self.art.food[0],
                        &self.art.food[1],
                        person.food,
                        20.,
                    )),
            )
            .child(
                div()
                    .relative()
                    .flex()
                    .p(px(5.))
                    .mb(px(20.))
                    .rounded(px(18.))
                    .bg(white(0.11))
                    .children(modes),
            )
            .child(if mute {
                div().relative().child(soft(17., SILENT)).into_any_element()
            } else {
                div()
                    .id("bag")
                    .relative()
                    .flex()
                    .gap(px(18.))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(div().flex().flex_col().gap(px(6.)).children(armour))
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .children(person.bag.chunks(9).map(|part| line(part.to_vec(), 0.11)))
                            .child(line(person.hotbar.to_vec(), 0.2).mt(px(9.))),
                    )
                    .into_any_element()
            });
        on_stage(
            1368.,
            vec![list.into_any_element(), detail.into_any_element()],
        )
    }

    pub fn set_mode(&mut self, i: usize, m: usize) {
        if self.live.is_some() {
            let name = &self.people[i].name;
            self.run(&format!("gamemode {} {name}", MODE_WORDS[m]));
            // Doğrusu sunucudan gelene kadar.
            self.people[i].mode = Some(m);
            return;
        }
        self.people[i].mode = Some(m);
        self.say(
            format!("{} artık {} modunda", self.people[i].name, MODES[m]),
            LineKind::Info,
        );
    }

    /// Oyuncunun yeri: Minecraft'ta boyut, Rust'ta ızgaradaki hücre.
    fn whereabouts(&self, i: usize) -> String {
        let person = &self.people[i];
        if !person.placed {
            return String::new();
        }
        match self.grid() {
            Some(grid) => grid.name(self.walkers[i].at).unwrap_or("Açık deniz".into()),
            None => DIMS[person.dim].into(),
        }
    }

    /// Rust oyuncusunun bilinenleri ve yasaklama.
    fn facts(&self, i: usize, cx: &mut Context<Self>) -> Div {
        let person = &self.people[i];
        let steam = person.steam.clone().unwrap_or_default();
        let copy = steam.clone();
        let fact = |label: &'static str, value: String| {
            div()
                .relative()
                .flex_1()
                .min_w_0()
                .p(px(20.))
                .rounded(px(22.))
                .bg(white(0.1))
                .child(soft(14., label))
                .child(bold(22., value).mt(px(4.)).truncate())
        };
        let row = || div().relative().flex().gap(px(12.));
        div()
            .relative()
            .flex()
            .flex_col()
            .gap(px(12.))
            .mt(px(26.))
            .child(
                row()
                    .child(fact(
                        "Can",
                        person.hearts.map_or("?".into(), |h| format!("%{}", h * 10)),
                    ))
                    .child(fact(
                        "Gecikme",
                        person.ping.map_or("?".into(), |p| format!("{p} ms")),
                    ))
                    .child(fact("Oyunda", span(person.minutes))),
            )
            .child(
                row()
                    .child(
                        fact("SteamID", steam)
                            .id("steam")
                            .cursor_pointer()
                            .taps()
                            .hover(|s| s.bg(white(0.16)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let text = gpui::ClipboardItem::new_string(copy.clone());
                                cx.write_to_clipboard(text);
                                this.tell("SteamID kopyalandı");
                                cx.notify();
                            })),
                    )
                    .child(
                        pill("ban-player", "Yasakla", c(RED), gpui::white())
                            .relative()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.ban(i);
                                cx.notify();
                            })),
                    ),
            )
    }

    pub fn chat_page(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let accent = self.accent();
        let lines = self
            .chat
            .iter()
            .rev()
            .take(14)
            .enumerate()
            .map(|(n, (who, line))| {
                let mine = who.is_none();
                div()
                    .id(("line", n))
                    .flex()
                    .flex_none()
                    .items_end()
                    .gap(px(13.))
                    .when(mine, |d| d.justify_end())
                    .when_some(*who, |d, i| d.child(head(&self.art.faces[i], 44.)))
                    .child(
                        div()
                            .max_w(px(560.))
                            .px(px(19.))
                            .py(px(12.))
                            .rounded(px(24.))
                            .when(mine, |d| {
                                d.rounded_br(px(6.)).bg(accent).text_color(c(0x10200A))
                            })
                            .when(!mine, |d| {
                                d.rounded_bl(px(6.)).bg(gpui::white()).text_color(ink())
                            })
                            .when_some(*who, |d, i| {
                                d.child(bold(13.5, self.people[i].name.clone()).opacity(0.6))
                            })
                            .child(
                                div()
                                    .text_size(px(17.))
                                    .line_height(px(23.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(line.clone()),
                            ),
                    )
            });
        let column = div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(
                div()
                    .flex()
                    .flex_col_reverse()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .gap(px(12.))
                    .children(lines),
            )
            .child(
                self.glass(30.)
                    .relative()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(px(66.))
                    .pl(px(26.))
                    .pr(px(9.))
                    .text_size(px(18.))
                    .child(self.input(Field::Say, "Herkese yaz", window, cx).relative()),
            );
        on_stage(820., vec![column.into_any_element()])
    }

    pub fn console_page(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let rust = self.on_rust();
        let accent = self.accent();
        let lines =
            self.log
                .iter()
                .rev()
                .enumerate()
                .map(|(n, (time, line, kind))| {
                    let color = match kind {
                        LineKind::Info => white(0.6),
                        LineKind::Chat => gpui::white(),
                        LineKind::Warn => c(0xFF8A78),
                        LineKind::Command => accent,
                    };
                    div()
                        .id(("log", n))
                        .flex()
                        .flex_none()
                        .gap(px(22.))
                        .child(
                            div()
                                .flex_none()
                                .text_color(white(0.42))
                                .child(time.clone()),
                        )
                        .child(div().min_w_0().text_color(color).child(
                            if *kind == LineKind::Command {
                                format!("› {line}").into()
                            } else {
                                line.clone()
                            },
                        ))
                });
        let terminal = self
            .glass(26.)
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .font_family("Geist Mono")
            .text_size(px(16.))
            .line_height(px(28.))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(26.))
                    .bg(gpui::black().opacity(0.5)),
            )
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col_reverse()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .px(px(32.))
                    .py(px(18.))
                    .children(lines),
            )
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(14.))
                    .h(px(68.))
                    .m(px(13.))
                    .px(px(24.))
                    .rounded(px(19.))
                    .bg(white(0.11))
                    .text_size(px(19.))
                    .child(div().text_color(accent).child("›"))
                    .child(self.input(
                        Field::Command,
                        if rust {
                            "Komut yaz: say, status, server.save, find"
                        } else {
                            "Komut yaz: say, list, save-all, kick"
                        },
                        window,
                        cx,
                    )),
            );
        // (simge, ad, Minecraft komutu, Rust komutu)
        let quick = [
            ("floppy-disk", "Kaydet", "save-all", "server.save"),
            (
                "megaphone",
                "Duyur",
                "say Sunucu 10 dakika sonra yeniden başlayacak",
                "say Sunucu 10 dakika sonra yeniden başlayacak",
            ),
            ("sun", "Sabah yap", "time set day", "env.time 9"),
            ("moon", "Gece yap", "time set night", "env.time 23"),
            ("users", "Kim var", "list", "status"),
        ];
        let side = self
            .glass(26.)
            .relative()
            .flex_none()
            .w(px(160.))
            .p(px(10.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .children(quick.map(|(glyph, label, minecraft, facepunch)| {
                let command = if rust { facepunch } else { minecraft };
                div()
                    .id(label)
                    .relative()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(8.))
                    .py(px(17.))
                    .rounded(px(18.))
                    .bg(white(0.12))
                    .cursor_pointer()
                    .taps()
                    .hover(|s| s.bg(white(0.2)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.run(command);
                        cx.notify();
                    }))
                    .child(icon(glyph, 28., gpui::white()))
                    .child(bold(15., label))
            }));
        on_stage(
            1180.,
            vec![
                terminal.into_any_element(),
                div().child(side).into_any_element(),
            ],
        )
    }

    pub fn plugins_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let icons = self.plugins.iter().enumerate().map(|(i, plugin)| {
            let picked = i == self.plugin;
            div()
                .id(("plugin", i))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(9.))
                .w(px(172.))
                .cursor_pointer()
                .taps()
                .when(!plugin.on, |d| d.opacity(0.45))
                .hover(|s| s.opacity(0.85))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.plugin = i;
                    cx.notify();
                }))
                .child(
                    div()
                        .p(px(5.))
                        .rounded(px(38.))
                        .when(picked, |d| d.bg(gpui::white()))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_center()
                                .size(px(108.))
                                .rounded(px(33.))
                                .bg(c(plugin.color))
                                .child(icon(
                                    plugin.icon,
                                    56.,
                                    if plugin.color == 0xFFC83D {
                                        c(0x3A2A00)
                                    } else {
                                        gpui::white()
                                    },
                                )),
                        ),
                )
                .child(bold(15.5, plugin.name))
        });
        let plugin = &self.plugins[self.plugin];
        let i = self.plugin;
        let detail =
            self.glass(26.)
                .relative()
                .flex_none()
                .w(px(388.))
                .p(px(28.))
                .child(
                    div()
                        .relative()
                        .flex()
                        .items_center()
                        .gap(px(18.))
                        .child(
                            div()
                                .flex()
                                .flex_none()
                                .items_center()
                                .justify_center()
                                .size(px(78.))
                                .rounded(px(24.))
                                .bg(c(plugin.color))
                                .child(icon(plugin.icon, 42., gpui::white())),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(big(26., plugin.name))
                                .child(soft(15., "Modrinth'ten")),
                        )
                        .child(switch("plugin-on", plugin.on, self.accent()).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.plugins[i].on ^= true;
                                let what = if this.plugins[i].on {
                                    "açıldı"
                                } else {
                                    "kapandı"
                                };
                                this.say(
                                    format!("{} {what}", this.plugins[i].name),
                                    LineKind::Info,
                                );
                                cx.notify();
                            }),
                        )),
                )
                .child(
                    div()
                        .relative()
                        .my(px(20.))
                        .text_size(px(16.))
                        .line_height(px(23.))
                        .text_color(white(0.86))
                        .child(plugin.about),
                )
                .children(plugin.options.iter().map(|(name, value)| {
                    div()
                        .relative()
                        .flex()
                        .justify_between()
                        .px(px(17.))
                        .py(px(14.))
                        .mb(px(8.))
                        .rounded(px(16.))
                        .bg(white(0.12))
                        .child(bold(16., *name))
                        .child(soft(16., *value))
                }))
                .when(plugin.name == "Blok Kaydı", |d| {
                    d.child(
                        pill("damage", "Zararları aç", self.accent(), c(0x10200A))
                            .relative()
                            .mt(px(16.))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.page = Page::Damage;
                                this.dim = 0;
                                cx.notify();
                            })),
                    )
                });
        on_stage(
            1200.,
            vec![
                div()
                    .id("plugins")
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_y_scroll()
                    .flex()
                    .flex_wrap()
                    .content_start()
                    .gap_y(px(30.))
                    .pt(px(20.))
                    .children(icons)
                    .into_any_element(),
                div().child(detail).into_any_element(),
            ],
        )
    }

    pub fn worlds_page(&self, cx: &mut Context<Self>) -> AnyElement {
        const ABOUT: [(&str, f32, &str, Spot); 3] = [
            ("4,2 GB", 0.74, "Etrafı önceden üretiliyor", (0.40, 0.42)),
            ("1,9 GB", 1.0, "Üretimi bitti", (0.45, 0.40)),
            ("0,7 GB", 0.12, "Üretim durdu", (0.43, 0.36)),
        ];
        let cards = ABOUT
            .iter()
            .enumerate()
            .map(|(i, &(size, part, state, middle))| {
                let on = i == self.dim;
                let thumb = self.thumb(i, middle, 2000., 700.);
                let area = self.live.as_ref().map(|l| l.saved(i));
                let size = match area {
                    None => size.to_string(),
                    Some(None) => "henüz üretilmedi".into(),
                    Some(Some([x0, z0, x1, z1])) => format!("{} x {} blok", x1 - x0, z1 - z0),
                };
                let people = self.online().filter(|p| self.people[*p].dim == i).count();
                let who = if people == 0 {
                    "Kimse yok".to_string()
                } else {
                    format!("{people} kişi burada")
                };
                let card = div()
                    .relative()
                    .h_full()
                    .min_w_0()
                    .overflow_hidden()
                    .rounded(px(36.))
                    .children(crops(thumb, 36.))
                    .child(shade(36.))
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .rounded(px(36.))
                            .when(on, |d| d.border_4().border_color(self.accent())),
                    )
                    .child(
                        div()
                            .absolute()
                            .left(px(28.))
                            .right(px(28.))
                            .bottom(px(26.))
                            .child(big(if on { 58. } else { 42. }, DIMS[i]))
                            .child(soft(17., format!("{who}, {size}")).mt(px(6.)).mb(px(18.)))
                            .when(area.is_none(), |d| {
                                d.child(
                                    div()
                                        .flex()
                                        .justify_between()
                                        .mb(px(8.))
                                        .child(bold(15., state))
                                        .child(bold(15., format!("%{:.0}", part * 100.0))),
                                )
                                .child(bar(
                                    ("page-bar", 1_usize),
                                    part,
                                    8.,
                                    c(0xA6F25C),
                                ))
                            })
                            .child(
                                pill(
                                    ("open", i),
                                    "Haritasını aç",
                                    if on { self.accent() } else { white(0.16) },
                                    if on { c(0x10200A) } else { gpui::white() },
                                )
                                .mt(px(20.))
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.dim = i;
                                        this.page = Page::Map;
                                        this.selected = this.here().first().copied();
                                        cx.notify();
                                    },
                                )),
                            ),
                    );
                if on {
                    card.flex_grow(1.6).flex_basis(px(0.))
                } else {
                    card.flex_grow(1.0).flex_basis(px(0.))
                }
                .into_any_element()
            });
        on_stage(1232., cards.collect())
    }

    pub fn backups_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let ground = self.grounds[0].as_ref().map(|g| g.full.clone());
        let (when, _, about, middle) = BACKUPS[self.backup];
        let hero = div()
            .relative()
            .flex_1()
            .min_h_0()
            .rounded(px(26.))
            .child(crop(ground.clone(), middle, 2600., 26.))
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
                    .child(
                        div()
                            .child(big(58., when))
                            .child(soft(18., about).mt(px(8.))),
                    )
                    .child(
                        pill("restore", "Bu ana dön", self.accent(), c(0x10200A)).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.say(
                                    format!("{} yedeğine dönüldü", BACKUPS[this.backup].0),
                                    LineKind::Info,
                                );
                                this.page = Page::Map;
                                this.dim = 0;
                                cx.notify();
                            }),
                        ),
                    ),
            );
        let strip = BACKUPS
            .iter()
            .enumerate()
            .map(|(i, (when, why, _, middle))| {
                div()
                    .id(("backup", i))
                    .relative()
                    .flex_1()
                    .h(px(124.))
                    .rounded(px(25.))
                    .cursor_pointer()
                    .taps()
                    .hover(|s| s.opacity(0.88))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.backup = i;
                        cx.notify();
                    }))
                    .child(crop(ground.clone(), *middle, 1100., 25.))
                    .child(shade(25.))
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .rounded(px(25.))
                            .when(i == self.backup, |d| {
                                d.border_4().border_color(self.accent())
                            }),
                    )
                    .child(
                        div()
                            .absolute()
                            .left(px(16.))
                            .bottom(px(12.))
                            .child(bold(17., *when))
                            .child(soft(14., *why)),
                    )
            });
        let now = self
            .glass(25.)
            .id("backup-now")
            .relative()
            .flex_1()
            .h(px(124.))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .cursor_pointer()
            .taps()
            .on_click(cx.listener(|this, _, _, cx| {
                this.say("Yedek alındı, 4,2 GB", LineKind::Info);
                this.page = Page::Console;
                cx.notify();
            }))
            .child(div().relative().child(icon("plus", 30., gpui::white())))
            .child(bold(16., "Yeni").relative());
        let column = div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(22.))
            .child(hero)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap(px(14.))
                    .children(strip)
                    .child(now),
            );
        on_stage(1080., vec![column.into_any_element()])
    }

    pub fn settings_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let sliders = [
            ("Kişi", "users", 0x7DDB4F),
            ("Görüş", "eye", 0x8FB4FF),
            ("Büyüme", "plant", 0xFFC83D),
            ("Uyuyan", "moon", 0xC9A4FF),
        ];
        let r = self.rules;
        let values = [
            format!("{:.0}", (r[0] * 100.0).max(1.0)),
            format!("{:.0}", (r[1] * 32.0).max(2.0)),
            format!("{:.0}x", (r[2] * 10.0).max(1.0)),
            format!("%{:.0}", r[3] * 100.0),
        ];
        let bars =
            sliders
                .iter()
                .zip(values)
                .enumerate()
                .map(|(i, (&(label, glyph, color), value))| {
                    div()
                        .id(("rule", i))
                        .relative()
                        .flex_1()
                        .h_full()
                        .rounded(px(30.))
                        .overflow_hidden()
                        .bg(white(0.12))
                        .cursor_pointer()
                        .taps()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                                this.grab = Some(Grab::Rule(i));
                                this.drag(e.position, cx);
                            }),
                        )
                        .child(self.track(i))
                        .child(
                            div()
                                .absolute()
                                .left_0()
                                .right_0()
                                .bottom_0()
                                .h(gpui::relative(self.rules[i]))
                                .rounded(px(30.))
                                .bg(c(color)),
                        )
                        .child(
                            div()
                                .absolute()
                                .left_0()
                                .right_0()
                                .top(px(20.))
                                .flex()
                                .justify_center()
                                .child(bold(30., value)),
                        )
                        .child(
                            div()
                                .absolute()
                                .left_0()
                                .right_0()
                                .bottom(px(18.))
                                .flex()
                                .flex_col()
                                .items_center()
                                .gap(px(6.))
                                .text_color(if self.rules[i] > 0.24 {
                                    ink()
                                } else {
                                    gpui::white()
                                })
                                .child(icon(
                                    glyph,
                                    32.,
                                    if self.rules[i] > 0.24 {
                                        ink()
                                    } else {
                                        gpui::white()
                                    },
                                ))
                                .child(bold(15., label)),
                        )
                });
        let tiles = [
            (
                "Eşyalar kalsın",
                ["Ölünce düşer", "Ölünce düşmez"],
                "backpack",
                0x4FAE4A,
            ),
            (
                "Creeper patlaması",
                ["Blok kırmaz", "Blok kırar"],
                "bomb",
                0x17191C,
            ),
            (
                "PvP",
                ["Kapalı", "Oyuncular savaşabilir"],
                "sword",
                0xF2553D,
            ),
            ("Ateş yayılır", ["Kapalı", "Açık"], "fire", 0xF08A2C),
            (
                "Beyaz liste",
                ["Herkes girebilir", "14 kişi ekli"],
                "lock",
                0x3F7DF0,
            ),
            (
                "Uçuş izni",
                ["Yalnız yetkililer", "Herkes uçabilir"],
                "navigation-arrow",
                0x8A5CF0,
            ),
        ];
        let tiles: Vec<AnyElement> = tiles
            .iter()
            .enumerate()
            .map(|(i, &(label, about, glyph, color))| {
                let on = self.toggles[i];
                self.glass(26.)
                    .id(("tile", i))
                    .relative()
                    .flex_1()
                    .h_full()
                    .p(px(20.))
                    .flex()
                    .flex_col()
                    .justify_between()
                    .cursor_pointer()
                    .taps()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggles[i] ^= true;
                        cx.notify();
                    }))
                    .when(on, |d| {
                        d.text_color(ink())
                            .child(div().absolute().inset_0().rounded(px(26.)).bg(white(0.93)))
                    })
                    .child(
                        div()
                            .relative()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(50.))
                            .rounded_full()
                            .bg(if on { c(color) } else { white(0.15) })
                            .child(icon(glyph, 27., gpui::white())),
                    )
                    .child(
                        div().relative().child(bold(18., label)).child(
                            div()
                                .opacity(0.72)
                                .text_size(px(14.5))
                                .font_weight(FontWeight::MEDIUM)
                                .child(about[on as usize]),
                        ),
                    )
                    .into_any_element()
            })
            .collect();
        let mut tiles = tiles.into_iter();
        let mut pair = || {
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .gap(px(16.))
                .children(tiles.by_ref().take(2).collect::<Vec<_>>())
        };
        let right = div()
            .flex_1()
            .h_full()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(pair())
            .child(pair())
            .child(pair());
        let levels = ["Barışçıl", "Kolay", "Normal", "Zor"]
            .iter()
            .enumerate()
            .map(|(i, label)| {
                let on = i == self.difficulty;
                div()
                    .id(*label)
                    .flex_1()
                    .flex()
                    .justify_center()
                    .py(px(15.))
                    .rounded(px(16.))
                    .cursor_pointer()
                    .taps()
                    .when(on, |d| d.bg(c([0x4FAE4A, 0x3F7DF0, 0xF08A2C, 0xFF5A45][i])))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.difficulty = i;
                        cx.notify();
                    }))
                    .child(bold(17., *label))
            });
        let about = [
            "Canavar çıkmaz",
            "Canavarlar az vurur",
            "Alışılmış hâli",
            "Canavarlar daha çok vurur",
        ][self.difficulty];
        let left = div()
            .flex_1()
            .h_full()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(
                self.glass(30.)
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .p(px(18.))
                    .flex()
                    .gap(px(12.))
                    .children(bars),
            )
            .child(
                self.glass(26.)
                    .relative()
                    .flex_none()
                    .p(px(24.))
                    .flex()
                    .flex_col()
                    .gap(px(22.))
                    .child(
                        div()
                            .relative()
                            .flex()
                            .justify_between()
                            .child(bold(19., "Zorluk"))
                            .child(soft(16., about)),
                    )
                    .child(
                        div()
                            .relative()
                            .flex()
                            .p(px(6.))
                            .rounded(px(21.))
                            .bg(white(0.11))
                            .children(levels),
                    ),
            );
        on_stage(
            1080.,
            vec![left.into_any_element(), right.into_any_element()],
        )
    }

    /// Yıkılan evin önceki ve şimdiki hâli yan yana.
    pub fn damage_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let area = self.area;
        // Evin çatısı pencerenin ortasında.
        let view = View {
            center: (117.5, 82.0),
            scale: 30.0 * (area.1 / 900.0).max(0.8),
            room: SAMPLE,
            loose: false,
            near: 40.0,
        };
        let ground = self.grounds[0].as_ref().map(|g| g.full.clone());
        let (ruin, split, restored) = (self.art.ruin.clone(), self.split, self.restored);
        // Kayıt ilerledikçe hasar büyür.
        let grown = ((self.time - 0.34) / 0.24).clamp(0.0, 1.0);
        let picture = canvas(
            |_, _, _| (),
            move |room, _, window, _| {
                let at = view.place((0.0, 0.0), area);
                let whole = bounds(
                    point(px(at.0), px(at.1)),
                    size(px(SIZE.0 * view.scale), px(SIZE.1 * view.scale)),
                );
                if let Some(ground) = ground {
                    let _ = window.paint_image(whole, whole, Corners::default(), ground, 0, false);
                }
                if !restored && grown > 0.0 {
                    let (w, h) = (
                        RUIN.0 as f32 * view.scale * grown,
                        RUIN.1 as f32 * view.scale * grown,
                    );
                    let middle = view.place((118.5, 83.0), area);
                    let hole = bounds(
                        point(px(middle.0 - w / 2.), px(middle.1 - h / 2.)),
                        size(px(w), px(h)),
                    );
                    let cut = px(area.0 * split);
                    let left = hole.origin.x.max(cut);
                    let shown = bounds(
                        point(left, hole.origin.y),
                        size(hole.right() - left, hole.size.height),
                    );
                    if shown.size.width > px(0.) {
                        let _ = window.paint_image(shown, hole, Corners::default(), ruin, 0, false);
                    }
                }
                let mut shade = |y: f32, h: f32, a: f32, b: f32| {
                    let paint = gpui::linear_gradient(
                        180.,
                        gpui::linear_color_stop(gpui::black().opacity(a), 0.),
                        gpui::linear_color_stop(gpui::black().opacity(b), 1.),
                    );
                    window.paint_quad(fill(
                        bounds(point(px(0.), px(y)), size(room.size.width, px(h))),
                        paint,
                    ));
                };
                shade(0., 190., 0.6, 0.);
                shade(area.1 - 300., 300., 0., 0.62);
            },
        )
        .absolute()
        .size_full();
        let x = area.0 * split;
        let label = |value: &'static str, color| {
            bold(16., value)
                .px(px(20.))
                .py(px(8.))
                .rounded(px(19.))
                .bg(color)
        };
        let handle = div()
            .id("split")
            .absolute()
            .left(px(x - 30.))
            .top(px(area.1 * 0.5 - 78.))
            .flex()
            .items_center()
            .justify_center()
            .size(px(60.))
            .rounded_full()
            .bg(gpui::white())
            .shadow_lg()
            .cursor_pointer()
            .taps()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.grab = Some(Grab::Split)),
            )
            .child(
                div()
                    .flex()
                    .gap(px(5.))
                    .child(bold(22., "‹").text_color(ink()))
                    .child(bold(22., "›").text_color(ink())),
            );
        let thief = |i: usize, about: &'static str, part: f32| {
            div()
                .relative()
                .flex()
                .gap(px(13.))
                .mb(px(17.))
                .child(head(&self.art.faces[i], 46.))
                .child(
                    div()
                        .flex_1()
                        .child(bold(15.5, self.people[i].name.clone()))
                        .child(soft(14.5, about))
                        .child(bar(("page-bar", 2_usize), part, 6., c(0xFF6B57)).mt(px(7.))),
                )
        };
        let lost = [
            (Thing::Diamond, 9),
            (Thing::Planks, 120),
            (Thing::Glass, 18),
            (Thing::Log, 44),
            (Thing::Bread, 6),
        ];
        let who = self
            .glass(26.)
            .absolute()
            .left(px(36.))
            .top(px(196.))
            .w(px(330.))
            .p(px(22.))
            .child(bold(23., "Kim ne kırdı").relative().mb(px(16.)))
            .child(thief(9, "198 blok, çoğu TNT ile", 1.0))
            .child(thief(12, "16 blok, sandıktan 9 elmas", 0.22))
            .child(div().relative().h(px(1.)).bg(white(0.17)).mb(px(14.)))
            .child(soft(15., "Giden eşyalar").relative())
            .child(
                div()
                    .relative()
                    .flex()
                    .justify_between()
                    .mt(px(11.))
                    .children(lost.map(|(t, n)| {
                        slot(
                            &self.art,
                            Some(&Stack {
                                thing: Some(t),
                                key: "".into(),
                                name: "".into(),
                                count: n,
                            }),
                            52.,
                            0.11,
                        )
                    })),
            );
        let accent = self.accent();
        let banned = self.gone.contains(&9);
        let act = self
            .glass(26.)
            .absolute()
            .right(px(28.))
            .top(px(196.))
            .w(px(268.))
            .p(px(14.))
            .flex()
            .flex_col()
            .gap(px(9.))
            .child(
                pill(
                    "rebuild",
                    if restored {
                        "Geri aldığını boz"
                    } else {
                        "Evi geri getir"
                    },
                    accent,
                    c(0x10200A),
                )
                .relative()
                .h(px(92.))
                .rounded(px(22.))
                .text_size(px(21.))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.restored ^= true;
                    this.say(
                        if this.restored {
                            "214 blok yerine kondu"
                        } else {
                            "Geri alma bozuldu"
                        },
                        LineKind::Info,
                    );
                    cx.notify();
                })),
            )
            .child(
                pill("give", "Yalnız eşyaları ver", white(0.14), gpui::white())
                    .relative()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.say("Baran'a 197 eşya verildi", LineKind::Info);
                        cx.notify();
                    })),
            )
            .child(
                pill(
                    "ban",
                    if banned {
                        "Yaman yasaklandı"
                    } else {
                        "Yaman'ı yasakla"
                    },
                    c(RED),
                    gpui::white(),
                )
                .relative()
                .when(banned, |d| d.opacity(0.5))
                .on_click(cx.listener(|this, _, _, cx| {
                    if !this.gone.contains(&9) {
                        this.remove(9, "yasaklandı");
                    }
                    cx.notify();
                })),
            );
        let marks = [0.34, 0.41, 0.47, 0.58].map(|at| {
            div()
                .absolute()
                .left(gpui::relative(at))
                .ml(px(-9.))
                .top(px(-6.))
                .size(px(19.))
                .rounded_full()
                .bg(gpui::white())
                .border_4()
                .border_color(c(RED))
        });
        let minute = 8.0 + self.time * 12.0;
        let step = |id: &'static str, by: f32, cx: &mut Context<Self>| {
            div()
                .id(id)
                .relative()
                .cursor_pointer()
                .taps()
                .child(icon(id, 25., gpui::white()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.time = (this.time + by).clamp(0.0, 1.0);
                    cx.notify();
                }))
        };
        let player = self
            .glass(26.)
            .relative()
            .w(px(660.))
            .h(px(104.))
            .px(px(24.))
            .py(px(15.))
            .flex()
            .flex_col()
            .justify_between()
            .child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(20.))
                    .child(
                        bold(16., format!("23.{:02}", minute as u32))
                            .absolute()
                            .left_0(),
                    )
                    .child(step("rewind", -0.05, cx))
                    .child(
                        div()
                            .id("play")
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(44.))
                            .rounded_full()
                            .bg(gpui::white())
                            .cursor_pointer()
                            .taps()
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.time >= 1.0 {
                                    this.time = 0.0;
                                }
                                this.playing ^= true;
                                cx.notify();
                            }))
                            .child(icon(
                                if self.playing { "pause" } else { "play" },
                                22.,
                                ink(),
                            )),
                    )
                    .child(step("fast-forward", 0.05, cx))
                    .child(soft(16., "23.20").absolute().right_0()),
            )
            .child(
                div()
                    .id("time")
                    .relative()
                    .h(px(7.))
                    .mb(px(8.))
                    .rounded_full()
                    .bg(white(0.19))
                    .cursor_pointer()
                    .taps()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, e: &MouseDownEvent, _, cx| {
                            this.grab = Some(Grab::Time);
                            this.drag(e.position, cx);
                        }),
                    )
                    .child(self.track(4))
                    .child(
                        div()
                            .h_full()
                            .rounded_full()
                            .bg(c(0xFF6B57))
                            .w(gpui::relative(self.time)),
                    )
                    .children(marks),
            );
        div()
            .absolute()
            .size_full()
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.grab = None),
            )
            .child(picture)
            .child(
                div()
                    .absolute()
                    .left(px(x - 2.))
                    .top_0()
                    .bottom_0()
                    .w(px(4.))
                    .bg(gpui::white()),
            )
            .child(
                div()
                    .absolute()
                    .left(px(x - 110.))
                    .top(px(120.))
                    .w(px(92.))
                    .flex()
                    .justify_end()
                    .child(label("Önce", gpui::black().opacity(0.6))),
            )
            .child(
                div()
                    .absolute()
                    .left(px(x + 18.))
                    .top(px(120.))
                    .flex()
                    .child(label(
                        if restored { "Geri geldi" } else { "Şimdi" },
                        if restored { c(0x4FAE4A) } else { c(RED) },
                    )),
            )
            .child(handle)
            .child(who)
            .child(act)
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom(px(158.))
                    .flex()
                    .justify_center()
                    .child(player),
            )
            .into_any_element()
    }
}
