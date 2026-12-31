//! Rust'ın kendiliğinden sıfırlanması: planlar listesi ve adım adım plan yazma.
//!
//! Plan yazmak hiçbir şeyi silmez. Her değişiklikte servise "şimdi olsa ne giderdi" diye sorulur;
//! sayılar, tarihler ve hatalar oradan gelir.

use gpui::{
    AnyElement, Context, Div, FontWeight, IntoElement, PathPromptOptions, SharedString, Stateful,
    Window, div, prelude::*, px,
};
use jiff::{Timestamp, ToSpan, Zoned, civil::Date, tz::TimeZone};
use slice_proto::{
    Ask, MapCheck, MapChoice, Server, WipeEvery, WipeGroup, WipeKind, WipeMaps, WipeOutlook,
    WipeParts, WipePlan, WipePreview, WipeState, WipeWhen,
};

use crate::{
    icons::icon,
    live::Wait,
    motion::{rise, slide, thumb},
    options::Section,
    shell::{Field, Page, Shell},
    sound::{self, Sound, Taps},
    ui::{AMBER, LIME, RED, bar, bold, c, ink, pill, soft, switch, tip, white},
    wipe::{MONTHS, when},
};

const STEPS: [(&str, &str); 5] = [
    ("Ad", "scroll"),
    ("Neler", "trash"),
    ("Harita", "map-trifold"),
    ("Zaman", "timer"),
    ("Gözden geçir", "eye"),
];
const EVERY: [(WipeEvery, &str); 5] = [
    (WipeEvery::Weekly, "Haftalık"),
    (WipeEvery::Biweekly, "2 haftada bir"),
    (WipeEvery::Monthly, "Aylık"),
    (WipeEvery::Forced, "Oyunun günü"),
    (WipeEvery::Once, "Bir kez"),
];
const DAYS: [&str; 7] = ["Pt", "Sa", "Ça", "Pe", "Cu", "Ct", "Pz"];
const WARNS: [(u32, &str); 7] = [
    (24 * 60, "24 saat"),
    (6 * 60, "6 saat"),
    (60, "1 saat"),
    (30, "30 dk"),
    (10, "10 dk"),
    (5, "5 dk"),
    (1, "1 dk"),
];
const SIZES: std::ops::RangeInclusive<u32> = 1000..=6000;
const USUAL_SIZE: u32 = 4000;

/// Açık sıfırlama sayfası.
#[derive(Default)]
pub struct Desk {
    draft: Option<Draft>,
    /// İki onaylı iş: hangi plan ve ne.
    sure: Option<(String, Act)>,
}

#[derive(Clone, Copy, PartialEq)]
enum Act {
    Run,
    Delete,
}

/// Yazılan plan.
struct Draft {
    plan: WipePlan,
    step: usize,
    /// Son adımın yönü: ileri 1, geri -1. Sayfa oradan kayar.
    way: f32,
    seen: Option<Result<WipePreview, String>>,
    /// Sonucu gelen ya da yolda olan soru.
    asked: Option<WipePlan>,
    waiting: bool,
    /// Eklenecek haritanın boyu.
    size: u32,
    /// Bir kerelik tarihin takviminde gösterilen ay.
    month: Date,
}

/// Hazır başlangıçlar: ad, açıklama, ne sıklıkta, neler.
const STARTS: [(&str, &str, WipeEvery, WipeParts); 3] = [
    (
        "Haftalık wipe",
        "Yeni dünya, blueprint'ler kalır",
        WipeEvery::Weekly,
        WipeParts {
            world: true,
            players: false,
            clans: false,
            blueprints_every: None,
        },
    ),
    (
        "Büyük wipe",
        "Oyunun gününde her şey baştan",
        WipeEvery::Forced,
        WipeParts {
            world: true,
            players: false,
            clans: true,
            blueprints_every: Some(1),
        },
    ),
    (
        "Blueprint temizliği",
        "Dünya durur, öğrenilenler gider",
        WipeEvery::Monthly,
        WipeParts {
            world: false,
            players: false,
            clans: false,
            blueprints_every: Some(1),
        },
    ),
];

/// Yeni plan: her perşembe akşamı, yeni harita, blueprint'ler durur.
fn usual() -> WipePlan {
    WipePlan {
        id: String::new(),
        name: String::new(),
        about: String::new(),
        on: true,
        when: WipeWhen {
            every: WipeEvery::Weekly,
            day: 4,
            hour: 20,
            minute: 0,
            date: None,
        },
        parts: WipeParts {
            world: true,
            ..WipeParts::default()
        },
        maps: WipeMaps::Random { size: None },
        extra: Vec::new(),
        warn: vec![24 * 60, 60, 10, 1],
        message: String::new(),
    }
}

fn local(ms: u64) -> Zoned {
    let at = Timestamp::from_millisecond(ms as i64).unwrap_or_default();
    at.to_zoned(TimeZone::system())
}

/// Sayının okunuşuna göre "-de" eki: 20.00'de, 19.30'da, 23.45'te.
fn at_clock(hour: i8, minute: i8) -> String {
    let said = if minute == 0 { hour } else { minute };
    let end = match said % 10 {
        1 | 2 | 7 | 8 => "de",
        3..=5 => "te",
        6 | 9 => "da",
        _ => match said {
            20 | 50 => "de",
            40 => "ta",
            _ => "da",
        },
    };
    format!("{hour:02}.{minute:02}'{end}")
}

/// "1 Ocak Perşembe 20.00'de"
fn on_date(ms: u64) -> String {
    let at = local(ms);
    let whole = when(&at);
    let day = whole.split(',').next().unwrap_or_default();
    format!("{day} {}", at_clock(at.hour(), at.minute()))
}

/// "3 gün sonra", "2 saat sonra"
fn until(ms: u64, now: u64) -> String {
    let minutes = ms.saturating_sub(now) / 60_000;
    match minutes {
        0 => "şimdi".into(),
        1..60 => format!("{minutes} dakika sonra"),
        60..2880 => format!("{} saat sonra", minutes / 60),
        _ => format!("{} gün sonra", minutes / 1440),
    }
}

fn now_ms() -> u64 {
    Timestamp::now().as_millisecond().max(0) as u64
}

fn map_name(map: &MapChoice) -> String {
    match map {
        MapChoice::Made {
            seed: Some(seed),
            size,
        } => format!("{size} / {seed}"),
        MapChoice::Made { seed: None, size } => format!("{size}, rastgele tohum"),
        MapChoice::Url { url } => {
            let file = url.split(['?', '#']).next().unwrap_or(url);
            file.rsplit('/').next().unwrap_or(file).to_owned()
        }
        MapChoice::File { path } => {
            let file = path.rsplit(['/', '\\']).next();
            file.unwrap_or(path).to_owned()
        }
    }
}

fn megabytes(bytes: u64) -> String {
    match bytes {
        0..1_000_000 => format!("{} KB", bytes.div_ceil(1000)),
        1_000_000..1_000_000_000 => format!("{} MB", bytes / 1_000_000),
        _ => format!("{:.1} GB", bytes as f64 / 1e9).replace('.', ","),
    }
}

/// "a, b ve c"
fn listed(parts: &[&str]) -> String {
    match parts {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [first @ .., last] => format!("{} ve {last}", first.join(", ")),
    }
}

