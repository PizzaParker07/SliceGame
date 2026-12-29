//! Canlı haritanın arayüz tarafı: fare, araç çubuğu, etiketler, oyuncu kartı ve sağ tık menüsü.

use glam::{Vec2, Vec3};
use gpui::{
    AnyElement, Bounds, Context, Corners, FontWeight, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollEvent, SharedString, Window, canvas, div,
    point, prelude::*, px,
};
use slice_map::world::{World, grid_name, pick_ground};

use crate::{
    data::{PLAYERS, State, TEAMS},
    icons::icon,
    shell::{Drag, LineKind, Page, Shell, tool},
    theme::{self, a, c},
    widgets::{bar, button, dim, dot, heading, panel, sparkline},
};

fn number(p: Pixels) -> f32 {
    p.into()
}

/// Oyuncu başına sabit, inandırıcı değerler.
pub fn vitals(i: usize) -> (f32, f32, f32) {
    let v = |k: usize, low: f32| low + (1.0 - low) * ((i * 37 + k * 53) % 100) as f32 / 100.0;
    (v(1, 0.35), v(2, 0.2), v(3, 0.25))
}

impl Shell {
    pub fn map_live(&self) -> bool {
        self.page == Page::Overview && self.running()
    }

    /// Harita iş parçacığına güncel kamerayı ve boyutu bildirir.
    pub fn send_request(&self, window: &Window) {
        let size = self.map_bounds.get().size;
        let scale = window.scale_factor();
        let pixels = |v: Pixels| (number(v) * scale).round().max(0.0) as u32;
        let mut request = self.request.lock().expect("istek kilidi");
        request.camera = self.camera;
        request.size = (pixels(size.width), pixels(size.height));
        request.night = self.night;
        request.show_bases = self.show_bases;
        request.show_players = self.show_players;
        request.selected = self.selected;
        request.visible = self.map_live();
    }

    fn local(&self, at: Point<Pixels>) -> Point<Pixels> {
        at - self.map_bounds.get().origin
    }

    /// Dünya noktasının harita içindeki pikseli; görünmüyorsa `None`.
    fn place(&self, world: Vec3) -> Option<Point<Pixels>> {
        let frame = self.frame.as_ref()?;
        let at = frame.camera.project(world, frame.aspect)?;
        let inside = (0.0..1.0).contains(&at.x) && (0.0..1.0).contains(&at.y);
        let size = self.map_bounds.get().size;
        inside.then(|| point(size.width * at.x, size.height * at.y))
    }

    fn on_map_down(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        self.drag = Some(Drag {
            button: event.button,
            last: event.position,
            travelled: 0.0,
        });
        self.menu = None;
        cx.notify();
    }

