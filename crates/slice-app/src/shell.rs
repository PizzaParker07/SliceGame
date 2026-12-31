//! Uygulamanın durumu ve bütün ekranların ortak çerçevesi: başlık, dock, pencere düğmeleri.

use std::{
    cell::Cell,
    collections::VecDeque,
    ops::Range,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::{
    AnimationExt, AnyElement, Bounds, Context, Corners, Div, ElementInputHandler, FocusHandle,
    FontWeight, IntoElement, KeyDownEvent, MouseButton, MouseMoveEvent, MouseUpEvent, Pixels,
    Point, Render, SharedString, SpringAnimation, Stateful, Window, WindowControlArea, bounds,
    canvas, div, fill, linear_color_stop, linear_gradient, point, prelude::*, px, rgba, size,
};
use image::{RgbaImage, imageops};
use slice_proto::{Ask, Role, Software, State};

use crate::{
    art::{Art, Picture, frosted, hash, picture},
    data::{self, Person, Plugin},
    filepage::Next,
    game::Tab,
    icons::icon,
    island::{Islands, Scene},
    keys::Paste,
    link,
    live::{Live, MEMORY, NO_STEAM, RUST_SIZE, RUST_SLOTS, Status},
    map::{Room, SAMPLE, Spot, View, Walker, is_dry},
    motion::{self, LIVELY},
    options, people,
    power::Power,
    setup::state_word,
    sound::Taps,
    sound::{self, Sound},
    tiles::{self, SEA, VOID},
    typing::one_line,
    ui::{AMBER, LIME, RED, bold, c, soft, tip, white},
    wipe,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Map,
    Players,
    Chat,
    Damage,
    Console,
    Plugins,
    Worlds,
    Backups,
    Settings,
}

/// Rust sunucusunda da olan sayfalar.
pub fn for_rust(page: Page) -> bool {
    page != Page::Worlds
}

const DOCK: [(Page, &str, u32, &str); 9] = [
    (Page::Map, "map-trifold", 0x4FAE4A, "Harita"),
    (Page::Players, "users", 0x3F7DF0, "Oyuncular"),
    (Page::Chat, "chat-circle-dots", 0xFFC83D, "Sohbet"),
    (Page::Damage, "shield-warning", 0xF2553D, "Zararlar"),
    (Page::Console, "terminal-window", 0x17191C, "Konsol"),
    (Page::Plugins, "puzzle-piece", 0x8A5CF0, "Eklentiler"),
    (Page::Worlds, "globe-hemisphere-west", 0x18A3A3, "Dünyalar"),
    (Page::Backups, "archive", 0xF08A2C, "Yedekler"),
    (Page::Settings, "gear-six", 0x8B9096, "Ayarlar"),
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    Info,
    Chat,
    Warn,
    Command,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Command,
    Say,
    Search,
    /// Yeni sunucunun adı.
    Name,
    /// Silmeden önce yazılan ad.
    Erase,
    /// Modrinth araması.
    Plugin,
    /// İzin listesine eklenecek ad.
    Guest,
    /// Yeni dünyanın tohumu.
    Seed,
    /// Rust eklentisinin ayarındaki yeni değer.
    Value,
    /// Rust sunucusunun listede görünen yazıları.
    About,
    Website,
    Banner,
    /// Yetki verilecek SteamID.
    Staff,
    /// Verilecek eşyanın araması.
    Item,
    /// Dosyalar'daki arama, yeni ad ve dosyada bul.
    FileSearch,
    FileName,
    Find,
    /// Sıfırlama planının yazıları.
    WipeName,
    WipeAbout,
    WipeSaid,
    /// Listeye eklenecek harita ve ek dosya.
    WipeMap,
    WipeFile,
    Logo,
    /// Rust'ta yeni haritanın adresi ve tohumu.
    MapUrl,
    MapSeed,
    PlusPort,
    /// Ek başlangıç parametreleri.
    Extra,
}

/// Fareyle sürüklenen şey.
#[derive(Clone, Copy, PartialEq)]
pub enum Grab {
    Map {
        last: Point<Pixels>,
        moved: f32,
    },
    /// Ayarlardaki dikey sürgüler.
    Rule(usize),
    /// Kişi sayısı ve bellek, yatay.
    Draft(usize),
    /// Oyun ayarlarındaki dikey sürgüler.
    Game(usize),
    /// Oyuncunun canı, suyu, açlığı.
    Vital(usize),
    Split,
    Time,
}

/// Bir boyutun (Dünya, Nether, End) resimleri.
#[derive(Clone)]
pub struct Ground {
    pub source: Arc<RgbaImage>,
    pub full: Picture,
    pub frost: Picture,
}

/// Kurulum sahnesinin gidişatı.
struct Stage {
    software: Software,
    before: Software,
    turn: f32,
    built: f32,
    working: bool,
    last: Option<Instant>,
    notch: (usize, i32),
}

impl Default for Stage {
    fn default() -> Self {
        Self {
            software: Software::Paper,
            before: Software::Paper,
            turn: 1.0,
            built: 0.0,
            working: false,
            last: None,
            notch: (0, -1),
        }
    }
}

pub struct Shell {
    /// Gerçek sunucuya bağlıyken dolu; örnek gezilirken boş.
    pub live: Option<Live>,
    pub picker: bool,
    /// Her ekran değişiminde artar; giriş hareketleri baştan oynar.
    pub visit: usize,
    /// Haritanın kalan yakınlaşması ve ekrandaki yeri; her karede biraz erir.
    rush: (f32, Spot, Option<Instant>),
    seen: Page,
    islands: Rc<Islands>,
    stage: Stage,
    pub erasing: bool,
    /// Rust güncellemesi onay bekliyor.
    pub refreshing: bool,
    pub wipe_draft: wipe::Draft,
    pub section: options::Section,
    pub map_draft: options::MapDraft,
    /// Ek parametreler kaydedilemediyse nedeni.
    pub extra_wrong: Option<SharedString>,
    /// Logo ve kapak resmi.
    pub previews: [options::Preview; 2],
    /// Verilecek yetki.
    pub staff_role: Role,
    /// Getirilen her dosyanın ve bakışın numarası.
    pub turn_file: u64,
    pub notice: Option<(SharedString, u32)>,
    /// 3B görünümün tuş odağı.
    pub wings: FocusHandle,
    /// Geçen tur sayısı (saniyede 30) ve 3B yardım yazısının çıktığı tur.
    pub turn: u32,
    pub told: u32,
    pub page: Page,
    pub dim: usize,
    pub grounds: [Option<Ground>; 3],
    pub views: [View; 3],
    /// Pencerenin boyutu; harita bütün pencereyi kaplar.
    pub area: Spot,
    pub art: Art,
    pub people: Vec<Person>,
    pub walkers: Vec<Walker>,
    pub speech: Vec<Option<(SharedString, u32)>>,
    pub selected: Option<usize>,
    /// Haritada onay bekleyen kapatma ya da yeniden başlatma.
    pub power: Option<Power>,
    /// Haritada açık geçmiş penceresi.
    pub pulse: Option<crate::pulse::Pulse>,
    pub tab: people::Tab,
    pub desk: Option<people::Desk>,
    /// Envanterde eldeki eşya.
    pub carry: Option<crate::bag::Carry>,
    /// Listeden seçilecek eşyanın gideceği boş yuva.
    pub aim: Option<i32>,
    /// Sürüklenen durum çubuğu ve yeri.
    pub vital: Option<(usize, f32)>,
    /// Listeden bir seferde alınan.
    pub handful: u32,
    /// Oyuncuların önden görünüşü.
    pub bodies: std::collections::HashMap<gpui::SharedString, crate::art::Picture>,
    pub follow: bool,
    pub gone: Vec<usize>,

    pub grab: Option<Grab>,
    pub tracks: [Rc<Cell<Bounds<Pixels>>>; 9],
    pub rules: [f32; 4],
    pub toggles: [bool; 6],
    pub difficulty: usize,
    pub split: f32,
    pub time: f32,
    pub playing: bool,
    pub restored: bool,

    pub plugins: Vec<Plugin>,
    pub plugin: usize,
    pub backup: usize,
    pub chat: VecDeque<(Option<usize>, SharedString)>,
    pub unread: usize,
    pub log: VecDeque<(SharedString, SharedString, LineKind)>,
    pub texts: [String; 27],
    focus: [FocusHandle; 27],
    pub files: crate::filepage::Files,
    /// Odaktaki alanda henüz bitmemiş harfin bayt aralığı (bkz. `typing`).
    pub marked: Option<Range<usize>>,
    pub clock: u32,
    pub searching: bool,
}

/// Resmi bir nokta büyütür. Karo kendi yerinden kırpılınca kenarı hep kendi içinden okunur;
/// yoksa ekran kartı kenarda yanındaki resimden okuyup ince çizgi bırakır.
fn inner(at: Bounds<Pixels>, image: &Picture) -> Bounds<Pixels> {
    let all = image.size(0);
    let dot = size(
        at.size.width / all.width.0.max(3) as f32,
        at.size.height / all.height.0.max(3) as f32,
    );
    bounds(
        point(at.origin.x - dot.width, at.origin.y - dot.height),
        size(
            at.size.width + dot.width * 2.,
            at.size.height + dot.height * 2.,
        ),
    )
}

impl Shell {
    pub fn new(sample: bool, cx: &mut Context<Self>) -> Self {
        // Haritaların çözülmesi zaman alır; pencere beklemeden açılsın.
        for dim in 0..3 {
            let work = cx.background_executor().spawn(async move {
                let bytes: &[u8] = match dim {
                    0 => include_bytes!("../assets/maps/dunya.png"),
                    1 => include_bytes!("../assets/maps/nether.png"),
                    _ => include_bytes!("../assets/maps/end.png"),
                };
                let source = image::load_from_memory(bytes)
                    .expect("gömülü harita geçerli")
                    .into_rgba8();
                let (w, h) = source.dimensions();
                // İki kat büyütme, yakınlaşınca blok kenarlarını keskin tutar.
                let full = imageops::resize(&source, w * 2, h * 2, imageops::FilterType::Nearest);
                Ground {
                    frost: frosted(&source),
                    full: picture(full),
                    source: Arc::new(source),
                }
            });
            cx.spawn(async move |this, cx| {
                let ground = work.await;
                let _ = this.update(cx, |this, cx| {
                    this.grounds[dim] = Some(ground);
                    this.warm_up(dim);
                    cx.notify();
                });
            })
            .detach();
        }
        cx.spawn(async move |this, cx| {
            let mut frame = 0u32;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(33))
                    .await;
                frame += 1;
                if this.update(cx, |this, cx| this.tick(frame, cx)).is_err() {
                    return;
                }
            }
        })
        .detach();

        sound::set_quiet(link::quiet());
        let mut shell = Self {
            live: None,
            picker: false,
            visit: 0,
            rush: (0.0, (0.0, 0.0), None),
            seen: Page::Map,
            islands: Islands::new(),
            stage: Stage::default(),
            erasing: false,
            refreshing: false,
            wipe_draft: Default::default(),
            section: Default::default(),
            map_draft: Default::default(),
            extra_wrong: None,
            previews: Default::default(),
            staff_role: Role::Owner,
            turn_file: 0,
            notice: None,
            wings: cx.focus_handle(),
            turn: 0,
            told: 0,
            page: Page::Map,
            dim: 0,
            grounds: [None, None, None],
            views: sample_views(),
            area: (1440.0, 900.0),
            art: Art::new(0),
            walkers: Vec::new(),
            speech: Vec::new(),
            people: Vec::new(),
            selected: None,
            follow: false,
            gone: Vec::new(),
            power: None,
            pulse: None,
            tab: Default::default(),
            desk: None,
            carry: None,
            aim: None,
            vital: None,
            handful: 1,
            bodies: Default::default(),
            grab: None,
            tracks: Default::default(),
            rules: [0.40, 0.38, 0.30, 0.30],
            toggles: [true, false, true, false, true, false],
            difficulty: 3,
            split: 0.5,
            time: 0.58,
            playing: false,
            restored: false,
            plugins: data::plugins(),
            plugin: 3,
            backup: 3,
            chat: VecDeque::new(),
            unread: 0,
            log: VecDeque::new(),
            texts: Default::default(),
            files: Default::default(),
            focus: std::array::from_fn(|_| cx.focus_handle()),
            marked: None,
            clock: 18 * 3600 + 38 * 60,
            searching: false,
        };
        if sample {
            shell.go_sample();
        } else {
            shell.go_live();
        }
        shell
    }

    /// Sunucu olmadan gezilebilen örnek.
    pub fn go_sample(&mut self) {
        self.live = None;
        self.picker = false;
        self.people = data::people();
        self.walkers = self.people.iter().map(|p| Walker::new(p.home)).collect();
        self.speech = self.people.iter().map(|_| None).collect();
        self.art = Art::new(self.people.len());
        self.views = sample_views();
        self.gone.clear();
        self.log.clear();
        self.chat.clear();
        self.dim = 0;
        self.page = Page::Map;
        self.selected = Some(3);
        self.clock = 18 * 3600 + 38 * 60;
        self.say("Paper hazır, 25565 portu dinleniyor", LineKind::Info);
        for (who, line) in &data::CHAT[..6] {
            self.clock += 41;
            self.speak(Some(*who), *line);
        }
        self.unread = 3;
        (0..3).for_each(|dim| self.warm_up(dim));
    }

    /// Kısa süre görünen bilgi.
    pub fn tell(&mut self, text: impl Into<SharedString>) {
        self.notice = Some((text.into(), self.clock + 7));
    }

    /// İzler açılışta boş görünmesin diye oyuncular biraz önceden yürür.
    fn warm_up(&mut self, dim: usize) {
        let Some(ground) = self.grounds[dim].clone() else {
            return;
        };
        for (i, walker) in self
            .walkers
            .iter_mut()
            .enumerate()
            .filter(|(i, _)| self.people[*i].dim == dim)
        {
            for _ in 0..700 {
                walker.step(i, 0.06, |at| is_dry(&ground.source, at));
            }
        }
    }

    fn tick(&mut self, frame: u32, cx: &mut Context<Self>) {
        self.turn = frame;
        if self.live.is_some() {
            self.live_tick(frame, cx);
            self.files_tick(frame, cx);
        } else {
            self.sample_tick(frame);
        }
        self.keep_up();
        if frame.is_multiple_of(30) {
            self.clock += 1;
            let now = self.clock;
            self.speech
                .iter_mut()
                .filter(|s| s.as_ref().is_some_and(|(_, end)| *end < now))
                .for_each(|s| *s = None);
            self.notice.take_if(|(_, end)| *end < now);
        }
        // Gerçek sunucuda ekranda kıpırdayan yoksa boşuna çizilmez.
        let moving = match self.live {
            Some(_) => self.astir() || self.deep().is_some_and(|d| d.has_news()),
            None => matches!(self.page, Page::Map | Page::Damage),
        };
        if moving || frame.is_multiple_of(30) {
            cx.notify();
        }
    }

    /// "Takip et": harita seçili oyuncuyla gider.
    pub fn keep_up(&mut self) {
        if let (true, Some(i)) = (self.follow, self.selected)
            && self.people[i].placed
        {
            self.dim = self.people[i].dim;
            self.views[self.dim].center = self.walkers[i].at;
        }
    }

    fn sample_tick(&mut self, frame: u32) {
        for (i, walker) in self.walkers.iter_mut().enumerate() {
            if let Some(ground) = &self.grounds[self.people[i].dim] {
                walker.step(i, 0.033, |at| is_dry(&ground.source, at));
            }
        }
        if self.playing {
            self.time += 0.0016;
            if self.time >= 1.0 {
                self.time = 1.0;
                self.playing = false;
            }
        }
        if frame.is_multiple_of(30) {
            let now = self.clock;
            if now.is_multiple_of(5) {
                let pick = (hash(now as i32, 1, 9) * data::CHAT.len() as f32) as usize;
                let (who, line) = data::CHAT[pick.min(data::CHAT.len() - 1)];
                if !self.gone.contains(&who) {
                    self.speak(Some(who), line);
                }
            } else if now.is_multiple_of(13) {
                self.say(
                    data::EVENTS[(now / 13) as usize % data::EVENTS.len()],
                    LineKind::Info,
                );
            }
        }
    }

    pub fn accent(&self) -> gpui::Hsla {
        c(if self.dim == 1 { AMBER } else { LIME })
    }
    pub fn view(&self) -> View {
        self.views[self.dim]
    }
    pub fn online(&self) -> impl Iterator<Item = usize> + '_ {
        (0..self.people.len()).filter(|i| !self.gone.contains(i))
    }
    /// En uzun süredir oynayan; eşitse listede önce gelen.
    pub fn longest(&self) -> Option<usize> {
        self.online()
            .min_by_key(|i| std::cmp::Reverse(self.people[*i].minutes))
    }
    pub fn here(&self) -> Vec<usize> {
        self.online()
            .filter(|i| self.people[*i].placed && self.people[*i].dim == self.dim)
            .collect()
    }

    pub fn say(&mut self, line: impl Into<SharedString>, kind: LineKind) {
        let t = self.clock;
        let time = format!("{:02}.{:02}", t / 3600 % 24, t / 60 % 60);
        self.log.push_back((time.into(), line.into(), kind));
        if self.log.len() > 120 {
            self.log.pop_front();
        }
    }
    pub fn speak(&mut self, who: Option<usize>, line: impl Into<SharedString>) {
        let line = line.into();
        self.say(
            format!(
                "{} {line}",
                who.map_or("Sunucu", |i| self.people[i].name.as_ref())
            ),
            LineKind::Chat,
        );
        if let Some(i) = who {
            self.speech[i] = Some((line.clone(), self.clock + 9));
        }
        self.chat.push_back((who, line));
        if self.chat.len() > 60 {
            self.chat.pop_front();
        }
        if self.page != Page::Chat {
            self.unread = (self.unread + 1).min(99);
        }
    }
    pub fn show(&mut self, player: usize) {
        self.page = Page::Map;
        self.selected = Some(player);
        if !self.people[player].placed {
            return;
        }
        self.dim = self.people[player].dim;
        self.views[self.dim].center = self.walkers[player].at;
    }
    /// Oyuncuyu atar. Gerçek sunucuda listeden çıkması servisten gelir.
    pub fn kick(&mut self, player: usize) {
        let steam = self.people[player].steam.clone();
        if let Some(player) = steam.filter(|_| self.on_rust()) {
            self.order(|server| Ask::Kick {
                server,
                player,
                reason: None,
            });
        } else if self.live.is_some() {
            self.run(&format!("kick {}", self.people[player].name));
        } else {
            self.remove(player, "sunucudan atıldı");
        }
    }

    pub fn remove(&mut self, player: usize, how: &str) {
        self.gone.push(player);
        if self.selected == Some(player) {
            self.selected = None;
            self.follow = false;
        }
        self.say(
            format!("{} {how}", self.people[player].name),
            LineKind::Warn,
        );
    }

    pub fn run(&mut self, command: &str) {
        let command = command.trim().trim_start_matches('/');
        if command.is_empty() {
            return;
        }
        if let Some(live) = &mut self.live {
            let line = command.to_owned();
            live.send(|server| Ask::Console { server, line });
            return;
        }
        self.say(command.to_string(), LineKind::Command);
        let (name, rest) = command.split_once(' ').unwrap_or((command, ""));
        let known = self.online().find(|i| self.people[*i].name == rest);
        match (name, known) {
            ("say", _) if !rest.is_empty() => self.speak(None, rest.to_string()),
            ("list", _) => {
                let names: Vec<_> = self
                    .online()
                    .map(|i| self.people[i].name.as_ref())
                    .collect();
                self.say(
                    format!("{} kişi: {}", names.len(), names.join(", ")),
                    LineKind::Info,
                );
            }
            ("save-all", _) => self.say("Dünya kaydedildi", LineKind::Info),
            ("time", _) => self.say("Saat değişti", LineKind::Info),
            ("kick", Some(i)) => self.remove(i, "sunucudan atıldı"),
            ("kick", None) => self.say(format!("Oyuncu bulunamadı: {rest}"), LineKind::Warn),
            _ => self.say(
                format!("Komut bulunamadı: {name}. say, list, save-all, time, kick"),
                LineKind::Warn,
            ),
        }
    }

    pub fn take_text(&mut self, field: Field) -> String {
        std::mem::take(&mut self.texts[field as usize])
    }
    pub fn text(&self, field: Field) -> &str {
        &self.texts[field as usize]
    }
    pub fn focus_field(&self, field: Field, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus[field as usize], cx);
    }
    /// Yazılan alanın sırası.
    pub fn focused(&self, window: &Window) -> Option<usize> {
        self.focus.iter().position(|f| f.is_focused(window))
    }
    fn on_key(&mut self, field: Field, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        if key.modifiers.control || key.modifiers.platform {
            return;
        }
        // macOS'ta harfler `typing` üzerinden gelir; tuşu tüketirsek oraya ulaşmaz.
        let named = matches!(key.key.as_str(), "enter" | "backspace" | "escape");
        if cfg!(target_os = "macos") && !named {
            return;
        }
        self.marked = None;
        let text = &mut self.texts[field as usize];
        match key.key.as_str() {
            "enter" => {
                // Aramada metin kalır; sonuçlar yazdıkça gelir.
                if field == Field::Plugin {
                    self.web_go(cx);
                    return;
                }
                let text = std::mem::take(text);
                match field {
                    Field::Command => self.run(&text),
                    Field::Say if text.trim().is_empty() => {}
                    Field::Say if self.live.is_some() => self.run(&format!("say {text}")),
                    Field::Say => self.speak(None, text),
                    Field::Name | Field::Seed => {
                        self.texts[field as usize] = text;
                        // Tohum kutusu sıfırlama kartında da var; Enter orada sunucu kurmasın.
                        let setup = self.live.as_ref().is_some_and(|l| l.setup) || !self.ready();
                        if setup {
                            self.create_server();
                        }
                    }
                    Field::About
                    | Field::Website
                    | Field::Banner
                    | Field::Logo
                    | Field::MapSeed => {
                        self.texts[field as usize] = text;
                    }
                    Field::Item | Field::FileSearch => self.texts[field as usize] = text,
                    Field::Find => {
                        self.texts[field as usize] = text;
                        self.next_hit(key.modifiers.shift, cx);
                    }
                    Field::FileName => {
                        self.texts[field as usize] = text;
                        self.file_named();
                    }
                    Field::MapUrl => {
                        self.texts[field as usize] = text;
                        self.check_map();
                    }
                    Field::PlusPort => {
                        self.texts[field as usize] = text;
                        self.save_plus_port();
                    }
                    Field::Extra => {
                        self.texts[field as usize] = text;
                        self.save_extra();
                    }
                    Field::WipeName
                    | Field::WipeAbout
                    | Field::WipeSaid
                    | Field::WipeMap
                    | Field::WipeFile => {
                        self.texts[field as usize] = text;
                        self.wipe_enter(field);
                    }
                    Field::Staff => {
                        self.texts[field as usize] = text;
                        self.add_staff();
                    }
                    Field::Value => {
                        self.texts[field as usize] = text;
                        self.save_typed();
                    }
                    Field::Guest => {
                        self.texts[Field::Guest as usize] = text;
                        self.allow_typed();
                    }
                    Field::Search => {
                        let found = self.found(&text);
                        if let Some(i) = found.first() {
                            self.show(*i);
                        }
                        self.searching = false;
                    }
                    _ => {}
                }
            }
            "backspace" => {
                text.pop();
            }
            "escape" => {
                text.clear();
                self.searching = false;
            }
            _ => match &key.key_char {
                Some(typed) if !typed.chars().any(char::is_control) => text.push_str(typed),
                _ => return,
            },
        }
        cx.stop_propagation();
        cx.notify();
    }
    pub fn found(&self, needle: &str) -> Vec<usize> {
        let needle = needle.trim().to_lowercase();
        self.online()
            .filter(|i| self.people[*i].name.to_lowercase().contains(&needle))
            .collect()
    }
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
        let (typed, shell) = (focus.clone(), cx.entity());
        div()
            .id(hint)
            .track_focus(&focus)
            .on_key_down(cx.listener(move |this, event, _, cx| this.on_key(field, event, cx)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    this.marked = None;
                    window.focus(&focus, cx);
                    cx.notify();
                }),
            )
            .on_action(cx.listener(move |this, _: &Paste, _, cx| {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    this.marked = None;
                    this.texts[field as usize].push_str(&one_line(&text));
                    cx.notify();
                }
            }))
            .when(cfg!(target_os = "macos"), |d| {
                d.child(
                    canvas(
                        |_, _, _| (),
                        move |area, _, window, cx| {
                            window.handle_input(&typed, ElementInputHandler::new(area, shell), cx);
                        },
                    )
                    .absolute()
                    .size_full(),
                )
            })
            .flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .items_center()
            .overflow_hidden()
            .whitespace_nowrap()
            .cursor_text()
            .when(text.is_empty() && !focused, |d| {
                d.text_color(white(0.55)).child(hint)
            })
            .when(!text.is_empty(), |d| {
                d.child(SharedString::from(text.clone()))
            })
            .when(focused, |d| {
                d.child(
                    div()
                        .ml(px(1.))
                        .w(px(2.))
                        .h(px(21.))
                        .flex_none()
                        .bg(self.accent()),
                )
            })
    }

    /// Ekranda gerçek dünya mı var, yoksa örnek harita mı?
    pub fn real(&self) -> bool {
        self.live
            .as_ref()
            .is_some_and(|l| l.known && l.current.is_some() && !l.setup)
    }

    /// Bu boyutun haritası çıkmış mı?
    pub fn charted(&self) -> bool {
        let area = |l: &Live| l.area(self.dim).is_some();
        self.live.as_ref().is_none_or(|l| self.real() && area(l))
    }

    fn on_screen(&self, room: Room) -> Bounds<Pixels> {
        let view = match self.live {
            Some(_) if !self.charted() => sample_views()[0].filling(self.area),
            _ => self.view(),
        };
        let at = view.place((room[0], room[1]), self.area);
        let side = |a: f32, b: f32| px((b - a) * view.scale);
        bounds(
            point(px(at.0), px(at.1)),
            size(side(room[0], room[2]), side(room[1], room[3])),
        )
    }

    /// Gezilmemiş yerler, tohumdan.
    fn seed_layers(&self) -> Vec<(Picture, Bounds<Pixels>)> {
        let Some(live) = self.live.as_ref().filter(|_| self.charted()) else {
            return Vec::new();
        };
        let most = live.most(self.dim);
        let parts = live.seed.layers(self.dim, &self.view(), self.area, most);
        let place = |(p, room)| (p, self.on_screen(room));
        parts.into_iter().map(place).collect()
    }

    /// Haritanın görünen parçaları, alttan üste.
    fn layers(&self) -> Vec<(Picture, Bounds<Pixels>)> {
        let parts = match &self.live {
            Some(live) if self.charted() => {
                live.tiles
                    .layers(self.dim, &self.view(), self.area, live.most(self.dim))
            }
            _ => self
                .sample_ground()
                .map(|g| (g.full.clone(), SAMPLE))
                .into_iter()
                .collect(),
        };
        let ban = self
            .live
            .as_ref()
            .filter(|l| l.filters.ban && self.on_rust());
        let ban = ban.map(|l| {
            l.ban
                .layers(self.dim, &self.view(), self.area, l.most(self.dim))
        });
        parts
            .into_iter()
            .chain(ban.into_iter().flatten())
            .map(|(p, room)| (p, self.on_screen(room)))
            .collect()
    }

    /// Haritanın bulanık kopyası; buzlu camlar da bunu kullanır.
    fn frost(&self) -> Option<(Picture, Bounds<Pixels>)> {
        let (picture, room) = match &self.live {
            Some(live) if self.charted() => live.tiles.frost(self.dim)?,
            _ => (self.sample_ground()?.frost.clone(), SAMPLE),
        };
        Some((picture, self.on_screen(room)))
    }

    fn sample_ground(&self) -> Option<&Ground> {
        // Örnek harita Minecraft'ındır.
        if self.on_rust() {
            return None;
        }
        self.grounds[if self.live.is_some() { 0 } else { self.dim }].as_ref()
    }

    /// Boyutun küçük resmi (alttan üste iki kat), ortası ve bütün resmin eni.
    pub fn thumb(
        &self,
        dim: usize,
        middle: Spot,
        wide: f32,
        real: f32,
    ) -> ([Option<Picture>; 2], Spot, f32) {
        match &self.live {
            Some(live) => {
                let (Some(tile), Some(at)) = (live.cover(dim), live.focus(dim)) else {
                    return ([None, None], middle, wide);
                };
                let [x, z, end, _] = tiles::room(tile);
                let side = end - x;
                // Kimsenin gitmediği yer alttaki tohum resminden görünür.
                let pictures = [live.seed.get(dim, tile), live.tiles.get(dim, tile)];
                // Kutunun enine yaklaşık 150 blok sığar.
                (
                    pictures,
                    ((at.0 - x) / side, (at.1 - z) / side),
                    real * side / 150.0,
                )
            }
            None => (
                [self.grounds[dim].as_ref().map(|g| g.full.clone()), None],
                middle,
                wide,
            ),
        }
    }

    /// Buzlu cam panel: arkasında haritanın bulanık kopyası, haritayla birlikte kayar.
    pub fn glass(&self, radius: f32) -> Div {
        // Sahnenin üstünde arkada harita yok; cam yalnızca koyulaştırır.
        let frost = if self.scenic() { None } else { self.frost() };
        // Haritada tekerlek kartın altındaki haritayı oynatmasın; sayfalarda kart tekerleği
        // yutmasın, sayfa kaysın.
        let plate = if self.page == Page::Map {
            div().occlude()
        } else {
            div().block_mouse_except_scroll()
        };
        plate
            .rounded(px(radius))
            .border_1()
            .border_color(white(0.14))
            .shadow_lg()
            .child(
                canvas(
                    |_, _, _| (),
                    move |area, _, window, _| {
                        let corners = Corners::all(px(radius));
                        if let Some((frost, at)) = frost {
                            let _ = window.paint_image(area, at, corners, frost, 0, false);
                        }
                        window.paint_quad(fill(area, rgba(0x12161199)).corner_radii(corners));
                    },
                )
                .absolute()
                .inset_0(),
            )
    }

    /// Harita yerine ada mı görünüyor?
    pub fn scenic(&self) -> bool {
        self.live.is_some() && (!self.ready() || self.page == Page::Map && !self.charted())
    }

    /// Adanın bu karedeki hâli; örülme ve gök geçişi burada ilerler.
    fn scene(&mut self) -> Option<Scene> {
        if !self.scenic() {
            self.stage.last = None;
            return None;
        }
        let live = self.live.as_ref()?;
        let server = live.server().filter(|_| self.ready());
        let software = server.map_or(live.draft_software, |s| s.software);
        let working = server.and_then(|s| match s.state {
            State::Installing { done, .. } => Some(done),
            _ => None,
        });
        let stage = &mut self.stage;
        let step = stage
            .last
            .map_or(0.0, |at| at.elapsed().as_secs_f32().min(0.1));
        stage.last = Some(Instant::now());
        if stage.software != software {
            (stage.before, stage.software) = (stage.software, software);
            (stage.turn, stage.built) = (0.0, 0.0);
        }
        // Kurulum başlayınca ada sıfırdan örülür.
        if working.is_some() && !stage.working {
            stage.built = 0.0;
        }
        stage.working = working.is_some();
        stage.turn = (stage.turn + step * 1.6).min(1.0);
        let old = (stage.built * 26.0) as i32;
        stage.built = match working {
            Some(done) => {
                stage.built + (done.max(0.03) - stage.built) * (1.0 - (-step * 2.5).exp())
            }
            None => (stage.built + step * 0.85).min(1.0),
        };
        if (stage.built * 26.0) as i32 > old {
            sound::play_at(Sound::Tap, 0.8 + stage.built * 0.7);
        }
        Some(Scene {
            software,
            built: stage.built,
            before: stage.before,
            turn: stage.turn,
            // Kurulum kartının solunda kalan yerin ortası.
            middle: (((self.area.0 - 560.0) * 0.5 + 57.0) / self.area.0, 0.45),
        })
    }

    /// Haritayı `at` noktasına doğru yumuşakça yakınlaştırır.
    pub fn rush(&mut self, amount: f32, at: Spot) {
        self.rush.0 = (self.rush.0 + amount).clamp(-2.5, 2.5);
        self.rush.1 = at;
    }

    /// Kalan yakınlaşmanın bir kısmını uygular; bitmediyse `true`.
    fn glide(&mut self) -> bool {
        let (left, at, last) = self.rush;
        if left == 0.0 {
            return false;
        }
        let step = last.map_or(0.016, |t| t.elapsed().as_secs_f32().min(0.05));
        let mut part = left * (1.0 - (-step * 15.0).exp());
        if left.abs() < 0.004 {
            part = left;
        }
        self.views[self.dim].zoom(part, at, self.area);
        let rest = left - part;
        self.rush = (rest, at, (rest != 0.0).then(Instant::now));
        rest != 0.0
    }

    /// Sürgü bir çentik atlayınca tıkırdar; yukarı çıktıkça incelir.
    fn notch(&mut self, slider: usize, at: i32) {
        if self.stage.notch != (slider, at) {
            self.stage.notch = (slider, at);
            sound::play_at(Sound::Tick, 0.85 + at as f32 / 60.0);
        }
    }

    /// Bir sürgünün yerini kaydeden görünmez katman.
    pub fn track(&self, index: usize) -> impl IntoElement {
        let cell = self.tracks[index].clone();
        canvas(move |area, _, _| cell.set(area), |_, _, _, _| ())
            .absolute()
            .inset_0()
    }

    pub fn drag(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let along = |cell: &Rc<Cell<Bounds<Pixels>>>, up: bool| {
            let b = cell.get();
            let part = if up {
                1.0 - f32::from(at.y - b.origin.y) / f32::from(b.size.height).max(1.0)
            } else {
                f32::from(at.x - b.origin.x) / f32::from(b.size.width).max(1.0)
            };
            part.clamp(0.0, 1.0)
        };
        match &mut self.grab {
            Some(Grab::Map { last, moved }) => {
                let (dx, dy) = (f32::from(at.x - last.x), f32::from(at.y - last.y));
                *last = at;
                *moved += dx.hypot(dy);
                self.follow = false;
                if let Some(live) = &mut self.live {
                    live.settled[self.dim] = true;
                }
                let area = self.area;
                self.views[self.dim].pan(dx, dy, area);
            }
            Some(Grab::Rule(i)) => self.rules[*i] = along(&self.tracks[*i], true).max(0.05),
            Some(Grab::Draft(i)) => {
                let (i, part) = (*i, along(&self.tracks[*i], false));
                let Some(live) = &mut self.live else { return };
                if i == 0 {
                    let server = live.server().filter(|_| !live.setup);
                    let rust =
                        server.map_or(live.draft_software, |s| s.software) == Software::Facepunch;
                    let most = if rust { RUST_SLOTS } else { 100.0 };
                    live.draft.0 = (part * most).round().max(1.0) as u32;
                } else if i == 2 {
                    let [least, most] = RUST_SIZE;
                    let steps = (part * (most - least) as f32 / 250.0).round() as u32;
                    live.draft_size = least + steps * 250;
                } else {
                    let [least, most] = MEMORY;
                    let steps = (part * (most - least) as f32 / 512.0).round() as u32;
                    live.draft.1 = least + steps * 512;
                }
                self.notch(i, (part * 32.0) as i32);
            }
            Some(Grab::Game(i)) => {
                let (i, part) = (*i, along(&self.tracks[*i], true));
                if let Some(live) = &mut self.live {
                    live.game_drag = Some((i, part));
                }
                self.notch(i, (part * 30.0) as i32);
            }
            Some(Grab::Vital(i)) => {
                let i = *i;
                let part = along(&self.tracks[crate::players::VITALS + i], false);
                self.vital = Some((i, part));
                self.notch(i, (part * 30.0) as i32);
            }
            Some(Grab::Split) => self.split = (f32::from(at.x) / self.area.0).clamp(0.08, 0.92),
            Some(Grab::Time) => {
                self.time = along(&self.tracks[4], false);
                self.playing = false;
            }
            None => return,
        }
        cx.notify();
    }

    fn header(
        &self,
        title: SharedString,
        about: SharedString,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let menu = self.page == Page::Map;
        div()
            .absolute()
            .left(px(36.))
            .top(px(24.))
            .child(
                div()
                    .id("title")
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .text_size(px(34.))
                    .line_height(px(40.))
                    .font_weight(FontWeight::BOLD)
                    .when(menu, |d| {
                        d.cursor_pointer()
                            .taps()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.picker ^= true;
                                cx.notify();
                            }))
                    })
                    .child(title)
                    .when(menu, |d| d.child(icon("caret-down", 22., white(0.8)))),
            )
            .child(soft(15., about))
    }

    fn notice(&self) -> Option<impl IntoElement> {
        let lost = self
            .live
            .as_ref()
            .filter(|l| l.known)
            .and_then(|l| match &l.status {
                Status::Trouble(_) => Some("Servisle bağlantı koptu, yeniden bağlanılıyor".into()),
                _ => None,
            });
        // Haritadaki şerit aynısını söyler; üst üste binmesinler.
        let said = |text: &SharedString| self.page == Page::Map && text.as_ref() == NO_STEAM;
        let own = self.notice.as_ref().map(|n| n.0.clone());
        let text: SharedString = lost.or(own.filter(|text| !said(text)))?;
        let card = self
            .glass(20.)
            .relative()
            .px(px(22.))
            .py(px(13.))
            .child(bold(15.5, text).relative());
        Some(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom(px(if self.page == Page::Damage && !self.on_rust() {
                    278.
                } else if self.page == Page::Plugins
                    && self.live.as_ref().is_some_and(|l| l.watch.is_some())
                {
                    // Alttaki şeridi örtmesin.
                    226.
                } else if self.files_open() {
                    208.
                } else {
                    168.
                }))
                .flex()
                .justify_center()
                .child(card),
        )
    }

    fn dock(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let server = self.live.as_ref().and_then(|l| l.server());
        let old = server.is_some_and(|s| s.outdated == Some(true));
        let rust = self.on_rust();
        let items = DOCK
            .iter()
            .enumerate()
            .filter(move |(_, d)| !rust || for_rust(d.0))
            .flat_map(|(i, &(page, glyph, color, label))| {
                let label = match page {
                    Page::Plugins => self.addons(),
                    Page::Damage if rust => "Olaylar",
                    _ => label,
                };
                let on = page == self.page;
                let up = SpringAnimation::new(LIVELY).to(if on { 1.0 } else { 0.0 });
                let badge = match page {
                    Page::Chat if self.unread > 0 && !on => Some(self.unread),
                    // Rust'ın yeni sürümü çıktı; güncellemeyen sunucuya girilemez.
                    Page::Settings if old && !on => Some(1),
                    Page::Damage if on => None,
                    Page::Damage => match &self.live {
                        Some(live) if rust => Some(live.fresh_reports as usize).filter(|n| *n > 0),
                        Some(live) => Some(live.harms.open()).filter(|n| *n > 0),
                        None => (!self.restored).then_some(1),
                    },
                    _ => None,
                };
                let dark = page == Page::Chat;
                let item = div()
                    .id(label)
                    .relative()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(60.))
                    .rounded(px(20.))
                    .bg(c(color))
                    .cursor_pointer()
                    .taps()
                    .when(on, |d| {
                        d.shadow_lg().child(
                            div()
                                .absolute()
                                .top(px(-34.))
                                .left(px(-35.))
                                .w(px(140.))
                                .flex()
                                .justify_center()
                                .child(
                                    bold(13., label)
                                        .px(px(11.))
                                        .py(px(4.))
                                        .rounded(px(12.))
                                        .bg(rgba(0x121611D0)),
                                ),
                        )
                    })
                    .when(!on, |d| {
                        d.hover(|s| s.bg(c(color).opacity(0.82)))
                            .tooltip(tip(label))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.page = page;
                        if page == Page::Chat {
                            this.unread = 0;
                        }
                        // Kurulu eklenti yoksa raf boş görünmesin, mağaza açılsın.
                        if page == Page::Plugins
                            && !this.on_rust()
                            && let Some(live) = &mut this.live
                        {
                            live.plugins.shop |=
                                live.plugins.list.as_ref().is_some_and(Vec::is_empty);
                        }
                        if page == Page::Damage
                            && let Some(live) = &mut this.live
                        {
                            live.fresh_reports = 0;
                            this.time = 1.0;
                            this.playing = false;
                        }
                        if page == Page::Damage {
                            this.dim = 0;
                        }
                        cx.notify();
                    }))
                    .child(icon(
                        glyph,
                        31.,
                        if dark { c(0x3A2A00) } else { gpui::white() },
                    ))
                    .when_some(badge, |d, count| {
                        d.child(
                            div()
                                .absolute()
                                .right(px(-6.))
                                .top(px(-6.))
                                .min_w(px(23.))
                                .h(px(23.))
                                .px(px(6.))
                                .rounded_full()
                                .bg(c(RED))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(bold(13., count.to_string())),
                        )
                    })
                    .with_spring((label, 0usize), up, |d, up| {
                        d.size(px(60. + 10. * up)).mt(px(-28. * up))
                    })
                    .into_any_element();
                let gap =
                    (i == 5).then(|| div().w(px(1.)).h(px(46.)).bg(white(0.2)).into_any_element());
                gap.into_iter().chain([item])
            });
        div()
            .absolute()
            .left_0()
            .right_0()
            .bottom(px(24.))
            .flex()
            .justify_center()
            .child(
                self.glass(32.)
                    .relative()
                    .flex()
                    .items_center()
                    .gap(px(11.))
                    .h(px(92.))
                    .px(px(16.))
                    .children(items),
            )
    }

    /// Üst aramanın sonuç listesi açık mı?
    pub fn listing(&self) -> bool {
        let text = self.text(Field::Search);
        self.searching && !text.is_empty() && !self.found(text).is_empty()
    }

    fn corner(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let control =
            |id: &'static str, glyph: &'static str, side: f32, area: WindowControlArea| {
                div()
                    .id(id)
                    .window_control_area(area)
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(42.))
                    .rounded_full()
                    .cursor_pointer()
                    .taps()
                    .hover(|s| s.bg(white(0.16)))
                    .child(icon(glyph, side, gpui::white()))
            };
        let found = self.found(self.text(Field::Search));
        let list = self.listing();
        div()
            .absolute()
            .right(px(28.))
            .top(px(28.))
            .flex()
            .flex_col()
            .items_end()
            .gap(px(8.))
            .child(
                self.glass(26.)
                    .relative()
                    .flex()
                    .items_center()
                    .h(px(52.))
                    .px(px(6.))
                    .when(self.searching, |d| {
                        d.child(
                            div()
                                .w(px(180.))
                                .h_full()
                                .pl(px(16.))
                                .text_size(px(16.))
                                .child(self.input(Field::Search, "Oyuncu ara", window, cx)),
                        )
                    })
                    .child(
                        div()
                            .id("search")
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(42.))
                            .rounded_full()
                            .cursor_pointer()
                            .taps()
                            .hover(|s| s.bg(white(0.16)))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.searching ^= true;
                                if this.searching {
                                    window.focus(&this.focus[Field::Search as usize], cx);
                                }
                                cx.notify();
                            }))
                            .child(icon("magnifying-glass", 20., gpui::white())),
                    )
                    .child(
                        div()
                            .id("sound")
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(42.))
                            .rounded_full()
                            .cursor_pointer()
                            .hover(|s| s.bg(white(0.16)))
                            .tooltip(tip(if sound::quiet() {
                                "Sesi aç"
                            } else {
                                "Sesi kapat"
                            }))
                            .on_click(cx.listener(|_, _, _, cx| {
                                let quiet = !sound::quiet();
                                sound::set_quiet(quiet);
                                link::keep_quiet(quiet);
                                sound::play(Sound::On);
                                cx.notify();
                            }))
                            .child(icon(
                                if sound::quiet() {
                                    "speaker-slash"
                                } else {
                                    "speaker-high"
                                },
                                20.,
                                gpui::white(),
                            )),
                    )
                    // macOS kendi düğmelerini sol üste çizer.
                    .when(!cfg!(target_os = "macos"), |d| {
                        d.child(
                            control("min", "minus", 20., WindowControlArea::Min)
                                .on_click(|_, w, _| w.minimize_window()),
                        )
                        .child(
                            control("max", "square", 16., WindowControlArea::Max)
                                .on_click(|_, w, _| w.zoom_window()),
                        )
                        .child(
                            control("close", "x", 20., WindowControlArea::Close).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.leave_file(Next::Quit, cx);
                                }),
                            ),
                        )
                    }),
            )
            .when(list, |d| {
                d.child(self.glass(22.).relative().w(px(250.)).p(px(8.)).children(
                    found.into_iter().take(6).map(|i| {
                        div()
                            .id(("found", i))
                            .relative()
                            .flex()
                            .items_center()
                            .gap(px(11.))
                            .p(px(7.))
                            .rounded(px(14.))
                            .cursor_pointer()
                            .taps()
                            .hover(|s| s.bg(white(0.14)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.show(i);
                                this.searching = false;
                                cx.notify();
                            }))
                            .child(crate::ui::head(&self.art.faces[i], 34.))
                            .child(bold(15., self.people[i].name.clone()))
                    }),
                ))
            })
    }

    fn titles(&self) -> (SharedString, SharedString) {
        let count = self.online().count();
        let away = self.online().filter(|i| self.people[*i].dim == 1).count();
        let here = self.here().len();
        let live = self.live.as_ref();
        let server = live.and_then(|l| l.server());
        let name: SharedString = server.map_or("Köy SMP".into(), |s| s.name.clone().into());
        let port = server.map_or(25565, |s| s.port);
        let (title, about): (SharedString, String) = match self.page {
            Page::Map if let Some(server) = server => {
                let state = state_word(&server.state);
                let running = matches!(server.state, State::Running { .. });
                (
                    name,
                    if running {
                        format!("{count} kişi oyunda")
                    } else {
                        state.into()
                    },
                )
            }
            Page::Map if self.dim == 0 => (name, format!("{count} kişi oyunda, 214. gün")),
            Page::Map => (
                name,
                format!("{}, {here} kişi burada", data::DIMS[self.dim]),
            ),
            Page::Players => (
                "Oyuncular".into(),
                if self.on_rust() {
                    format!("{count} kişi oyunda")
                } else {
                    format!("{count} kişi oyunda, {away} kişi Nether'da")
                },
            ),
            Page::Chat => ("Sohbet".into(), "Yazdığını oyundaki herkes görür".into()),
            Page::Damage if self.on_rust() => return self.incident_titles(),
            Page::Damage if live.is_some() => return self.harm_titles(),
            Page::Damage => (
                "Baran'ın evini kim yıktı?".into(),
                "Dün gece 23.12, 214 blok eksik".into(),
            ),
            Page::Console => ("Konsol".into(), format!("{name}, {port}")),
            Page::Plugins if let Some(live) = live => {
                let list = live.plugins.list.as_deref().unwrap_or_default();
                let on = list.iter().filter(|p| p.on).count();
                let idle = self.on_rust() && live.mods.installed().is_none();
                let about = match list.len() {
                    0 => "Henüz kurulu olan yok".into(),
                    // Çatı kaldırılınca dosyalar durur ama hiçbiri çalışmaz.
                    all if idle => format!("{all} eklenti duruyor, Carbon ya da Oxide bekliyor"),
                    all => format!("{all} tanenin {on} tanesi açık"),
                };
                (self.addons().into(), about)
            }
            Page::Plugins => {
                let on = self.plugins.iter().filter(|p| p.on).count();
                (
                    "Eklentiler".into(),
                    format!("Paper, {} eklentinin {on} tanesi açık", self.plugins.len()),
                )
            }
            Page::Worlds if live.is_some() => ("Dünyalar".into(), "Haritası çıkan alanlar".into()),
            Page::Worlds => ("Dünyalar".into(), "Üç dünya, toplam 6,8 GB".into()),
            Page::Backups => (
                "Yedekler".into(),
                "Bir ana dön, dünya o hâline gelsin".into(),
            ),
            Page::Settings if self.wipes_open() => return self.wipes_titles(),
            Page::Settings => (
                "Ayarlar".into(),
                server.map_or("Değişenler hemen uygulanır".into(), |s| {
                    format!("{}, {}", s.name, s.version)
                }),
            ),
        };
        (title, about.into())
    }

    /// Sürükleme bütün pencerede dinlenir; fare bir panelin üstünden geçince kopmasın.
    fn drag_listener(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let shell = cx.entity().downgrade();
        canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                let moving = shell.clone();
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                    if !phase.bubble() {
                        return;
                    }
                    let _ = moving.update(cx, |this, cx| {
                        if this.grab.is_some() && e.pressed_button.is_none() {
                            this.grab = None;
                        }
                        this.drag(e.position, cx);
                    });
                });
                window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                    if phase.bubble() {
                        let _ = shell.update(cx, |this, _| {
                            // Haritadaki tıklamayı harita kendisi sonuçlandırır.
                            if !matches!(this.grab, Some(Grab::Map { .. })) {
                                this.grab = None;
                                this.drop_slider();
                                this.send_vital();
                            }
                        });
                    }
                });
            },
        )
        .absolute()
    }

    /// Harita ve üstündeki koyu geçiş. `dim` sayfalarda harita bulanıktır.
    fn backdrop(&self, blurred: bool) -> impl IntoElement {
        let frost = blurred.then(|| self.frost()).flatten();
        let layers = if blurred { Vec::new() } else { self.layers() };
        let seed = if blurred {
            Vec::new()
        } else {
            self.seed_layers()
        };
        let void = if self.on_rust() {
            Some(c(SEA))
        } else {
            self.charted().then(|| c(VOID[self.dim]))
        };
        canvas(
            |_, _, _| (),
            move |area, _, window, _| {
                if let Some(void) = void {
                    window.paint_quad(fill(area, void));
                }
                let guessed = !seed.is_empty();
                for (image, at) in seed {
                    let _ = window.paint_image(
                        at,
                        inner(at, &image),
                        Corners::default(),
                        image,
                        0,
                        false,
                    );
                }
                // Hesaplanan yer soluk durur; oyuncuların gezdiği yer üstünde canlı görünür.
                if guessed {
                    window.paint_quad(fill(area, rgba(0x10181C38)));
                }
                for (image, at) in layers {
                    let _ = window.paint_image(
                        at,
                        inner(at, &image),
                        Corners::default(),
                        image,
                        0,
                        false,
                    );
                }
                if let Some((image, at)) = frost {
                    let _ = window.paint_image(at, at, Corners::default(), image, 0, false);
                }
                if blurred {
                    window.paint_quad(fill(area, rgba(0x0A0F0870)));
                }
                let mut shade = |top: bool, height: f32, alpha: f32| {
                    let h = px(height);
                    let y = if top { px(0.) } else { area.size.height - h };
                    let (a, b) = (gpui::black().opacity(alpha), gpui::black().opacity(0.0));
                    let (a, b) = if top { (a, b) } else { (b, a) };
                    let paint =
                        linear_gradient(180., linear_color_stop(a, 0.), linear_color_stop(b, 1.));
                    window.paint_quad(fill(
                        bounds(point(px(0.), y), size(area.size.width, h)),
                        paint,
                    ));
                };
                shade(true, 190., 0.52);
                shade(false, 240., 0.5);
            },
        )
        .absolute()
        .size_full()
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport = window.viewport_size();
        self.area = (f32::from(viewport.width), f32::from(viewport.height));
        let area = self.area;
        if self.live.is_some() {
            self.pace();
        }
        self.files_focus(window, cx);
        self.views[self.dim].fit(area);
        // Kare başına bir adım: yürüyen simge saatin 33 milisaniyelik adımını beklemez.
        if self.glide() | (self.live.is_some() && self.astir()) {
            window.request_animation_frame();
        }

        if self.page != Page::Map {
            self.close_deep();
        }
        if self.deep_step(window) {
            window.request_animation_frame();
        }
        let scene = self.scene();
        if !self.ready() {
            let body = self.front_page(window, cx);
            return self
                .frame(true, scene, body, cx)
                .children(self.notice())
                .child(self.corner(window, cx));
        }
        if self.seen != self.page {
            self.seen = self.page;
            self.visit += 1;
            sound::play(Sound::Open);
        }
        let (title, about) = self.titles();
        let live = self.live.is_some();
        let body: AnyElement = match self.page {
            Page::Damage if self.on_rust() => self.incidents_page(cx),
            Page::Damage if live => self.real_damage_page(cx),
            Page::Plugins if self.on_rust() => self.mods_page(window, cx),
            Page::Plugins if live => self.real_plugins_page(window, cx),
            Page::Backups if live => self.real_backups_page(cx),
            Page::Settings if self.wipes_open() => self.wipes_page(window, cx),
            Page::Settings if let Some(live) = &self.live => match live.tab {
                Tab::Game if self.on_rust() => self.rust_game_page(cx),
                Tab::Game => self.game_page(cx),
                Tab::Server => self.server_page(window, cx),
                Tab::Files => self.files_page(window, cx),
            },
            Page::Map if self.deep().is_some_and(|d| d.picture.is_some()) => self.deep_page(cx),
            Page::Map => self.map_page(cx),
            Page::Players if live && self.tab == people::Tab::Past => self.past_page(),
            Page::Players if live && self.tab == people::Tab::Banned => self.banned_page(cx),
            Page::Players => self.players_page(window, cx),
            Page::Chat => self.chat_page(window, cx),
            Page::Damage => self.damage_page(cx),
            Page::Console => self.console_page(window, cx),
            Page::Plugins => self.plugins_page(cx),
            Page::Worlds => self.worlds_page(cx),
            Page::Backups => self.backups_page(cx),
            Page::Settings => self.settings_page(cx),
        };
        let blurred =
            self.page != Page::Map && (live || self.page != Page::Damage) || !self.charted();
        let inner = div().absolute().inset_0().child(body);
        let body = match self.page {
            // Harita yerinde durur; yalnızca sayfalar yükselerek gelir.
            Page::Map => inner.into_any_element(),
            _ => motion::rise(inner, ("page", self.visit), 0).into_any_element(),
        };
        self.frame(blurred, scene, body, cx)
            .child(self.header(title, about, cx))
            .children((!self.browsing()).then(|| self.dock(cx)))
            .children((live && self.page == Page::Settings).then(|| {
                if self.wipes_open() {
                    self.wipes_back(cx)
                } else {
                    self.settings_tabs(cx)
                }
            }))
            .children((live && self.page == Page::Players).then(|| self.people_tabs(cx)))
            .children(self.notice().filter(|_| !self.browsing()))
            .children(self.knock(cx))
            .child(self.corner(window, cx))
            .children((self.picker && self.page == Page::Map).then(|| self.server_menu(cx)))
    }
}