/// Sıradaki sıfırlamada ne olacağı, düz cümlelerle.
fn story(plan: &WipePlan, outlook: &WipeOutlook) -> Vec<String> {
    let parts = plan.parts;
    let mut said = Vec::new();
    let mut gone = Vec::new();
    let mut kept = Vec::new();
    let mut sort = |goes: bool, name: &'static str| match goes {
        true => gone.push(name),
        false => kept.push(name),
    };
    sort(parts.world, "dünya");
    sort(outlook.blueprints, "blueprint'ler");
    sort(parts.clans, "klanlar");
    if !parts.world {
        sort(parts.players, "oyuncu durumları");
    }
    if !plan.extra.is_empty() {
        gone.push("seçtiğin dosyalar");
    }
    let date = match outlook.next_ms.first() {
        Some(at) => on_date(*at),
        None => "Zamanı gelince".into(),
    };
    said.push(format!(
        "{date} önce yedek alınır. Yedek alınamazsa hiçbir şey silinmez."
    ));
    if gone.is_empty() {
        said.push("Bu sefer bir şey silinmez, blueprint'lerin sırası gelmedi.".into());
    } else {
        let kept = match kept.is_empty() {
            true => String::new(),
            false => format!(", {} kalır", listed(&kept)),
        };
        let gone = listed(&gone);
        let mut line = format!("{gone} silinir{kept}.");
        // Türkçede "i" büyürken "İ" olur; burada başa gelen harflerden yalnız o özeldir.
        if let Some(first) = line.chars().next() {
            let big = match first {
                'i' => "İ".to_owned(),
                other => other.to_uppercase().collect(),
            };
            line.replace_range(..first.len_utf8(), &big);
        }
        said.push(line);
    }
    if let Some(map) = &outlook.map {
        said.push(match (&plan.maps, map) {
            (WipeMaps::Same, _) => format!("Harita aynı kalır: {}.", map_name(map)),
            (_, MapChoice::Made { seed: None, size }) => {
                format!("Yeni harita rastgele seçilir, kenarı {size} metre.")
            }
            _ => format!("Sıradaki harita {}.", map_name(map)),
        });
    }
    if !plan.warn.is_empty() {
        let names = plan.warn.iter().map(|n| {
            let known = WARNS.iter().find(|(m, _)| m == n);
            known.map_or_else(|| format!("{n} dk"), |(_, name)| (*name).to_owned())
        });
        let names: Vec<String> = names.collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        said.push(format!("Oyunculara {} kala haber verilir.", listed(&names)));
    }
    if plan.when.every == WipeEvery::Forced {
        said.push(
            "Rust'ın güncellemesi çıkınca önce o kurulur; öteki Rust sunucuların kapalı olmalı."
                .into(),
        );
    }
    said
}

/// Yarım saatlik adım; gece yarısını aşınca aynı günün öbür ucuna geçer.
fn shift(when: &mut WipeWhen, steps: i32) {
    let now = i32::from(when.hour) * 2 + i32::from(when.minute) / 30;
    let next = (now + steps).rem_euclid(48);
    (when.hour, when.minute) = ((next / 2) as u8, (next % 2 * 30) as u8);
}

/// Duyurulardan birini açar ya da kapatır; büyükten küçüğe kalır.
fn flip(warn: &mut Vec<u32>, minutes: u32) {
    match warn.iter().position(|n| *n == minutes) {
        Some(at) => drop(warn.remove(at)),
        None => warn.push(minutes),
    }
    warn.sort_unstable_by(|a, b| b.cmp(a));
}

fn sized(size: u32, steps: i32) -> u32 {
    let next = i64::from(size) + i64::from(steps) * 250;
    next.clamp(i64::from(*SIZES.start()), i64::from(*SIZES.end())) as u32
}

/// Takvimin altı haftası; pazartesiden başlar.
fn weeks(month: Date) -> Vec<Date> {
    let first = month.first_of_month();
    let back = i64::from(first.weekday().to_monday_zero_offset());
    let start = first.checked_sub(back.days()).unwrap_or(first);
    (0..42)
        .filter_map(|n: i64| start.checked_add(n.days()).ok())
        .collect()
}

/// Tohum kutusundaki yazı: boşsa rastgele.
fn typed_map(text: &str, size: u32) -> Result<MapChoice, &'static str> {
    let text = text.trim();
    if text.starts_with("http://") || text.starts_with("https://") {
        return Ok(MapChoice::Url { url: text.into() });
    }
    if std::path::Path::new(text).is_absolute() {
        return Ok(MapChoice::File { path: text.into() });
    }
    let seed = match text {
        "" => None,
        _ => match text.parse::<u32>() {
            Ok(seed) if seed <= i32::MAX as u32 => Some(seed),
            _ => return Err("Tohum 0 ile 2147483647 arasında bir sayı ya da .map adresi olmalı"),
        },
    };
    Ok(MapChoice::Made { seed, size })
}

fn title(size: f32, text: impl Into<SharedString>) -> Div {
    div()
        .relative()
        .text_size(px(size))
        .line_height(px(size * 1.2))
        .font_weight(FontWeight::BOLD)
        .child(text.into())
}

fn calm(id: impl Into<gpui::ElementId>, text: impl Into<SharedString>) -> Stateful<Div> {
    pill(id, text, white(0.14), gpui::white()).relative()
}

fn go(id: &'static str, text: impl Into<SharedString>) -> Stateful<Div> {
    pill(id, text, c(LIME), c(0x10200A)).relative()
}

fn chip(id: impl Into<gpui::ElementId>, label: impl Into<SharedString>, on: bool) -> Stateful<Div> {
    div()
        .id(id)
        .relative()
        .flex()
        .flex_1()
        .items_center()
        .justify_center()
        .h(px(44.))
        .px(px(10.))
        .rounded(px(15.))
        .bg(if on { gpui::white() } else { white(0.12) })
        .when(on, |d| d.text_color(ink()))
        .cursor_pointer()
        .taps()
        .when(!on, |d| d.hover(|s| s.bg(white(0.2))))
        .child(bold(15., label).whitespace_nowrap())
}

fn row() -> Div {
    div().relative().flex().items_center().gap(px(8.))
}

/// Silinecek türün simgesi, rengi ve adı.
fn kind_look(kind: WipeKind) -> (&'static str, u32, &'static str) {
    match kind {
        WipeKind::World => ("globe-hemisphere-west", 0x18A3A3, "Dünya"),
        WipeKind::Blueprints => ("scroll", 0x3F7DF0, "Blueprint'ler"),
        WipeKind::Clans => ("shield", 0x8A5CF0, "Klanlar"),
        WipeKind::Players => ("users", 0xF08A2C, "Oyuncu durumları"),
        WipeKind::Extra => ("floppy-disk", 0x8B9096, "Ek dosyalar"),
    }
}

fn badge(kind: WipeKind, side: f32) -> Div {
    let (glyph, color, _) = kind_look(kind);
    tile_icon(glyph, color, side)
}

fn tile_icon(glyph: &'static str, color: u32, side: f32) -> Div {
    div()
        .size(px(side))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(px(side * 0.32))
        .bg(c(color))
        .child(icon(glyph, side * 0.56, gpui::white()))
}

/// Planın sildiği türler.
fn kinds(plan: &WipePlan) -> Vec<WipeKind> {
    let parts = plan.parts;
    [
        (parts.world, WipeKind::World),
        (parts.blueprints_every.is_some(), WipeKind::Blueprints),
        (parts.clans, WipeKind::Clans),
        (parts.players && !parts.world, WipeKind::Players),
        (!plan.extra.is_empty(), WipeKind::Extra),
    ]
    .into_iter()
    .filter_map(|(on, kind)| on.then_some(kind))
    .collect()
}

impl Draft {
    fn new(plan: WipePlan) -> Self {
        let today = Zoned::now().date();
        let date = plan.when.date;
        let date = date.and_then(|(y, m, d)| Date::new(y, m as i8, d as i8).ok());
        Self {
            plan,
            step: 0,
            way: 1.0,
            seen: None,
            asked: None,
            waiting: false,
            size: USUAL_SIZE,
            month: date.unwrap_or(today),
        }
    }

    fn preview(&self) -> Option<&WipePreview> {
        self.seen.as_ref()?.as_ref().ok()
    }

    /// Sorulacak hâli: adsız plan da sayılabilsin.
    fn question(&self) -> WipePlan {
        let mut plan = self.plan.clone();
        if plan.name.trim().is_empty() {
            plan.name = "Adsız".into();
        }
        plan
    }
}

impl Shell {
    fn desk(&mut self) -> Option<&mut Desk> {
        self.live.as_mut()?.wipes.as_mut()
    }

    pub fn wipes_open(&self) -> bool {
        self.page == Page::Settings && self.live.as_ref().is_some_and(|l| l.wipes.is_some())
    }

    pub fn open_wipes(&mut self) {
        self.page = Page::Settings;
        // Geri dönünce kartın olduğu bölüm açılsın.
        self.section = Section::World;
        if let Some(live) = &mut self.live {
            live.tab = crate::game::Tab::Server;
            live.wipes = Some(Desk::default());
        }
        self.visit += 1;
        sound::play(Sound::Open);
    }

