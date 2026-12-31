//! Rust oyununun ayarları: PvE, çürüme, gün uzunluğu ve sunucu listesinde görünen yazılar.

use gpui::{
    AnyElement, Context, Div, FontWeight, IntoElement, Stateful, Window, div, prelude::*, px,
};
use slice_proto::{Ask, FrameworkKind, ModuleChange, Modules, RustSettings};

use crate::{
    icons::icon,
    live::Wait,
    shell::{Field, Page, Shell},
    sound::Taps,
    ui::{LIME, bold, c, pill, soft, switch, white},
};

type Get = fn(&RustSettings) -> Option<bool>;
type Set = fn(&mut RustSettings, bool);

/// (ad, kapalıyken, açıkken, simge, renk, oyunun varsayılanı, okuma, yazma)
type Choice = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    u32,
    bool,
    Get,
    Set,
);
const CHOICES: [Choice; 6] = [
    (
        "Yalnız bu bilgisayar",
        "Başka bilgisayardan da girilebilir",
        "Başka bilgisayardan girilemez",
        "lock",
        0x3E8E5A,
        false,
        |s| s.only_here,
        |s, v| s.only_here = Some(v),
    ),
    (
        "PvE",
        "Oyuncular birbirine zarar verir",
        "Oyuncular birbirine zarar veremez",
        "shield",
        0x3F7DF0,
        false,
        |s| s.pve,
        |s, v| s.pve = Some(v),
    ),
    (
        "Olaylar",
        "Helikopter, kargo ve hava desteği yok",
        "Helikopter, kargo ve hava desteği gelir",
        "fan",
        0xCE422B,
        true,
        |s| s.events,
        |s, v| s.events = Some(v),
    ),
    (
        "Radyasyon",
        "Önemli yerlerde radyasyon yok",
        "Önemli yerlerde koruyucu giysi gerekir",
        "radioactive",
        0xC9A227,
        true,
        |s| s.radiation,
        |s, v| s.radiation = Some(v),
    ),
    (
        "Bakım malzemesi",
        "Dolap malzeme istemez",
        "Dolapta malzeme biterse ev çürür",
        "toolbox",
        0xA8743A,
        true,
        |s| s.upkeep,
        |s, v| s.upkeep = Some(v),
    ),
    (
        "Gece ve gündüz",
        "Saat durur",
        "Saat işler",
        "sun-horizon",
        0xF08A2C,
        true,
        |s| s.time_passes,
        |s, v| s.time_passes = Some(v),
    ),
];

/// Artırılıp azaltılan değerler.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Dial {
    Day,
    Decay,
    Idle,
    Team,
}
const DIALS: [(Dial, &str, &str); 4] = [
    (Dial::Day, "Bir oyun günü", "Oyunun varsayılanı 80 dakika"),
    (
        Dial::Decay,
        "Çürüme hızı",
        "Evlerin bakımsız kalınca yıkılması",
    ),
    (Dial::Idle, "Boşta duranı at", "Kımıldamadan geçen süre"),
    (Dial::Team, "Takım sınırı", "Bir takımda en çok kişi"),
];

const DAYS: [u32; 10] = [10, 20, 30, 45, 60, 80, 120, 180, 240, 480];
const DECAYS: [f32; 8] = [0.0, 0.1, 0.25, 0.5, 1.0, 1.5, 2.0, 5.0];
const IDLES: [u32; 9] = [0, 5, 10, 15, 30, 45, 60, 120, 240];
const TEAMS: [u32; 11] = [0, 1, 2, 3, 4, 5, 6, 8, 10, 16, 32];

/// Listede bir ileri ya da geri. Listede olmayan değerden en yakın komşuya geçilir.
fn step<T: Copy + PartialOrd>(all: &[T], now: T, up: bool) -> T {
    let next = if up {
        all.iter().find(|v| **v > now)
    } else {
        all.iter().rev().find(|v| **v < now)
    };
    next.copied().unwrap_or(now)
}

fn turn(dial: Dial, now: &RustSettings, up: bool) -> RustSettings {
    let mut change = RustSettings::default();
    match dial {
        Dial::Day => change.day_minutes = Some(step(&DAYS, now.day_minutes.unwrap_or(80), up)),
        Dial::Decay => change.decay = Some(step(&DECAYS, now.decay.unwrap_or(1.0), up)),
        Dial::Idle => {
            change.idle_kick_minutes = Some(step(&IDLES, now.idle_kick_minutes.unwrap_or(30), up));
        }
        Dial::Team => change.max_team = Some(step(&TEAMS, now.max_team.unwrap_or(8), up)),
    }
    change
}

