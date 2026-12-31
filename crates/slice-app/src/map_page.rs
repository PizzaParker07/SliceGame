//! Harita ekranı: oyuncular, konuşma balonları, oyuncu kartı ve dünya seçici.

use gpui::{
    AnyElement, Context, Div, FontWeight, IntoElement, MouseButton, MouseDownEvent, PathBuilder,
    PinchEvent, ScrollEvent, SharedString, canvas, div, point, prelude::*, px,
};

use slice_proto::AlarmKind;

use crate::{
    data::DIMS,
    icons::icon,
    live::opening,
    shell::{Grab, LineKind, Page, Shell, sample_views},
    sound::Taps,
    ui::{LIME, RED, bar, bold, c, crops, ink, meter, pill, round, slot, soft, tip, white},
};

impl Shell {
    pub fn map_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("map")
            .absolute()
            .size_full()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, _, _| {
                    this.grab = Some(Grab::Map {
                        last: e.position,
                        moved: 0.0,
                    });
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    // Boş yere tıklayınca kart kapanır.
                    if matches!(this.grab.take(), Some(Grab::Map { moved, .. }) if moved < 5.0) {
                        this.selected = None;
                        this.power = None;
                        this.pulse = None;
                        this.follow = false;
                        cx.notify();
                    }
                }),
            )
            .on_scroll(cx.listener(|this, e: &ScrollEvent, _, cx| {
                let amount = f32::from(e.delta.pixel_delta(px(40.)).y) * 0.004;
                this.rush(amount, (f32::from(e.position.x), f32::from(e.position.y)));
                cx.notify();
            }))
            // Dokunmatik yüzeyde iki parmakla açma.
            .on_pinch(cx.listener(|this, e: &PinchEvent, _, cx| {
                let at = (f32::from(e.position.x), f32::from(e.position.y));
                this.rush(e.delta, at);
                cx.notify();
            }))
            .children(self.grid_lines())
            .child(self.trail())
            .children(self.thing_pins())
            .children(self.place_pins(cx))
            .children(self.death_pins())
            .children(self.markers(cx))
            .children(self.party(cx))
            .children(self.invite_pill(cx))
            .when(
                self.live.is_none()
                    || (0..3).any(|d| self.live.as_ref().is_some_and(|l| l.area(d).is_some())),
                |d| d.children((!self.on_rust()).then(|| self.dims(cx))),
            )
            .when(self.on_rust(), |d| d.children(self.wipe_pill(cx)))
            .children(self.numbers(cx))
            .children(self.power_card(cx))
            .children(self.pulse_card(cx))
            .when(self.charted(), |d| d.child(self.zoom(cx)))
            .children(self.card(cx))
            .children(self.state_card(cx))
            .into_any_element()
    }

    /// Seçili oyuncunun geçtiği yer, beyaz noktalarla.
    fn trail(&self) -> impl IntoElement {
        let (view, area) = (self.view(), self.area);
        let dots: Vec<_> = self
            .selected
            .filter(|i| self.people[*i].dim == self.dim)
            .map(|i| {
                self.walkers[i]
                    .trail
                    .iter()
                    .map(|p| view.place(*p, area))
                    .collect()
            })
            .unwrap_or_default();
        canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                let mut last = (f32::MIN, 0.0);
                for (x, y) in dots {
                    if (x - last.0).hypot(y - last.1) < 11.0 {
                        continue;
                    }
                    last = (x, y);
                    let mut dot = PathBuilder::fill();
                    let r = px(2.6);
                    dot.move_to(point(px(x) - r, px(y)));
                    dot.arc_to(point(r, r), px(0.), false, true, point(px(x) + r, px(y)));
                    dot.arc_to(point(r, r), px(0.), false, true, point(px(x) - r, px(y)));
                    if let Ok(dot) = dot.build() {
                        window.paint_path(dot, gpui::white());
                    }
                }
            },
        )
        .absolute()
        .size_full()
    }

    pub fn markers(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let area = self.area;
        let mut here = self.here();
        // Seçili olan üstte dursun.
        here.sort_by_key(|i| self.selected == Some(*i));
        let mut out = Vec::new();
        for i in here {
            let Some((x, y)) = self.spot_of_person(i) else {
                continue;
            };
            if x < -80.0 || y < -80.0 || x > area.0 + 80.0 || y > area.1 + 80.0 {
                continue;
            }
            let on = self.selected == Some(i);
            let side = if on { 62. } else { 46. };
            let accent = self.accent();
            out.push(
                div()
                    .absolute()
                    .left(px(x - 80.))
                    .top(px(y - side / 2. - 4.))
                    .w(px(160.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(
                        div()
                            .id(("marker", i))
                            .occlude()
                            .when(on, |d| {
                                d.m(px(-7.))
                                    .p(px(7.))
                                    .rounded(px(if self.on_rust() { 60. } else { 24. }))
                                    .bg(accent.opacity(0.34))
                            })
                            .cursor_pointer()
                            .taps()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.selected = Some(i);
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .p(px(if on { 4. } else { 3. }))
                                    .rounded(px(if self.on_rust() {
                                        side
                                    } else {
                                        side * 0.2 + 3.5
                                    }))
                                    .bg(if on { accent } else { gpui::white() })
                                    .shadow_lg()
                                    .child(self.portrait(i, side)),
                            ),
                    )
                    .when(!on, |d| d.child(tag(self.people[i].name.clone())))
                    .into_any_element(),
            );
            if let Some((line, _)) = &self.speech[i] {
                out.push(
                    div()
                        .absolute()
                        .left(px(x + side / 2. + 12.))
                        .top(px(y - side / 2. - 18.))
                        .px(px(14.))
                        .py(px(8.))
                        .rounded(px(18.))
                        .rounded_bl(px(5.))
                        .bg(gpui::white())
                        .text_color(ink())
                        .shadow_lg()
                        .whitespace_nowrap()
                        .child(
                            gpui::div()
                                .text_size(px(14.))
                                .font_weight(FontWeight::MEDIUM)
                                .child(line.clone()),
                        )
                        .into_any_element(),
                );
            }
        }
        out
    }

    /// Üstteki oyuncu şeridi.
    pub fn party(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let here = self.here();
        if here.is_empty() {
            return None;
        }
        let more = here.len().saturating_sub(8);
        let faces = here.iter().take(8).copied().map(|i| {
            div()
                .id(("party", i))
                .relative()
                .flex()
                .flex_col()
                .gap(px(4.))
                .cursor_pointer()
                .taps()
                .hover(|s| s.opacity(0.8))
                .tooltip(tip(self.people[i].name.clone()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.show(i);
                    cx.notify();
                }))
                .child(self.portrait(i, 42.))
                .when_some(self.people[i].hearts, |d, hearts| {
                    d.child(bar(
                        ("map-bar", 1_usize),
                        hearts as f32 / 10.0,
                        4.,
                        c(0xFF5A4D),
                    ))
                })
        });
        Some(
            div()
                .absolute()
                .top(px(24.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    self.glass(22.)
                        .relative()
                        .flex()
                        .items_center()
                        .gap(px(9.))
                        .h(px(68.))
                        .px(px(13.))
                        .children(faces)
                        .child(
                            bold(
                                15.,
                                if more > 0 {
                                    format!("+{more}")
                                } else {
                                    format!("{} kişi", here.len())
                                },
                            )
                            .px(px(6.))
                            .relative(),
                        ),
                ),
        )
    }

    fn dims(&self, cx: &mut Context<Self>) -> impl IntoElement {
        const MIDDLE: [(f32, f32); 3] = [(0.43, 0.49), (0.42, 0.45), (0.43, 0.42)];
        let short = self.area.1 < 780.;
        let accent = self.accent();
        let items = (0..3).map(|i| {
            let on = i == self.dim;
            let thumb = self.thumb(i, MIDDLE[i], 900., 90.);
            div()
                .id(("dim", i))
                .relative()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(5.))
                .cursor_pointer()
                .taps()
                .hover(|s| s.opacity(0.85))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.dim = i;
                    this.follow = false;
                    this.selected = this.here().first().copied();
                    cx.notify();
                }))
                .child(
                    div()
                        .relative()
                        .w(px(90.))
                        .h(px(74.))
                        .rounded(px(17.))
                        .children(crops(thumb, 17.))
                        .child(
                            div()
                                .absolute()
                                .inset_0()
                                .rounded(px(17.))
                                .when(on, |d| d.border_4().border_color(accent)),
                        ),
                )
                .child(bold(14., DIMS[i]))
        });
        div()
            .absolute()
            .left(px(28.))
            // Kısa pencerede başlıkla alttaki TPS kartının arasında kalır.
            .top(px(if short { 88. } else { 0. }))
            .bottom(px(if short { self.low() + 92. } else { 0. }))
            .flex()
            .items_center()
            .child(
                self.glass(26.)
                    .relative()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .p(px(10.))
                    .children(items),
            )
    }

    /// Dar pencerede sol alt köşe dock'un üstüne çıkar.
    pub fn low(&self) -> f32 {
        // Alttaki menünün altına girmeyecek kadar geniş değilse üstünde durur.
        let need = if self.server_open() { 1600.0 } else { 1250.0 };
        if self.area.0 < need { 134. } else { 28. }
    }

    pub fn numbers(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let item = |value: String, label: &'static str| {
            let mark = match label {
                "TPS" | "Kare/sn" => self.alarm_mark(AlarmKind::Speed),
                "Bellek" => self.alarm_mark(AlarmKind::Memory),
                _ => None,
            };
            div()
                .relative()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_size(px(25.))
                        .line_height(px(28.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .children(mark)
                        .child(value),
                )
                .child(soft(13., label))
        };
        let comma = |value: f32| format!("{value:.1}").replace(".0", "").replace('.', ",");
        let values = match &self.live {
            Some(live) => {
                let stats = live.stats?;
                [
                    // Eski Vanilla TPS'ini söylemez; o zaman hiç yazılmaz.
                    stats
                        .tps
                        .map(|v| (comma(v), "TPS"))
                        .or(stats.fps.map(|v| (format!("{v:.0}"), "Kare/sn"))),
                    Some((
                        format!("{} GB", comma(stats.memory_mb as f32 / 1024.0)),
                        "Bellek",
                    )),
                    Some((format!("%{:.0}", stats.cpu), "İşlemci")),
                ]
            }
            None => {
                let (tps, ram, area) = [
                    ("20", "3,1 GB", "812"),
                    ("19,6", "3,4 GB", "146"),
                    ("20", "2,9 GB", "61"),
                ][self.dim];
                [
                    Some((tps.into(), "TPS")),
                    Some((ram.into(), "Bellek")),
                    Some((area.into(), "Yüklü alan")),
                ]
            }
        };
        Some(
            self.glass(26.)
                .absolute()
                .left(px(28.))
                .bottom(px(self.low()))
                .flex()
                .items_center()
                .gap(px(26.))
                .h(px(84.))
                .px(px(24.))
                .child(
                    div()
                        .id("pulse")
                        .relative()
                        .flex()
                        .items_center()
                        .gap(px(26.))
                        .when(self.live.is_some(), |d| {
                            d.cursor_pointer()
                                .taps()
                                .tooltip(tip("Geçmişi ve uyarılar"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.toggle_pulse();
                                    cx.notify();
                                }))
                        })
                        .children(
                            values
                                .into_iter()
                                .flatten()
                                .map(|(v, label)| item(v, label)),
                        ),
                )
                .children(self.power_buttons(cx)),
        )
    }

    fn zoom(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let press = |id: &'static str, label, act: fn(&mut Shell), cx: &mut Context<Self>| {
            div()
                .id(id)
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .size(px(42.))
                .rounded_full()
                .cursor_pointer()
                .taps()
                .hover(|s| s.bg(white(0.16)))
                .tooltip(tip(label))
                .on_click(cx.listener(move |this, _, _, cx| {
                    act(this);
                    cx.notify();
                }))
                .child(icon(id, 20., gpui::white()))
        };
        fn by(shell: &mut Shell, amount: f32) {
            shell.rush(amount, (shell.area.0 * 0.5, shell.area.1 * 0.5));
        }
        self.glass(26.)
            .absolute()
            .right(px(28.))
            .bottom(px(28.))
            .p(px(5.))
            .when(self.live.is_some(), |d| {
                d.child(
                    div()
                        .id("dive")
                        .relative()
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(42.))
                        .rounded_full()
                        .bg(c(LIME))
                        .cursor_pointer()
                        .taps()
                        .hover(|s| s.opacity(0.86))
                        .tooltip(tip("3B görünüme in"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.told = this.turn;
                            this.dive(window, cx);
                            cx.notify();
                        }))
                        .child(icon("cube", 22., ink())),
                )
            })
            .when(self.live.is_some(), |d| {
                d.child(press(
                    "house-line",
                    "Yapıları göster ya da gizle",
                    |s| {
                        if let Some(live) = &mut s.live {
                            live.show_places ^= true;
                        }
                    },
                    cx,
                ))
            })
            .when(self.on_rust(), |d| {
                d.child(press(
                    "steering-wheel",
                    "Araçlar, dolaplar ve son ölümler",
                    |s| {
                        if let Some(live) = &mut s.live {
                            live.show_things ^= true;
                        }
                    },
                    cx,
                ))
            })
            .when(self.live.as_ref().is_some_and(|l| l.bans_builds()), |d| {
                d.child(press(
                    "wall",
                    "Ev kurulamayan yerler",
                    |s| {
                        if let Some(live) = &mut s.live {
                            live.show_ban ^= true;
                        }
                    },
                    cx,
                ))
            })
            .child(press("plus", "Yakınlaş", |s| by(s, 0.35), cx))
            .child(press("minus", "Uzaklaş", |s| by(s, -0.35), cx))
            .child(press(
                "crosshair-simple",
                "Ortala",
                |s| {
                    s.follow = false;
                    let place = s.live.as_ref();
                    let place = place.and_then(|l| Some((l.area(s.dim)?, l.focus(s.dim)?)));
                    s.views[s.dim] =
                        place.map_or(sample_views()[s.dim], |(room, at)| opening(room, at));
                },
                cx,
            ))
    }

    fn card(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let i = self.selected.filter(|i| {
            self.people[*i].placed && self.people[*i].dim == self.dim && !self.gone.contains(i)
        })?;
        let person = &self.people[i];
        let at = self.walkers[i].at;
        let (x, y) = self.view().place(at, self.area);
        let rust = self.on_rust();
        // Kısa pencerede çanta yerine yalnız kemer.
        let short = !person.searched || self.area.1 < 860.0;
        let (width, height) = match (rust, short) {
            (true, false) => (372.0, 540.0),
            (true, true) => (372.0, 316.0),
            _ => (386.0, 246.0),
        };
        // Kart oyuncunun sağında açılır, sığmazsa soluna geçer.
        let right = x + 62.0;
        let left = if right + width > self.area.0 - 28.0 {
            x - 62.0 - width
        } else {
            right
        };
        let left = left.clamp(160.0, (self.area.0 - width - 28.0).max(160.0));
        let top = (y - height * 0.5).clamp(112.0, (self.area.1 - height - 150.0).max(112.0));
        if rust {
            let card = self.rust_card(i, short, cx);
            return Some(
                card.absolute()
                    .left(px(left))
                    .top(px(top))
                    .w(px(width))
                    .into_any_element(),
            );
        }
        let accent = self.accent();
        let place = if self.live.is_none()
            && self.dim == 0
            && crate::map::distance(at, (126.0, 92.0)) < 9.0
        {
            "Köy meydanı"
        } else {
            DIMS[self.dim]
        };
        Some(
            self.glass(26.)
                .absolute()
                .left(px(left))
                .top(px(top))
                .w(px(width))
                .p(px(21.))
                .flex()
                .flex_col()
                .child(
                    div()
                        .relative()
                        .flex()
                        .justify_between()
                        .child(
                            div()
                                .child(
                                    div()
                                        .text_size(px(25.))
                                        .line_height(px(29.))
                                        .font_weight(FontWeight::BOLD)
                                        .child(person.name.clone()),
                                )
                                .child(soft(
                                    14.5,
                                    format!(
                                        "{place}, {:.0} {:.0} {:.0}",
                                        at.0, person.height, at.1
                                    ),
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .items_end()
                                .child(
                                    div()
                                        .text_size(px(27.))
                                        .line_height(px(29.))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(c(0xB7FF70))
                                        .child(person.level.map_or("".into(), |l| l.to_string())),
                                )
                                .child(soft(13., "Seviye")),
                        ),
                )
                .child(
                    div()
                        .relative()
                        .flex()
                        .justify_between()
                        .mt(px(15.))
                        .mb(px(11.))
                        .child(meter(
                            &self.art.heart[0],
                            &self.art.heart[1],
                            person.hearts,
                            13.6,
                        ))
                        .child(meter(
                            &self.art.food[0],
                            &self.art.food[1],
                            person.food,
                            13.6,
                        )),
                )
                .child(bar(("map-bar", 2_usize), person.progress, 8., c(0xA6F25C)).relative())
                .child(
                    div()
                        .relative()
                        .flex()
                        .justify_between()
                        .mt(px(15.))
                        .mb(px(17.))
                        .children(person.hotbar.iter().enumerate().map(|(n, item)| {
                            slot(&self.art, item.as_ref(), 35., 0.11)
                                .when(n == 0, |d| d.border_2().border_color(gpui::white()))
                        })),
                )
                .child(
                    div()
                        .relative()
                        .flex()
                        .gap(px(9.))
                        .child(
                            pill(
                                "follow",
                                if self.follow { "Bırak" } else { "Takip et" },
                                accent,
                                c(0x10200A),
                            )
                            .flex_1()
                            .h(px(46.))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.follow ^= true;
                                cx.notify();
                            })),
                        )
                        .child(
                            pill("bag", "Çantası", white(0.14), gpui::white())
                                .h(px(46.))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.page = Page::Players;
                                    cx.notify();
                                })),
                        )
                        .when(self.live.is_none(), |d| {
                            d.child(
                                round("mute", "speaker-slash", "Sustur", white(0.14))
                                    .size(px(46.))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.speech[i] = None;
                                        this.say(
                                            format!("{} 30 dakika susturuldu", this.people[i].name),
                                            LineKind::Warn,
                                        );
                                        cx.notify();
                                    })),
                            )
                        })
                        .child(
                            round("kick", "sign-out", "Sunucudan at", c(RED))
                                .size(px(46.))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.kick(i);
                                    cx.notify();
                                })),
                        ),
                )
                .into_any_element(),
        )
    }
}

