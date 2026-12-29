//! Canlı haritanın arayüz tarafı: fare, araç çubukları, avatarlar, izler ve sağ tık menüsü.

use glam::{Vec2, Vec3};
use gpui::{
    AnyElement, Bounds, Context, Corners, Div, FontWeight, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, PathBuilder, Pixels, Point, ScrollEvent,
    SharedString, Window, canvas, div, point, prelude::*, px,
};
use slice_map::world::grid_name;

use crate::{
    data::{PLAYERS, State},
    icons::icon,
    shell::{Drag, LineKind, Page, Shell},
    theme::srgb,
    widgets::{marker, plain, primary, small, strong},
};

/// Haritanın bir karesi, dünya birimiyle.
const CELL: f32 = 400.0 / 26.0;

fn number(p: Pixels) -> f32 {
    p.into()
}

impl Shell {
    /// Harita iş parçacığına güncel kamerayı ve boyutu bildirir.
    pub fn send_request(&self, window: &Window) {
        let size = self.map_bounds.get().size;
        let scale = window.scale_factor();
        let pixels = |v: Pixels| (number(v) * scale).round().max(0.0) as u32;
        let on = self.running();
        let mut request = self.request.lock().expect("istek kilidi");
        request.world = self.current;
        request.camera = self.camera;
        request.size = (pixels(size.width), pixels(size.height));
        // Kapalı sunucunun adası gece ve tek tonlu durur.
        request.hour = if on { self.hour } else { 1.0 };
        request.grade = if on && !self.tactical { 0.0 } else { 1.0 };
        request.background = srgb(self.theme.card());
        request.accent = srgb(self.theme.accent());
        request.show_bases = self.show_bases;
        request.show_players = self.show_players && on;
        request.selected = self.selected;
        request.tracked = self.tracked.clone();
        request.visible = self.page == Page::Map;
    }

    /// Dünya noktasının harita içindeki pikseli; görünmüyorsa `None`.
    fn place(&self, world: Vec3) -> Option<Point<Pixels>> {
        let frame = self.live_frame()?;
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
        if drag.travelled > 5.0 || drag.button != MouseButton::Right || !self.running() {
            return;
        }
        let area = self.map_bounds.get();
        let at = event.position - area.origin;
        let view = Vec2::new(at.x / area.size.width, at.y / area.size.height);
        let (origin, dir) = self.camera.ray(view, area.size.width / area.size.height);
        self.menu = self.server().terrain.pick(origin, dir).map(|hit| (at, hit));
        cx.notify();
    }

    fn on_map_scroll(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        self.camera
            .zoom(number(event.delta.pixel_delta(px(40.)).y) * 0.0035);
        self.menu = None;
        cx.notify();
    }