    fn leave_wipes(&mut self) {
        let draft = self.desk().and_then(|desk| desk.draft.take());
        if draft.is_none()
            && let Some(live) = &mut self.live
        {
            live.wipes = None;
        }
        self.visit += 1;
        sound::play(Sound::Open);
    }

    fn start_draft(&mut self, plan: WipePlan) {
        for (field, text) in [
            (Field::WipeName, plan.name.clone()),
            (Field::WipeAbout, plan.about.clone()),
            (Field::WipeSaid, plan.message.clone()),
            (Field::WipeFile, String::new()),
            (Field::WipeMap, String::new()),
        ] {
            self.texts[field as usize] = text;
        }
        if let Some(desk) = self.desk() {
            (desk.draft, desk.sure) = (Some(Draft::new(plan)), None);
        }
        self.visit += 1;
        sound::play(Sound::Open);
    }

    fn change_draft(&mut self, change: impl FnOnce(&mut Draft)) {
        if let Some(draft) = self.desk().and_then(|desk| desk.draft.as_mut()) {
            change(draft);
        }
    }

    fn step_to(&mut self, step: usize) {
        self.change_draft(|draft| {
            if step != draft.step {
                draft.way = if step > draft.step { 1.0 } else { -1.0 };
                draft.step = step;
                // Yol ilerledikçe ses tizleşir.
                sound::play_at(Sound::Tick, 0.9 + step as f32 * 0.09);
            }
        });
    }

    /// Yazılanlar plana geçer, değiştiyse servise sorulur. Her turda çağrılır.
    pub fn wipes_tick(&mut self) -> bool {
        let text = |field: Field| self.texts[field as usize].trim().to_owned();
        let texts = [
            text(Field::WipeName),
            text(Field::WipeAbout),
            text(Field::WipeSaid),
        ];
        let Some(live) = &mut self.live else {
            return false;
        };
        let Some(draft) = live.wipes.as_mut().and_then(|desk| desk.draft.as_mut()) else {
            return false;
        };
        let [name, about, message] = texts;
        (draft.plan.name, draft.plan.about, draft.plan.message) = (name, about, message);
        let plan = draft.question();
        if draft.waiting || draft.asked.as_ref() == Some(&plan) {
            return false;
        }
        (draft.waiting, draft.asked) = (true, Some(plan.clone()));
        if let Some(server) = live.current.clone() {
            live.ask(Ask::PreviewWipe { server, plan }, Wait::WipePreview);
        }
        true
    }

    pub fn wipe_seen(&mut self, seen: Result<WipePreview, String>) {
        self.change_draft(|draft| {
            draft.waiting = false;
            draft.seen = Some(seen);
        });
    }

    /// Enter: kutudakini ekler.
    pub fn wipe_enter(&mut self, field: Field) {
        match field {
            Field::WipeMap => self.add_map(),
            Field::WipeFile => self.add_file(),
            Field::WipeName => self.step_to(1),
            _ => {}
        }
    }

    fn add_map(&mut self) {
        let size = self
            .live
            .as_ref()
            .and_then(|l| l.wipes.as_ref()?.draft.as_ref());
        let size = size.map_or(USUAL_SIZE, |draft| draft.size);
        match typed_map(self.text(Field::WipeMap), size) {
            Ok(map) => {
                self.take_text(Field::WipeMap);
                self.put_map(map);
            }
            Err(why) => {
                self.tell(why);
                sound::play(Sound::Fail);
            }
        }
    }

    /// Hazır harita listeye girmeden indirilip denetlenir: hata wipe gecesi çıkmasın.
    fn put_map(&mut self, map: MapChoice) {
        if matches!(map, MapChoice::Made { .. }) {
            self.list_map(map);
            return;
        }
        if let Some(live) = &mut self.live {
            let ask = Ask::CheckMap { map: map.clone() };
            live.ask(ask, Wait::WipeMap(map));
            self.tell("Harita denetleniyor");
        }
    }

    pub fn wipe_map_ready(&mut self, map: MapChoice, check: &MapCheck) {
        self.tell(format!("{} eklendi, {} metre", check.name, check.size));
        self.list_map(map);
    }

    fn list_map(&mut self, map: MapChoice) {
        self.change_draft(|draft| {
            if let WipeMaps::List { maps, .. } = &mut draft.plan.maps {
                maps.push(map);
            }
        });
        sound::play(Sound::On);
    }

    fn pick_wipe_map(&mut self, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Haritayı seç".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                match paths.first().and_then(|path| path.to_str()) {
                    Some(path) => this.put_map(MapChoice::File { path: path.into() }),
                    None => this.tell("Dosyanın adı okunamıyor"),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn add_file(&mut self) {
        let file = self.take_text(Field::WipeFile).trim().replace('\\', "/");
        if !file.is_empty() {
            self.change_draft(|draft| {
                if !draft.plan.extra.contains(&file) {
                    draft.plan.extra.push(file);
                }
            });
            sound::play(Sound::On);
        }
    }

    fn save_plan(&mut self) {
        let Some(draft) = self.desk().and_then(|desk| desk.draft.as_ref()) else {
            return;
        };
        if draft.plan.name.is_empty() {
            self.tell("Plana bir ad ver");
            sound::play(Sound::Fail);
            self.step_to(0);
            return;
        }
        if let Some(Err(why)) = &draft.seen {
            let why = why.clone();
            self.tell(why);
            sound::play(Sound::Fail);
            return;
        }
        let plan = draft.plan.clone();
        let Some(live) = &mut self.live else { return };
        if let Some(server) = live.current.clone() {
            live.ask(Ask::SaveWipe { server, plan }, Wait::WipeSaved);
        }
    }

    /// Servis planı aldı. Almadıysa nedeni söylenir, yazılan plan ekranda kalır.
    pub fn wipe_saved(&mut self) {
        if let Some(desk) = self.desk() {
            desk.draft = None;
        }
        self.tell("Plan kaydedildi");
        self.visit += 1;
        sound::play(Sound::Ready);
    }

    // ---- Kartlar ----

    /// Ayarlar > Sunucu'daki belirgin kart.
    pub fn wipes_card(&self, server: &Server, cx: &mut Context<Self>) -> Div {
        let next = soonest(server);
        let on = server.wipes.iter().filter(|w| w.plan.on).count();
        self.glass(30.)
            .relative()
            .p(px(28.))
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(
                row().gap(px(16.)).child(badge(WipeKind::World, 58.)).child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(title(25., "Wipe"))
                        .child(soft(
                            15.,
                            match server.wipes.len() {
                                0 => "Henüz plan yok".to_owned(),
                                all => format!("{all} planın {on} tanesi açık"),
                            },
                        )),
                ),
            )
            .children(next.map(|(at, state)| {
                div()
                    .relative()
                    .child(bold(21., until(at, now_ms())).text_color(c(LIME)))
                    .child(soft(
                        15.,
                        format!("{}, {}", state.plan.name, when(&local(at))),
                    ))
            }))
            .when(server.wipes.is_empty(), |d| {
                d.child(soft(
                    15.5,
                    "Dünyan seçtiğin günlerde kendiliğinden yenilensin. Önce hep yedek alınır.",
                ))
            })
            .child(
                go("open-wipes", "Wipe planları").on_click(cx.listener(|this, _, _, cx| {
                    this.open_wipes();
                    cx.notify();
                })),
            )
    }

    /// Haritanın üstünde, sıradaki sıfırlamaya kısayol.
    pub fn wipe_pill(&self, cx: &mut Context<Self>) -> Option<Div> {
        let server = self.live.as_ref()?.server()?;
        let text = match soonest(server) {
            Some((at, _)) => format!("Wipe {}", until(at, now_ms())),
            None => "Wipe planla".to_owned(),
        };
        let inner = self
            .glass(19.)
            .id("wipe-pill")
            .relative()
            .flex()
            .items_center()
            .gap(px(10.))
            .h(px(46.))
            .px(px(16.))
            .cursor_pointer()
            .taps()
            .hover(|s| s.bg(white(0.2)))
            .on_click(cx.listener(|this, _, _, cx| {
                this.open_wipes();
                cx.notify();
            }))
            .child(icon("globe-hemisphere-west", 20., gpui::white()))
            .child(bold(15.5, text).whitespace_nowrap());
        let place = div()
            .absolute()
            .top(px(28.))
            .left_0()
            .right_0()
            .flex()
            .justify_center();
        Some(place.child(inner))
    }

