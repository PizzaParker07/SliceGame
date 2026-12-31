//! Ayarlar > Sunucu: bölümler ve Rust'ın harita, görünüş, Rust+ ve ek parametre kartları.

use gpui::{
    AnyElement, Context, Div, FontWeight, IntoElement, ObjectFit, PathPromptOptions, SharedString,
    Stateful, StyledImage, Window, div, img, prelude::*, px,
};
use slice_proto::{Ask, Change, Game, Gate, MapCheck, MapChoice, RustSettings, Server, State};

use crate::{
    art::Picture,
    icons::icon,
    live::Wait,
    motion::thumb,
    rustgame::knob,
    shell::{Field, Page, Shell},
    sound::Taps,
    ui::{AMBER, LIME, RED, bar, bold, c, ink, pill, soft, switch, white},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Section {
    #[default]
    General,
    World,
    Look,
    Access,
    Advanced,
}

const SECTIONS: [(Section, &str, &str, u32); 5] = [
    (Section::General, "Genel", "power", 0x4FAE4A),
    (Section::World, "Dünya", "map-trifold", 0x18A3A3),
    (Section::Look, "Görünüş", "storefront", 0x8A5CF0),
    (Section::Access, "Erişim", "wifi-high", 0x3F7DF0),
    (Section::Advanced, "Gelişmiş", "terminal-window", 0x5B6067),
];

/// Dünyanın geleceği yer, onaylanmadan önce.
#[derive(Clone, Debug)]
pub struct MapDraft {
    /// 0: oyun üretir, 1: adres, 2: bu bilgisayardaki dosya.
    kind: usize,
    size: u32,
    plans: bool,
    sure: bool,
    file: Option<String>,
    /// Denetlenen harita ve sonucu. Adres sonradan değişirse geçersizdir.
    checked: Option<(MapChoice, Result<MapCheck, SharedString>)>,
    /// Servisten yanıt bekleniyor.
    asking: bool,
}

impl Default for MapDraft {
    fn default() -> Self {
        Self {
            kind: 0,
            size: 3000,
            plans: false,
            sure: false,
            file: None,
            checked: None,
            asking: false,
        }
    }
}

impl MapDraft {
    /// Şimdiki haritanın boyuyla başlar.
    pub fn of(server: &Server) -> Self {
        Self {
            size: server.world_size.unwrap_or(3000),
            ..Self::default()
        }
    }
}

/// Oyuncuların göreceği resmin önizlemesi.
#[derive(Clone, Default)]
pub struct Preview {
    url: String,
    /// `None`: bekleniyor. `Some(None)`: açılmadı.
    pub picture: Option<Option<Picture>>,
}

const SIZES: [u32; 11] = [
    1000, 1500, 2000, 2500, 3000, 3500, 4000, 4500, 5000, 5500, 6000,
];
const SAVES: [u32; 8] = [60, 120, 300, 600, 900, 1200, 1800, 3600];

/// Listede bir ileri ya da geri.
fn step(all: &[u32], now: u32, up: bool) -> u32 {
    let next = if up {
        all.iter().find(|v| **v > now)
    } else {
        all.iter().rev().find(|v| **v < now)
    };
    next.copied().unwrap_or(now)
}

fn megabytes(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1_048_576.0).replace('.', ",")
}

/// Haritanın bir satırlık anlatımı.
fn told(map: &MapChoice) -> String {
    match map {
        MapChoice::Made { seed, size } => match seed {
            Some(seed) => format!("Oyunun ürettiği harita, {size} metre, tohum {seed}"),
            None => format!("Oyunun ürettiği harita, {size} metre"),
        },
        MapChoice::Url { url } => format!("Hazır harita: {url}"),
        MapChoice::File { path } => format!("Bilgisayardan seçilen harita: {path}"),
    }
}

