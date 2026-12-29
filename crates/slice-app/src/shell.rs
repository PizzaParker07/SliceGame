//! Uygulamanın durumu ve iskeleti: sol menü, üst çubuk ve seçili sayfa.

use std::{
    cell::Cell,
    collections::VecDeque,
    rc::Rc,
    sync::{Arc, Mutex},
    time::Duration,
};

use futures::StreamExt as _;
use glam::Vec3;
use gpui::{
    AnyElement, Bounds, Context, Div, FocusHandle, FontWeight, IntoElement, KeyDownEvent,
    MouseButton, Pixels, Point, Render, RenderImage, SharedString, Stateful, Window, div,
    prelude::*, px,
};
use slice_map::{Camera, world::Rng};

use crate::{
    data::{self, Plugin, Server, State},
    icons::icon,
    map_thread::{self, Frame, Request, Update},
    theme::{self, a, c},
    widgets::{button, dim, dot, icon_button, panel},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Overview,
    Console,
    Players,
    Plugins,
    Settings,
    Backups,
}

const PAGES: [(Page, &str, &str); 6] = [
    (Page::Overview, "map", "Canlı harita"),
    (Page::Console, "terminal", "Konsol"),
    (Page::Players, "users", "Oyuncular"),
    (Page::Plugins, "plug", "Eklentiler"),
    (Page::Settings, "sliders", "Ayarlar"),
    (Page::Backups, "archive", "Yedek ve wipe"),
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

pub struct Shell {
    pub servers: Vec<Server>,
    pub current: usize,
    pub page: Page,
    pub plugins: Vec<Plugin>,
    pub settings: Settings,

    pub log: VecDeque<LogLine>,
    pub command: String,
    pub command_focus: FocusHandle,
    pub clock: u32,
    pub cpu: VecDeque<f32>,
    pub ram: VecDeque<f32>,
    pub rng: Rng,

    pub request: Arc<Mutex<Request>>,
    pub frame: Option<Frame>,
    pub retired: Vec<Arc<RenderImage>>,
    pub map_error: Option<SharedString>,
    pub monuments: Vec<(&'static str, Vec3)>,
    pub parts: usize,
    pub map_bounds: Rc<Cell<Bounds<Pixels>>>,
    pub camera: Camera,
    pub drag: Option<Drag>,
    pub show_players: bool,
    pub show_bases: bool,
    pub show_monuments: bool,
    pub night: bool,
    pub selected: Option<usize>,
    pub follow: bool,
    /// Sağ tık menüsü: haritadaki yer ve dünyadaki karşılığı.
    pub menu: Option<(Point<Pixels>, Vec3)>,
    /// Sağ tıkla bırakılanlar (airdrop gibi).
    pub drops: Vec<(&'static str, Vec3)>,
    pub kicked: Vec<usize>,
}

impl Shell {
    pub fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        let camera = Camera::default();
        let request = Arc::new(Mutex::new(Request {
            camera,
            size: (0, 0),
            night: false,
            show_bases: true,
            show_players: true,
            selected: None,
            visible: true,
        }));
        // Performans denemesi: SLICE_EXTRA=100000 haritaya o kadar yapı parçası ekler.
        let extra = std::env::var("SLICE_EXTRA")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        let mut updates = map_thread::spawn(data::PLAYERS.to_vec(), extra, request.clone());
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

        let mut rng = Rng::new(7);
        let mut walk = |base: f32, wobble: f32| {
            (0..60)
                .map(|_| base + rng.range(-wobble, wobble))
                .collect::<VecDeque<_>>()
        };
        let (cpu, ram) = (walk(0.36, 0.07), walk(0.58, 0.012));
        let mut shell = Self {
            servers: data::servers(),
            current: 0,
            page: Page::Overview,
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
            command: String::new(),
            command_focus: cx.focus_handle(),
            clock: 18 * 3600 + 42 * 60 + 7,
            cpu,
            ram,
            rng,
            request,
            frame: None,
            retired: Vec::new(),
            map_error: None,
            monuments: Vec::new(),
            parts: 0,
            map_bounds: Rc::default(),
            camera,
            drag: None,
            show_players: true,
            show_bases: true,
            show_monuments: true,
            night: false,
            selected: None,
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
            Update::Ready { monuments, parts } => {
                self.monuments = monuments;
                self.parts = parts;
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
        if self.servers.iter().any(|s| s.state == State::Restarting) && self.clock.is_multiple_of(4)
        {
            for i in 0..self.servers.len() {
                if self.servers[i].state == State::Restarting {
                    self.servers[i].state = State::Running;
                    let name = self.servers[i].name;
                    self.say(format!("{name} açıldı"), LineKind::Info);
                }
            }
        }
        if self.running() {
            let next = |history: &mut VecDeque<f32>, rng: &mut Rng, base: f32, wobble: f32| {
                let last = *history.back().unwrap_or(&base);
                history.push_back(last + (base - last) * 0.25 + rng.range(-wobble, wobble));
                history.pop_front();
            };
            next(&mut self.cpu, &mut self.rng, 0.37, 0.07);
            next(&mut self.ram, &mut self.rng, 0.585, 0.006);
            if self.clock.is_multiple_of(5) {
                let line = data::CHATTER[self.rng.below(data::CHATTER.len())];
                // Atılmış oyuncu konuşmaz.
                let gone = self.kicked.iter().any(|i| line.contains(data::PLAYERS[*i]));
                if !gone {
                    let kind = if line.contains(": ") {
                        LineKind::Chat
                    } else {
                        LineKind::Info
                    };
                    self.say(line, kind);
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
        self.run_command(&format!("kick {}", data::PLAYERS[player]));
        if self.selected == Some(player) {
            self.selected = None;
            self.follow = false;
        }
        cx.notify();
    }

    pub fn is_online(&self, player: usize) -> bool {
        !self.kicked.contains(&player)
    }

    pub fn run_command(&mut self, command: &str) {
        let command = command.trim();
        if command.is_empty() {
            return;
        }
        self.say(format!("> {command}"), LineKind::Command);
        let (name, rest) = command.split_once(' ').unwrap_or((command, ""));
        let known = data::PLAYERS.iter().position(|p| *p == rest);
        let online = data::PLAYERS.len() - self.kicked.len();
        let (reply, kind) = match (name, known) {
            ("say", _) if !rest.is_empty() => (format!("SUNUCU: {rest}"), LineKind::Chat),
            ("status", _) => (
                format!("{online} oyuncu, 58 FPS, 61.204 varlık"),
                LineKind::Info,
            ),
            ("save", _) => ("Kayıt tamamlandı, 0,43 sn".into(), LineKind::Info),
            ("kick", Some(i)) if self.is_online(i) => {
                self.kicked.push(i);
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
        self.servers[0].online = (data::PLAYERS.len() - self.kicked.len()) as u32;
    }

    pub fn on_command_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        match key.key.as_str() {
            "enter" => {
                let command = std::mem::take(&mut self.command);
                self.run_command(&command);
            }
            "backspace" => {
                self.command.pop();
            }
            "escape" => self.command.clear(),
            _ if key.modifiers.control || key.modifiers.platform => return,
            _ => match &key.key_char {
                Some(text) => self.command.push_str(text),
                None => return,
            },
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let servers = self.servers.iter().enumerate().map(|(i, server)| {
            let on = i == self.current;
            let color = match server.state {
                State::Running => theme::GOOD,
                State::Restarting => theme::WARN,
                State::Stopped => 0x6B6D71,
            };
            let detail = match server.state {
                State::Running => format!("{}, {}/{}", server.game, server.online, server.slots),
                State::Restarting => format!("{}, açılıyor", server.game),
                State::Stopped => format!("{}, kapalı", server.game),
            };
            div()
                .id(("server", i))
                .flex()
                .items_center()
                .gap(px(11.))
                .px(px(11.))
                .py(px(9.))
                .rounded(px(10.))
                .cursor_pointer()
                .when(on, |d| d.bg(c(theme::RAISED)))
                .hover(|s| s.bg(c(theme::RAISED)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.current = i;
                    this.menu = None;
                    cx.notify();
                }))
                .child(dot(color))
                .child(
                    div()
                        .min_w_0()
                        .child(
                            div()
                                .text_size(px(14.))
                                .font_weight(FontWeight::MEDIUM)
                                .child(server.name),
                        )
                        .child(dim(detail)),
                )
        });
        let pages = PAGES.iter().map(|&(page, glyph, label)| {
            let on = page == self.page;
            let color = c(if on { theme::TEXT } else { theme::DIM });
            div()
                .id(label)
                .flex()
                .items_center()
                .gap(px(11.))
                .h(px(38.))
                .px(px(11.))
                .rounded(px(10.))
                .cursor_pointer()
                .text_size(px(14.))
                .text_color(color)
                .when(on, |d| {
                    d.bg(c(theme::RAISED)).font_weight(FontWeight::MEDIUM)
                })
                .hover(|s| s.bg(c(theme::RAISED)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.page = page;
                    this.menu = None;
                    cx.notify();
                }))
                .child(icon(glyph, px(18.)).text_color(c(if on {
                    theme::ACCENT
                } else {
                    theme::DIM
                })))
                .child(label)
        });
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(226.))
            .h_full()
            .p(px(14.))
            .gap(px(4.))
            .bg(c(theme::PANEL))
            .border_r_1()
            .border_color(c(theme::LINE))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(8.))
                    .pt(px(4.))
                    .pb(px(16.))
                    .child(logo())
                    .child(
                        div()
                            .text_size(px(18.))
                            .font_weight(FontWeight::BOLD)
                            .child("SliceGame"),
                    ),
            )
            .children(servers)
            .child(
                div()
                    .id("add-server")
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    .px(px(8.))
                    .h(px(36.))
                    .rounded(px(10.))
                    .cursor_pointer()
                    .text_size(px(14.))
                    .text_color(c(theme::DIM))
                    .hover(|s| s.bg(c(theme::RAISED)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.say("Sunucu kurma sihirbazı bu örnekte yok", LineKind::Warn);
                        cx.notify();
                    }))
                    .child(icon("plus", px(15.)).text_color(c(theme::DIM)))
                    .child("Sunucu ekle"),
            )
            .child(div().h(px(1.)).my(px(12.)).mx(px(8.)).bg(c(theme::LINE)))
            .children(pages)
            .child(div().flex_1())
            .child(
                div()
                    .px(px(10.))
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .child("Bu bilgisayar"),
                    )
                    .child(dim("Ryzen 7, 32 GB RAM"))
                    .child(dim("Örnek veriler gösteriliyor")),
            )
    }

    fn header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let server = self.server();
        let (label, color) = match server.state {
            State::Running => ("Çalışıyor", theme::GOOD),
            State::Restarting => ("Açılıyor", theme::WARN),
            State::Stopped => ("Kapalı", 0x8A8C90),
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(14.))
            .child(
                div()
                    .text_size(px(25.))
                    .font_weight(FontWeight::BOLD)
                    .whitespace_nowrap()
                    .child(server.name),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(7.))
                    .h(px(28.))
                    .px(px(11.))
                    .rounded_full()
                    .bg(a(color, 0.14))
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(c(color))
                    .child(dot(color))
                    .child(label),
            )
            .child(dim(server.address).whitespace_nowrap())
            .child(dim(format!("Wipe: {}", server.wipe)).whitespace_nowrap())
            .child(div().flex_1())
            .when(server.state != State::Stopped, |d| {
                d.child(
                    button("restart", "restart", "Yeniden başlat", false).on_click(
                        cx.listener(|this, _, _, cx| this.set_state(State::Restarting, cx)),
                    ),
                )
                .child(
                    button("stop", "stop", "Durdur", false)
                        .on_click(cx.listener(|this, _, _, cx| this.set_state(State::Stopped, cx))),
                )
            })
            .when(server.state == State::Stopped, |d| {
                d.child(
                    button("start", "play", "Başlat", true).on_click(
                        cx.listener(|this, _, _, cx| this.set_state(State::Restarting, cx)),
                    ),
                )
            })
    }

    /// Konsol paneli; hem genel bakışta hem kendi sayfasında kullanılır.
    pub fn console(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let focused = self.command_focus.is_focused(window);
        let lines = self.log.iter().rev().enumerate().map(|(i, line)| {
            let color = match line.kind {
                LineKind::Info => theme::DIM,
                LineKind::Chat => theme::TEXT,
                LineKind::Warn => theme::WARN,
                LineKind::Command => 0xFF8A6E,
            };
            div()
                .id(("line", i))
                .flex()
                .flex_none()
                .gap(px(14.))
                .child(
                    div()
                        .flex_none()
                        .text_color(c(0x85878B))
                        .child(line.time.clone()),
                )
                .child(
                    div()
                        .min_w_0()
                        .text_color(c(color))
                        .child(line.text.clone()),
                )
        });
        panel()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(
                // Son satır hep altta dursun diye ters sıra.
                div()
                    .flex()
                    .flex_col_reverse()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .px(px(16.))
                    .pt(px(12.))
                    .pb(px(8.))
                    .gap(px(5.))
                    .font_family("Geist Mono")
                    .text_size(px(13.))
                    .children(lines),
            )
            .child(
                div()
                    .id("command")
                    .track_focus(&self.command_focus)
                    .on_key_down(cx.listener(|this, event, _, cx| this.on_command_key(event, cx)))
                    .on_click(cx.listener(|this, _, window, cx| {
                        window.focus(&this.command_focus, cx);
                        cx.notify();
                    }))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(10.))
                    .h(px(42.))
                    .px(px(16.))
                    .border_t_1()
                    .border_color(c(if focused { theme::ACCENT } else { theme::LINE }))
                    .cursor_text()
                    .font_family("Geist Mono")
                    .text_size(px(13.))
                    .child(div().text_color(c(theme::ACCENT)).child(">"))
                    .map(|d| {
                        if self.command.is_empty() && !focused {
                            return d.child(
                                div()
                                    .text_color(c(theme::DIM))
                                    .child("Komut yaz, örneğin: say merhaba"),
                            );
                        }
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .child(SharedString::from(self.command.clone()))
                                .when(focused, |d| {
                                    d.child(
                                        div().ml(px(1.)).w(px(2.)).h(px(17.)).bg(c(theme::ACCENT)),
                                    )
                                }),
                        )
                    }),
            )
    }

    fn overview(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .gap(px(14.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(14.))
                    .child(self.map_view(window, cx))
                    .child(self.console(window, cx).h(px(204.)).flex_none()),
            )
            .child(self.side_column(cx))
            .into_any_element()
    }
}