    pub fn wipes_titles(&self) -> (SharedString, SharedString) {
        let desk = self.live.as_ref().and_then(|l| l.wipes.as_ref());
        match desk.and_then(|desk| desk.draft.as_ref()) {
            Some(draft) if draft.plan.id.is_empty() => (
                "Yeni wipe planı".into(),
                "Kaydedene kadar hiçbir şey değişmez".into(),
            ),
            Some(draft) => (
                draft.plan.name.clone().into(),
                "Kaydedene kadar hiçbir şey değişmez".into(),
            ),
            None => (
                "Wipe planları".into(),
                "Dünya ne zaman, nasıl yenilensin".into(),
            ),
        }
    }

    /// Üstteki geri düğmesi; sekmelerin yerine geçer.
    pub fn wipes_back(&self, cx: &mut Context<Self>) -> Div {
        div()
            .absolute()
            .top(px(28.))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(
                self.glass(22.).relative().p(px(5.)).child(
                    calm("wipes-back", "Geri")
                        .h(px(42.))
                        .bg(gpui::transparent_black())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.leave_wipes();
                            cx.notify();
                        })),
                ),
            )
    }

    pub fn wipes_page(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let live = self.live.as_ref();
        let (Some(desk), Some(server)) = (
            live.and_then(|l| l.wipes.as_ref()),
            live.and_then(|l| l.server()),
        ) else {
            return div().into_any_element();
        };
        let inner = match &desk.draft {
            Some(draft) => self.draft_page(draft, window, cx).into_any_element(),
            None => self.plans_page(desk, server, window, cx).into_any_element(),
        };
        div()
            .id("wipes")
            .absolute()
            .top(px(112.))
            .bottom(px(140.))
            .left_0()
            .right_0()
            .px(px(32.))
            .overflow_y_scroll()
            .flex()
            .justify_center()
            .items_start()
            .child(inner)
            .into_any_element()
    }

    // ---- Liste ----

    fn plans_page(
        &self,
        desk: &Desk,
        server: &Server,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let cards = server.wipes.iter().enumerate().map(|(i, state)| {
            let sure = desk.sure.as_ref().filter(|(id, _)| *id == state.plan.id);
            let card = self.plan_card(i, state, sure.map(|(_, act)| *act), cx);
            rise(card, ("wipe-card", self.visit * 32 + i), i)
        });
        let cards: Vec<_> = cards.collect();
        let none = cards.is_empty();
        let fresh = self
            .glass(30.)
            .relative()
            .p(px(28.))
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(title(
                25.,
                if none {
                    "İlk planını yaz"
                } else {
                    "Yeni plan"
                },
            ))
            .child(soft(
                15.5,
                "Beş adım. Sonunda ne olacağını düz cümleyle görürsün.",
            ))
            .children(STARTS.iter().enumerate().map(|(i, start)| {
                let &(name, about, every, parts) = start;
                div()
                    .id(("wipe-start", i))
                    .relative()
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .p(px(12.))
                    .rounded(px(20.))
                    .bg(white(0.1))
                    .cursor_pointer()
                    .taps()
                    .hover(|s| s.bg(white(0.18)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let mut plan = usual();
                        (plan.name, plan.when.every, plan.parts) = (name.into(), every, parts);
                        this.start_draft(plan);
                        cx.notify();
                    }))
                    .child(match (parts.world, parts.clans) {
                        (true, true) => tile_icon("fire", 0xF2553D, 44.),
                        (true, false) => badge(WipeKind::World, 44.),
                        _ => badge(WipeKind::Blueprints, 44.),
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(bold(16.5, name))
                            .child(soft(14., about)),
                    )
            }))
            .child(
                calm("wipe-blank", "Boş başla").on_click(cx.listener(|this, _, _, cx| {
                    this.start_draft(usual());
                    cx.notify();
                })),
            );
        let column = || div().min_w_0().flex().flex_col().gap(px(16.));
        let at_once = self.wipe_card(window, cx);
        let page = div()
            .w_full()
            .max_w(px(1180.))
            .flex()
            .items_start()
            .justify_center()
            .gap(px(16.));
        if none {
            return page
                .child(column().w(px(560.)).child(fresh))
                .child(column().w(px(460.)).child(at_once));
        }
        page.child(column().flex_1().children(cards))
            .child(column().w(px(440.)).flex_none().child(fresh).child(at_once))
    }

    fn plan_card(
        &self,
        i: usize,
        state: &WipeState,
        sure: Option<Act>,
        cx: &mut Context<Self>,
    ) -> Div {
        let (plan, outlook) = (&state.plan, &state.outlook);
        let on = plan.on;
        let next = outlook.next_ms.first().copied();
        let id = plan.id.clone();
        let toggle = {
            let mut plan = plan.clone();
            plan.on ^= true;
            cx.listener(move |this, _, _, cx| {
                let plan = plan.clone();
                this.order(|server| Ask::SaveWipe { server, plan });
                cx.notify();
            })
        };
        let act = |act: Act| {
            let id = id.clone();
            cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, _, cx| {
                let sure = this.desk().and_then(|desk| desk.sure.take());
                if sure == Some((id.clone(), act)) {
                    let wipe = id.clone();
                    this.order(|server| match act {
                        Act::Run => Ask::RunWipe { server, wipe },
                        Act::Delete => Ask::DeleteWipe { server, wipe },
                    });
                } else if let Some(desk) = this.desk() {
                    desk.sure = Some((id.clone(), act));
                    sound::play(Sound::Knock);
                }
                cx.notify();
            })
        };
        let skip = {
            let (id, skip) = (plan.id.clone(), state.skipped_ms.is_none());
            cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, _, cx| {
                let wipe = id.clone();
                this.order(|server| Ask::SkipWipe { server, wipe, skip });
                cx.notify();
            })
        };
        let edit = {
            let plan = plan.clone();
            cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, _, cx| {
                this.start_draft(plan.clone());
                cx.notify();
            })
        };
        let later: Vec<_> = (outlook.next_ms.iter().skip(1))
            .map(|at| when(&local(*at)))
            .collect();
        let small = |id: (&'static str, usize), text: &'static str| {
            calm(id, text).h(px(42.)).px(px(16.)).rounded(px(14.))
        };
        let warn = match sure {
            Some(Act::Run) => {
                Some("Şimdi yedek alınıp bu plan uygulanacak. Oyuncular varsa duyurulur.")
            }
            Some(Act::Delete) => Some("Plan silinecek. Dünyana dokunulmaz."),
            None => None,
        };
        let head = row()
            .gap(px(14.))
            .children(kinds(plan).into_iter().map(|kind| badge(kind, 40.)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(title(22., plan.name.clone()).truncate())
                    .when(!plan.about.is_empty(), |d| {
                        d.child(soft(14.5, plan.about.clone()).truncate())
                    }),
            )
            .child(switch(("wipe-on", i), on, c(LIME)).on_click(toggle));
        let dates = div()
            .relative()
            .children(next.map(|at| {
                row()
                    .items_end()
                    .gap(px(12.))
                    .child(bold(26., until(at, now_ms())).text_color(c(LIME)))
                    .child(soft(16., when(&local(at))).pb(px(3.)))
            }))
            .when(next.is_none(), |d| {
                d.child(soft(
                    16.,
                    match state.done {
                        0 => "Kapalı",
                        _ if plan.when.every == WipeEvery::Once => "Yapıldı",
                        _ => "Kapalı",
                    },
                ))
            })
            .when(!later.is_empty(), |d| {
                d.child(soft(14., format!("Sonra {}", later.join("; "))))
            })
            .children(state.skipped_ms.map(|at| {
                bold(14.5, format!("{} atlanacak", when(&local(at)))).text_color(c(AMBER))
            }));
        let words = story(plan, outlook);
        self.glass(30.)
            .relative()
            .p(px(26.))
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(head)
            .child(dates)
            .when(on, |d| d.child(soft(15.5, words[1..].join(" "))))
            .children(warn.map(|text| bold(15.5, text).text_color(c(AMBER))))
            .child(
                row()
                    .flex_wrap()
                    .child(small(("wipe-edit", i), "Düzenle").on_click(edit))
                    .when(on && next.is_some() || state.skipped_ms.is_some(), |d| {
                        d.child(
                            small(
                                ("wipe-skip", i),
                                match state.skipped_ms {
                                    Some(_) => "Atlamaktan vazgeç",
                                    None => "Sıradakini atla",
                                },
                            )
                            .on_click(skip),
                        )
                    })
                    .child(
                        small(
                            ("wipe-run", i),
                            match sure {
                                Some(Act::Run) => "Eminim, şimdi yap",
                                _ => "Şimdi yap",
                            },
                        )
                        .when(sure == Some(Act::Run), |d| d.bg(c(RED)))
                        .on_click(act(Act::Run)),
                    )
                    .child(
                        small(
                            ("wipe-delete", i),
                            match sure {
                                Some(Act::Delete) => "Evet, planı sil",
                                _ => "Sil",
                            },
                        )
                        .when(sure == Some(Act::Delete), |d| d.bg(c(RED)))
                        .on_click(act(Act::Delete)),
                    ),
            )
    }

    // ---- Adımlar ----

    fn draft_page(&self, draft: &Draft, window: &Window, cx: &mut Context<Self>) -> Div {
        let step = draft.step;
        let tabs = STEPS.iter().enumerate().map(|(i, &(name, glyph))| {
            div()
                .id(("wipe-step", i))
                .relative()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .gap(px(9.))
                .h(px(48.))
                .cursor_pointer()
                .taps()
                .when(i == step, |d| d.text_color(ink()))
                .when(i > step, |d| d.text_color(white(0.6)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.step_to(i);
                    cx.notify();
                }))
                .child(icon(
                    glyph,
                    19.,
                    if i == step {
                        ink()
                    } else {
                        white(if i > step { 0.6 } else { 1.0 })
                    },
                ))
                .child(bold(15.5, name).whitespace_nowrap())
        });
        let tabs = self.glass(24.).relative().p(px(6.)).child(
            div()
                .relative()
                .flex()
                .child(thumb("wipe-steps", step, STEPS.len(), gpui::white(), 18.))
                .children(tabs.collect::<Vec<_>>()),
        );
        let body = match step {
            0 => self.name_step(draft, window, cx),
            1 => self.parts_step(draft, window, cx),
            2 => self.maps_step(draft, window, cx),
            3 => self.time_step(draft, window, cx),
            _ => self.last_step(draft, cx),
        };
        let trouble = draft.seen.as_ref().and_then(|seen| seen.as_ref().err());
        let last = step + 1 == STEPS.len();
        let feet = row()
            .gap(px(10.))
            .when(step > 0, |d| {
                d.child(
                    calm("wipe-prev", "Önceki").on_click(cx.listener(move |this, _, _, cx| {
                        this.step_to(step - 1);
                        cx.notify();
                    })),
                )
            })
            .child(div().flex_1())
            .child(if last {
                go("wipe-save", "Planı kaydet")
                    .when(trouble.is_some(), |d| d.opacity(0.45))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.save_plan();
                        cx.notify();
                    }))
            } else {
                go("wipe-next", "Devam").on_click(cx.listener(move |this, _, _, cx| {
                    this.step_to(step + 1);
                    cx.notify();
                }))
            });
        // Yan sütun dar; yazı düğmelerin yanında değil üstünde durur.
        let feet = div()
            .relative()
            .flex()
            .flex_col()
            .gap(px(12.))
            .children(trouble.map(|why| bold(15., why.clone()).text_color(c(AMBER))))
            .child(feet);
        let page = self
            .glass(30.)
            .relative()
            .p(px(30.))
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(slide(body, ("wipe-body", step), draft.way));
        let columns = div().flex().items_start().gap(px(16.));
        let columns = if last {
            columns.child(page.flex_1().min_w_0().child(feet))
        } else {
            // Uzun adımda da düğmeler hep görünür.
            let side = div().w(px(330.)).flex_none().flex().flex_col().gap(px(16.));
            columns
                .child(page.flex_1().min_w_0())
                .child(side.child(self.side_card(draft)).child(feet))
        };
        div()
            .w_full()
            .max_w(px(1100.))
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(tabs)
            .child(columns)
    }

    /// Yandaki kart: seçtikçe değişen cümleler.
    fn side_card(&self, draft: &Draft) -> Div {
        let outlook = draft.preview().map(|seen| seen.outlook.clone());
        let words = outlook.map(|outlook| story(&draft.plan, &outlook));
        self.glass(30.)
            .relative()
            .p(px(24.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(bold(17., "Şöyle olacak"))
            .children(
                words
                    .unwrap_or_default()
                    .into_iter()
                    .map(|line| soft(15., line)),
            )
            .when(draft.seen.is_none(), |d| d.child(soft(15., "Bakılıyor…")))
    }

    fn box_for(
        &self,
        field: Field,
        hint: &'static str,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .relative()
            .flex_none()
            .w_full()
            .h(px(52.))
            .px(px(18.))
            .rounded(px(17.))
            .bg(white(0.13))
            .text_size(px(16.5))
            .child(self.input(field, hint, window, cx))
    }

    fn name_step(&self, draft: &Draft, window: &Window, cx: &mut Context<Self>) -> Div {
        step_body("Bu plana ne diyelim?", "Yalnız sen görürsün.")
            .child(self.box_for(Field::WipeName, "Haftalık wipe", window, cx))
            .child(self.box_for(
                Field::WipeAbout,
                "Açıklama, istersen: cuma günü turnuva var",
                window,
                cx,
            ))
            .child(
                row()
                    .justify_between()
                    .child(div().child(bold(16.5, "Plan açık olsun")).child(soft(
                        14.5,
                        "Kapalı plan durur, sırası gelince bir şey yapmaz.",
                    )))
                    .child(
                        switch("wipe-draft-on", draft.plan.on, c(LIME)).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.change_draft(|draft| draft.plan.on ^= true);
                                cx.notify();
                            },
                        )),
                    ),
            )
    }

    fn parts_step(&self, draft: &Draft, window: &Window, cx: &mut Context<Self>) -> Div {
        type Set = fn(&mut WipeParts);
        let parts = draft.plan.parts;
        let counted = |kind| {
            let groups = &draft.preview()?.groups;
            let WipeGroup { count, bytes, .. } = groups.iter().find(|g| g.kind == kind)?;
            Some(format!("{count} dosya, {}", megabytes(*bytes)))
        };
        let tile = |kind: WipeKind, about: &'static str, on: bool, set: Set| {
            let (.., name) = kind_look(kind);
            div()
                .id(name)
                .relative()
                .flex()
                .items_center()
                .gap(px(16.))
                .p(px(14.))
                .rounded(px(22.))
                .bg(white(if on { 0.18 } else { 0.08 }))
                .cursor_pointer()
                .taps()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.change_draft(|draft| set(&mut draft.plan.parts));
                    cx.notify();
                }))
                .child(badge(kind, 48.).when(!on, |d| d.opacity(0.45)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(bold(17., name))
                        .child(soft(14.5, about)),
                )
                .children(
                    counted(kind)
                        .filter(|_| on)
                        .map(|text| bold(14.5, text).text_color(white(0.85)).whitespace_nowrap()),
                )
                .child(switch((name, 0_usize), on, c(LIME)))
        };
        let often: [(Option<u32>, &str); 4] = [
            (Some(1), "Her seferinde"),
            (Some(2), "2'de bir"),
            (Some(4), "4'te bir"),
            (Some(8), "8'de bir"),
        ];
        let extra = draft.plan.extra.iter().enumerate().map(|(i, file)| {
            row()
                .p(px(8.))
                .pl(px(16.))
                .rounded(px(15.))
                .bg(white(0.1))
                .child(bold(15., file.clone()).flex_1().truncate())
                .child(
                    remove(("wipe-file", i)).on_click(cx.listener(move |this, _, _, cx| {
                        this.change_draft(|draft| {
                            if i < draft.plan.extra.len() {
                                draft.plan.extra.remove(i);
                            }
                        });
                        cx.notify();
                    })),
                )
        });
        let extra: Vec<_> = extra.collect();
        let listing = draft.preview().and_then(|seen| {
            let group = seen.groups.iter().find(|g| g.kind == WipeKind::Extra)?;
            let names: Vec<&str> = group.files.iter().take(4).map(String::as_str).collect();
            let more = group.count as usize - names.len();
            let more = match more {
                0 => String::new(),
                n => format!(" ve {n} dosya daha"),
            };
            Some(format!(
                "Şu an {} dosya, {}: {}{more}",
                group.count,
                megabytes(group.bytes),
                names.join(", ")
            ))
        });
        let missing =
            !draft.plan.extra.is_empty() && draft.preview().is_some() && listing.is_none();
        step_body("Neler silinsin?", "Yasaklar, yetkililer ve sunucu ayarları hep kalır.")
            .child(tile(
                WipeKind::World,
                "Harita, evler, eşyalar, ölümler, tabela resimleri",
                parts.world,
                |parts| parts.world ^= true,
            ))
            .child(tile(
                WipeKind::Blueprints,
                "Oyuncuların öğrendikleri",
                parts.blueprints_every.is_some(),
                |parts| {
                    parts.blueprints_every = match parts.blueprints_every {
                        Some(_) => None,
                        None => Some(1),
                    }
                },
            ))
            .when_some(parts.blueprints_every, |d, now| {
                d.child(row().children(often.into_iter().enumerate().map(
                    |(i, (value, label))| {
                        chip(("wipe-often", i), label, value == Some(now)).on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.change_draft(|draft| {
                                    draft.plan.parts.blueprints_every = value;
                                });
                                cx.notify();
                            },
                        ))
                    },
                )))
            })
            .child(tile(
                WipeKind::Clans,
                "Oyunun kendi klanları",
                parts.clans,
                |parts| parts.clans ^= true,
            ))
            .when(!parts.world, |d| {
                d.child(tile(
                    WipeKind::Players,
                    "Görevler, harita işaretleri. Dünyayla birlikte hep silinir",
                    parts.players,
                    |parts| parts.players ^= true,
                ))
            })
            .child(
                div()
                    .relative()
                    .child(bold(17., "Ek dosyalar"))
                    .child(soft(
                        14.5,
                        "Eklentilerin kayıtları gibi. Sunucunun klasörüne göre yaz, * birden çok dosyayı seçer.",
                    )),
            )
            .child(
                row()
                    .child(div().flex_1().min_w_0().child(self.box_for(Field::WipeFile, "oxide/data/Kits*.json", window, cx)))
                    .child(calm("wipe-add-file", "Ekle").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.add_file();
                            cx.notify();
                        },
                    ))),
            )
            .children(extra)
            .children(listing.map(|text| soft(14.5, text)))
            .when(missing, |d| {
                d.child(soft(14.5, "Şu an bu adda dosya yok; o gün varsa silinir."))
            })
    }

    fn maps_step(&self, draft: &Draft, window: &Window, cx: &mut Context<Self>) -> Div {
        if !draft.plan.parts.world {
            return step_body(
                "Harita aynı kalıyor",
                "Bu plan dünyayı silmiyor, o yüzden harita seçmene gerek yok. İstersen önceki adımda Dünya'yı aç.",
            );
        }
        let now = match draft.plan.maps {
            WipeMaps::Random { .. } => 0,
            WipeMaps::List { .. } => 1,
            WipeMaps::Same => 2,
        };
        let ways = ["Hep yeni", "Kendi listem", "Aynı harita"];
        let parts = ways.into_iter().enumerate().map(|(i, label)| {
            div()
                .id(label)
                .relative()
                .flex_1()
                .flex()
                .justify_center()
                .py(px(12.))
                .cursor_pointer()
                .taps()
                .when(i == now, |d| d.text_color(ink()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.change_draft(|draft| {
                        if i != now {
                            draft.plan.maps = match i {
                                0 => WipeMaps::Random { size: None },
                                1 => WipeMaps::List {
                                    maps: Vec::new(),
                                    shuffle: false,
                                },
                                _ => WipeMaps::Same,
                            };
                        }
                    });
                    cx.notify();
                }))
                .child(bold(16., label))
        });
        let parts: Vec<_> = parts.collect();
        let segments = div()
            .relative()
            .p(px(5.))
            .rounded(px(20.))
            .bg(white(0.12))
            .child(
                div()
                    .relative()
                    .flex()
                    .child(thumb("wipe-maps", now, 3, gpui::white(), 16.))
                    .children(parts),
            );
        let seed_box = self.box_for(Field::WipeMap, "Tohum ya da .map adresi", window, cx);
        let stepper = |size: u32, act: fn(&mut Draft, i32)| {
            let step = |id: &'static str, label: &'static str, by: i32| {
                chip(id, label, false)
                    .flex_none()
                    .w(px(46.))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.change_draft(|draft| act(draft, by));
                        cx.notify();
                    }))
            };
            row()
                .child(step("size-less", "−", -1))
                .child(bold(18., format!("{size} m")).w(px(82.)).text_center())
                .child(step("size-more", "+", 1))
        };
        let body = step_body(
            "Hangi haritayla açılsın?",
            "Dünya her silindiğinde sıradaki harita gelir.",
        )
        .child(segments);
        match &draft.plan.maps {
            WipeMaps::Same => body.child(soft(
                15.5,
                "Ada aynı kalır, üstündeki her şey silinir. Oyuncular yerleri bilir.",
            )),
            WipeMaps::Random { size } => {
                let own = size.is_some();
                body.child(soft(15.5, "Her wipe'ta tohum rastgele seçilir."))
                    .child(
                        row()
                            .justify_between()
                            .child(
                                div()
                                    .child(bold(16.5, "Boyu ben seçeyim"))
                                    .child(soft(14.5, "Kapalıysa şimdiki boy kalır.")),
                            )
                            .child(
                                row()
                                    .gap(px(16.))
                                    .children(size.map(|size| {
                                        stepper(size, |draft, by| {
                                            if let WipeMaps::Random { size: Some(size) } =
                                                &mut draft.plan.maps
                                            {
                                                *size = sized(*size, by);
                                            }
                                        })
                                    }))
                                    .child(switch("wipe-size", own, c(LIME)).on_click(
                                        cx.listener(move |this, _, _, cx| {
                                            this.change_draft(|draft| {
                                                draft.plan.maps = WipeMaps::Random {
                                                    size: (!own).then_some(USUAL_SIZE),
                                                };
                                            });
                                            cx.notify();
                                        }),
                                    )),
                            ),
                    )
            }
            WipeMaps::List { maps, shuffle } => {
                let shuffle = *shuffle;
                let next = draft.preview().and_then(|seen| seen.outlook.map.clone());
                let rows = maps.iter().enumerate().map(|(i, map)| {
                    let mine = next.as_ref() == Some(map);
                    row()
                        .p(px(8.))
                        .pl(px(16.))
                        .rounded(px(16.))
                        .bg(white(if mine { 0.2 } else { 0.1 }))
                        .child(
                            bold(15., format!("{}", i + 1))
                                .w(px(24.))
                                .text_color(white(0.6)),
                        )
                        .child(bold(16., map_name(map)).flex_1().truncate())
                        .when(mine, |d| d.child(bold(14., "Sıradaki").text_color(c(LIME))))
                        .when(i > 0, |d| {
                            d.child(
                                small_round(("wipe-map-up", i), "arrow-up", "Öne al").on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        this.change_draft(|draft| {
                                            if let WipeMaps::List { maps, .. } =
                                                &mut draft.plan.maps
                                                && i < maps.len()
                                            {
                                                maps.swap(i, i - 1);
                                            }
                                        });
                                        cx.notify();
                                    }),
                                ),
                            )
                        })
                        .child(remove(("wipe-map", i)).on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.change_draft(|draft| {
                                    if let WipeMaps::List { maps, .. } = &mut draft.plan.maps
                                        && i < maps.len()
                                    {
                                        maps.remove(i);
                                    }
                                });
                                cx.notify();
                            },
                        )))
                });
                let rows: Vec<_> = rows.collect();
                body.child(
                    row()
                        .child(div().flex_1().min_w_0().child(seed_box))
                        .child(stepper(draft.size, |draft, by| {
                            draft.size = sized(draft.size, by);
                        }))
                        .child(calm("wipe-add-map", "Ekle").on_click(cx.listener(
                            |this, _, _, cx| {
                                this.add_map();
                                cx.notify();
                            },
                        )))
                        .child(
                            calm("wipe-pick-map", "Dosya")
                                .on_click(cx.listener(|this, _, _, cx| this.pick_wipe_map(cx))),
                        ),
                )
                .child(soft(
                    14.5,
                    "Tohum kutusunu boş bırakırsan o sıra rastgele olur. Liste bitince başa döner.",
                ))
                .children(rows)
                .when(maps.len() > 1, |d| {
                    d.child(
                        row()
                            .justify_between()
                            .child(
                                div().child(bold(16.5, "Karışık sırayla")).child(soft(
                                    14.5,
                                    "Hepsi bir kez gelmeden hiçbiri yinelenmez.",
                                )),
                            )
                            .child(
                                switch("wipe-shuffle", shuffle, c(LIME)).on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.change_draft(|draft| {
                                            if let WipeMaps::List { shuffle, .. } =
                                                &mut draft.plan.maps
                                            {
                                                *shuffle ^= true;
                                            }
                                        });
                                        cx.notify();
                                    },
                                )),
                            ),
                    )
                })
            }
        }
    }

    fn time_step(&self, draft: &Draft, window: &Window, cx: &mut Context<Self>) -> Div {
        let when_ = &draft.plan.when;
        let every = when_.every;
        let kinds = EVERY.iter().enumerate().map(|(i, &(value, label))| {
            chip(("wipe-every", i), label, value == every).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.change_draft(|draft| {
                        let when = &mut draft.plan.when;
                        when.every = value;
                        if value == WipeEvery::Once && when.date.is_none() {
                            let day = Zoned::now().date().saturating_add(1.day());
                            when.date = Some((day.year(), day.month() as u8, day.day() as u8));
                            draft.month = day;
                        }
                    });
                    cx.notify();
                },
            ))
        });
        let kinds: Vec<_> = kinds.collect();
        let days = DAYS.iter().enumerate().map(|(i, label)| {
            let day = i as u8 + 1;
            chip(("wipe-day", i), *label, when_.day == day).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.change_draft(|draft| draft.plan.when.day = day);
                    cx.notify();
                },
            ))
        });
        let days: Vec<_> = days.collect();
        let step = |id: &'static str, label: &'static str, by: i32| {
            chip(id, label, false)
                .flex_none()
                .w(px(46.))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.change_draft(|draft| shift(&mut draft.plan.when, by));
                    cx.notify();
                }))
        };
        let clock = row()
            .child(div().flex_1().child(bold(16.5, "Saat")).child(soft(
                14.5,
                "Bu bilgisayarın saati, yaz saatinde de yerinde kalır.",
            )))
            .child(step("wipe-earlier", "−", -1))
            .child(
                bold(22., format!("{:02}.{:02}", when_.hour, when_.minute))
                    .w(px(80.))
                    .text_center(),
            )
            .child(step("wipe-later", "+", 1));
        let about = match every {
            WipeEvery::Weekly => "Her hafta aynı gün.",
            WipeEvery::Biweekly => {
                "Ayın birinci, üçüncü ve varsa beşinci haftasında; oyunun kendi sayacı da böyle sayar."
            }
            WipeEvery::Monthly => "Ayın ilk haftasında, seçtiğin gün.",
            WipeEvery::Forced => {
                "Ayın ilk perşembesi, Rust'ın zorunlu güncellemesi çıkınca. Saatini oyun belirler."
            }
            WipeEvery::Once => "Yalnız o gün; yapılınca plan kapanır.",
        };
        let dates = draft.preview().map(|seen| seen.outlook.next_ms.clone());
        let dates = dates
            .unwrap_or_default()
            .into_iter()
            .enumerate()
            .map(|(i, at)| {
                div()
                    .relative()
                    .flex_1()
                    .p(px(14.))
                    .rounded(px(18.))
                    .bg(white(if i == 0 { 0.2 } else { 0.1 }))
                    .child(bold(15.5, when(&local(at))))
                    .child(soft(14., until(at, now_ms())).when(i == 0, |d| d.text_color(c(LIME))))
            });
        let dates: Vec<_> = dates.collect();
        let warns = WARNS.iter().enumerate().map(|(i, &(minutes, label))| {
            let on = draft.plan.warn.contains(&minutes);
            chip(("wipe-warn", i), label, on).on_click(cx.listener(move |this, _, _, cx| {
                this.change_draft(|draft| flip(&mut draft.plan.warn, minutes));
                cx.notify();
            }))
        });
        let warns: Vec<_> = warns.collect();
        step_body("Ne zaman?", about)
            .child(row().children(kinds))
            .when(
                matches!(
                    every,
                    WipeEvery::Weekly | WipeEvery::Biweekly | WipeEvery::Monthly
                ),
                |d| d.child(row().children(days)),
            )
            .when(every == WipeEvery::Once, |d| d.child(self.calendar(draft, cx)))
            .when(every != WipeEvery::Forced, |d| d.child(clock))
            .when(!dates.is_empty(), |d| d.child(row().children(dates)))
            .child(soft(
                14.5,
                "O saatte bilgisayar ya da SliceGame kapalıysa o seferki atlanır, sonradan yapılmaz.",
            ))
            .child(bold(17., "Oyunculara ne kala söylensin?"))
            .child(row().children(warns))
            .child(self.box_for(
                Field::WipeSaid,
                "Kendi duyurun, istersen: {dakika} sonra yeni dünya!",
                window,
                cx,
            ))
    }

    /// Bir kerelik tarih için ay takvimi.
    fn calendar(&self, draft: &Draft, cx: &mut Context<Self>) -> Div {
        let (month, today) = (draft.month, Zoned::now().date());
        let turn = |id: &'static str, label: &'static str, by: i32| {
            chip(id, label, false)
                .flex_none()
                .w(px(46.))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.change_draft(|draft| {
                        let first = draft.month.first_of_month();
                        draft.month = first.checked_add(by.months()).unwrap_or(first);
                    });
                    cx.notify();
                }))
        };
        let chosen = draft.plan.when.date;
        let cell = |i: usize, day: Date| {
            let this_day = (day.year(), day.month() as u8, day.day() as u8);
            let (past, inside) = (day < today, day.month() == month.month());
            let on = chosen == Some(this_day);
            chip(("wipe-date", i), format!("{}", day.day()), on)
                .h(px(38.))
                .when(!on, |d| d.bg(white(if inside { 0.1 } else { 0.03 })))
                .when(past, |d| d.opacity(0.3).cursor_default())
                .when(!past, |d| {
                    d.on_click(cx.listener(move |this, _, _, cx| {
                        this.change_draft(|draft| {
                            draft.plan.when.date = Some(this_day);
                            draft.month = day;
                        });
                        cx.notify();
                    }))
                })
        };
        let name = format!("{} {}", MONTHS[month.month() as usize - 1], month.year());
        let days = weeks(month);
        div()
            .relative()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                row()
                    .child(bold(17., name).flex_1())
                    .child(turn("month-back", "‹", -1))
                    .child(turn("month-next", "›", 1)),
            )
            .child(
                row()
                    .gap(px(6.))
                    .children(DAYS.map(|day| soft(13.5, day).flex_1().text_center())),
            )
            .children(days.chunks(7).enumerate().map(|(week, days)| {
                let days = days.iter().enumerate();
                row().gap(px(6.)).children(
                    days.map(|(i, day)| cell(week * 7 + i, *day))
                        .collect::<Vec<_>>(),
                )
            }))
    }

    fn last_step(&self, draft: &Draft, cx: &mut Context<Self>) -> Div {
        let Some(seen) = draft.preview() else {
            let text = match &draft.seen {
                Some(Err(_)) => "Aşağıdaki yazıyı düzeltince burası dolar.",
                _ => "Bakılıyor…",
            };
            return step_body("Şöyle olacak", text);
        };
        let lines = story(&draft.plan, &seen.outlook);
        let groups = seen.groups.iter().map(|group| {
            let (.., name) = kind_look(group.kind);
            let files = SharedString::from(group.files.join("\n"));
            div()
                .id(name)
                .relative()
                .flex()
                .flex_1()
                .items_center()
                .gap(px(12.))
                .p(px(14.))
                .rounded(px(20.))
                .bg(white(0.1))
                .tooltip(tip(files))
                .child(badge(group.kind, 42.))
                .child(
                    div()
                        .min_w_0()
                        .child(bold(15.5, name).truncate())
                        .child(soft(
                            14.,
                            format!("{} dosya, {}", group.count, megabytes(group.bytes)),
                        )),
                )
        });
        let groups: Vec<_> = groups.collect();
        let none = groups.is_empty();
        step_body(
            "Şöyle olacak",
            "Kaydetmek hiçbir şeyi silmez; bunlar yalnız zamanı gelince yapılır.",
        )
        .child(div().relative().flex().flex_col().gap(px(8.)).children(
            lines.into_iter().enumerate().map(|(i, line)| {
                let size = if i < 3 { 20. } else { 16.5 };
                rise(
                    bold(size, line)
                        .relative()
                        .when(i >= 3, |d| d.text_color(white(0.8))),
                    ("wipe-line", i),
                    i,
                )
            }),
        ))
        .child(bold(17., "Bugün olsa gidecekler"))
        .when(!none, |d| d.child(row().flex_wrap().children(groups)))
        .when(none, |d| {
            d.child(soft(
                15.,
                "Şu an silinecek dosya yok: dünya henüz kurulmamış olabilir.",
            ))
        })
        .when(!draft.plan.on, |d| {
            d.child(
                row()
                    .child(bold(15.5, "Plan kapalı, açmadan çalışmaz.").text_color(c(AMBER)))
                    .child(
                        calm("wipe-turn-on", "Aç").on_click(cx.listener(|this, _, _, cx| {
                            this.change_draft(|draft| draft.plan.on = true);
                            cx.notify();
                        })),
                    ),
            )
        })
    }

    /// Süren sıfırlamanın ilerlemesi; yoksa `None`.
    pub fn wipe_work(&self) -> Option<Div> {
        let work = self.live.as_ref()?.backups.work.as_ref()?;
        Some(
            div()
                .relative()
                .child(soft(16., work.step.clone()))
                .child(bar(("wipe-bar", 1_usize), work.done, 12., c(LIME)).relative()),
        )
    }
}

