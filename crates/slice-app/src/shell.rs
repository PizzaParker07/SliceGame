//! Uygulamanın durumu, sol menü ve sunucu seçici.

use std::{cell::Cell, collections::VecDeque, rc::Rc, sync::Arc, time::Duration};

use gpui::{
    AnyElement, Bounds, Context, Div, FocusHandle, FontWeight, IntoElement, KeyDownEvent,
    MouseButton, Pixels, Point, Render, RenderImage, SharedString, Stateful, Window,
    WindowControlArea, div, prelude::*, px,
};

use crate::{
    data::{self, GAMES, PLAYERS, Plugin, Server, State},
    icons::icon,
    map::{Rng, Spot, View, World, grid_name, picture},
    theme,
    widgets::{glyph, small, tip},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Players,
    Chat,
    Reports,
    Map,
    Bans,
    Console,
    Plugins,
    Backups,
    Settings,
}

type Link = (Page, &'static str, &'static str);
const GROUPS: [(&str, &[Link]); 2] = [
    (
        "Moderasyon",
        &[
            (Page::Players, "users", "Oyuncular"),
            (Page::Chat, "chat-circle-dots", "Sohbet"),
            (Page::Reports, "shield-warning", "Raporlar"),
            (Page::Map, "map-trifold", "Harita"),
            (Page::Bans, "lock", "Yasaklar"),
        ],
    ),
    (
        "Kontrol",
        &[
            (Page::Console, "terminal-window", "Konsol"),
            (Page::Plugins, "puzzle-piece", "Eklentiler"),
            (Page::Backups, "archive", "Yedekler"),
            (Page::Settings, "gear-six", "Ayarlar"),
        ],
    ),
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    Info,
    Chat,
    Warn,
    Command,
}

pub struct LogLine {
    pub time: SharedString,
    pub text: SharedString,
    pub kind: LineKind,
}

pub struct Settings {
    pub slots: u32,
    pub world: u32,
    pub gather: u32,
    pub pvp: bool,
    pub auto_update: bool,
    pub auto_restart: bool,
}

/// Haritada açılıp kapanan katmanlar.
pub struct Layers {
    pub grid: bool,
    pub names: bool,
    pub players: bool,
    pub sleepers: bool,
    pub events: bool,
    pub chat: bool,
    pub trails: bool,
    pub only_tracked: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Menu,
    Player,
    Command,
}

/// Sağ tıkın neye yapıldığı.
#[derive(Clone, Copy)]
pub enum Target {
    Player(usize),
    Ground(Spot),
}

pub struct Shell {
    pub servers: Vec<Server>,
    pub current: usize,
    pub page: Page,
    pub open: bool,
    closed_groups: Vec<usize>,
    pub picker: bool,
    pub menu: Option<(Point<Pixels>, Target)>,

    pub plugins: Vec<Plugin>,
    pub settings: Settings,
    pub log: VecDeque<LogLine>,
    /// (konuşan, saat, mesaj); konuşan yoksa sunucu duyurusu.
    pub chat: VecDeque<(Option<usize>, SharedString, SharedString)>,
    texts: [String; 3],
    focus: [FocusHandle; 3],
    root: FocusHandle,
    clock: u32,
    rng: Rng,

    pub world: World,
    pub map_large: Option<Arc<RenderImage>>,
    pub map_small: Option<Arc<RenderImage>>,
    pub faces: Vec<Arc<RenderImage>>,
    pub view: View,
    pub map_bounds: Rc<Cell<Bounds<Pixels>>>,
    pub drag: Option<(Point<Pixels>, f32)>,
    pub layers: Layers,
    /// Haritadaki avatarın çapı.
    pub face_size: f32,
    pub tracked: Vec<usize>,
    pub drops: Vec<(&'static str, &'static str, Spot)>,
    pub gone: Vec<usize>,
}