fn logo() -> impl IntoElement {
    // Üç dilim: üst üste duran, kaydırılmış katmanlar.
    let slice = |x: f32, color: u32| {
        div()
            .h(px(6.))
            .w(px(19.))
            .ml(px(x))
            .rounded(px(2.))
            .bg(c(color))
    };
    div()
        .flex()
        .flex_col()
        .gap(px(2.))
        .w(px(27.))
        .child(slice(7., theme::ACCENT))
        .child(slice(3.5, 0xF2F0EB))
        .child(slice(0., theme::ACCENT))
}

pub fn tool(id: &'static str, glyph: &'static str, on: bool) -> Stateful<Div> {
    icon_button(id, glyph, on)
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Ekranda kalan son karenin dokusu, yenisi gelince ekran kartından silinir.
        for old in self.retired.drain(..) {
            let _ = window.drop_image(old);
        }
        self.send_request(window);
        let body = match self.page {
            Page::Overview => self.overview(window, cx),
            Page::Console => self
                .console(window, cx)
                .flex_1()
                .min_h_0()
                .into_any_element(),
            Page::Players => self.players_page(cx),
            Page::Plugins => self.plugins_page(cx),
            Page::Settings => self.settings_page(cx),
            Page::Backups => self.backups_page(cx),
        };
        div()
            .flex()
            .size_full()
            .bg(c(theme::GROUND))
            .text_color(c(theme::TEXT))
            .font_family("Geist")
            .line_height(px(20.))
            .child(self.sidebar(cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .p(px(18.))
                    .gap(px(16.))
                    .child(self.header(cx))
                    .child(body),
            )
    }
}