fn step_body(head: &'static str, about: &'static str) -> Div {
    div().relative().flex().flex_col().gap(px(16.)).child(
        div()
            .relative()
            .child(title(28., head))
            .child(soft(15.5, about)),
    )
}

fn small_round(
    id: impl Into<gpui::ElementId>,
    glyph: &'static str,
    label: &'static str,
) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(36.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(px(12.))
        .bg(white(0.12))
        .cursor_pointer()
        .taps()
        .hover(|s| s.bg(white(0.24)))
        .tooltip(tip(label))
        .child(icon(glyph, 17., gpui::white()))
}

fn remove(id: impl Into<gpui::ElementId>) -> Stateful<Div> {
    small_round(id, "x", "Çıkar")
}

/// Sıradaki sıfırlama ve planı.
fn soonest(server: &Server) -> Option<(u64, &WipeState)> {
    let times = server.wipes.iter();
    let times = times.filter_map(|w| Some((*w.outlook.next_ms.first()?, w)));
    times.min_by_key(|(at, _)| *at)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> u64 {
        let local = text.parse::<jiff::civil::DateTime>().unwrap();
        let zoned = local.to_zoned(TimeZone::system()).unwrap();
        zoned.timestamp().as_millisecond() as u64
    }

    #[test]
    fn the_plan_reads_like_a_sentence() {
        let mut plan = usual();
        let mut outlook = WipeOutlook {
            next_ms: vec![at("2027-01-07T20:00")],
            map: Some(MapChoice::Made {
                seed: Some(12345),
                size: 4000,
            }),
            blueprints: false,
        };
        plan.maps = WipeMaps::List {
            maps: Vec::new(),
            shuffle: false,
        };
        assert_eq!(
            story(&plan, &outlook),
            [
                "7 Ocak Perşembe 20.00'de önce yedek alınır. Yedek alınamazsa hiçbir şey silinmez.",
                "Dünya silinir, blueprint'ler ve klanlar kalır.",
                "Sıradaki harita 4000 / 12345.",
                "Oyunculara 24 saat, 1 saat, 10 dk ve 1 dk kala haber verilir.",
            ]
        );
        // Öğrenilenlerin sırası gelmediyse söylenir; dünya durursa harita sözü edilmez.
        plan.parts = WipeParts {
            blueprints_every: Some(4),
            ..WipeParts::default()
        };
        plan.warn.clear();
        outlook.map = None;
        let words = story(&plan, &outlook);
        assert_eq!(words.len(), 2);
        assert!(words[1].contains("sırası gelmedi"), "{words:?}");
        outlook.blueprints = true;
        assert_eq!(
            story(&plan, &outlook)[1],
            "Blueprint'ler silinir, dünya, klanlar ve oyuncu durumları kalır."
        );
    }

    #[test]
    fn clocks_take_the_right_ending() {
        for (hour, minute, text) in [
            (20, 0, "20.00'de"),
            (19, 0, "19.00'da"),
            (0, 0, "00.00'da"),
            (3, 0, "03.00'te"),
            (10, 0, "10.00'da"),
            (21, 30, "21.30'da"),
            (6, 0, "06.00'da"),
            (17, 0, "17.00'de"),
        ] {
            assert_eq!(at_clock(hour, minute), text);
        }
    }

    #[test]
    fn small_steps_stay_in_range() {
        assert_eq!(
            (sized(1000, -1), sized(6000, 1), sized(4000, 1)),
            (1000, 6000, 4250)
        );
        let mut when = usual().when;
        shift(&mut when, 7);
        assert_eq!((when.hour, when.minute), (23, 30));
        shift(&mut when, 1);
        assert_eq!((when.hour, when.minute, when.day), (0, 0, 4));
        let mut warn = vec![60, 1];
        flip(&mut warn, 10);
        flip(&mut warn, 1);
        assert_eq!(warn, [60, 10]);
    }

    #[test]
    fn the_calendar_starts_on_monday() {
        let days = weeks(Date::new(2027, 1, 15).unwrap());
        assert_eq!(days.len(), 42);
        assert_eq!(days[0], Date::new(2026, 12, 28).unwrap());
        assert!(days.contains(&Date::new(2027, 1, 31).unwrap()));
    }

    #[test]
    fn a_map_is_a_seed_or_an_address() {
        let made = |seed| Ok(MapChoice::Made { seed, size: 3000 });
        assert_eq!(typed_map(" 777 ", 3000), made(Some(777)));
        assert_eq!(typed_map("", 3000), made(None));
        assert!(matches!(
            typed_map("https://a.b/c.map", 1),
            Ok(MapChoice::Url { .. })
        ));
        for bad in ["köy", "-1", "2147483648"] {
            assert!(typed_map(bad, 3000).is_err(), "{bad}");
        }
        let url = "https://a.b/x/ada.map?dl=1".into();
        assert_eq!(map_name(&MapChoice::Url { url }), "ada.map");
    }

    #[test]
    fn the_time_left_is_short() {
        let hour = 3_600_000;
        assert_eq!(until(hour, 0), "1 saat sonra");
        assert_eq!(until(47 * hour, 0), "47 saat sonra");
        assert_eq!(until(75 * hour, 0), "3 gün sonra");
        assert_eq!(until(5, 10), "şimdi");
        assert_eq!(
            (megabytes(1), megabytes(5_400_000_000)),
            ("1 KB".into(), "5,4 GB".into())
        );
    }
}