/// Rust+'ın durumu ve dikkat isteyip istemediği.
fn companion(
    on: bool,
    here: bool,
    running: bool,
    port: u16,
    now: Option<&slice_proto::Companion>,
) -> (String, bool) {
    if here {
        return (
            "\"Yalnız bu bilgisayar\" açıkken Rust+ kullanılamaz.".into(),
            false,
        );
    }
    if !on {
        return (
            "Kapalı. Oyuna etkisi yok; telefondaki Rust+ uygulaması bu sunucuya bağlanamaz.".into(),
            false,
        );
    }
    let Some(now) = now.filter(|_| running) else {
        return (
            format!("Sunucu bir sonraki açılışında {port} portunu (TCP) açacak."),
            false,
        );
    };
    match (now.reached, &now.gate) {
        (Some(true), _) => (
            "Çalışıyor. Telefonunu eşleştirmek için oyunda Esc'e basıp Rust+'ı seç.".into(),
            false,
        ),
        (Some(false), Gate::Shut) => (
            format!(
                "Facepunch bu sunucuya internetten ulaşamadı, Rust+ bu açılışta kapalı. Oyuna etkisi yok. \
                 \"İnternetten girilsin\"i aç ya da modemde {} (TCP) portunu bu bilgisayara yönlendir.",
                now.port
            ),
            true,
        ),
        (Some(false), _) => (
            format!(
                "Facepunch bu sunucuya internetten ulaşamadı, Rust+ bu açılışta kapalı. Oyuna etkisi yok. \
                 Modemde {} (TCP) portunu ve bilgisayarının güvenlik duvarını denetle.",
                now.port
            ),
            true,
        ),
        (None, _) => (
            "Facepunch bağlantıyı deniyor, bir iki dakika sürebilir.".into(),
            false,
        ),
    }
}

fn title(text: &'static str) -> Div {
    div()
        .relative()
        .text_size(px(25.))
        .font_weight(FontWeight::BOLD)
        .child(text)
}

impl Shell {
    /// Bu oyunda bölümün içinde bir şey var mı?
    fn has_section(&self, section: Section) -> bool {
        self.on_rust() || !matches!(section, Section::World | Section::Look)
    }

    /// Gösterilen bölüm.
    pub fn section(&self) -> Section {
        match self.has_section(self.section) {
            true => self.section,
            false => Section::General,
        }
    }