impl Shell {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        // Haritanın çözülmesi zaman alır; pencere beklemeden açılsın.
        for large in [false, true] {
            let work = cx.background_executor().spawn(async move {
                picture(if large {
                    include_bytes!("../assets/map/ada.jpg")
                } else {
                    include_bytes!("../assets/map/ada-kucuk.jpg")
                })
            });
            cx.spawn(async move |this, cx| {
                let image = work.await;
                let _ = this.update(cx, |this, cx| {
                    *(if large {
                        &mut this.map_large
                    } else {
                        &mut this.map_small
                    }) = Some(image);
                    cx.notify();
                });
            })
            .detach();
        }
        cx.spawn(async move |this, cx| {
            let mut frame = 0u32;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(40))
                    .await;
                frame += 1;
                let alive = this.update(cx, |this, cx| {
                    if this.running() {
                        this.world.step(0.04);
                    }
                    if frame.is_multiple_of(25) {
                        this.second();
                    }
                    if this.page == Page::Map || frame.is_multiple_of(25) {
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    return;
                }
            }
        })
        .detach();

        let root = cx.focus_handle();
        window.focus(&root, cx);
        let world = World::new(PLAYERS.len(), 6);
        let tracked = vec![6, 1, 3];
        let start = world.players[tracked[0]].at;
        let mut shell = Self {
            servers: data::servers(),
            current: 0,
            page: Page::Map,
            open: true,
            closed_groups: Vec::new(),
            picker: false,
            menu: None,
            plugins: data::plugins(),
            settings: Settings {
                slots: 100,
                world: 4000,
                gather: 2,
                pvp: true,
                auto_update: true,
                auto_restart: true,
            },
            log: VecDeque::new(),
            chat: VecDeque::new(),
            texts: Default::default(),
            focus: std::array::from_fn(|_| cx.focus_handle()),
            root,
            clock: 18 * 3600 + 42 * 60 + 7,
            rng: Rng::new(7),
            world,
            map_large: None,
            map_small: None,
            faces: data::AVATARS.iter().map(|bytes| picture(bytes)).collect(),
            view: View {
                center: (start.0 + 0.03, start.1 - 0.01),
                side: 4600.0,
            },
            map_bounds: Rc::default(),
            drag: None,
            layers: Layers {
                grid: true,
                names: true,
                players: true,
                sleepers: false,
                events: true,
                chat: false,
                trails: true,
                only_tracked: false,
            },
            face_size: 36.0,
            tracked,
            drops: Vec::new(),
            gone: Vec::new(),
        };
        shell.say("Sunucu hazır, 28015 portu dinleniyor", LineKind::Info);
        shell.say("SliceGame Köprüsü 0.1.0 yüklendi", LineKind::Info);
        for (who, text) in &data::CHAT[..7] {
            shell.clock += 23;
            shell.speak(Some(*who), *text);
        }
        shell
    }

    pub fn server(&self) -> &Server {
        &self.servers[self.current]
    }

    pub fn running(&self) -> bool {
        self.server().state == State::Running
    }

    /// Şu an oyunda olanlar. Örnekte yalnızca ilk sunucuda oyuncu var.
    pub fn online(&self) -> Vec<usize> {
        if self.current != 0 || !self.running() {
            return Vec::new();
        }
        (0..PLAYERS.len())
            .filter(|i| !self.gone.contains(i))
            .collect()
    }

    /// Oyuncu aramasına uyanlar.
    pub fn matching(&self) -> Vec<usize> {
        let needle = self.text(Field::Player).to_lowercase();
        let mut online = self.online();
        online.retain(|i| {
            PLAYERS[*i].to_lowercase().contains(&needle) || data::steam_id(*i).contains(&needle)
        });
        online
    }

    pub fn text(&self, field: Field) -> &str {
        &self.texts[field as usize]
    }

    fn time(&self) -> SharedString {
        let t = self.clock;
        format!("{:02}:{:02}:{:02}", t / 3600 % 24, t / 60 % 60, t % 60).into()
    }

    pub fn say(&mut self, text: impl Into<SharedString>, kind: LineKind) {
        self.log.push_back(LogLine {
            time: self.time(),
            text: text.into(),
            kind,
        });
        if self.log.len() > 200 {
            self.log.pop_front();
        }
    }

    pub fn speak(&mut self, who: Option<usize>, text: impl Into<SharedString>) {
        let text = text.into();
        let speaker = who.map_or("SUNUCU", |i| PLAYERS[i]);
        self.say(format!("{speaker}: {text}"), LineKind::Chat);
        self.chat.push_back((who, self.time(), text));
        if self.chat.len() > 60 {
            self.chat.pop_front();
        }
    }

    fn second(&mut self) {
        self.clock += 1;
        if self.clock.is_multiple_of(4) {
            for i in 0..self.servers.len() {
                if self.servers[i].state == State::Restarting {
                    self.servers[i].state = State::Running;
                    self.say(format!("{} açıldı", self.servers[i].name), LineKind::Info);
                }
            }
        }
        if self.current == 0 && self.running() && self.clock.is_multiple_of(6) {
            if self.rng.unit() > 0.45 {
                let (who, text) = data::CHAT[self.rng.below(data::CHAT.len())];
                if !self.gone.contains(&who) {
                    self.speak(Some(who), text);
                }
            } else {
                let line = data::EVENTS[self.rng.below(data::EVENTS.len())];
                self.say(line, LineKind::Info);
            }
        }
    }

    pub fn set_state(&mut self, state: State) {
        let name = self.server().name;
        let (line, kind) = match state {
            State::Restarting => (format!("{name} açılıyor"), LineKind::Info),
            State::Stopped => (format!("{name} kaydedildi ve durduruldu"), LineKind::Warn),
            State::Running => (format!("{name} açıldı"), LineKind::Info),
        };
        self.servers[self.current].state = state;
        self.say(line, kind);
    }

    pub fn track(&mut self, player: usize) {
        if !self.tracked.contains(&player) {
            self.tracked.push(player);
            if self.tracked.len() > 5 {
                self.tracked.remove(0);
            }
        }
    }

    /// Oyuncuyu takibe alır ve haritayı ona götürür.
    pub fn show_on_map(&mut self, player: usize) {
        self.track(player);
        self.page = Page::Map;
        self.view.center = self.world.players[player].at;
        self.view.side = self.view.side.max(3600.0);
    }

    pub fn remove_player(&mut self, player: usize, how: &str) {
        self.gone.push(player);
        self.tracked.retain(|p| *p != player);
        self.say(format!("{} {how}", PLAYERS[player]), LineKind::Warn);
    }

    pub fn run_command(&mut self, command: &str) {
        let command = command.trim();
        if command.is_empty() {
            return;
        }
        self.say(format!("> {command}"), LineKind::Command);
        let (name, rest) = command.split_once(' ').unwrap_or((command, ""));
        let known = PLAYERS
            .iter()
            .position(|p| *p == rest)
            .filter(|i| !self.gone.contains(i));
        match (name, known) {
            ("say", _) if !rest.is_empty() => self.speak(None, rest.to_string()),
            ("status", _) => {
                self.say(
                    format!("{} oyuncu, 58 FPS, 61.204 varlık", self.online().len()),
                    LineKind::Info,
                );
            }
            ("save", _) => self.say("Kayıt tamamlandı, 0,43 sn", LineKind::Info),
            ("kick", Some(i)) => self.remove_player(i, "sunucudan atıldı"),
            ("kick", None) => self.say(format!("Oyuncu bulunamadı: {rest}"), LineKind::Warn),
            ("help", _) => self.say("say, status, save, kick <oyuncu>", LineKind::Info),
            _ => self.say(
                format!("Komut bulunamadı: {name}. help yazabilirsin."),
                LineKind::Warn,
            ),
        }
    }

    fn enter(&mut self, field: Field) {
        match field {
            Field::Menu => {
                if let Some((page, ..)) = self.links().first() {
                    self.page = *page;
                    self.texts[field as usize].clear();
                }
            }
            Field::Player => {
                if let Some(i) = self.matching().first().copied() {
                    self.show_on_map(i);
                    self.texts[field as usize].clear();
                }
            }
            Field::Command => {
                let command = std::mem::take(&mut self.texts[field as usize]);
                self.run_command(&command);
            }
        }
    }

    fn on_field_key(&mut self, field: Field, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        if key.modifiers.control || key.modifiers.platform {
            return;
        }
        let text = &mut self.texts[field as usize];
        match key.key.as_str() {
            "enter" => self.enter(field),
            "backspace" => {
                text.pop();
            }
            "escape" => text.clear(),
            _ => match &key.key_char {
                Some(typed) if !typed.chars().any(char::is_control) => text.push_str(typed),
                _ => return,
            },
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Tek satırlık yazı alanının içi: odaklanınca imleç, boşken ipucu.
    pub fn input(
        &self,
        field: Field,
        hint: &'static str,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let text = &self.texts[field as usize];
        let focus = self.focus[field as usize].clone();
        let focused = focus.is_focused(window);
        div()
            .id(hint)
            .track_focus(&focus)
            .on_key_down(cx.listener(move |this, event, _, cx| this.on_field_key(field, event, cx)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |_, _, window, cx| {
                    window.focus(&focus, cx);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .items_center()
            .overflow_hidden()
            .whitespace_nowrap()
            .cursor_text()
            .text_size(px(13.))
            .text_color(theme::text())
            .when(text.is_empty() && !focused, |d| {
                d.text_color(theme::dim()).child(hint)
            })
            .when(!text.is_empty(), |d| {
                d.child(SharedString::from(text.clone()))
            })
            .when(focused, |d| {
                d.child(
                    div()
                        .ml(px(1.))
                        .w(px(1.))
                        .h(px(15.))
                        .flex_none()
                        .bg(theme::text()),
                )
            })
    }

    /// Menü aramasına uyan sayfalar.
    fn links(&self) -> Vec<Link> {
        let needle = self.text(Field::Menu).to_lowercase();
        GROUPS
            .iter()
            .flat_map(|(_, links)| links.iter().copied())
            .filter(|(_, _, label)| label.to_lowercase().contains(&needle))
            .collect()
    }

    fn sidebar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let searching = !self.text(Field::Menu).is_empty();
        let found = self.links();
        let mut nav: Vec<AnyElement> = Vec::new();
        for (g, (label, links)) in GROUPS.iter().enumerate() {
            let closed = self.closed_groups.contains(&g) && !searching;
            nav.push(
                div()
                    .id(*label)
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .px(px(6.))
                    .pt(px(if g == 0 { 14. } else { 18. }))
                    .pb(px(5.))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        match this.closed_groups.iter().position(|c| *c == g) {
                            Some(at) => {
                                this.closed_groups.remove(at);
                            }
                            None => this.closed_groups.push(g),
                        }
                        cx.notify();
                    }))
                    .child(small(*label))
                    .child(icon("caret-down", 9., theme::dim()))
                    .into_any_element(),
            );
            for &(page, glyph, label) in links.iter().filter(|l| !closed && found.contains(l)) {
                let on = page == self.page;
                let color = if on { theme::text() } else { theme::soft() };
                nav.push(
                    div()
                        .id(label)
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(10.))
                        .h(px(29.))
                        .px(px(8.))
                        .rounded(px(5.))
                        .cursor_pointer()
                        .text_size(px(13.5))
                        .text_color(color)
                        .when(on, |d| d.bg(theme::active()))
                        .when(!on, |d| d.hover(|s| s.bg(theme::hover())))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.page = page;
                            this.menu = None;
                            cx.notify();
                        }))
                        .child(icon(glyph, 15., color))
                        .child(label)
                        .into_any_element(),
                );
            }
        }
        let key = |text: &'static str| {
            div()
                .px(px(5.))
                .rounded(px(3.))
                .bg(theme::active())
                .text_size(px(11.))
                .line_height(px(17.))
                .text_color(theme::soft())
                .child(text)
        };
        let (state, color) = match self.server().state {
            State::Running => ("Çalışıyor", theme::green()),
            State::Restarting => ("Açılıyor", theme::orange()),
            State::Stopped => ("Kapalı", theme::dim()),
        };
        let stopped = self.server().state == State::Stopped;
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(214.))
            .h_full()
            .bg(theme::side())
            .child(
                div()
                    .id("drag")
                    .window_control_area(WindowControlArea::Drag)
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move())
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(9.))
                    .h(px(58.))
                    .pl(px(18.))
                    .pr(px(14.))
                    .child(logo())
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("SliceGame"),
                    )
                    .child(self.fold(cx)),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.))
                    .h(px(32.))
                    .mx(px(14.))
                    .px(px(10.))
                    .rounded(px(6.))
                    .bg(theme::field())
                    .child(icon("magnifying-glass", 13., theme::dim()))
                    .child(self.input(Field::Menu, "Ara", window, cx))
                    .child(key("ctrl"))
                    .child(key("f")),
            )
            .child(
                div()
                    .id("nav")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(12.))
                    .gap(px(1.))
                    .children(nav),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(4.))
                    .h(px(50.))
                    .mx(px(14.))
                    .border_t_1()
                    .border_color(theme::line())
                    .child(div().size(px(7.)).rounded_full().bg(color))
                    .child(
                        div()
                            .flex_1()
                            .pl(px(4.))
                            .text_size(px(12.5))
                            .text_color(theme::soft())
                            .child(state),
                    )
                    .when(!stopped, |d| {
                        d.child(
                            glyph(
                                "restart",
                                "arrow-clockwise",
                                "Yeniden başlat",
                                theme::soft(),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.set_state(State::Restarting);
                                cx.notify();
                            })),
                        )
                        .child(
                            glyph("stop", "stop", "Sunucuyu durdur", theme::red()).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.set_state(State::Stopped);
                                    cx.notify();
                                }),
                            ),
                        )
                    })
                    .when(stopped, |d| {
                        d.child(
                            glyph("start", "play", "Sunucuyu başlat", theme::green()).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.set_state(State::Restarting);
                                    cx.notify();
                                }),
                            ),
                        )
                    }),
            )
    }

    /// Menüyü kapatıp açan düğme.
    pub fn fold(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        glyph("fold", "sidebar-simple", "Menü", theme::dim())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _, _, cx| {
                this.open ^= true;
                cx.notify();
            }))
    }

    /// Sunucu seçici: haritanın ve bütün sayfaların sol üstünde.
    pub fn server_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("server")
            .occlude()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(px(34.))
            .px(px(12.))
            .rounded(px(6.))
            .bg(theme::float())
            .hover(|s| s.bg(theme::float_hover()))
            .cursor_pointer()
            .text_size(px(13.))
            .font_weight(FontWeight::MEDIUM)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _, _, cx| {
                this.picker ^= true;
                this.menu = None;
                cx.notify();
            }))
            .child(self.server().name)
            .child(icon("caret-down", 10., theme::soft()))
    }

    fn picker(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut rows: Vec<AnyElement> = Vec::new();
        for game in &GAMES {
            rows.push(
                small(game.name)
                    .px(px(9.))
                    .pt(px(8.))
                    .pb(px(4.))
                    .into_any_element(),
            );
            if game.servers.is_empty() {
                rows.push(
                    div()
                        .px(px(9.))
                        .pb(px(8.))
                        .text_size(px(13.))
                        .text_color(theme::dim())
                        .child("Yakında")
                        .into_any_element(),
                );
            }
            for i in game.servers.clone() {
                let server = &self.servers[i];
                let on = i == self.current;
                let color = match server.state {
                    State::Running => theme::green(),
                    State::Restarting => theme::orange(),
                    State::Stopped => theme::dim(),
                };
                rows.push(
                    div()
                        .id(("server-row", i))
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .h(px(32.))
                        .px(px(9.))
                        .rounded(px(5.))
                        .cursor_pointer()
                        .text_size(px(13.))
                        .when(on, |d| d.bg(theme::float_hover()))
                        .hover(|s| s.bg(theme::float_hover()))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.current = i;
                            this.picker = false;
                            cx.notify();
                        }))
                        .child(div().size(px(7.)).rounded_full().bg(color))
                        .child(div().flex_1().child(server.name))
                        .child(small(server.address.rsplit(':').next().unwrap_or_default()))
                        .into_any_element(),
                );
            }
        }
        let left = if self.open { 214. } else { 0. } + 14.;
        div()
            .occlude()
            .absolute()
            .left(px(left))
            .top(px(54.))
            .w(px(236.))
            .p(px(5.))
            .rounded(px(8.))
            .bg(theme::panel())
            .shadow_lg()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.picker = false;
                cx.notify();
            }))
            .children(rows)
    }

    /// Sağ üstteki oyuncu araması ve pencere düğmeleri.
    pub fn corner(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let control = |id: &'static str, glyph: &'static str, label, side: f32, area| {
            div()
                .id(id)
                .window_control_area(area)
                .flex()
                .items_center()
                .justify_center()
                .w(px(34.))
                .h_full()
                .cursor_pointer()
                .tooltip(tip(label))
                .hover(|s| s.bg(theme::float_hover()))
                .child(icon(glyph, side, theme::soft()))
        };
        div()
            .flex()
            .flex_none()
            .gap(px(8.))
            .h(px(34.))
            .child(
                div()
                    .occlude()
                    .relative()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .w(px(206.))
                    .h_full()
                    .px(px(11.))
                    .rounded(px(6.))
                    .bg(theme::float())
                    .child(icon("magnifying-glass", 13., theme::dim()))
                    .child(self.input(Field::Player, "Oyuncu ya da SteamID", window, cx)),
            )
            .when(!cfg!(target_os = "macos"), |d| {
                d.child(
                    div()
                        .occlude()
                        .flex()
                        .h_full()
                        .rounded(px(6.))
                        .overflow_hidden()
                        .bg(theme::float())
                        .child(
                            control("min", "minus", "Küçült", 12., WindowControlArea::Min)
                                .on_click(|_, window, _| window.minimize_window()),
                        )
                        .child(
                            control("max", "square", "Büyüt", 11., WindowControlArea::Max)
                                .on_click(|_, window, _| window.zoom_window()),
                        )
                        .child(
                            control("close", "x", "Kapat", 12., WindowControlArea::Close)
                                .on_click(|_, window, _| window.remove_window()),
                        ),
                )
            })
    }

    fn context_menu(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (at, target) = self.menu?;
        type Act = fn(&mut Shell, Target);
        let items: &[(&'static str, &'static str, Act)] = match target {
            Target::Player(_) => &[
                ("crosshair-simple", "Haritada göster", |s, t| {
                    if let Target::Player(i) = t {
                        s.show_on_map(i);
                    }
                }),
                ("backpack", "Envanteri konsola yaz", |s, t| {
                    if let Target::Player(i) = t {
                        s.say(
                            format!("{}: AK-47, 214 mermi, 6 şırınga, 1.200 odun", PLAYERS[i]),
                            LineKind::Info,
                        );
                        s.page = Page::Console;
                    }
                }),
                ("speaker-slash", "30 dakika sustur", |s, t| {
                    if let Target::Player(i) = t {
                        s.say(
                            format!("{} 30 dakika susturuldu", PLAYERS[i]),
                            LineKind::Warn,
                        );
                    }
                }),
                ("sign-out", "Sunucudan at", |s, t| {
                    if let Target::Player(i) = t {
                        s.remove_player(i, "sunucudan atıldı");
                    }
                }),
                ("lock", "Yasakla", |s, t| {
                    if let Target::Player(i) = t {
                        s.remove_player(i, "yasaklandı");
                    }
                }),
            ],
            Target::Ground(_) => &[
                ("navigation-arrow", "Buraya ışınlan", |s, t| {
                    if let Target::Ground(p) = t {
                        s.say(
                            format!("{} karesine ışınlandın", grid_name(p)),
                            LineKind::Info,
                        );
                    }
                }),
                ("package", "Airdrop çağır", |s, t| {
                    if let Target::Ground(p) = t {
                        s.drops.push(("package", "Airdrop", p));
                        s.say(
                            format!("{} karesine airdrop yola çıktı", grid_name(p)),
                            LineKind::Info,
                        );
                    }
                }),
                ("paw-print", "Ayı yerleştir", |s, t| {
                    if let Target::Ground(p) = t {
                        s.drops.push(("paw-print", "Ayı", p));
                        s.say(
                            format!("{} karesine ayı yerleştirildi", grid_name(p)),
                            LineKind::Info,
                        );
                    }
                }),
                ("x", "İşaretleri temizle", |s, _| s.drops.clear()),
            ],
        };
        let title = match target {
            Target::Player(i) => PLAYERS[i].to_string(),
            Target::Ground(p) => format!("{} karesi", grid_name(p)),
        };
        let rows = items.iter().map(|&(glyph, label, act)| {
            div()
                .id(label)
                .flex()
                .items_center()
                .gap(px(10.))
                .h(px(30.))
                .px(px(9.))
                .rounded(px(5.))
                .cursor_pointer()
                .text_size(px(13.))
                .hover(|s| s.bg(theme::float_hover()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    act(this, target);
                    this.menu = None;
                    cx.notify();
                }))
                .child(icon(glyph, 14., theme::soft()))
                .child(label)
        });
        let height = px(40. + 30. * items.len() as f32);
        let area = window.viewport_size();
        Some(
            div()
                .occlude()
                .absolute()
                .left(at.x.min(area.width - px(208.)))
                .top(at.y.min(area.height - height - px(8.)))
                .w(px(200.))
                .p(px(5.))
                .rounded(px(8.))
                .bg(theme::panel())
                .shadow_lg()
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    this.menu = None;
                    cx.notify();
                }))
                .child(small(title).px(px(9.)).py(px(5.)))
                .children(rows)
                .into_any_element(),
        )
    }
}

fn logo() -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .flex_none()
        .justify_center()
        .items_center()
        .gap(px(2.))
        .size(px(20.))
        .rounded(px(5.))
        .bg(theme::orange())
        .children(
            [9., 11., 7.].map(|w| div().w(px(w)).h(px(2.)).rounded(px(1.)).bg(theme::field())),
        )
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = match self.page {
            Page::Map => self.map_page(window, cx),
            _ => self.list_page(window, cx),
        };
        div()
            .track_focus(&self.root)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let key = &event.keystroke;
                if key.key == "f" && (key.modifiers.control || key.modifiers.platform) {
                    this.open = true;
                    window.focus(&this.focus[Field::Menu as usize], cx);
                    cx.notify();
                }
            }))
            .relative()
            .flex()
            .size_full()
            .bg(theme::page())
            .text_color(theme::text())
            .font_family("Inter")
            .line_height(px(20.))
            .when(self.open, |d| d.child(self.sidebar(window, cx)))
            .child(div().flex().flex_1().min_w_0().h_full().child(body))
            .when(self.picker, |d| d.child(self.picker(cx)))
            .children(self.context_menu(window, cx))
    }
}