    pub fn map_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(self.map_view(cx))
            .when(self.console_open, |d| {
                d.child(
                    self.console(window, cx)
                        .flex_none()
                        .h(px(212.))
                        .border_t_1()
                        .border_color(t.line()),
                )
            })
            .into_any_element()
    }

    fn map_view(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let image = self.live_frame().map(|f| f.image.clone());
        let ready = image.is_some();
        let bounds_cell = self.map_bounds.clone();
        let entity = cx.entity().downgrade();
        let trails = self.trails();
        let ink = self.theme.text().opacity(0.75);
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
                    let corners = Corners {
                        top_left: px(11.),
                        top_right: px(11.),
                        ..Default::default()
                    };
                    let _ = window.paint_image(bounds, bounds, corners, image, 0, false);
                }
                for trail in trails {
                    let mut path = PathBuilder::stroke(px(1.5)).dash_array(&[px(3.), px(4.)]);
                    for (i, at) in trail.iter().enumerate() {
                        let at = bounds.origin + *at;
                        if i == 0 {
                            path.move_to(at)
                        } else {
                            path.line_to(at)
                        }
                    }
                    if let Ok(path) = path.build() {
                        window.paint_path(path, ink);
                    }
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
            .overflow_hidden()
            .child(picture);
        if let Some(error) = self.map_error.clone() {
            return base
                .child(self.notice("Harita çizilemiyor", error))
                .into_any_element();
        }
        if !ready {
            return base
                .child(self.notice("Harita hazırlanıyor", "Arazi ve yapılar yükleniyor."))
                .into_any_element();
        }
        let base = base
            .on_mouse_down(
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
            .on_scroll(cx.listener(|this, e, _, cx| this.on_map_scroll(e, cx)));
        if !self.running() {
            return base.child(self.stopped(cx)).into_any_element();
        }
        base.children(self.grid_labels())
            .children(self.landmark_labels())
            .children(self.markers(cx))
            .child(self.layers(cx))
            .child(self.zoom_group(cx))
            .child(self.tracked_list(cx))
            .children(self.context_menu(cx))
            .into_any_element()
    }

    /// Kapalı sunucu: kendi adasının üstünde adı ve başlatma düğmesi.
    fn stopped(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let server = self.server();
        let opening = server.state == State::Restarting;
        let about = if opening {
            "Dünya yükleniyor, birkaç saniye sürer.".into()
        } else {
            format!("Rust sunucusu, 4 km harita, {}", server.wipe)
        };
        div()
            .absolute()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .bg(t.card().opacity(0.45))
            .gap(px(6.))
            .child(
                div()
                    .text_size(px(44.))
                    .line_height(px(50.))
                    .font_weight(FontWeight::BOLD)
                    .child(server.name),
            )
            .child(
                div()
                    .text_size(px(14.))
                    .text_color(t.text().opacity(0.8))
                    .child(about),
            )
            .child(div().h(px(14.)))
            .when(!opening, |d| {
                d.child(
                    primary("map-start", "play", "Sunucuyu başlat", t).on_click(
                        cx.listener(|this, _, _, cx| this.set_state(State::Restarting, cx)),
                    ),
                )
            })
    }

    fn notice(&self, title: &'static str, text: impl Into<SharedString>) -> impl IntoElement {
        div()
            .absolute()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(4.))
            .child(strong(title))
            .child(small(text, self.theme))
    }

    /// Takip edilenlerin izleri, harita içi piksellerle.
    fn trails(&self) -> Vec<Vec<Point<Pixels>>> {
        if !self.show_players || !self.running() {
            return Vec::new();
        }
        let Some(frame) = self.live_frame() else {
            return Vec::new();
        };
        frame
            .trails
            .iter()
            .map(|trail| {
                trail
                    .iter()
                    .filter_map(|p| self.place(*p + Vec3::Y * 0.4))
                    .collect()
            })
            .filter(|t: &Vec<_>| t.len() > 1)
            .collect()
    }

    /// Kare adları, oyundaki harita gibi zemine yazılı durur.
    fn grid_labels(&self) -> Vec<AnyElement> {
        let Some(frame) = self.live_frame() else {
            return Vec::new();
        };
        let height = number(self.map_bounds.get().size.height);
        // Kare ekranda küçükken yazılar birbirine girer.
        let cell_pixels = CELL * height / (frame.camera.distance * 0.64);
        if cell_pixels < 52.0 {
            return Vec::new();
        }
        let ink = self.theme.text().opacity(0.26);
        let mut out = Vec::new();
        for column in 0..26 {
            for row in 0..26 {
                let corner = Vec2::new(column as f32, row as f32) * CELL - Vec2::splat(200.0);
                let middle = corner + Vec2::splat(CELL * 0.14);
                let ground = self.server().terrain.height(middle).max(0.0);
                let Some(at) = self.place(Vec3::new(middle.x, ground, middle.y)) else {
                    continue;
                };
                let name = grid_name(Vec3::new(corner.x + 1.0, 0.0, corner.y + 1.0));
                out.push(
                    div()
                        .absolute()
                        .left(at.x)
                        .top(at.y)
                        .text_size(px((cell_pixels * 0.13).clamp(12.0, 22.0)))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(ink)
                        .whitespace_nowrap()
                        .child(name)
                        .into_any_element(),
                );
            }
        }
        out
    }

    /// Genişliği bilinmeyen parçayı `at` noktasına ortalar.
    fn pinned(at: Point<Pixels>, lift: f32) -> Div {
        div()
            .absolute()
            .left(at.x - px(80.))
            .top(at.y - px(lift))
            .w(px(160.))
            .flex()
            .flex_col()
            .items_center()
    }

    fn landmark_labels(&self) -> Vec<AnyElement> {
        let t = self.theme;
        let pill = |text: &'static str, strong: bool| {
            div()
                .px(px(7.))
                .rounded(px(6.))
                .bg(if strong {
                    t.accent()
                } else {
                    t.ground().opacity(0.62)
                })
                .text_color(if strong { t.on_accent() } else { t.text() })
                .text_size(px(12.))
                .font_weight(FontWeight::MEDIUM)
                .whitespace_nowrap()
                .child(text)
        };
        let mut out = Vec::new();
        if let Some(marks) = self
            .landmarks
            .get(&self.current)
            .filter(|_| self.show_monuments)
        {
            for &(name, pos) in &marks.monuments {
                if let Some(at) = self.place(pos + Vec3::Y * 14.0) {
                    out.push(
                        Self::pinned(at, 22.)
                            .child(pill(name, false))
                            .into_any_element(),
                    );
                }
            }
        }
        for &(name, pos) in &self.drops {
            if let Some(at) = self.place(pos) {
                out.push(
                    Self::pinned(at, 26.)
                        .child(pill(name, true))
                        .into_any_element(),
                );
            }
        }
        out
    }

    /// Oyuncu avatarları. Seçili olan en üstte çizilsin diye sona kalır.
    fn markers(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(frame) = self.live_frame().filter(|_| self.show_players) else {
            return Vec::new();
        };
        let t = self.theme;
        let near = frame.camera.distance < 210.0;
        let mut online = self.online();
        online.sort_by_key(|i| (self.selected == Some(*i), self.tracked.contains(i)));
        let mut out = Vec::new();
        for i in online {
            let Some(at) = self.place(frame.players[i] + Vec3::Y * 1.6) else {
                continue;
            };
            let picked = self.selected == Some(i);
            let tracked = self.tracked.contains(&i);
            let side = match (picked, near) {
                (true, _) => 38.0,
                (_, true) => 32.0,
                _ if tracked => 28.0,
                _ => 20.0,
            };
            out.push(
                Self::pinned(at, side * 0.5)
                    .child(
                        marker(PLAYERS[i], px(side), picked || tracked, t)
                            .id(("marker", i))
                            .occlude()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.select(i);
                                cx.notify();
                            })),
                    )
                    .when(near || picked || tracked, |d| {
                        d.child(
                            div()
                                .mt(px(3.))
                                .px(px(5.))
                                .rounded(px(5.))
                                .bg(t.ground().opacity(0.62))
                                .text_size(px(12.))
                                .line_height(px(16.))
                                .font_weight(FontWeight::MEDIUM)
                                .child(PLAYERS[i]),
                        )
                    })
                    .into_any_element(),
            );
        }
        out
    }

    fn glass(&self) -> Div {
        let t = self.theme;
        div()
            .occlude()
            .rounded(px(11.))
            .bg(t.ground().opacity(0.78))
            .border_1()
            .border_color(t.line())
    }

    fn layers(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let toggle = |id, glyph, label, on, flip: fn(&mut Shell), cx: &mut Context<Self>| {
            plain(id, glyph, label, on, t).on_click(cx.listener(move |this, _, _, cx| {
                flip(this);
                cx.notify();
            }))
        };
        self.glass()
            .absolute()
            .top(px(14.))
            .left(px(14.))
            .flex()
            .gap(px(3.))
            .p(px(3.))
            .child(toggle(
                "l-players",
                "users",
                "Oyuncular",
                self.show_players,
                |s| s.show_players ^= true,
                cx,
            ))
            .child(toggle(
                "l-bases",
                "house",
                "Üsler",
                self.show_bases,
                |s| s.show_bases ^= true,
                cx,
            ))
            .child(toggle(
                "l-marks",
                "flag",
                "Anıtlar",
                self.show_monuments,
                |s| s.show_monuments ^= true,
                cx,
            ))
            .child(toggle(
                "l-tactical",
                "palette",
                "Tek renk görünüm",
                self.tactical,
                |s| s.tactical ^= true,
                cx,
            ))
    }

    fn zoom_group(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let press = |id, glyph, label, act: fn(&mut Shell), cx: &mut Context<Self>| {
            plain(id, glyph, label, false, t).on_click(cx.listener(move |this, _, _, cx| {
                act(this);
                cx.notify();
            }))
        };
        let fps = self.live_frame().map_or(0.0, |f| f.fps);
        let parts = self.landmarks.get(&self.current).map_or(0, |l| l.parts);
        div()
            .absolute()
            .top(px(14.))
            .right(px(14.))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                self.glass()
                    .px(px(11.))
                    .h(px(40.))
                    .flex()
                    .items_center()
                    .child(small(
                        format!("{fps:.0} FPS, {} parça", thousands(parts)),
                        t,
                    )),
            )
            .child(
                self.glass()
                    .flex()
                    .gap(px(3.))
                    .p(px(3.))
                    .child(press(
                        "z-out",
                        "minus",
                        "Uzaklaş",
                        |s| s.camera.zoom(-0.3),
                        cx,
                    ))
                    .child(press(
                        "z-reset",
                        "crosshair",
                        "Bütün ada",
                        |s| {
                            s.camera = Default::default();
                            s.follow = false;
                        },
                        cx,
                    ))
                    .child(press(
                        "z-in",
                        "plus",
                        "Yakınlaş",
                        |s| s.camera.zoom(0.3),
                        cx,
                    )),
            )
    }

    /// Sol altta takip edilen oyuncular.
    fn tracked_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let online = self.online();
        let rows = self
            .tracked
            .iter()
            .copied()
            .filter(|i| online.contains(i))
            .map(|i| {
                let (grid, home) = self.whereabouts(i);
                self.glass()
                    .id(("tracked", i))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .w(px(196.))
                    .p(px(7.))
                    .cursor_pointer()
                    .hover(|s| s.bg(t.head()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.focus_player(i);
                        cx.notify();
                    }))
                    .child(marker(PLAYERS[i], px(32.), self.selected == Some(i), t))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(strong(PLAYERS[i]).truncate())
                            .child(small(
                                format!("{grid}, {}", if home { "üssünde" } else { "üs dışında" }),
                                t,
                            )),
                    )
                    .child(
                        plain(("untrack", i), "x", "Takipten çıkar", false, t)
                            .size(px(24.))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.tracked.retain(|p| *p != i);
                                cx.notify();
                            })),
                    )
            });
        div()
            .absolute()
            .bottom(px(14.))
            .left(px(14.))
            .flex()
            .flex_col()
            .gap(px(7.))
            .children(rows)
    }

    fn context_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (at, world) = self.menu?;
        let t = self.theme;
        let area = self.map_bounds.get().size;
        let (width, height) = (px(204.), px(178.));
        let item = |id, glyph, label, act: fn(&mut Shell, Vec3), cx: &mut Context<Self>| {
            div()
                .id(id)
                .flex()
                .items_center()
                .gap(px(11.))
                .h(px(34.))
                .px(px(10.))
                .rounded(px(8.))
                .cursor_pointer()
                .text_size(px(14.))
                .hover(|s| s.bg(t.wash(0.13)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    act(this, world);
                    this.menu = None;
                    cx.notify();
                }))
                .child(icon(glyph, px(16.)).text_color(t.accent()))
                .child(label)
        };
        Some(
            self.glass()
                .id("map-menu")
                .bg(t.head())
                .shadow_lg()
                .absolute()
                .left(at.x.min((area.width - width - px(8.)).max(px(0.))))
                .top(at.y.min((area.height - height - px(8.)).max(px(0.))))
                .w(width)
                .p(px(5.))
                .flex()
                .flex_col()
                .child(
                    small(format!("{} karesi", grid_name(world)), t)
                        .px(px(10.))
                        .py(px(5.)),
                )
                .child(item(
                    "m-go",
                    "locate-fixed",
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
                    "package",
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
                    "paw-print",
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
                    "x",
                    "İşaretleri temizle",
                    |s, _| s.drops.clear(),
                    cx,
                ))
                .into_any_element(),
        )
    }
}

fn thousands(n: usize) -> String {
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
    use super::thousands;

    #[test]
    fn thousands_are_grouped_the_turkish_way() {
        assert_eq!(thousands(7), "7");
        assert_eq!(thousands(1234), "1.234");
        assert_eq!(thousands(100_000), "100.000");
    }
}