fn shown(dial: Dial, now: &RustSettings) -> String {
    let minutes = |m: u32| match (m / 60, m % 60) {
        (0, m) => format!("{m} dk"),
        (h, 0) => format!("{h} saat"),
        (h, m) => format!("{h} sa {m} dk"),
    };
    match dial {
        Dial::Day => minutes(now.day_minutes.unwrap_or(80)),
        Dial::Decay => match now.decay.unwrap_or(1.0) {
            0.0 => "Çürümez".into(),
            1.0 => "Normal".into(),
            v => times(v),
        },
        Dial::Idle => match now.idle_kick_minutes.unwrap_or(30) {
            0 => "Kapalı".into(),
            m => minutes(m),
        },
        Dial::Team => match now.max_team.unwrap_or(8) {
            0 => "Takım yok".into(),
            n => format!("{n} kişi"),
        },
    }
}

/// 1.5 → "1,5x".
fn times(value: f32) -> String {
    format!("{value}x").replace('.', ",")
}

/// Carbon'la gelen çarpanlar.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Boost {
    Gather,
    Stack,
}
const BOOSTS: [(Boost, &str, &str); 2] = [
    (Boost::Gather, "Toplama", "Odun, taş, hayvan ve ekin"),
    (Boost::Stack, "Eşya yığını", "Bir yığına sığan eşya"),
];
const TIMES: [f32; 9] = [1.0, 1.5, 2.0, 3.0, 5.0, 10.0, 20.0, 50.0, 100.0];

impl Boost {
    fn of(self, now: &Modules) -> f32 {
        match self {
            Self::Gather => now.gather,
            Self::Stack => now.stack,
        }
    }

    /// Yeni hâli ve yollanacak değişiklik.
    fn turn(self, mut now: Modules, up: bool) -> (Modules, ModuleChange) {
        let value = step(&TIMES, self.of(&now), up);
        let mut change = ModuleChange::default();
        match self {
            Self::Gather => (now.gather, change.gather) = (value, Some(value)),
            Self::Stack => (now.stack, change.stack) = (value, Some(value)),
        }
        (now, change)
    }
}

