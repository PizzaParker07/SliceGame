//! 2D harita ekranı: görüntü, kareler, izler, avatarlar ve üstündeki çubuklar.

use gpui::{
    AnyElement, Bounds, Context, Corners, Div, FontWeight, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, PathBuilder, Pixels, Point, ScrollEvent,
    SharedString, Window, bounds, canvas, div, fill, point, prelude::*, px, rgb, rgba, size,
};

use crate::{
    data::{PLAYERS, State},
    icons::icon,
    map::{CELLS, Spot, View, grid_name},
    shell::{Shell, Target},
    theme,
    widgets::{button, face, glyph, name, small},
};

fn number(p: Pixels) -> f32 {
    p.into()
}

impl Shell {
    fn area(&self) -> (f32, f32) {
        let size = self.map_bounds.get().size;
        (number(size.width), number(size.height))
    }

    /// Noktanın harita alanındaki pikseli; `margin` kadar dışarısı da sayılır.
    fn place(&self, at: Spot, margin: f32) -> Option<(f32, f32)> {
        let area = self.area();
        let (x, y) = self.view.place(at, area);
        let inside = x > -margin && y > -margin && x < area.0 + margin && y < area.1 + margin;
        inside.then_some((x, y))
    }

    fn local(&self, at: Point<Pixels>) -> (f32, f32) {
        let at = at - self.map_bounds.get().origin;
        (number(at.x), number(at.y))
    }

    fn on_down(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        self.drag = Some((event.position, 0.0));
        cx.notify();
    }