/// Örnek haritaların açılış yerleri.
pub fn sample_views() -> [View; 3] {
    [(128.0, 92.0, 9.6), (142.0, 82.0, 9.6), (130.0, 92.0, 8.0)].map(|(x, z, scale)| View {
        center: (x, z),
        scale,
        room: SAMPLE,
        loose: false,
        near: 40.0,
    })
}

impl Shell {
    /// Arka plan, gövde ve pencereyi taşıma şeridi.
    fn frame(
        &self,
        blurred: bool,
        scene: Option<Scene>,
        body: AnyElement,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(c(0x1C2B16))
            .text_color(gpui::white())
            .font_family("Geist")
            .text_size(px(15.))
            .line_height(px(20.))
            .child(self.drag_listener(cx))
            .map(|d| match scene {
                Some(scene) => d.child(self.islands.show(scene)),
                None => match self.deep().and_then(|deep| deep.picture.clone()) {
                    Some(picture) => d.child(gpui::img(picture).absolute().size_full()),
                    None => d.child(self.backdrop(blurred)),
                },
            })
            .child(body)
            // Pencere üstten tutulup taşınır.
            .child(
                div()
                    .id("drag")
                    .window_control_area(WindowControlArea::Drag)
                    .on_mouse_down(MouseButton::Left, |e, window, _| {
                        // Çift tıklamanın ne yapacağını macOS'ta kullanıcının ayarı belirler.
                        if cfg!(target_os = "macos") && e.click_count == 2 {
                            window.titlebar_double_click();
                        } else {
                            window.start_window_move();
                        }
                    })
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(22.)),
            )
    }
}