    pub fn section_list(&self, cx: &mut Context<Self>) -> Div {
        let now = self.section();
        let rows = SECTIONS
            .iter()
            .filter(|(section, ..)| self.has_section(*section));
        let rows = rows.map(|&(section, name, glyph, color)| {
            let on = section == now;
            div()
                .id(name)
                .relative()
                .flex()
                .items_center()
                .gap(px(12.))
                .p(px(9.))
                .rounded(px(18.))
                .cursor_pointer()
                .taps()
                .when(on, |d| d.bg(white(0.2)))
                .hover(|s| s.bg(white(if on { 0.2 } else { 0.1 })))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.section = section;
                    cx.notify();
                }))
                .child(
                    div()
                        .size(px(36.))
                        .flex_none()
                        .rounded(px(12.))
                        .bg(c(color))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(glyph, 19., gpui::white())),
                )
                .child(bold(16., name))
        });
        let rows: Vec<_> = rows.collect();
        self.glass(28.)
            .relative()
            .flex_none()
            .w(px(188.))
            .p(px(9.))
            .flex()
            .flex_col()
            .gap(px(4.))
            .children(rows)
    }

    fn option_sheet(&self) -> Div {
        self.glass(30.)
            .relative()
            .p(px(28.))
            .flex()
            .flex_col()
            .gap(px(14.))
    }

    fn typed(
        &self,
        name: &'static str,
        field: Field,
        hint: &'static str,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        div().relative().child(bold(16., name).mb(px(7.))).child(
            div()
                .h(px(50.))
                .px(px(18.))
                .rounded(px(16.))
                .bg(white(0.13))
                .text_size(px(16.))
                .overflow_hidden()
                .child(self.input(field, hint, window, cx)),
        )
    }

    fn save_rust(&mut self, change: RustSettings) {
        self.order(|server| Ask::SetRust { server, change });
    }

    // ---- Dünya ----

    /// Yazılanlara göre istenen harita.
    fn wanted_map(&self) -> Result<MapChoice, &'static str> {
        let draft = &self.map_draft;
        match draft.kind {
            0 => {
                let typed = self.text(Field::MapSeed).trim();
                let seed = typed.parse::<u32>().ok().filter(|n| *n <= i32::MAX as u32);
                if !typed.is_empty() && seed.is_none() {
                    return Err("Tohum 0 ile 2147483647 arasında bir sayı olmalı");
                }
                let size = draft.size;
                Ok(MapChoice::Made { seed, size })
            }
            1 => match self.text(Field::MapUrl).trim() {
                "" => Err("Haritanın adresini yaz"),
                url => Ok(MapChoice::Url { url: url.into() }),
            },
            _ => match &draft.file {
                Some(path) => Ok(MapChoice::File { path: path.clone() }),
                None => Err("Önce harita dosyasını seç"),
            },
        }
    }

    pub fn check_map(&mut self) {
        let map = match self.wanted_map() {
            Ok(map) => map,
            Err(why) => return self.tell(why),
        };
        self.map_draft.asking = true;
        self.map_draft.checked = None;
        if let Some(live) = &mut self.live {
            live.ask(Ask::CheckMap { map: map.clone() }, Wait::MapCheck(map));
        }
    }

    pub fn map_checked(&mut self, map: MapChoice, result: Result<MapCheck, SharedString>) {
        self.map_draft.asking = false;
        self.map_draft.checked = Some((map, result));
    }

    /// Harita değiştirme isteği kabul edildi ya da geri çevrildi.
    pub fn map_set(&mut self, done: bool) {
        self.map_draft.asking = false;
        self.map_draft.sure = false;
        if done {
            let server = self.live.as_ref().and_then(|l| l.server());
            self.map_draft = server.map(MapDraft::of).unwrap_or_default();
            self.take_text(Field::MapSeed);
            self.take_text(Field::MapUrl);
        }
    }

    fn change_map(&mut self) {
        let map = match self.wanted_map() {
            Ok(map) => map,
            Err(why) => return self.tell(why),
        };
        self.map_draft.asking = true;
        let blueprints = self.map_draft.plans;
        let Some(live) = &mut self.live else { return };
        if let Some(server) = live.current.clone() {
            let ask = Ask::SetMap {
                server,
                map,
                blueprints,
            };
            live.ask(ask, Wait::MapSet);
        }
    }

    fn pick_map(&mut self, cx: &mut Context<Self>) {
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
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                match path.to_str() {
                    Some(path) => {
                        this.map_draft.file = Some(path.to_owned());
                        this.check_map();
                    }
                    None => this.tell("Dosyanın adı okunamıyor"),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn map_card(&self, server: &Server, window: &Window, cx: &mut Context<Self>) -> Div {
        let draft = &self.map_draft;
        let now = server.map.as_ref().map(told).unwrap_or_default();
        let card = self
            .option_sheet()
            .child(title("Harita"))
            .child(soft(15., now).truncate());
        let work = self.live.as_ref().and_then(|l| l.backups.work.as_ref());
        if let Some(work) = work {
            return card
                .child(soft(16., work.step.clone()))
                .child(bar(("map-bar", 1_usize), work.done, 12., c(LIME)).relative());
        }
        let kinds = ["Oyun üretsin", "Adresten", "Dosyadan"];
        let parts = kinds.into_iter().enumerate().map(|(i, label)| {
            div()
                .id(label)
                .relative()
                .flex_1()
                .flex()
                .justify_center()
                .py(px(11.))
                .rounded(px(15.))
                .cursor_pointer()
                .taps()
                .when(draft.kind == i, |d| d.text_color(ink()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.map_draft.kind = i;
                    this.map_draft.sure = false;
                    cx.notify();
                }))
                .child(bold(15., label))
        });
        let parts: Vec<_> = parts.collect();
        let picker = div()
            .relative()
            .p(px(5.))
            .rounded(px(19.))
            .bg(white(0.12))
            .child(
                div()
                    .relative()
                    .flex()
                    .child(thumb("map-kind", draft.kind, 3, gpui::white(), 15.))
                    .children(parts),
            );
        let wanted = self.wanted_map().ok();
        let checked = draft.checked.as_ref();
        let checked = checked.filter(|(map, _)| wanted.as_ref() == Some(map));
        let good = draft.kind == 0 || checked.is_some_and(|(_, result)| result.is_ok());
        let card = card.child(picker);
        let card = match draft.kind {
            0 => card
                .child(knob(
                    "Harita boyu",
                    "Büyük harita daha çok bellek ister",
                    format!("{} m", draft.size),
                    |this: &mut Self, up| {
                        this.map_draft.size = step(&SIZES, this.map_draft.size, up);
                        this.map_draft.sure = false;
                    },
                    cx,
                ))
                .child(self.typed("Tohum", Field::MapSeed, "Boş bırakırsan rastgele", window, cx)),
            1 => card
                .child(self.typed(
                    "Haritanın adresi",
                    Field::MapUrl,
                    "https://…/harita.map",
                    window,
                    cx,
                ))
                .child(soft(
                    14.5,
                    "Oyuncular da haritayı bu adresten indirir. Adres herkese açık olmalı ve dosyanın kendisini indirmeli.",
                ))
                .child(
                    pill("check-map", "Haritayı denetle", white(0.16), gpui::white())
                        .relative()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.check_map();
                            cx.notify();
                        })),
                ),
            _ => card
                .child(
                    pill("pick-map", "Dosyayı seç", white(0.16), gpui::white())
                        .relative()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.pick_map(cx);
                            cx.notify();
                        })),
                )
                .child(soft(
                    14.5,
                    "Arkadaşların bu haritayı indiremeyebilir. Herkes girsin istiyorsan dosyayı internete yükle ve \"Adresten\"i seç.",
                )),
        };
        let result = checked.map(|(_, result)| match result {
            Ok(check) => bold(
                15.5,
                format!(
                    "{}: {} metre, {}",
                    check.name,
                    check.size,
                    megabytes(check.bytes)
                ),
            )
            .text_color(c(LIME)),
            Err(why) => bold(15.5, why.clone()).text_color(c(AMBER)),
        });
        let card = card
            .children(draft.asking.then(|| soft(15.5, "Haritaya bakılıyor")))
            .children(result)
            .child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(bold(16., "Öğrenilen planlar da silinsin"))
                    .child(
                        switch("map-plans", draft.plans, c(LIME)).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.map_draft.plans ^= true;
                                this.map_draft.sure = false;
                                cx.notify();
                            },
                        )),
                    ),
            );
        let sure = draft.sure && good;
        card.when(sure, |d| {
            d.child(
                bold(
                    15.5,
                    "Bu dünya silinir: evler, eşyalar ve ölümler gider. Önce yedeği alınır, istersen Yedekler'den geri dönersin. Sunucu açıksa kapanıp yeni haritayla açılır.",
                )
                .text_color(c(AMBER)),
            )
        })
        .child(
            pill(
                "set-map",
                if sure {
                    "Eminim, yeni dünyayı kur"
                } else {
                    "Haritayı değiştir"
                },
                if sure { c(RED) } else { white(0.16) },
                gpui::white(),
            )
            .relative()
            .when(!good || draft.asking, |d| d.opacity(0.4))
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.map_draft.asking {
                    // Yanıt bekleniyor.
                } else if !good {
                    this.tell("Önce haritayı denetle");
                } else if sure {
                    this.change_map();
                } else if let Err(why) = this.wanted_map() {
                    this.tell(why);
                } else {
                    this.map_draft.sure = true;
                }
                cx.notify();
            })),
        )
    }

    pub fn saving_card(&self, cx: &mut Context<Self>) -> Div {
        let now = self.live.as_ref().and_then(|l| l.rust.as_ref());
        let seconds = now.and_then(|now| now.save_seconds).unwrap_or(600);
        self.option_sheet().child(title("Kayıt")).child(knob(
            "Dünyayı kaydet",
            "Sık kaydetmek anlık takılma yapabilir",
            format!("{} dk", seconds.div_ceil(60)),
            |this: &mut Self, up| {
                let now = this.live.as_ref().and_then(|l| l.rust.as_ref());
                let now = now.and_then(|now| now.save_seconds).unwrap_or(600);
                this.save_rust(RustSettings {
                    save_seconds: Some(step(&SAVES, now, up)),
                    ..RustSettings::default()
                });
            },
            cx,
        ))
    }

    // ---- Görünüş ----

    /// Adresi değişen resmi ister.
    pub fn ask_previews(&mut self) {
        let Some(live) = &mut self.live else { return };
        let (Some(server), Some(rust)) = (live.current.clone(), live.rust.as_ref()) else {
            return;
        };
        let urls = [&rust.logo_image, &rust.header_image];
        for (i, url) in urls.into_iter().enumerate() {
            let url = url.clone().unwrap_or_default();
            if self.previews[i].url != url {
                self.previews[i] = Preview {
                    picture: url.is_empty().then_some(None),
                    url,
                };
                if self.previews[i].picture.is_none() {
                    live.link.look_picture(server.clone(), i == 0);
                }
            }
        }
    }

    pub fn words_card(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        self.option_sheet()
            .gap(px(16.))
            .child(title("Sunucu listesinde"))
            .child(self.typed("Açıklama", Field::About, "Sunucunu anlat", window, cx))
            .child(self.typed(
                "Web sitesi ya da Discord",
                Field::Website,
                "https://",
                window,
                cx,
            ))
            .child(self.typed(
                "Logonun adresi",
                Field::Logo,
                "https://…/logo.png",
                window,
                cx,
            ))
            .child(self.typed(
                "Kapak resminin adresi",
                Field::Banner,
                "https://…/resim.jpg",
                window,
                cx,
            ))
            .child(
                pill("save-words", "Kaydet", c(LIME), c(0x10200A))
                    .relative()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.save_words();
                        cx.notify();
                    })),
            )
    }

    /// Oyuncunun göreceği hâli.
    pub fn preview_card(&self, server: &Server) -> Div {
        let shown = |i: usize, hint: &'static str| -> AnyElement {
            let Preview { url, picture } = &self.previews[i];
            let word = match picture {
                Some(Some(picture)) => {
                    // Kutu taşanı köşeden kesmez, resmin kendisi yuvarlanır.
                    return img(picture.clone())
                        .size_full()
                        .object_fit(ObjectFit::Cover)
                        .rounded(px([42., 20.][i]))
                        .into_any_element();
                }
                _ if url.is_empty() => hint,
                Some(None) => "Açılmadı",
                None => "Yükleniyor",
            };
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_center()
                .child(soft(14., word))
                .into_any_element()
        };
        let rust = self.live.as_ref().and_then(|l| l.rust.as_ref());
        let about = rust.and_then(|r| r.description.clone()).unwrap_or_default();
        let about = match about.is_empty() {
            true => "Açıklama yok".to_owned(),
            false => about,
        };
        self.option_sheet()
            .child(title("Oyuncuların göreceği"))
            .child(
                div()
                    .relative()
                    .w_full()
                    // Servis resmi 2:1 kırpar.
                    .aspect_ratio(2.)
                    .rounded(px(20.))
                    .overflow_hidden()
                    .bg(white(0.1))
                    .child(shown(1, "Kapak resmi yok")),
            )
            .child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .child(
                        div()
                            .size(px(84.))
                            .flex_none()
                            .rounded_full()
                            .overflow_hidden()
                            .bg(white(0.1))
                            .child(shown(0, "Logo yok")),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(bold(19., server.name.clone()).truncate())
                            .child(soft(14.5, about)),
                    ),
            )
            .child(soft(
                14.,
                "Logo kare, 256×256; oyunda yuvarlak görünür. Kapak 1024×512. İkisi de herkese açık bir adreste durmalı.",
            ))
    }

    // ---- Erişim ----

    fn row_switch(
        &self,
        name: &'static str,
        about: impl Into<SharedString>,
        on: bool,
        set: impl Fn(&mut Self) + 'static,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id(name)
            .relative()
            .flex()
            .items_center()
            .gap(px(14.))
            .cursor_pointer()
            .taps()
            .on_click(cx.listener(move |this, _, _, cx| {
                set(this);
                cx.notify();
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(bold(17., name))
                    .child(soft(14.5, about)),
            )
            .child(switch((name, 0_usize), on, c(LIME)))
    }

    pub fn here_card(&self, cx: &mut Context<Self>) -> Div {
        let now = self.live.as_ref().and_then(|l| l.rust.as_ref());
        let on = now.and_then(|now| now.only_here) == Some(true);
        let about = match on {
            true => "Başka bilgisayardan girilemez",
            false => "Başka bilgisayardan da girilebilir",
        };
        self.option_sheet().child(self.row_switch(
            "Yalnız bu bilgisayar",
            about,
            on,
            move |this| {
                this.save_rust(RustSettings {
                    only_here: Some(!on),
                    ..RustSettings::default()
                });
            },
            cx,
        ))
    }

    pub fn save_plus_port(&mut self) {
        let typed = self.text(Field::PlusPort).trim().parse::<u16>();
        let Ok(port) = typed
            .map_err(drop)
            .and_then(|p| if p < 10_000 { Err(()) } else { Ok(p) })
        else {
            return self.tell("Rust+ portu 10000 ile 65535 arasında olmalı");
        };
        self.save_rust(RustSettings {
            rust_plus_port: Some(port),
            ..RustSettings::default()
        });
        self.tell("Kaydedildi");
    }

    pub fn plus_card(&self, server: &Server, window: &Window, cx: &mut Context<Self>) -> Div {
        let live = self.live.as_ref();
        let now = live.and_then(|l| l.rust.clone()).unwrap_or_default();
        let on = now.rust_plus == Some(true);
        let here = now.only_here == Some(true);
        let port = now.rust_plus_port.unwrap_or(28_082);
        let running = matches!(server.state, State::Running { .. });
        let reach = live.and_then(|l| l.reach.as_ref());
        let link = reach.and_then(|r| r.companion.as_ref());
        let (about, alert) = companion(on, here, running, port, link);
        let typed = self.text(Field::PlusPort).trim() != port.to_string();
        self.option_sheet()
            .child(title("Rust+"))
            .child(self.row_switch(
                "Telefon uygulaması bağlansın",
                "Haritayı, takım sohbetini ve alarmları telefondan gösterir",
                on,
                move |this| {
                    this.save_rust(RustSettings {
                        rust_plus: Some(!on),
                        ..RustSettings::default()
                    });
                },
                cx,
            ))
            .child(
                div()
                    .relative()
                    .flex()
                    .gap(px(9.))
                    .when(alert, |d| {
                        d.child(icon("shield-warning", 18., c(AMBER)).flex_none())
                    })
                    .child(soft(14.5, about).flex_1().min_w_0()),
            )
            .when(on, |d| {
                d.child(self.typed("Port (TCP)", Field::PlusPort, "28082", window, cx))
                    .when(typed, |d| {
                        d.child(
                            pill("save-port", "Portu kaydet", white(0.16), gpui::white())
                                .relative()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.save_plus_port();
                                    cx.notify();
                                })),
                        )
                    })
            })
    }

    // ---- Gelişmiş ----

    pub fn save_extra(&mut self) {
        let extra = Some(self.text(Field::Extra).trim().to_owned());
        let change = Change {
            extra,
            ..Change::default()
        };
        let Some(live) = &mut self.live else { return };
        if let Some(server) = live.current.clone() {
            live.ask(Ask::Configure { server, change }, Wait::ExtraSet);
        }
    }

    pub fn extra_card(&self, server: &Server, window: &Window, cx: &mut Context<Self>) -> Div {
        let rust = server.game == Game::Rust;
        let (hint, about) = if rust {
            (
                "+server.tickrate 20",
                "Her ayar +ad değer biçiminde yazılır, aralarına boşluk konur. Ayarlar'da yeri olanlar ve SliceGame'in yönettiği port, parola gibi ayarlar buradan değişmez.",
            )
        } else {
            (
                "-XX:+UseZGC",
                "Java'ya verilecek seçenekler. Java'nın tanımadığı bir seçenek kaydedilmez. Belleği Genel bölümünden değiştir.",
            )
        };
        self.option_sheet()
            .child(title("Ek başlangıç parametreleri"))
            .child(soft(14.5, about))
            .child(self.typed("Parametreler", Field::Extra, hint, window, cx))
            .children((self.extra_wrong.clone()).map(|why| bold(15.5, why).text_color(c(AMBER))))
            .child(
                pill("save-extra", "Kaydet", c(LIME), c(0x10200A))
                    .relative()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.save_extra();
                        cx.notify();
                    })),
            )
            .child(soft(14., "Sunucu yeniden başlayınca geçerli olur."))
    }

    pub fn framework_card(&self, cx: &mut Context<Self>) -> Div {
        self.option_sheet()
            .child(title("Eklenti çatısı"))
            .child(soft(
                14.5,
                "Sunucunun eklenti çalıştırması için gereken program Eklentiler sayfasından kurulur ve kaldırılır.",
            ))
            .child(
                pill("to-framework", "Eklentilere git", white(0.16), gpui::white())
                    .relative()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.page = Page::Plugins;
                        cx.notify();
                    })),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use slice_proto::Companion;

    #[test]
    fn a_map_reads_like_a_sentence() {
        let made = |seed| MapChoice::Made { seed, size: 3000 };
        assert_eq!(told(&made(None)), "Oyunun ürettiği harita, 3000 metre");
        assert!(told(&made(Some(7))).ends_with("tohum 7"));
        assert_eq!(megabytes(1_592_888), "1,5 MB");
        assert_eq!(step(&SIZES, 3000, true), 3500);
        assert_eq!(step(&SIZES, 6000, true), 6000);
        assert_eq!(step(&SAVES, 600, false), 300);
    }

    #[test]
    fn rust_plus_never_scares() {
        let link = |reached, gate| Companion {
            port: 28_082,
            gate,
            reached,
        };
        let say =
            |on, here, link: Option<Companion>| companion(on, here, true, 28_082, link.as_ref());
        let (text, alert) = say(false, false, None);
        assert!(text.contains("Oyuna etkisi yok") && !alert);
        let (text, alert) = say(true, false, Some(link(Some(false), Gate::Shut)));
        assert!(text.contains("28082") && text.contains("Oyuna etkisi yok") && alert);
        assert!(!say(true, false, Some(link(Some(true), Gate::Open))).1);
        assert!(say(true, true, None).0.contains("kullanılamaz"));
        assert!(say(true, false, None).0.contains("bir sonraki"));
    }
}