    fn on_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some((last, travelled)) = self.drag else {
            return;
        };
        if event.pressed_button.is_none() {
            self.drag = None;
            return;
        }
        let delta = event.position - last;
        let (dx, dy) = (number(delta.x), number(delta.y));
        self.view.pan(dx, dy);
        self.drag = Some((event.position, travelled + dx.hypot(dy)));
        cx.notify();
    }

    fn on_right_up(&mut self, event: &MouseUpEvent, cx: &mut Context<Self>) {
        let still = self
            .drag
            .take()
            .is_some_and(|(_, travelled)| travelled < 5.0);
        if still && self.running() {
            let spot = self.view.spot(self.local(event.position), self.area());
            self.menu = Some((event.position, Target::Ground(spot)));
            cx.notify();
        }
    }

    fn on_wheel(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let amount = number(event.delta.pixel_delta(px(40.)).y) * 0.004;
        self.view
            .zoom_at(amount, self.local(event.position), self.area());
        self.menu = None;
        cx.notify();
    }

    pub fn map_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let on = self.running();
        let base = div()
            .id("map")
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(rgb(0x22343D))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e, _, cx| this.on_down(e, cx)),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, e, _, cx| this.on_down(e, cx)),
            )
            .on_mouse_move(cx.listener(|this, e, _, cx| this.on_move(e, cx)))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.drag = None),
            )
            .on_mouse_up(
                MouseButton::Right,
                cx.listener(|this, e, _, cx| this.on_right_up(e, cx)),
            )
            .on_scroll(cx.listener(|this, e, _, cx| this.on_wheel(e, cx)))
            .child(self.ground(cx));
        let base = if on {
            base.children(self.grid_names())
                .children(self.monument_names())
                .children(self.event_marks())
                .children(self.sleepers())
                .children(self.markers(cx))
        } else {
            base.child(self.closed(cx))
        };
        base.child(
            div()
                .absolute()
                .top(px(14.))
                .left(px(14.))
                .right(px(14.))
                .flex()
                .gap(px(8.))
                .when(!self.open, |d| d.child(bar().child(self.fold(cx))))
                .child(self.server_button(cx))
                .when(on, |d| d.child(self.layer_bar(cx)).child(self.size_bar(cx)))
                .child(div().flex_1())
                .child(self.corner(window, cx)),
        )
        .when(on, |d| {
            d.children(self.suggestions(cx))
                .child(self.tracked_stack(cx))
                .when(self.layers.chat, |d| d.child(self.feed()))
        })
        .into_any_element()
    }

    /// Harita görüntüsü, kare çizgileri ve izler.
    fn ground(&self, cx: &mut Context<Self>) -> impl IntoElement {
        // Uzaktan küçük görüntü daha temiz durur.
        let far = self.view.side < 1700.0;
        let image = if far {
            self.map_small.clone()
        } else {
            self.map_large.clone()
        }
        .or_else(|| self.map_small.clone())
        .or_else(|| self.map_large.clone());
        let (cell, view, on) = (self.map_bounds.clone(), self.view, self.running());
        let grid = self.layers.grid && on;
        let entity = cx.entity().downgrade();
        let trails: Vec<Vec<Spot>> = if self.layers.trails && on && self.layers.players {
            let online = self.online();
            let shown = self.tracked.iter().filter(|i| online.contains(i));
            shown
                .map(|i| {
                    let p = &self.world.players[*i];
                    p.trail.iter().copied().chain([p.at]).collect()
                })
                .collect()
        } else {
            Vec::new()
        };
        canvas(
            move |area: Bounds<Pixels>, window, _| {
                if cell.replace(area) != area {
                    // Yerleşim ilk kez belli oldu ya da değişti: işaretleri yeniden diz.
                    window.on_next_frame(move |_, cx| {
                        let _ = entity.update(cx, |_, cx| cx.notify());
                    });
                }
            },
            move |area, _, window, _| {
                let extent = (number(area.size.width), number(area.size.height));
                let to = |at: Spot| {
                    let (x, y) = view.place(at, extent);
                    area.origin + point(px(x), px(y))
                };
                let whole = bounds(to((0.0, 0.0)), size(px(view.side), px(view.side)));
                if let Some(image) = image {
                    let _ = window.paint_image(whole, whole, Corners::default(), image, 0, !on);
                }
                if grid {
                    let ink = rgba(if far { 0x14160F33 } else { 0x14160F66 });
                    for i in 0..=CELLS {
                        let v = i as f32 / CELLS as f32;
                        let (a, b) = (to((v, 0.0)), to((0.0, v)));
                        window.paint_quad(fill(bounds(a, size(px(1.), px(view.side))), ink));
                        window.paint_quad(fill(bounds(b, size(px(view.side), px(1.))), ink));
                    }
                }
                for trail in trails {
                    let mut path = PathBuilder::stroke(px(1.75)).dash_array(&[px(5.), px(5.)]);
                    for (i, at) in trail.iter().enumerate() {
                        if i == 0 {
                            path.move_to(to(*at))
                        } else {
                            path.line_to(to(*at))
                        }
                    }
                    if let Ok(path) = path.build() {
                        window.paint_path(path, rgba(0x12140CD9));
                    }
                }
            },
        )
        .absolute()
        .size_full()
    }

    fn grid_names(&self) -> Vec<AnyElement> {
        let cell = self.view.side / CELLS as f32;
        // Kare küçükken yazılar birbirine girer.
        if !self.layers.grid || cell < 44.0 {
            return Vec::new();
        }
        let text = (cell * 0.14).clamp(11.0, 24.0);
        let mut out = Vec::new();
        for column in 0..CELLS {
            for row in 0..CELLS {
                let corner = (column as f32 / CELLS as f32, row as f32 / CELLS as f32);
                let Some((x, y)) = self.place(corner, cell) else {
                    continue;
                };
                out.push(
                    div()
                        .absolute()
                        .left(px(x + cell * 0.05))
                        .top(px(y + cell * 0.04))
                        .font_family("Geist Mono")
                        .text_size(px(text))
                        .line_height(px(text * 1.3))
                        .whitespace_nowrap()
                        .text_color(rgba(0x14160F99))
                        .child(grid_name((corner.0 + 0.001, corner.1 + 0.001)))
                        .into_any_element(),
                );
            }
        }
        out
    }

    /// Genişliği bilinmeyen parçayı `x`e ortalar, üst kenarını `y`ye koyar.
    fn pin(x: f32, y: f32) -> Div {
        div()
            .absolute()
            .left(px(x - 90.))
            .top(px(y))
            .w(px(180.))
            .flex()
            .flex_col()
            .items_center()
    }

    fn monument_names(&self) -> Vec<AnyElement> {
        if !self.layers.names {
            return Vec::new();
        }
        let shown = self.world.monuments.iter().filter_map(|&(text, at)| {
            let (x, y) = self.place(at, 90.)?;
            Some(Self::pin(x, y - 9.).child(tag(text)).into_any_element())
        });
        shown.collect()
    }

    fn event_marks(&self) -> Vec<AnyElement> {
        let mut marks = self.drops.clone();
        if self.layers.events {
            marks.extend(self.world.events());
        }
        let shown = marks.into_iter().filter_map(|(glyph, text, at)| {
            let (x, y) = self.place(at, 60.)?;
            let badge = div()
                .flex()
                .items_center()
                .justify_center()
                .size(px(28.))
                .rounded_full()
                .bg(theme::orange())
                .child(icon(glyph, 16., theme::field()));
            Some(
                Self::pin(x, y - 14.)
                    .gap(px(2.))
                    .child(badge)
                    .child(tag(text))
                    .into_any_element(),
            )
        });
        shown.collect()
    }

    fn sleepers(&self) -> Vec<AnyElement> {
        if !self.layers.sleepers {
            return Vec::new();
        }
        let shown = self.world.sleepers.iter().filter_map(|&at| {
            let (x, y) = self.place(at, 30.)?;
            let mark = div()
                .flex()
                .items_center()
                .justify_center()
                .size(px(22.))
                .rounded_full()
                .bg(theme::float())
                .child(icon("moon", 12., theme::soft()));
            Some(Self::pin(x, y - 11.).child(mark).into_any_element())
        });
        shown.collect()
    }

    fn markers(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if !self.layers.players {
            return Vec::new();
        }
        let found = self.matching();
        let mut online = self.online();
        // Takip edilenler üstte kalsın.
        online.sort_by_key(|i| self.tracked.contains(i));
        let mut out = Vec::new();
        for i in online {
            let tracked = self.tracked.contains(&i);
            if self.layers.only_tracked && !tracked {
                continue;
            }
            let Some((x, y)) = self.place(self.world.players[i].at, 60.) else {
                continue;
            };
            // Bütün harita görünürken avatarlar üst üste binmesin.
            let side = self.face_size * if self.view.side < 1700.0 { 0.72 } else { 1.0 };
            let ring = if tracked {
                theme::green()
            } else {
                theme::float()
            };
            out.push(
                Self::pin(x, y - side * 0.5)
                    .when(!found.contains(&i), |d| d.opacity(0.3))
                    .child(
                        div()
                            .id(("marker", i))
                            .occlude()
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .size(px(side))
                            .rounded_full()
                            .bg(ring)
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.track(i);
                                cx.notify();
                            }))
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                                    this.menu = Some((e.position, Target::Player(i)));
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            )
                            .child(face(&self.faces[i], side - 5.)),
                    )
                    .child(tag(PLAYERS[i]).mt(px(3.)))
                    .into_any_element(),
            );
        }
        out
    }

    fn layer_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        type Pick = fn(&mut Shell) -> &mut bool;
        let l = &self.layers;
        let items: [(&'static str, &'static str, bool, Pick); 6] = [
            ("grid-four", "Kareler", l.grid, |s| &mut s.layers.grid),
            ("text-t", "Anıt adları", l.names, |s| &mut s.layers.names),
            ("users", "Oyuncular", l.players, |s| &mut s.layers.players),
            ("moon", "Uyuyanlar", l.sleepers, |s| &mut s.layers.sleepers),
            ("airplane-tilt", "Helikopter ve kargo", l.events, |s| {
                &mut s.layers.events
            }),
            ("chat-circle-dots", "Sohbet", l.chat, |s| &mut s.layers.chat),
        ];
        bar().children(items.map(|(icon, label, on, pick)| toggle(icon, label, on, pick, cx)))
    }

    /// Avatar boyutu.
    fn size_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let step = |glyph_name: &'static str, label, by: f32, cx: &mut Context<Self>| {
            glyph(glyph_name, glyph_name, label, theme::soft()).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.face_size = (this.face_size + by).clamp(20.0, 60.0);
                    cx.notify();
                },
            ))
        };
        bar()
            .child(step("minus", "Avatarları küçült", -4.0, cx))
            .child(
                div()
                    .w(px(48.))
                    .text_center()
                    .text_size(px(13.))
                    .text_color(theme::soft())
                    .child(format!("{:.0}px", self.face_size)),
            )
            .child(step("plus", "Avatarları büyüt", 4.0, cx))
    }

    /// Oyuncu aramasının altındaki eşleşmeler.
    fn suggestions(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.text(crate::shell::Field::Player).is_empty() {
            return None;
        }
        let found = self.matching();
        let none = found.is_empty();
        let rows = found.into_iter().take(6).map(|i| {
            div()
                .id(("found", i))
                .flex()
                .items_center()
                .gap(px(9.))
                .h(px(34.))
                .px(px(8.))
                .rounded(px(5.))
                .cursor_pointer()
                .hover(|s| s.bg(theme::float_hover()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.show_on_map(i);
                    cx.notify();
                }))
                .child(face(&self.faces[i], 22.))
                .child(name(PLAYERS[i]).flex_1())
                .child(small(grid_name(self.world.players[i].at)))
        });
        Some(
            card()
                .absolute()
                .top(px(54.))
                .right(px(if cfg!(target_os = "macos") { 14. } else { 124. }))
                .w(px(206.))
                .p(px(4.))
                .when(none, |d| d.child(small("Eşleşen oyuncu yok").p(px(8.))))
                .children(rows)
                .into_any_element(),
        )
    }

    /// Sol altta takip edilenler ve takip araçları.
    fn tracked_stack(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let online = self.online();
        let cards = self
            .tracked
            .iter()
            .copied()
            .filter(|i| online.contains(i))
            .map(|i| {
                let at = self.world.players[i].at;
                let place = if self.world.at_base(at) {
                    "üssünde"
                } else {
                    "üs dışında"
                };
                card()
                    .id(("tracked", i))
                    .relative()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .w(px(180.))
                    .h(px(48.))
                    .px(px(8.))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::float_hover()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.show_on_map(i);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .relative()
                            .flex_none()
                            .child(face(&self.faces[i], 32.))
                            .child(
                                div()
                                    .absolute()
                                    .right(px(-1.))
                                    .bottom(px(-1.))
                                    .size(px(9.))
                                    .rounded_full()
                                    .border_1()
                                    .border_color(theme::float())
                                    .bg(theme::green()),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(name(PLAYERS[i]).truncate())
                            .child(small(format!("{}, {place}", grid_name(at)))),
                    )
                    .child(
                        glyph(("untrack", i), "x", "Takipten çıkar", theme::dim())
                            .size(px(20.))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.tracked.retain(|p| *p != i);
                                cx.notify();
                            })),
                    )
            });
        div()
            .absolute()
            .left(px(14.))
            .bottom(px(14.))
            .flex()
            .flex_col()
            .items_start()
            .gap(px(8.))
            .children(cards)
            .child(
                bar()
                    .child(
                        glyph("whole", "crosshair-simple", "Bütün harita", theme::text()).on_click(
                            cx.listener(|this, _, _, cx| {
                                let area = this.area();
                                this.view = View {
                                    center: (0.5, 0.5),
                                    side: area.0.min(area.1).max(View::MIN),
                                };
                                cx.notify();
                            }),
                        ),
                    )
                    .child(toggle(
                        "footprints",
                        "Yürüme izleri",
                        self.layers.trails,
                        |s| &mut s.layers.trails,
                        cx,
                    ))
                    .child(toggle(
                        "user-focus",
                        "Yalnız takip edilenler",
                        self.layers.only_tracked,
                        |s| &mut s.layers.only_tracked,
                        cx,
                    )),
            )
    }

    /// Haritanın sağ altındaki sohbet akışı.
    fn feed(&self) -> impl IntoElement {
        let from = self.chat.len().saturating_sub(6);
        let lines = self.chat.iter().skip(from).map(|(who, _, text)| {
            let speaker: SharedString = who.map_or("Sunucu", |i| PLAYERS[i]).into();
            div()
                .flex()
                .gap(px(8.))
                .text_size(px(12.5))
                .line_height(px(18.))
                .child(
                    div()
                        .flex_none()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(speaker),
                )
                .child(
                    div()
                        .min_w_0()
                        .text_color(theme::soft())
                        .child(text.clone()),
                )
        });
        card()
            .absolute()
            .right(px(14.))
            .bottom(px(14.))
            .w(px(320.))
            .px(px(12.))
            .py(px(10.))
            .flex()
            .flex_col()
            .gap(px(5.))
            .children(lines)
    }

    fn closed(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let opening = self.server().state == State::Restarting;
        div()
            .absolute()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(12.))
            .bg(theme::page().opacity(0.72))
            .child(
                div()
                    .text_size(px(20.))
                    .line_height(px(28.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(if opening {
                        "Sunucu açılıyor"
                    } else {
                        "Sunucu kapalı"
                    }),
            )
            .when(!opening, |d| {
                d.child(
                    button("open", "Sunucuyu başlat", true).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.set_state(State::Restarting);
                            cx.notify();
                        },
                    )),
                )
            })
    }
}

fn card() -> Div {
    div().occlude().rounded(px(6.)).bg(theme::float())
}

fn bar() -> Div {
    card()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(2.))
        .h(px(34.))
        .px(px(5.))
}

fn tag(text: &'static str) -> Div {
    div()
        .px(px(5.))
        .rounded(px(4.))
        .bg(rgba(0x14160F99))
        .text_size(px(11.5))
        .line_height(px(17.))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .child(text)
}

fn toggle(
    icon: &'static str,
    label: &'static str,
    on: bool,
    pick: fn(&mut Shell) -> &mut bool,
    cx: &mut Context<Shell>,
) -> gpui::AnyElement {
    let color = if on {
        theme::text()
    } else {
        gpui::Hsla::from(rgb(0x6A6B66))
    };
    glyph(icon, icon, label, color)
        .on_click(cx.listener(move |this, _, _, cx| {
            *pick(this) ^= true;
            cx.notify();
        }))
        .into_any_element()
}