    fn on_map_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(drag) = &mut self.drag else { return };
        if event.pressed_button != Some(drag.button) {
            self.drag = None;
            return;
        }
        let delta = event.position - drag.last;
        let delta = Vec2::new(number(delta.x), number(delta.y));
        drag.last = event.position;
        drag.travelled += delta.length();
        if drag.button == MouseButton::Left {
            self.follow = false;
            self.camera
                .pan(delta, number(self.map_bounds.get().size.height));
        } else {
            self.camera.orbit(delta);
        }
        cx.notify();
    }

    fn on_map_up(&mut self, event: &MouseUpEvent, cx: &mut Context<Self>) {
        let Some(drag) = self.drag.take() else { return };
        if drag.travelled > 5.0 {
            return;
        }
        let at = self.local(event.position);
        if drag.button == MouseButton::Left {
            self.selected = self.player_at(at);
            self.follow = false;
        } else {
            let size = self.map_bounds.get().size;
            let view = Vec2::new(at.x / size.width, at.y / size.height);
            let (origin, dir) = self.camera.ray(view, size.width / size.height);
            self.menu = pick_ground(origin, dir).map(|hit| (at, hit));
        }
        cx.notify();
    }

    fn player_at(&self, at: Point<Pixels>) -> Option<usize> {
        let frame = self.frame.as_ref()?;
        (0..frame.players.len())
            .filter(|i| self.show_players && self.is_online(*i))
            .filter_map(|i| {
                let p = self.place(frame.players[i])? - point(px(0.), px(8.));
                let distance = Vec2::new(number(p.x - at.x), number(p.y - at.y)).length();
                (distance < 20.0).then_some((i, distance))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i)
    }

    fn on_map_scroll(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        self.camera
            .zoom(number(event.delta.pixel_delta(px(40.)).y) * 0.0035);
        self.menu = None;
        cx.notify();
    }

    pub fn map_view(&mut self, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let image = self
            .frame
            .as_ref()
            .filter(|_| self.running())
            .map(|f| f.image.clone());
        let bounds_cell = self.map_bounds.clone();
        let radius = px(14.);
        let entity = cx.entity().downgrade();
        let picture = canvas(
            move |bounds: Bounds<Pixels>, window, _| {
                if bounds_cell.replace(bounds) != bounds {
                    // Boyut değişti: bir sonraki karede doğru çözünürlüğü iste.
                    window.on_next_frame(move |_, cx| {
                        let _ = entity.update(cx, |_, cx| cx.notify());
                    });
                }
            },
            move |bounds, _, window, _| {
                if let Some(image) = image {
                    let _ =
                        window.paint_image(bounds, bounds, Corners::all(radius), image, 0, false);
                }
            },
        )
        .absolute()
        .size_full();

        let base = div()
            .id("map")
            .relative()
            .flex_1()
            .min_h_0()
            .rounded(radius)
            .overflow_hidden()
            .child(picture);
        if let Some(error) = self.map_error.clone() {
            return base
                .child(notice("Harita çizilemiyor", error))
                .into_any_element();
        }
        if !self.running() {
            let (title, text) = if self.server().state == State::Restarting {
                ("Sunucu açılıyor", "Harita, sunucu hazır olunca görünecek.")
            } else {
                (
                    "Sunucu kapalı",
                    "Canlı haritayı görmek için sunucuyu başlat.",
                )
            };
            return base
                .border_1()
                .border_color(c(theme::LINE))
                .child(notice(title, text))
                .into_any_element();
        }
        if self.frame.is_none() {
            return base
                .child(notice(
                    "Harita hazırlanıyor",
                    "Arazi ve yapılar yükleniyor.",
                ))
                .into_any_element();
        }

        base.on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, e, _, cx| this.on_map_down(e, cx)),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(|this, e, _, cx| this.on_map_down(e, cx)),
        )
        .on_mouse_move(cx.listener(|this, e, _, cx| this.on_map_move(e, cx)))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|this, e, _, cx| this.on_map_up(e, cx)),
        )
        .on_mouse_up(
            MouseButton::Right,
            cx.listener(|this, e, _, cx| this.on_map_up(e, cx)),
        )
        .on_scroll(cx.listener(|this, e, _, cx| this.on_map_scroll(e, cx)))
        .children(self.labels())
        .child(self.toolbar(cx))
        .child(self.zoom_buttons(cx))
        .child(self.map_status())
        .children(self.player_card(cx))
        .children(self.context_menu(cx))
        .into_any_element()
    }

    fn labels(&self) -> Vec<AnyElement> {
        let tag = |at: Point<Pixels>, text: SharedString, color: u32, lift: f32| {
            // Genişliği bilinmeyen etiketi noktanın üstüne ortalamak için sabit kutu.
            div()
                .absolute()
                .left(at.x - px(90.))
                .top(at.y - px(lift))
                .w(px(180.))
                .flex()
                .justify_center()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .px(px(8.))
                        .h(px(24.))
                        .rounded(px(7.))
                        .bg(a(theme::GROUND, 0.82))
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .whitespace_nowrap()
                        .child(dot(color))
                        .child(text),
                )
                .into_any_element()
        };
        let mut out = Vec::new();
        if self.show_monuments {
            for &(name, pos) in &self.monuments {
                if let Some(at) = self.place(pos + Vec3::Y * 15.0) {
                    out.push(tag(at, name.into(), 0xF2F0EB, 24.0));
                }
            }
        }
        for &(name, pos) in &self.drops {
            if let Some(at) = self.place(pos) {
                out.push(tag(at, name.into(), theme::ACCENT, 30.0));
            }
        }
        let Some(frame) = &self.frame else { return out };
        if self.show_players && frame.camera.distance < 190.0 {
            for (i, pos) in frame.players.iter().enumerate() {
                if self.selected == Some(i) || !self.is_online(i) {
                    continue;
                }
                if let Some(at) = self.place(*pos) {
                    out.push(tag(at, PLAYERS[i].into(), World::team_color(i), 52.0));
                }
            }
        }
        out
    }

    fn toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let group = floating()
            .absolute()
            .top(px(14.))
            .left(px(14.))
            .flex()
            .gap(px(2.))
            .p(px(4.));
        let toggle = |id, glyph, on, flip: fn(&mut Shell), cx: &mut Context<Self>| {
            tool(id, glyph, on).on_click(cx.listener(move |this, _, _, cx| {
                flip(this);
                cx.notify();
            }))
        };
        group
            .child(toggle(
                "t-players",
                "users",
                self.show_players,
                |s| s.show_players ^= true,
                cx,
            ))
            .child(toggle(
                "t-bases",
                "home",
                self.show_bases,
                |s| s.show_bases ^= true,
                cx,
            ))
            .child(toggle(
                "t-monuments",
                "flag",
                self.show_monuments,
                |s| s.show_monuments ^= true,
                cx,
            ))
            .child(toggle(
                "t-night",
                "moon",
                self.night,
                |s| s.night ^= true,
                cx,
            ))
    }

    fn zoom_buttons(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let press = |id, glyph, act: fn(&mut Shell), cx: &mut Context<Self>| {
            tool(id, glyph, false).on_click(cx.listener(move |this, _, _, cx| {
                act(this);
                cx.notify();
            }))
        };
        floating()
            .absolute()
            .bottom(px(14.))
            .right(px(14.))
            .flex()
            .flex_col()
            .gap(px(2.))
            .p(px(4.))
            .child(press("z-in", "plus", |s| s.camera.zoom(0.3), cx))
            .child(press("z-out", "minus", |s| s.camera.zoom(-0.3), cx))
            .child(press(
                "z-reset",
                "target",
                |s| {
                    s.camera = Default::default();
                    s.follow = false;
                },
                cx,
            ))
    }

    fn map_status(&self) -> impl IntoElement {
        let fps = self.frame.as_ref().map_or(0.0, |f| f.fps);
        let parts = thousands(self.parts);
        floating()
            .absolute()
            .bottom(px(14.))
            .left(px(14.))
            .px(px(11.))
            .h(px(30.))
            .flex()
            .items_center()
            .child(dim(format!("{fps:.0} FPS, {parts} parça")))
    }

    fn player_card(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        // Sağ tık menüsü açıkken kart çekilir, üst üste binmesinler.
        let i = self
            .selected
            .filter(|i| self.show_players && self.menu.is_none() && self.is_online(*i))?;
        let pos = *self.frame.as_ref()?.players.get(i)?;
        let at = self.place(pos)?;
        let area = self.map_bounds.get().size;
        let (width, height) = (px(252.), px(252.));
        // Kart oyuncunun sağında açılır, sığmazsa soluna geçer.
        let right = at.x + px(26.);
        let left = if right + width > area.width - px(62.) {
            at.x - px(26.) - width
        } else {
            right
        };
        let left = left.max(px(14.));
        let top = (at.y - height * 0.5)
            .max(px(62.))
            .min((area.height - height - px(14.)).max(px(62.)));
        let (health, water, food) = vitals(i);
        let meter = |label: &'static str, value: f32, color: u32| {
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(dim(label).w(px(40.)).flex_none())
                .child(bar(value, color))
                .child(
                    div()
                        .w(px(28.))
                        .flex_none()
                        .text_right()
                        .text_size(px(13.))
                        .child(format!("{:.0}", value * 100.0)),
                )
        };
        Some(
            floating()
                .id("player-card")
                .occlude()
                .absolute()
                .left(left)
                .top(top)
                .w(width)
                .p(px(14.))
                .flex()
                .flex_col()
                .gap(px(11.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(9.))
                        .child(dot(World::team_color(i)))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(heading(PLAYERS[i]))
                                .child(dim(format!(
                                    "{}, {}",
                                    TEAMS[i % TEAMS.len()],
                                    grid_name(pos)
                                ))),
                        )
                        .child(tool("card-close", "close", false).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.selected = None;
                                this.follow = false;
                                cx.notify();
                            },
                        ))),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(5.))
                        .child(meter("Can", health, theme::ACCENT))
                        .child(meter("Su", water, 0x5FB4E5))
                        .child(meter("Yemek", food, theme::WARN)),
                )
                .child(
                    div()
                        .grid()
                        .grid_cols(2)
                        .gap(px(7.))
                        .child(
                            button(
                                "p-follow",
                                "target",
                                if self.follow { "Bırak" } else { "Takip et" },
                                self.follow,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.follow ^= true;
                                if this.follow {
                                    this.camera.distance = this.camera.distance.min(95.0);
                                }
                                cx.notify();
                            })),
                        )
                        .child(
                            button("p-bag", "box", "Envanter", false).on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.say(
                                        format!(
                                            "{}: AK-47, 214 mermi, 6 şırınga, 1.200 odun",
                                            PLAYERS[i]
                                        ),
                                        LineKind::Info,
                                    );
                                    cx.notify();
                                },
                            )),
                        )
                        .child(
                            button("p-mute", "mute", "Sustur", false).on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.say(
                                        format!("{} 30 dakika susturuldu", PLAYERS[i]),
                                        LineKind::Warn,
                                    );
                                    cx.notify();
                                },
                            )),
                        )
                        .child(
                            button("p-kick", "exit", "At", false)
                                .on_click(cx.listener(move |this, _, _, cx| this.kick(i, cx))),
                        ),
                )
                .into_any_element(),
        )
    }

    fn context_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (at, world) = self.menu?;
        let area = self.map_bounds.get().size;
        let (width, height) = (px(212.), px(188.));
        let grid = grid_name(world);
        let item = |id, glyph, label, act: fn(&mut Shell, Vec3), cx: &mut Context<Self>| {
            div()
                .id(id)
                .flex()
                .items_center()
                .gap(px(10.))
                .h(px(36.))
                .px(px(9.))
                .rounded(px(8.))
                .cursor_pointer()
                .text_size(px(14.))
                .hover(|s| s.bg(c(theme::RAISED)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    act(this, world);
                    this.menu = None;
                    cx.notify();
                }))
                .child(icon(glyph, px(17.)).text_color(c(theme::ACCENT)))
                .child(label)
        };
        Some(
            floating()
                .id("map-menu")
                .occlude()
                .absolute()
                .left(at.x.min((area.width - width - px(8.)).max(px(0.))))
                .top(at.y.min((area.height - height - px(8.)).max(px(0.))))
                .w(width)
                .p(px(6.))
                .flex()
                .flex_col()
                .child(dim(format!("{grid} karesi")).px(px(9.)).py(px(5.)))
                .child(item(
                    "m-go",
                    "target",
                    "Buraya ışınlan",
                    |s, p| {
                        s.say(
                            format!("{} karesine ışınlandın", grid_name(p)),
                            LineKind::Info,
                        );
                    },
                    cx,
                ))
                .child(item(
                    "m-drop",
                    "box",
                    "Airdrop çağır",
                    |s, p| {
                        s.drops.push(("Airdrop", p));
                        s.say(
                            format!("{} karesine airdrop yola çıktı", grid_name(p)),
                            LineKind::Info,
                        );
                    },
                    cx,
                ))
                .child(item(
                    "m-bear",
                    "paw",
                    "Ayı yerleştir",
                    |s, p| {
                        s.drops.push(("Ayı", p));
                        s.say(
                            format!("{} karesine ayı yerleştirildi", grid_name(p)),
                            LineKind::Info,
                        );
                    },
                    cx,
                ))
                .child(item(
                    "m-clear",
                    "close",
                    "İşaretleri temizle",
                    |s, _| s.drops.clear(),
                    cx,
                ))
                .into_any_element(),
        )
    }

    /// Haritanın sağındaki sütun: kaynaklar ve oyuncu listesi.
    pub fn side_column(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let on = self.running();
        let stat = |label: &'static str, value: String, history: Vec<f32>, color: u32| {
            panel()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .child(
                    div().px(px(14.)).pt(px(12.)).child(dim(label)).child(
                        div()
                            .text_size(px(22.))
                            .line_height(px(28.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(value),
                    ),
                )
                .child(div().h(px(38.)).mt(px(6.)).child(sparkline(history, color)))
        };
        let last = |h: &std::collections::VecDeque<f32>| h.back().copied().unwrap_or(0.0);
        let show = |text: String| if on { text } else { "Kapalı".into() };
        let history = |h: &std::collections::VecDeque<f32>, zoom: f32, floor: f32| {
            if on {
                h.iter().map(|v| (v - floor) * zoom).collect()
            } else {
                Vec::new()
            }
        };
        let rows = (0..PLAYERS.len())
            .filter(|i| on && self.is_online(*i) && self.current == 0)
            .map(|i| {
                let picked = self.selected == Some(i);
                let grid = self
                    .frame
                    .as_ref()
                    .map(|f| grid_name(f.players[i]))
                    .unwrap_or_default();
                div()
                    .id(("player", i))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(10.))
                    .h(px(38.))
                    .px(px(10.))
                    .rounded(px(9.))
                    .cursor_pointer()
                    .when(picked, |d| d.bg(c(theme::RAISED)))
                    .hover(|s| s.bg(c(theme::RAISED)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.focus_player(i);
                        cx.notify();
                    }))
                    .child(dot(World::team_color(i)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(14.))
                            .child(PLAYERS[i]),
                    )
                    .child(dim(grid))
                    .child(
                        div()
                            .w(px(44.))
                            .flex_none()
                            .child(bar(vitals(i).0, theme::ACCENT)),
                    )
            });
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(286.))
            .gap(px(14.))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap(px(14.))
                    .child(stat(
                        "İşlemci",
                        show(format!("%{:.0}", last(&self.cpu) * 100.0)),
                        history(&self.cpu, 1.6, 0.0),
                        theme::ACCENT,
                    ))
                    .child(stat(
                        "Bellek",
                        show(format!("{:.1} GB", last(&self.ram) * 16.0).replace('.', ",")),
                        history(&self.ram, 8.0, 0.52),
                        theme::GOOD,
                    )),
            )
            .child(
                panel()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .p(px(6.))
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .items_center()
                            .px(px(10.))
                            .pt(px(8.))
                            .pb(px(8.))
                            .child(heading("Oyuncular"))
                            .child(dim(if on {
                                format!("{}/{}", self.server().online, self.server().slots)
                            } else {
                                "0".into()
                            })),
                    )
                    .child(
                        div()
                            .id("player-list")
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .children(rows),
                    ),
            )
    }

    pub fn focus_player(&mut self, i: usize) {
        self.selected = Some(i);
        self.page = Page::Overview;
        self.menu = None;
        if let Some(frame) = &self.frame {
            self.camera.target = frame.players[i];
            self.camera.distance = self.camera.distance.min(120.0);
        }
    }
}

fn floating() -> gpui::Div {
    div()
        .bg(c(theme::PANEL))
        .border_1()
        .border_color(c(theme::LINE))
        .rounded(px(12.))
        .shadow_lg()
}

fn notice(title: &'static str, text: impl Into<SharedString>) -> impl IntoElement {
    div()
        .absolute()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(4.))
        .child(
            div()
                .text_size(px(19.))
                .line_height(px(26.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        )
        .child(dim(text))
}

pub fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, d) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push('.');
        }
        out.push(d);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thousands_are_grouped_the_turkish_way() {
        assert_eq!(thousands(7), "7");
        assert_eq!(thousands(1234), "1.234");
        assert_eq!(thousands(100_000), "100.000");
    }
}
