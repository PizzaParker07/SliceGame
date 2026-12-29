//! Uygulamanın durumu ve iskeleti: başlık çubuğu, sol menü, sağ panel ve alt çubuk.

use std::{
    cell::Cell,
    collections::{HashMap, VecDeque},
    rc::Rc,
    sync::{Arc, Mutex},
    time::Duration,
};

use futures::StreamExt as _;
use glam::Vec3;
use gpui::{
    AnyElement, Bounds, Context, Div, FocusHandle, FontWeight, IntoElement, KeyDownEvent,
    MouseButton, Pixels, Point, Render, RenderImage, SharedString, Stateful, Window,
    WindowControlArea, canvas, div, prelude::*, px, relative,
};
use slice_map::{
    Camera,
    world::{Rng, grid_name},
};

use crate::{
    data::{self, PLAYERS, Plugin, Server, State, TEAMS},
    icons::icon,
    map_thread::{self, Frame, Place, Request, Update},
    theme::{Theme, srgb},
    widgets::{avatar, bar, cover, outlined, plain, small, strong},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Map,
    Console,
    Players,
    Plugins,
    Settings,
    Backups,
}

const LIVE: [(Page, &str, &str); 3] = [
    (Page::Map, "map", "Harita"),
    (Page::Console, "square-terminal", "Konsol"),
    (Page::Players, "users", "Oyuncular"),
];
const MANAGE: [(Page, &str, &str); 3] = [
    (Page::Plugins, "puzzle", "Eklentiler"),
    (Page::Settings, "sliders-horizontal", "Ayarlar"),
    (Page::Backups, "archive", "Yedekler"),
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

/// Harita üstünde süren fare hareketi.
pub struct Drag {
    pub button: MouseButton,
    pub last: Point<Pixels>,
    pub travelled: f32,
}

pub struct Settings {
    pub slots: u32,
    pub world: u32,
    pub gather: u32,
    pub pvp: bool,
    pub auto_update: bool,
    pub auto_restart: bool,
}

/// Harita iş parçacığından bir kez gelen, değişmeyen bilgiler.
#[derive(Default)]
pub struct Landmarks {
    pub monuments: Vec<(&'static str, Vec3)>,
    pub bases: Vec<Vec3>,
    pub parts: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Column {
    Name,
    Health,
    Time,
    Ping,
}

/// Klavyeyle yazılan alanlar.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Command,
    Search,
}

pub struct Shell {
    pub servers: Vec<Server>,
    pub current: usize,
    pub page: Page,
    /// Geri ve ileri düğmeleri için gezilen yerler.
    history: Vec<(usize, Page)>,
    at: usize,
    pub theme: Theme,
    pub left_open: bool,
    pub right_open: bool,
    pub console_open: bool,

    pub plugins: Vec<Plugin>,
    pub settings: Settings,
    pub sort: (Column, bool),

    pub log: VecDeque<LogLine>,
    pub command: String,
    pub command_focus: FocusHandle,
    pub search: String,
    pub search_focus: FocusHandle,
    pub clock: u32,
    pub cpu: f32,
    pub ram: f32,
    pub rng: Rng,

    pub request: Arc<Mutex<Request>>,
    pub frame: Option<Frame>,
    pub retired: Vec<Arc<RenderImage>>,
    pub map_error: Option<SharedString>,
    pub landmarks: HashMap<usize, Landmarks>,
    pub covers: HashMap<usize, Arc<RenderImage>>,
    pub map_bounds: Rc<Cell<Bounds<Pixels>>>,
    pub camera: Camera,
    pub drag: Option<Drag>,

    /// Oyun içi saat, 0..24.
    pub hour: f32,
    pub time_running: bool,
    slider: Rc<Cell<Bounds<Pixels>>>,

    pub show_players: bool,
    pub show_bases: bool,
    pub show_monuments: bool,
    /// Tek tonlu taktik görünüm.
    pub tactical: bool,
    pub selected: Option<usize>,
    pub tracked: Vec<usize>,
    pub follow: bool,
    /// Sağ tık menüsü: haritadaki yer ve dünyadaki karşılığı.
    pub menu: Option<(Point<Pixels>, Vec3)>,
    /// Sağ tıkla bırakılanlar (airdrop gibi).
    pub drops: Vec<(&'static str, Vec3)>,
    pub kicked: Vec<usize>,
}

/// Oyuncu başına sabit, inandırıcı değerler.
pub fn vitals(i: usize) -> (f32, f32, f32) {
    let v = |k: usize, low: f32| low + (1.0 - low) * ((i * 37 + k * 53) % 100) as f32 / 100.0;
    (v(1, 0.35), v(2, 0.2), v(3, 0.25))
}

pub fn minutes(i: usize) -> usize {
    ((i * 7) % 5) * 60 + (i * 23 + 11) % 60
}

pub fn ping(i: usize) -> usize {
    18 + (i * 29) % 90
}

fn clock_text(hour: f32) -> String {
    let total = (hour * 60.0) as u32 % 1440;
    format!("{:02}.{:02}", total / 60, total % 60)
}

impl Shell {
    pub fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        let servers = data::servers();
        let camera = Camera::default();
        let theme = servers[0].theme;
        let request = Arc::new(Mutex::new(Request {
            world: 0,
            camera,
            size: (0, 0),
            hour: 16.0,
            grade: 0.0,
            background: srgb(theme.card()),
            accent: srgb(theme.accent()),
            show_bases: true,
            show_players: true,
            selected: None,
            tracked: Vec::new(),
            visible: true,
        }));
        let places = servers
            .iter()
            .map(|s| Place {
                terrain: s.terrain,
                accent: srgb(s.theme.accent()),
                background: srgb(s.theme.card()),
            })
            .collect();
        // Performans denemesi: SLICE_EXTRA=100000 haritaya o kadar yapı parçası ekler.
        let extra = std::env::var("SLICE_EXTRA")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        let mut updates = map_thread::spawn(PLAYERS.to_vec(), extra, places, request.clone());
        cx.spawn(async move |this, cx| {
            while let Some(update) = updates.next().await {
                if this.update(cx, |this, cx| this.on_map(update, cx)).is_err() {
                    return;
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                if this.update(cx, |this, cx| this.tick(cx)).is_err() {
                    return;
                }
            }
        })
        .detach();

        let mut shell = Self {
            servers,
            current: 0,
            page: Page::Map,
            history: vec![(0, Page::Map)],
            at: 0,
            theme,
            left_open: true,
            right_open: true,
            console_open: false,
            plugins: data::plugins(),
            settings: Settings {
                slots: 100,
                world: 4000,
                gather: 2,
                pvp: true,
                auto_update: true,
                auto_restart: true,
            },
            sort: (Column::Time, true),
            log: VecDeque::new(),
            command: String::new(),
            command_focus: cx.focus_handle(),
            search: String::new(),
            search_focus: cx.focus_handle(),
            clock: 18 * 3600 + 42 * 60 + 7,
            cpu: 0.37,
            ram: 0.58,
            rng: Rng::new(7),
            request,
            frame: None,
            retired: Vec::new(),
            map_error: None,
            landmarks: HashMap::new(),
            covers: HashMap::new(),
            map_bounds: Rc::default(),
            camera,
            drag: None,
            hour: 16.2,
            time_running: true,
            slider: Rc::default(),
            show_players: true,
            show_bases: true,
            show_monuments: true,
            tactical: false,
            selected: Some(3),
            tracked: vec![3, 6, 12],
            follow: false,
            menu: None,
            drops: Vec::new(),
            kicked: Vec::new(),
        };
        for (text, kind) in [
            ("Sunucu hazır, 28015 portu dinleniyor", LineKind::Info),
            ("SliceGame Köprüsü 0.1.0 yüklendi", LineKind::Info),
            ("Baran bağlandı (Windows, 24 ms)", LineKind::Info),
            ("Mira: selam herkese", LineKind::Chat),
            ("Kayıt tamamlandı, 61.180 varlık 0,41 sn", LineKind::Info),
            ("TasDevri 140 ms gecikmeyle bağlandı", LineKind::Warn),
            (
                "Baran: kuzeyde kar fırtınası var, mont alın",
                LineKind::Chat,
            ),
        ] {
            shell.clock += 9;
            shell.say(text, kind);
        }
        shell
    }

    pub fn server(&self) -> &Server {
        &self.servers[self.current]
    }

    pub fn running(&self) -> bool {
        self.server().state == State::Running
    }

    /// Seçili dünyaya ait son kare; sunucu değişirken eskisi gösterilmez.
    pub fn live_frame(&self) -> Option<&Frame> {
        self.frame.as_ref().filter(|f| f.world == self.current)
    }

    /// Şu an oyunda olanlar.
    pub fn online(&self) -> Vec<usize> {
        if self.current != 0 || !self.running() {
            return Vec::new();
        }
        (0..PLAYERS.len())
            .filter(|i| !self.kicked.contains(i))
            .collect()
    }

    pub fn whereabouts(&self, player: usize) -> (SharedString, bool) {
        let Some(frame) = self.live_frame() else {
            return Default::default();
        };
        let pos = frame.players[player];
        let home = self
            .landmarks
            .get(&self.current)
            .is_some_and(|l| l.bases.iter().any(|b| b.distance(pos) < 7.0));
        (grid_name(pos).into(), home)
    }

    pub fn go(&mut self, server: usize, page: Page) {
        if (server, page) != (self.current, self.page) {
            self.history.truncate(self.at + 1);
            self.history.push((server, page));
            self.at += 1;
        }
        self.visit(server, page);
    }

    fn visit(&mut self, server: usize, page: Page) {
        if server != self.current {
            self.camera = Camera::default();
            self.follow = false;
            self.drops.clear();
        }
        self.current = server;
        self.page = page;
        self.menu = None;
    }

    fn travel(&mut self, forward: bool) {
        let next = if forward {
            self.at + 1
        } else {
            self.at.wrapping_sub(1)
        };
        if let Some(&(server, page)) = self.history.get(next) {
            self.at = next;
            self.visit(server, page);
        }
    }

    pub fn say(&mut self, text: impl Into<SharedString>, kind: LineKind) {
        let t = self.clock;
        let time = format!("{:02}:{:02}:{:02}", t / 3600 % 24, t / 60 % 60, t % 60);
        self.log.push_back(LogLine {
            time: time.into(),
            text: text.into(),
            kind,
        });
        if self.log.len() > 200 {
            self.log.pop_front();
        }
    }

    fn on_map(&mut self, update: Update, cx: &mut Context<Self>) {
        match update {
            Update::World {
                world,
                monuments,
                bases,
                parts,
            } => {
                self.landmarks.insert(
                    world,
                    Landmarks {
                        monuments,
                        bases,
                        parts,
                    },
                );
            }
            Update::Cover(world, image) => {
                self.covers.insert(world, image);
            }
            Update::Failed(error) => self.map_error = Some(error.into()),
            Update::Frame(frame) => {
                if let (true, Some(i)) = (self.follow, self.selected) {
                    self.camera.target = frame.players[i];
                }
                if let Some(old) = self.frame.replace(frame) {
                    self.retired.push(old.image);
                }
            }
        }
        cx.notify();
    }

    fn tick(&mut self, cx: &mut Context<Self>) {
        self.clock += 1;
        if self.clock.is_multiple_of(4) {
            for i in 0..self.servers.len() {
                if self.servers[i].state == State::Restarting {
                    self.servers[i].state = State::Running;
                    let name = self.servers[i].name;
                    self.say(format!("{name} açıldı"), LineKind::Info);
                }
            }
        }
        if self.running() {
            if self.time_running {
                // Bir gerçek saniye, oyunda bir dakika.
                self.hour = (self.hour + 1.0 / 60.0) % 24.0;
            }
            self.cpu += (0.37 - self.cpu) * 0.25 + self.rng.range(-0.05, 0.05);
            self.ram += (0.585 - self.ram) * 0.25 + self.rng.range(-0.006, 0.006);
            if self.clock.is_multiple_of(5) {
                let line = data::CHATTER[self.rng.below(data::CHATTER.len())];
                // Atılmış oyuncu konuşmaz.
                if !self.kicked.iter().any(|i| line.contains(PLAYERS[*i])) {
                    let chat = line.contains(": ");
                    self.say(line, if chat { LineKind::Chat } else { LineKind::Info });
                }
            }
        }
        cx.notify();
    }

    pub fn set_state(&mut self, state: State, cx: &mut Context<Self>) {
        let name = self.server().name;
        let line = match state {
            State::Restarting => format!("{name} açılıyor"),
            State::Stopped => format!("{name} kaydedildi ve durduruldu"),
            State::Running => format!("{name} açıldı"),
        };
        self.servers[self.current].state = state;
        self.say(
            line,
            if state == State::Stopped {
                LineKind::Warn
            } else {
                LineKind::Info
            },
        );
        cx.notify();
    }

    pub fn kick(&mut self, player: usize, cx: &mut Context<Self>) {
        self.run_command(&format!("kick {}", PLAYERS[player]));
        cx.notify();
    }

    pub fn select(&mut self, player: usize) {
        self.selected = Some(player);
        if !self.tracked.contains(&player) {
            self.tracked.push(player);
            if self.tracked.len() > 4 {
                self.tracked.remove(0);
            }
        }
    }

    /// Oyuncuyu seçer ve haritayı ona götürür.
    pub fn focus_player(&mut self, player: usize) {
        self.select(player);
        self.go(self.current, Page::Map);
        if let Some(pos) = self.live_frame().map(|f| f.players[player]) {
            self.camera.target = pos;
            self.camera.distance = self.camera.distance.min(130.0);
        }
    }

    pub fn run_command(&mut self, command: &str) {
        let command = command.trim();
        if command.is_empty() {
            return;
        }
        self.say(format!("> {command}"), LineKind::Command);
        let (name, rest) = command.split_once(' ').unwrap_or((command, ""));
        let known = PLAYERS.iter().position(|p| *p == rest);
        let online = PLAYERS.len() - self.kicked.len();
        let (reply, kind) = match (name, known) {
            ("say", _) if !rest.is_empty() => (format!("SUNUCU: {rest}"), LineKind::Chat),
            ("status", _) => (
                format!("{online} oyuncu, 58 FPS, 61.204 varlık"),
                LineKind::Info,
            ),
            ("save", _) => ("Kayıt tamamlandı, 0,43 sn".into(), LineKind::Info),
            ("kick", Some(i)) if !self.kicked.contains(&i) => {
                self.kicked.push(i);
                self.tracked.retain(|t| *t != i);
                if self.selected == Some(i) {
                    self.selected = None;
                    self.follow = false;
                }
                (format!("{rest} sunucudan atıldı"), LineKind::Warn)
            }
            ("kick", _) => (format!("Oyuncu bulunamadı: {rest}"), LineKind::Warn),
            ("help", _) => ("say, status, save, kick <oyuncu>".into(), LineKind::Info),
            _ => (
                format!("Komut bulunamadı: {name}. help yazabilirsin."),
                LineKind::Warn,
            ),
        };
        self.say(reply, kind);
        self.servers[0].online = (PLAYERS.len() - self.kicked.len()) as u32;
    }

    fn on_field_key(&mut self, field: Field, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        if key.modifiers.control || key.modifiers.platform {
            return;
        }
        let text = match field {
            Field::Command => &mut self.command,
            Field::Search => &mut self.search,
        };
        match key.key.as_str() {
            "enter" if field == Field::Command => {
                let command = std::mem::take(text);
                self.run_command(&command);
            }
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
        let t = self.theme;
        let (text, focus) = match field {
            Field::Command => (&self.command, &self.command_focus),
            Field::Search => (&self.search, &self.search_focus),
        };
        let focused = focus.is_focused(window);
        let handle = focus.clone();
        div()
            .id(hint)
            .track_focus(focus)
            .on_key_down(cx.listener(move |this, event, _, cx| this.on_field_key(field, event, cx)))
            .on_click(cx.listener(move |_, _, window, cx| {
                window.focus(&handle, cx);
                cx.notify();
            }))
            .flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .items_center()
            .cursor_text()
            .text_size(px(13.))
            .when(text.is_empty() && !focused, |d| {
                d.text_color(t.dim()).child(hint)
            })
            .when(!text.is_empty(), |d| {
                d.child(SharedString::from(text.clone()))
            })
            .when(focused, |d| {
                d.child(div().ml(px(1.)).w(px(1.5)).h(px(16.)).bg(t.accent()))
            })
    }

    fn title_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let (back, forward) = (self.at > 0, self.at + 1 < self.history.len());
        let fade = |on: bool| if on { 1.0 } else { 0.35 };
        div()
            .id("title-bar")
            .window_control_area(WindowControlArea::Drag)
            .on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move())
            .flex()
            .flex_none()
            .items_center()
            .gap(px(2.))
            .h(px(46.))
            .px(px(12.))
            .child(
                plain("left", "panel-left", "Sol menü", false, t).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.left_open ^= true;
                        cx.notify();
                    },
                )),
            )
            .child(
                plain("back", "chevron-left", "Geri", false, t)
                    .opacity(fade(back))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.travel(false);
                        cx.notify();
                    })),
            )
            .child(
                plain("forward", "chevron-right", "İleri", false, t)
                    .opacity(fade(forward))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.travel(true);
                        cx.notify();
                    })),
            )
            .child(div().flex_1())
            .child(
                plain("right", "panel-right", "Oyuncu paneli", false, t).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.right_open ^= true;
                        cx.notify();
                    },
                )),
            )
            .when(!cfg!(target_os = "macos"), |d| {
                d.child(div().w(px(1.)).h(px(16.)).mx(px(8.)).bg(t.wash(0.2)))
                    .child(
                        plain("min", "minus", "Küçült", false, t)
                            .window_control_area(WindowControlArea::Min)
                            .on_click(|_, window, _| window.minimize_window()),
                    )
                    .child(
                        plain("max", "square", "Büyüt", false, t)
                            .window_control_area(WindowControlArea::Max)
                            .on_click(|_, window, _| window.zoom_window()),
                    )
                    .child(
                        plain("close", "x", "Kapat", false, t)
                            .window_control_area(WindowControlArea::Close)
                            .on_click(|_, window, _| window.remove_window()),
                    )
            })
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let link = |(page, glyph, label): (Page, &'static str, &'static str),
                    cx: &mut Context<Self>| {
            let on = page == self.page;
            div()
                .id(label)
                .flex()
                .flex_none()
                .items_center()
                .gap(px(11.))
                .h(px(33.))
                .px(px(10.))
                .rounded(px(8.))
                .cursor_pointer()
                .text_size(px(14.))
                .text_color(if on { t.text() } else { t.dim() })
                .when(on, |d| d.bg(t.wash(0.13)).font_weight(FontWeight::MEDIUM))
                .hover(|s| s.bg(t.wash(0.09)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.go(this.current, page);
                    cx.notify();
                }))
                .child(icon(glyph, px(16.)).text_color(if on { t.accent() } else { t.dim() }))
                .child(label)
        };
        let label = |text: &'static str| {
            small(text, t)
                .font_weight(FontWeight::MEDIUM)
                .px(px(10.))
                .pt(px(18.))
                .pb(px(6.))
        };
        let live = LIVE.map(|l| link(l, cx));
        let manage = MANAGE.map(|l| link(l, cx));
        let servers = self.servers.iter().enumerate().map(|(i, server)| {
            let on = i == self.current;
            let state = match server.state {
                State::Running => format!("{}/{} oyuncu", server.online, server.slots),
                State::Restarting => "Açılıyor".into(),
                State::Stopped => "Kapalı".into(),
            };
            div()
                .id(("server", i))
                .flex()
                .flex_none()
                .items_center()
                .gap(px(11.))
                .p(px(7.))
                .rounded(px(10.))
                .cursor_pointer()
                .when(on, |d| d.bg(t.wash(0.17)))
                .when(!on, |d| d.hover(|s| s.bg(t.wash(0.08))))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.go(i, this.page);
                    cx.notify();
                }))
                .child(
                    cover(self.covers.get(&i), px(38.), px(7.), server.theme)
                        .when(server.state == State::Stopped, |d| d.opacity(0.55)),
                )
                .child(
                    div()
                        .min_w_0()
                        .child(strong(server.name).truncate().text_color(if on {
                            t.text()
                        } else {
                            t.dim()
                        }))
                        .child(small(state, t)),
                )
        });
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(212.))
            .px(px(10.))
            .gap(px(1.))
            .children(live)
            .child(label("Yönetim"))
            .children(manage)
            .child(
                div()
                    .flex()
                    .items_end()
                    .justify_between()
                    .child(label("Sunucular"))
                    .child(
                        plain("add", "plus", "Sunucu ekle", false, t)
                            .size(px(26.))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.say("Sunucu kurma sihirbazı bu örnekte yok", LineKind::Warn);
                                this.console_open = true;
                                cx.notify();
                            })),
                    ),
            )
            .children(servers)
    }

    fn player_panel(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let online = self.online();
        let needle = self.search.to_lowercase();
        let title = |text: SharedString| {
            small(text, t)
                .font_weight(FontWeight::MEDIUM)
                .px(px(16.))
                .pt(px(16.))
                .pb(px(8.))
        };
        let chosen = self
            .selected
            .filter(|i| online.contains(i))
            .map(|i| self.chosen(i, cx).into_any_element());
        let shown: Vec<_> = online
            .iter()
            .copied()
            .filter(|i| PLAYERS[*i].to_lowercase().contains(&needle))
            .collect();
        let none = shown.is_empty();
        let search = self.input(Field::Search, "Oyuncu ara", window, cx);
        let rows = shown.into_iter().map(|i| {
            let on = self.selected == Some(i);
            let (grid, _) = self.whereabouts(i);
            div()
                .id(("player", i))
                .flex()
                .flex_none()
                .items_center()
                .gap(px(11.))
                .mx(px(8.))
                .px(px(8.))
                .py(px(6.))
                .rounded(px(9.))
                .cursor_pointer()
                .hover(|s| s.bg(t.wash(0.09)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.focus_player(i);
                    cx.notify();
                }))
                .child(avatar(PLAYERS[i], px(34.), t))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            strong(PLAYERS[i])
                                .truncate()
                                .when(on, |d| d.text_color(t.accent())),
                        )
                        .child(small(TEAMS[i % TEAMS.len()], t).truncate()),
                )
                .child(small(grid, t))
        });
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(264.))
            .min_h_0()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(9.))
                    .h(px(34.))
                    .mx(px(14.))
                    .px(px(11.))
                    .rounded(px(9.))
                    .bg(t.wash(0.08))
                    .child(icon("search", px(14.)).text_color(t.dim()))
                    .child(search),
            )
            .children(chosen)
            .child(title(format!("Oyunda, {}", online.len()).into()))
            .when(none, |d| {
                let text = if online.is_empty() {
                    "Şu an kimse yok."
                } else {
                    "Eşleşen oyuncu yok."
                };
                d.child(small(text, t).px(px(16.)))
            })
            .child(
                div()
                    .id("players")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(rows),
            )
    }

    /// Sağ panelin üstündeki seçili oyuncu.
    fn chosen(&self, i: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let (health, water, food) = vitals(i);
        let (grid, home) = self.whereabouts(i);
        let meter = |label: &'static str, value: f32| {
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(small(label, t).w(px(42.)).flex_none())
                .child(bar(value, t))
                .child(
                    small(format!("{:.0}", value * 100.0), t)
                        .w(px(24.))
                        .flex_none()
                        .text_right(),
                )
        };
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(13.))
            .mx(px(16.))
            .pt(px(18.))
            .pb(px(18.))
            .border_b_1()
            .border_color(t.line())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(avatar(PLAYERS[i], px(48.), t))
                    .child(
                        div()
                            .min_w_0()
                            .child(
                                div()
                                    .text_size(px(17.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .truncate()
                                    .child(PLAYERS[i]),
                            )
                            .child(small(
                                format!("{grid}, {}", if home { "üssünde" } else { "üs dışında" }),
                                t,
                            )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(meter("Can", health))
                    .child(meter("Su", water))
                    .child(meter("Yemek", food)),
            )
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(
                        outlined("p-follow", "locate-fixed", "Takip et", self.follow, t).on_click(
                            cx.listener(move |this, _, _, cx| {
                                let follow = !this.follow;
                                this.focus_player(i);
                                this.follow = follow;
                                cx.notify();
                            }),
                        ),
                    )
                    .child(outlined("p-bag", "package", "Envanter", false, t).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.say(
                                format!("{}: AK-47, 214 mermi, 6 şırınga, 1.200 odun", PLAYERS[i]),
                                LineKind::Info,
                            );
                            this.console_open = true;
                            cx.notify();
                        }),
                    ))
                    .child(outlined("p-mute", "volume-x", "Sustur", false, t).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.say(
                                format!("{} 30 dakika susturuldu", PLAYERS[i]),
                                LineKind::Warn,
                            );
                            this.console_open = true;
                            cx.notify();
                        }),
                    ))
                    .child(
                        outlined("p-kick", "log-out", "Sunucudan at", false, t)
                            .on_click(cx.listener(move |this, _, _, cx| this.kick(i, cx))),
                    ),
            )
    }

    fn drag_time(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let area = self.slider.get();
        let part = f32::from(x - area.origin.x) / f32::from(area.size.width).max(1.0);
        self.hour = part.clamp(0.0, 0.9999) * 24.0;
        cx.notify();
    }

    /// Alt çubuk: sunucu, oyunun saati ve kaynaklar.
    fn bottom_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let server = self.server();
        let on = self.running();
        let state = match server.state {
            State::Running => "Çalışıyor",
            State::Restarting => "Açılıyor",
            State::Stopped => "Kapalı",
        };
        let part = self.hour / 24.0;
        let area = self.slider.clone();
        let slider = div()
            .id("time")
            .relative()
            .flex()
            .flex_1()
            .items_center()
            .h(px(18.))
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &gpui::MouseDownEvent, _, cx| {
                    this.drag_time(e.position.x, cx);
                }),
            )
            .on_mouse_move(cx.listener(|this, e: &gpui::MouseMoveEvent, _, cx| {
                if e.pressed_button == Some(MouseButton::Left) {
                    this.drag_time(e.position.x, cx);
                }
            }))
            .child(
                canvas(move |bounds, _, _| area.set(bounds), |_, _, _, _| ())
                    .absolute()
                    .size_full(),
            )
            .child(
                div()
                    .h(px(4.))
                    .w_full()
                    .rounded_full()
                    .bg(t.wash(0.18))
                    .child(
                        div()
                            .h_full()
                            .w(relative(part))
                            .rounded_full()
                            .bg(t.accent()),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .left(relative(part))
                    .ml(px(-6.))
                    .size(px(12.))
                    .rounded_full()
                    .bg(t.text()),
            );
        let jump = |id, glyph, label, hour: f32, cx: &mut Context<Self>| {
            plain(id, glyph, label, false, t).on_click(cx.listener(move |this, _, _, cx| {
                this.hour = hour;
                cx.notify();
            }))
        };
        let load = |glyph: &'static str, value: String, part: f32| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .child(icon(glyph, px(15.)).text_color(t.dim()))
                .child(
                    div()
                        .w(px(52.))
                        .child(div().text_size(px(12.)).line_height(px(17.)).child(value))
                        .child(bar(if on { part } else { 0.0 }, t)),
                )
        };
        let ram = format!("{:.1} GB", self.ram * 16.0).replace('.', ",");
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(74.))
            .px(px(16.))
            .bg(t.head())
            .border_t_1()
            .border_color(t.line())
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(12.))
                    .child(cover(self.covers.get(&self.current), px(44.), px(8.), t))
                    .child(
                        div()
                            .min_w_0()
                            .child(strong(server.name).truncate())
                            .child(small(format!("{state}, {}", server.address), t).truncate()),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .w(px(420.))
                    .items_center()
                    .when(!on, |d| d.opacity(0.4))
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(jump("night", "moon", "Geceye geç", 22.0, cx))
                            .child(
                                plain(
                                    "run-time",
                                    if self.time_running { "pause" } else { "play" },
                                    if self.time_running {
                                        "Saati durdur"
                                    } else {
                                        "Saati başlat"
                                    },
                                    false,
                                    t,
                                )
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.time_running ^= true;
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(jump("day", "sun", "Sabaha geç", 8.0, cx)),
                    )
                    .child(
                        div()
                            .flex()
                            .w_full()
                            .items_center()
                            .gap(px(12.))
                            .child(small(clock_text(self.hour), t).w(px(34.)).text_right())
                            .child(slider)
                            .child(small("12. gün", t).w(px(42.))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .justify_end()
                    .gap(px(16.))
                    .child(load(
                        "cpu",
                        if on {
                            format!("%{:.0}", self.cpu * 100.0)
                        } else {
                            "0".into()
                        },
                        self.cpu,
                    ))
                    .child(load(
                        "memory-stick",
                        if on { ram } else { "0".into() },
                        self.ram,
                    ))
                    .child(
                        div()
                            .flex()
                            .gap(px(4.))
                            .child(
                                plain(
                                    "console",
                                    "square-terminal",
                                    "Konsolu aç",
                                    self.console_open,
                                    t,
                                )
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.console_open ^= true;
                                        if this.console_open && this.page != Page::Console {
                                            this.go(this.current, Page::Map);
                                        }
                                        cx.notify();
                                    },
                                )),
                            )
                            .when(server.state != State::Stopped, |d| {
                                d.child(
                                    plain("restart", "rotate-cw", "Yeniden başlat", false, t)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.set_state(State::Restarting, cx)
                                        })),
                                )
                                .child(
                                    plain("stop", "square", "Sunucuyu durdur", false, t).on_click(
                                        cx.listener(|this, _, _, cx| {
                                            this.set_state(State::Stopped, cx)
                                        }),
                                    ),
                                )
                            })
                            .when(server.state == State::Stopped, |d| {
                                d.child(
                                    plain("start", "play", "Sunucuyu başlat", true, t).on_click(
                                        cx.listener(|this, _, _, cx| {
                                            this.set_state(State::Restarting, cx)
                                        }),
                                    ),
                                )
                            }),
                    ),
            )
    }

    /// Konsol satırları ve komut alanı.
    pub fn console(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let lines = self.log.iter().rev().enumerate().map(|(i, line)| {
            let color = match line.kind {
                LineKind::Info => t.dim(),
                LineKind::Chat => t.text(),
                LineKind::Warn => gpui::hsla(0.11, 0.8, 0.70, 1.0),
                LineKind::Command => t.accent(),
            };
            div()
                .id(("line", i))
                .flex()
                .flex_none()
                .gap(px(16.))
                .child(
                    div()
                        .flex_none()
                        .text_color(t.dim())
                        .child(line.time.clone()),
                )
                .child(div().min_w_0().text_color(color).child(line.text.clone()))
        });
        div()
            .flex()
            .flex_col()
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
                    .px(px(20.))
                    .py(px(10.))
                    .gap(px(4.))
                    .children(lines),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(10.))
                    .h(px(42.))
                    .px(px(20.))
                    .border_t_1()
                    .border_color(t.line())
                    .child(div().text_color(t.accent()).child(">"))
                    .child(self.input(
                        Field::Command,
                        "Komut yaz, örneğin: say merhaba",
                        window,
                        cx,
                    )),
            )
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Ekranda kalan son karenin dokusu, yenisi gelince ekran kartından silinir.
        for old in self.retired.drain(..) {
            let _ = window.drop_image(old);
        }
        let goal = self.server().theme;
        if self.theme != goal {
            self.theme = self.theme.toward(goal);
            window.request_animation_frame();
        }
        self.send_request(window);
        let t = self.theme;
        let body: AnyElement = match self.page {
            Page::Map => self.map_page(window, cx),
            Page::Console => self.console_page(window, cx),
            Page::Players => self.players_page(cx),
            Page::Plugins => self.plugins_page(cx),
            Page::Settings => self.settings_page(cx),
            Page::Backups => self.backups_page(cx),
        };
        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(t.ground())
            .text_color(t.text())
            .font_family("Geist")
            .line_height(px(20.))
            .child(self.title_bar(cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .when(self.left_open, |d| d.child(self.sidebar(cx)))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .bg(t.card())
                            .rounded_t(px(12.))
                            .border_1()
                            .border_b_0()
                            .border_color(t.line())
                            .overflow_hidden()
                            .child(body),
                    )
                    .when(self.right_open, |d| d.child(self.player_panel(window, cx))),
            )
            .child(self.bottom_bar(cx))
    }
}