impl Shell {
    /// Rust oyuncusunun haritadaki kartı: profil resmi, durumu, çantası ve kemeri.
    fn rust_card(&self, i: usize, short: bool, cx: &mut Context<Self>) -> Div {
        let person = &self.people[i];
        let place = self.whereabouts(i);
        let about = match person.ping {
            Some(ping) => format!("{place}, {ping} ms"),
            None => place,
        };
        let buttons = div()
            .relative()
            .flex()
            .gap(px(8.))
            .child(
                pill(
                    "follow",
                    if self.follow { "Bırak" } else { "Takip et" },
                    self.accent(),
                    c(0x10200A),
                )
                .flex_1()
                .h(px(44.))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.follow ^= true;
                    cx.notify();
                })),
            )
            .child(
                pill("bag", "Yönet", white(0.14), gpui::white())
                    .h(px(44.))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.page = Page::Players;
                        cx.notify();
                    })),
            )
            .child(
                round("kick", "sign-out", "Sunucudan at", c(RED))
                    .size(px(44.))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.kick(i);
                        cx.notify();
                    })),
            );
        self.glass(26.)
            .p(px(18.))
            .flex()
            .flex_col()
            .gap(px(13.))
            .child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .gap(px(13.))
                    .child(self.portrait(i, 54.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_size(px(23.))
                                    .line_height(px(27.))
                                    .font_weight(FontWeight::BOLD)
                                    .truncate()
                                    .child(person.name.clone()),
                            )
                            .child(soft(14., about)),
                    ),
            )
            .child(self.vital_bars(i, 25., cx))
            .when(person.searched, |d| {
                d.child(self.pockets(i, 336.0, short, cx))
            })
            .child(buttons)
    }
}

fn tag(name: impl Into<SharedString>) -> Div {
    div()
        .mt(px(7.))
        .px(px(6.))
        .rounded(px(6.))
        .bg(gpui::black().opacity(0.42))
        .child(
            gpui::div()
                .text_size(px(13.))
                .line_height(px(17.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(name.into()),
        )
}