/// Adı, eksi ve artı düğmeleri, ortada değeri.
pub fn knob(
    name: &'static str,
    about: &'static str,
    value: String,
    turn: impl Fn(&mut Shell, bool) + Copy + 'static,
    cx: &mut Context<Shell>,
) -> Stateful<Div> {
    let part = |id: &'static str, label: &'static str, up: bool| {
        div()
            .id(id)
            .size(px(42.))
            .flex_none()
            .rounded(px(14.))
            .bg(white(0.14))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .taps()
            .hover(|s| s.bg(white(0.24)))
            .on_click(cx.listener(move |this, _, _, cx| {
                turn(this, up);
                cx.notify();
            }))
            .child(bold(19., label))
    };
    div()
        .id(name)
        .relative()
        .flex()
        .items_center()
        .gap(px(10.))
        .py(px(8.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(bold(17., name))
                .child(soft(14., about)),
        )
        .child(part("less", "−", false))
        .child(
            bold(17., value)
                .w(px(96.))
                .text_center()
                .whitespace_nowrap(),
        )
        .child(part("more", "+", true))
}

const WORDS: [(Field, &str, &str); 3] = [
    (Field::About, "Açıklama", "Sunucunu anlat"),
    (Field::Website, "Web sitesi ya da Discord", "https://"),
    (
        Field::Banner,
        "Kapak resminin adresi",
        "https://…/resim.jpg",
    ),
];

impl Shell {
    pub fn ask_rust(&mut self) {
        let Some(live) = &mut self.live else { return };
        if let Some(server) = live.current.clone() {
            live.ask(Ask::RustSettings { server }, Wait::RustSettings);
        }
    }

    fn has_carbon(&self) -> bool {
        self.live
            .as_ref()
            .is_some_and(|l| l.mods.has(FrameworkKind::Carbon))
    }

    pub fn ask_boosts(&mut self) {
        let carbon = self.has_carbon();
        let Some(live) = self.live.as_mut().filter(|_| carbon) else {
            return;
        };
        if let Some(server) = live.current.clone() {
            live.ask(Ask::Modules { server }, Wait::Boosts);
        }
    }

    fn boost(&mut self, boost: Boost, up: bool) {
        let Some(live) = &mut self.live else { return };
        let (Some(now), Some(server)) = (live.boosts, live.current.clone()) else {
            return;
        };
        let (next, change) = boost.turn(now, up);
        if next != now {
            // Açık sunucu geç yanıtlar; arka arkaya basınca sayı geride kalmasın.
            live.boosts = Some(next);
            live.ask(Ask::SetModules { server, change }, Wait::BoostSet);
        }
    }

    /// Servisin bildirdiği hâl; yazılar kutulara konur.
    pub fn take_rust(&mut self, settings: RustSettings) {
        type Read = fn(&RustSettings) -> &Option<String>;
        let texts: [(Field, Read); 3] = [
            (Field::About, |s| &s.description),
            (Field::Website, |s| &s.website),
            (Field::Banner, |s| &s.header_image),
        ];
        let old = self.live.as_ref().and_then(|l| l.rust.clone());
        for (field, read) in texts {
            // Başka bir ayar değişince yarım kalan yazı silinmesin.
            if old.as_ref().map(read) != Some(read(&settings)) {
                let text = read(&settings).clone().unwrap_or_default();
                self.texts[field as usize] = text.replace('\n', " ");
            }
        }
        if let Some(live) = &mut self.live {
            live.rust = Some(settings);
        }
    }

    fn set_rust(&mut self, change: RustSettings) {
        self.order(|server| Ask::SetRust { server, change });
    }

    fn save_words(&mut self) {
        let text = |field| Some(self.text(field).trim().to_owned());
        let change = RustSettings {
            description: text(Field::About),
            website: text(Field::Website),
            header_image: text(Field::Banner),
            ..RustSettings::default()
        };
        let links = [&change.website, &change.header_image];
        let good = |link: &&Option<String>| {
            let link = link.as_deref().unwrap_or_default();
            link.is_empty() || link.starts_with("https://") || link.starts_with("http://")
        };
        if !links.iter().all(good) {
            self.tell("Adresler https:// ile başlamalı");
            return;
        }
        self.set_rust(change);
        self.tell("Kaydedildi");
    }

    pub fn rust_game_page(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(now) = self.live.as_ref().and_then(|l| l.rust.as_ref()) else {
            return div().into_any_element();
        };
        let title = |text: &'static str| {
            div()
                .relative()
                .text_size(px(25.))
                .font_weight(FontWeight::BOLD)
                .child(text)
        };
        let card = || {
            self.glass(30.)
                .relative()
                .p(px(26.))
                .flex()
                .flex_col()
                .gap(px(10.))
        };
        let choices = CHOICES
            .iter()
            .map(|&(name, off, on, glyph, color, usual, get, set)| {
                let value = get(now).unwrap_or(usual);
                div()
                    .id(name)
                    .relative()
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .py(px(8.))
                    .cursor_pointer()
                    .taps()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let mut change = RustSettings::default();
                        set(&mut change, !value);
                        this.set_rust(change);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .size(px(44.))
                            .flex_none()
                            .rounded(px(14.))
                            .bg(c(color).opacity(if value { 1.0 } else { 0.35 }))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon(glyph, 23., gpui::white())),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(bold(17., name))
                            .child(soft(14., if value { on } else { off })),
                    )
                    .child(switch((name, 0_usize), value, c(LIME)))
            });
        let choices: Vec<_> = choices.collect();
        let dials = DIALS.iter().map(|&(dial, name, about)| {
            let turned = move |this: &mut Self, up: bool| {
                let now = this.live.as_ref().and_then(|l| l.rust.clone());
                this.set_rust(turn(dial, &now.unwrap_or_default(), up));
            };
            knob(name, about, shown(dial, now), turned, cx)
        });
        let dials: Vec<_> = dials.collect();
        let boosts = self.live.as_ref().and_then(|l| l.boosts);
        let boosts = boosts.filter(|_| self.has_carbon());
        let mods = self.live.as_ref().map(|l| &l.mods);
        let oxide = mods.is_some_and(|m| m.has(FrameworkKind::Oxide));
        let need = (!self.has_carbon()).then(|| {
            div()
                .relative()
                .flex()
                .flex_col()
                .gap(px(14.))
                .child(soft(
                    15.5,
                    if oxide {
                        "2x, 5x ayarı Carbon'la gelir. Oxide'da bunun için bir toplama eklentisi kurman gerekir."
                    } else {
                        "2x, 5x gibi toplama oranları için Carbon gerekir. Eklentiler sayfasından kurulur."
                    },
                ))
                .child(
                    pill("to-carbon", "Eklentilere git", white(0.16), gpui::white())
                        .relative()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.page = Page::Plugins;
                            cx.notify();
                        })),
                )
        });
        let boosts = boosts.map(|now| {
            BOOSTS.map(|(boost, name, about)| {
                let turned = move |this: &mut Self, up| this.boost(boost, up);
                knob(name, about, times(boost.of(&now)), turned, cx)
            })
        });
        let boosts = boosts.into_iter().flatten();
        let words = WORDS.iter().map(|&(field, name, hint)| {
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
        });
        let words: Vec<_> = words.collect();
        let column = || div().flex_1().min_w_0().flex().flex_col().gap(px(16.));
        let bar = self.restart_bar(cx).map(|bar| {
            let place = div().absolute().left_0().right_0().bottom(px(146.));
            place.flex().justify_center().child(bar.w(px(760.)))
        });
        let page = div()
            .id("rust-game")
            .absolute()
            .top(px(112.))
            .bottom(px(if bar.is_some() { 222. } else { 140. }))
            .left_0()
            .right_0()
            .px(px(32.))
            .overflow_y_scroll()
            .flex()
            .justify_center()
            .items_start()
            .child(
                div()
                    .w_full()
                    .max_w(px(1260.))
                    .flex()
                    .items_start()
                    .gap(px(16.))
                    .child(column().child(card().child(title("Oyun")).children(choices)))
                    .child(
                        column()
                            .child(
                                card()
                                    .child(title("Çarpanlar"))
                                    .children(boosts)
                                    .children(need),
                            )
                            .child(card().child(title("Hız ve sınırlar")).children(dials)),
                    )
                    .child(
                        column().child(
                            card()
                                .gap(px(16.))
                                .child(title("Sunucu listesinde"))
                                .children(words)
                                .child(
                                    pill("save-words", "Kaydet", c(LIME), c(0x10200A))
                                        .relative()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.save_words();
                                            cx.notify();
                                        })),
                                ),
                        ),
                    ),
            );
        div()
            .absolute()
            .inset_0()
            .child(page)
            .children(bar)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dials_walk_their_lists_and_stop_at_the_ends() {
        assert_eq!(step(&DAYS, 80, true), 120);
        assert_eq!(step(&DAYS, 480, true), 480);
        assert_eq!(step(&DAYS, 90, false), 80);
        assert_eq!(step(&DECAYS, 0.0, false), 0.0);
        let change = turn(Dial::Team, &RustSettings::default(), false);
        assert_eq!(change.max_team, Some(6));
        // Yalnızca çevrilen değer yollanır.
        assert_eq!(change.day_minutes, None);
    }

    #[test]
    fn a_boost_changes_only_itself() {
        let now = Modules {
            gather: 1.0,
            stack: 5.0,
        };
        let (next, change) = Boost::Gather.turn(now, true);
        assert_eq!((next.gather, next.stack), (1.5, 5.0));
        assert_eq!((change.gather, change.stack), (Some(1.5), None));
        assert_eq!(times(next.gather), "1,5x");
        // Oyunun kendi değerinin altına inilmez.
        assert_eq!(Boost::Gather.turn(now, false).0, now);
    }

    #[test]
    fn values_read_like_words() {
        let now = RustSettings {
            decay: Some(0.25),
            day_minutes: Some(120),
            idle_kick_minutes: Some(0),
            ..RustSettings::default()
        };
        assert_eq!(shown(Dial::Decay, &now), "0,25x");
        assert_eq!(shown(Dial::Day, &now), "2 saat");
        assert_eq!(shown(Dial::Idle, &now), "Kapalı");
        assert_eq!(shown(Dial::Team, &now), "8 kişi");
    }
}
