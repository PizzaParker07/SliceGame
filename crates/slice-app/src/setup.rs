//! Gerçek sunucunun ekranları: kurulum, EULA, açıp kapama, sunucu seçici ve ayarlar.

use gpui::{
    AnyElement, Context, Div, FontWeight, IntoElement, MouseButton, MouseDownEvent, SharedString,
    Stateful, Window, div, prelude::*, px,
};
use slice_proto::{Ask, Game, MapChoice, Software, State};

use crate::{
    game::SOFTWARE,
    game::{install_step, newer, suggested},
    icons::icon,
    live::{Live, MEMORY, NO_STEAM, RUST_DRAFT, RUST_SIZE, RUST_SLOTS, Status, TRIAL},
    motion::{TIGHT, filled, rise},
    options::Section,
    shell::{Field, Grab, Page, Shell},
    sound::Taps,
    ui::{AMBER, LIME, RED, bar, bold, c, ink, pill, soft, switch, tip, white},
};

const RUST_ABOUT: &str = "Hayatta kalma. Haritası kurduğun boyda, her sunucuda başka";
const RUST_NEEDS: &str = if TRIAL {
    "Deneysel: Mac'te eklenti ve özellik denemek içindir. Rust'ın Mac sunucusu olmadığından Windows sunucusu Wine adlı ayrı programla açılır. Yaklaşık 9 GB yer ister."
} else {
    "Diskte yaklaşık 6 GB yer ve 12 GB boş bellek ister. Harita büyüdükçe bellek de artar."
};
/// Tıklayınca kopyalanan bilgi.
fn copy_row(
    name: &'static str,
    text: String,
    told: &'static str,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let copy = text.clone();
    div()
        .id(name)
        .relative()
        .flex()
        .justify_between()
        .gap(px(12.))
        .px(px(16.))
        .py(px(11.))
        .rounded(px(15.))
        .bg(white(0.1))
        .cursor_pointer()
        .taps()
        .hover(|s| s.bg(white(0.18)))
        .tooltip(tip("Kopyala"))
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(copy.clone()));
            this.tell(told);
            cx.notify();
        }))
        .child(bold(15., name).flex_none())
        .child(soft(15., text).truncate())
}

/// Adı, açıklaması ve anahtarı olan satır.
fn toggle(
    name: &'static str,
    about: &'static str,
    on: bool,
    set: fn(&mut Live, bool),
    cx: &mut Context<Shell>,
) -> Div {
    let row = div()
        .id(name)
        .relative()
        .flex()
        .items_center()
        .gap(px(14.))
        .cursor_pointer()
        .taps()
        .on_click(cx.listener(move |this, _, _, cx| {
            if let Some(live) = &mut this.live {
                set(live, !on);
            }
            cx.notify();
        }))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(bold(16., name))
                .child(soft(14., about)),
        )
        .child(switch((name, 0_usize), on, c(LIME)));
    div().child(row)
}

const EULA: &str = "https://www.minecraft.net/eula";

pub fn state_word(state: &State) -> &'static str {
    match state {
        State::Installing { .. } => "Kuruluyor",
        State::NeedsEula => "Onayını bekliyor",
        State::Stopped => "Kapalı",
        State::Starting { .. } => "Açılıyor",
        State::Running { .. } => "Açık",
        State::Stopping => "Kapanıyor",
        State::Crashed { .. } => "Beklenmedik şekilde kapandı",
        State::Failed { .. } => "Kurulum tamamlanamadı",
    }
}

fn state_color(state: &State) -> u32 {
    match state {
        State::Running { .. } => LIME,
        State::Crashed { .. } | State::Failed { .. } => RED,
        State::Stopped => 0x9AA196,
        _ => AMBER,
    }
}

fn title(size: f32, text: impl Into<SharedString>) -> Div {
    div()
        .relative()
        .text_size(px(size))
        .line_height(px(size * 1.15))
        .font_weight(FontWeight::BOLD)
        .child(text.into())
}
fn note(text: impl Into<SharedString>) -> Div {
    div()
        .relative()
        .text_size(px(16.))
        .line_height(px(23.))
        .text_color(white(0.78))
        .child(text.into())
}
fn go(id: &'static str, text: impl Into<SharedString>, accent: gpui::Hsla) -> Stateful<Div> {
    pill(id, text, accent, c(0x10200A))
        .relative()
        .h(px(58.))
        .text_size(px(18.))
}
fn calm(id: &'static str, text: impl Into<SharedString>) -> Stateful<Div> {
    pill(id, text, white(0.14), gpui::white()).relative()
}
fn middle(card: impl IntoElement) -> AnyElement {
    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .child(card)
        .into_any_element()
}

impl Shell {
    /// Dock ve harita gösterilebilir mi?
    pub fn ready(&self) -> bool {
        self.live.is_none() || self.real()
    }

    /// Sunucu yokken görünen tek ekran.
    pub fn front_page(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(live) = &self.live else {
            return div().into_any_element();
        };
        let sample = calm("sample", "Örneği gez").on_click(cx.listener(|this, _, _, cx| {
            this.go_sample();
            cx.notify();
        }));
        if matches!(live.status, Status::Old) {
            let card = self
                .glass(30.)
                .relative()
                .w(px(500.))
                .p(px(34.))
                .flex()
                .flex_col()
                .gap(px(14.))
                .child(title(30., "Eski sürüm hâlâ çalışıyor"))
                .child(note(
                    "Önceki SliceGame arka planda açık bir sunucuyu yönetiyor. Bu sürüme geçmek için sunucunun kapanması gerekiyor. Dünyan kaydedilir, içerideki oyuncular düşer.",
                ))
                .child(
                    go("take-over", "Sunucuyu kapat ve geç", c(LIME)).on_click(cx.listener(
                        |this, _, _, cx| {
                            if let Some(live) = &mut this.live {
                                live.link.take_over();
                                live.status = Status::Trouble("Sunucu kaydedilip kapatılıyor.".into());
                            }
                            cx.notify();
                        },
                    )),
                )
                .child(sample);
            let place = div().absolute().inset_0().pr(px(76.));
            let place = place.flex().items_center().justify_end();
            return place.child(rise(card, "old", 0)).into_any_element();
        }
        if !live.known {
            let trouble = match &live.status {
                Status::Trouble(why) => Some(why.clone()),
                _ => None,
            };
            let lost = trouble.is_some();
            let card = self
                .glass(30.)
                .relative()
                .w(px(460.))
                .p(px(34.))
                .flex()
                .flex_col()
                .gap(px(14.))
                .child(title(
                    30.,
                    if lost {
                        "Servise ulaşılamadı"
                    } else {
                        "Hazırlanıyor"
                    },
                ))
                .child(note(
                    trouble.unwrap_or("Sunucularını yöneten servis başlatılıyor.".into()),
                ))
                .when(lost, |d| {
                    d.child(note("Yeniden deneniyor. Bu sırada örneği gezebilirsin."))
                        .child(sample)
                });
            return middle(card);
        }
        let creating = live.creating;
        let door = live.draft_door;
        let some = !live.servers.is_empty();
        let software = live.draft_software;
        let versions = live.versions.get(&software).map(Vec::as_slice);
        let picked = live.draft_version.as_deref();
        let about = SOFTWARE
            .iter()
            .find(|s| s.0 == software)
            .map_or(("Rust", RUST_ABOUT), |s| (s.1, s.2));
        let rust = software == Software::Facepunch;
        let games = [
            (Game::Minecraft, "Minecraft", 0x4FAE4A),
            (Game::Rust, "Rust", 0xCE422B),
        ]
        .map(|(game, name, color)| {
            let on = rust == (game == Game::Rust);
            div()
                .id(name)
                .relative()
                .px(px(20.))
                .py(px(10.))
                .rounded(px(15.))
                .bg(if on {
                    c(color)
                } else {
                    gpui::black().opacity(0.35)
                })
                .cursor_pointer()
                .taps()
                .hover(|s| s.opacity(0.88))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.pick_game(game);
                    cx.notify();
                }))
                .child(bold(16.5, name))
        });
        let blank = || {
            div()
                .relative()
                .flex_1()
                .min_w_0()
                .h(px(54.))
                .px(px(18.))
                .rounded(px(17.))
                .bg(white(0.13))
                .text_size(px(17.))
        };
        let name = div()
            .flex()
            .gap(px(9.))
            .child(blank().child(self.input(Field::Name, "Sunucunun adı", window, cx)))
            .child(blank().child(self.input(Field::Seed, "Tohum, istersen", window, cx)));
        let pick = self.version_picker(
            versions,
            picked,
            |this, id| {
                if let Some(live) = &mut this.live {
                    live.draft_version = Some(id)
                }
            },
            cx,
        );
        let create = go(
            "create",
            if creating {
                "Başlatılıyor"
            } else {
                "Sunucuyu kur"
            },
            c(LIME),
        )
        .flex_1()
        .when(creating, |d| d.opacity(0.6))
        .on_click(cx.listener(|this, _, _, cx| {
            this.create_server();
            cx.notify();
        }));
        let other = if some {
            calm("back", "Vazgeç").on_click(cx.listener(|this, _, _, cx| {
                if let Some(live) = &mut this.live {
                    live.setup = false;
                }
                cx.notify();
            }))
        } else {
            sample
        };
        let row = |order: usize, part: Div| {
            rise(part.relative().flex_none(), ("setup", order), order + 1)
        };
        let form = div()
            .id("setup")
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(15.))
            .child(row(
                0,
                title(
                    32.,
                    if some {
                        "Yeni sunucu"
                    } else {
                        "İlk sunucunu kur"
                    },
                ),
            ))
            .when(!rust, |d| {
                d.child(row(1, self.software_picker(software, cx)))
                    .child(row(
                        2,
                        div().child(bold(16., "Sürüm").mb(px(9.))).child(pick),
                    ))
            })
            .child(row(3, name))
            .child(row(4, self.drafts(rust, true, cx)))
            .when(rust, |d| d.child(row(5, note(RUST_NEEDS))))
            .when(rust, |d| {
                d.child(row(
                    6,
                    toggle(
                        "Yalnız bu bilgisayar",
                        "Açıkken başka bilgisayardan girilemez. Eklenti denerken uygundur.",
                        live.draft_here,
                        |live, on| live.draft_here = on,
                        cx,
                    ),
                ))
            })
            .when(rust && TRIAL, |d| {
                d.child(row(
                    7,
                    toggle(
                        "Wine'ın inmesine izin veriyorum",
                        "Gcenx'in GitHub'daki paketi. Apple'ın onayından geçmemiştir, SliceGame'in klasöründe durur.",
                        live.draft_wine,
                        |live, on| live.draft_wine = on,
                        cx,
                    ),
                ))
            })
            .when(!rust, |d| {
                d.child(row(
                    5,
                    self.door(
                        door,
                        |this, value| {
                            if let Some(live) = &mut this.live {
                                live.draft_door = value
                            }
                        },
                        cx,
                    ),
                ))
            });
        // Düğme kısa pencerede de hep görünür; yalnızca üstü kayar.
        let card = self
            .glass(34.)
            .relative()
            .w(px(520.))
            .max_h(px(self.area.1 - 112.0))
            .px(px(28.))
            .py(px(24.))
            .flex()
            .flex_col()
            .gap(px(15.))
            .child(form)
            .child(row(
                6,
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(create)
                    .child(other.h(px(58.))),
            ));
        let words = div()
            .relative()
            .child(
                div()
                    .relative()
                    .text_size(px(62.))
                    .line_height(px(68.))
                    .font_weight(FontWeight::BOLD)
                    .child(about.0),
            )
            .child(bold(18., about.1).opacity(0.92));
        div()
            .absolute()
            .inset_0()
            .child(
                div()
                    .absolute()
                    .left(px(56.))
                    .bottom(px(48.))
                    // Dar pencerede yazı kartın altına girmesin.
                    .w(px((self.area.0 - 660.0).clamp(240.0, 560.0)))
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .child(div().flex().gap(px(8.)).children(games))
                    .child(rise(words, about.0, 0)),
            )
            .child(
                div()
                    .absolute()
                    .top(px(88.))
                    .bottom(px(20.))
                    .right(px(56.))
                    .flex()
                    .items_center()
                    .child(rise(card, "setup-card", 0)),
            )
            .into_any_element()
    }

    /// Kişi sayısı, sonra Minecraft'ta bellek, kurulan Rust sunucusunda harita boyu.
    fn drafts(&self, rust: bool, new: bool, cx: &mut Context<Self>) -> Div {
        let live = self.live.as_ref();
        let (slots, memory) = live.map_or((20, 4096), |l| l.draft);
        let size = live.map_or(RUST_DRAFT.0, |l| l.draft_size);
        let share = |value: u32, [least, most]: [u32; 2]| {
            value.saturating_sub(least) as f32 / (most - least) as f32
        };
        let gigabytes = format!("{:.1} GB", memory as f32 / 1024.0)
            .replace(".0 ", " ")
            .replace('.', ",");
        let most = if rust { RUST_SLOTS } else { 100.0 };
        let mut rows = vec![(
            0,
            "En çok kişi",
            slots.to_string(),
            slots as f32 / most,
            0x7DDB4F,
        )];
        if !rust {
            rows.push((1, "Bellek", gigabytes, share(memory, MEMORY), 0x8FB4FF));
        } else if new {
            let text = format!("{size} metre");
            rows.push((2, "Harita boyu", text, share(size, RUST_SIZE), 0xF2A65A));
        }
        div()
            .relative()
            .flex()
            .flex_col()
            .gap(px(16.))
            .children(rows.into_iter().map(|(i, label, value, part, color)| {
                div()
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .mb(px(9.))
                            .child(bold(16., label))
                            .child(bold(16., value)),
                    )
                    .child(
                        div()
                            .id(("draft", i))
                            .relative()
                            .h(px(34.))
                            .rounded(px(12.))
                            .bg(white(0.13))
                            .cursor_pointer()
                            .taps()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                                    this.grab = Some(Grab::Draft(i));
                                    this.drag(e.position, cx);
                                }),
                            )
                            .child(self.track(i))
                            .child(filled(
                                div().h_full().min_w(px(24.)).rounded(px(12.)).bg(c(color)),
                                "fill",
                                part,
                                TIGHT,
                            )),
                    )
            }))
    }

    fn act(
        &self,
        button: Stateful<Div>,
        ask: fn(slice_proto::ServerId) -> Ask,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        button.on_click(cx.listener(move |this, _, _, cx| {
            if let Some(live) = &mut this.live {
                live.send(ask);
            }
            cx.notify();
        }))
    }

    /// Sunucu açık değilken haritanın ortasında ne yapılacağını söyler.
    pub fn state_card(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let server = self.live.as_ref()?.server()?;
        // Haritası olan kapalı sunucu gezilebilir: kart yerine altta ince bir şerit durur.
        if self.charted() && matches!(server.state, State::Stopped) {
            let open = self.act(
                go("start", "Sunucuyu aç", c(LIME))
                    .h(px(46.))
                    .text_size(px(16.)),
                |server| Ask::Start { server },
                cx,
            );
            let strip = self
                .glass(24.)
                .relative()
                .flex()
                .items_center()
                .gap(px(20.))
                .pl(px(24.))
                .pr(px(9.))
                .py(px(9.))
                .child(bold(16., format!("{} kapalı", server.name)).relative())
                .child(open);
            let place = div().absolute().left_0().right_0().bottom(px(146.));
            let place = place.flex().justify_center();
            return Some(place.child(rise(strip, "closed", 0)).into_any_element());
        }
        if self.charted() && server.steam == Some(false) {
            let strip = self
                .glass(24.)
                .relative()
                .flex()
                .items_center()
                .gap(px(16.))
                .px(px(22.))
                .py(px(13.))
                .child(div().relative().child(icon("shield-warning", 26., c(AMBER))))
                .child(
                    div()
                        .relative()
                        .child(bold(16., NO_STEAM))
                        .child(soft(
                            14.,
                            "İnternetini, antivirüsünü ve güvenlik duvarını denetle. Bağlanınca bu yazı kalkar.",
                        )),
                );
            let place = div().absolute().left_0().right_0().bottom(px(146.));
            let place = place.flex().justify_center();
            return Some(place.child(rise(strip, "no-steam", 0)).into_any_element());
        }
        let accent = c(LIME);
        let card = self
            .glass(32.)
            .relative()
            .w(px(480.))
            .p(px(32.))
            .flex()
            .flex_col()
            .gap(px(15.));
        let mut start = |label| {
            self.act(
                go("start", label, accent),
                |server| Ask::Start { server },
                cx,
            )
        };
        let card = match &server.state {
            // Dünya henüz üretilmedi: harita gelene kadar ada durur.
            State::Running { .. } if !self.charted() => card
                .child(title(30., "Harita hazırlanıyor"))
                .child(note("Dünya okunuyor. Harita birazdan burada görünecek.")),
            State::Running { .. } => return None,
            State::Installing { step, done } => card
                .child(title(30., format!("{} kuruluyor", server.name)))
                .child(note(install_step(step).to_string()))
                .child(bar(("install-bar", 1_usize), *done, 12., accent).relative())
                .child(self.act(calm("cancel", "Vazgeç"), |server| Ask::CancelInstall { server }, cx)),
            State::NeedsEula => card
                .child(title(30., "Bir onay gerekiyor"))
                .child(note(
                    "Minecraft sunucusu açmak için Mojang'ın son kullanıcı sözleşmesini (EULA) kabul etmen gerekiyor. Bunu senin yerine kimse yapamaz.",
                ))
                .child(calm("read", "Sözleşmeyi oku").on_click(|_, _, cx| cx.open_url(EULA)))
                .child(self.act(go("accept", "Okudum, kabul ediyorum", accent), |server| Ask::AcceptEula { server }, cx)),
            State::Stopped => card
                .child(title(30., format!("{} kapalı", server.name)))
                .child(note(format!("{}, {} portu", server.version, server.port)))
                .child(start("Sunucuyu aç")),
            State::Starting { step } => card
                .child(title(30., format!("{} açılıyor", server.name)))
                .children(step.clone().map(|step| bold(17., step)))
                .child(note(match server.game {
                    Game::Minecraft => "İlk açılışta dünya üretildiği için biraz uzun sürebilir.",
                    Game::Rust => "Rust sunucusu ağır açılır. İlk açılışta harita üretildiği için birkaç dakika sürebilir.",
                }))
                .child(calm("console", "Konsola bak").on_click(cx.listener(|this, _, _, cx| {
                    this.page = Page::Console;
                    cx.notify();
                }))),
            State::Stopping => card
                .child(title(30., format!("{} kapanıyor", server.name)))
                .child(note("Dünya kaydediliyor.")),
            State::Crashed { reason } | State::Failed { reason } => card
                .child(title(30., state_word(&server.state)))
                .child(note(reason.clone()))
                .child(start("Yeniden dene"))
                .child(calm("console", "Konsola bak").on_click(cx.listener(|this, _, _, cx| {
                    this.page = Page::Console;
                    cx.notify();
                }))),
        };
        let key = SharedString::from(format!("{}-{}", server.id.0, state_word(&server.state)));
        let card = rise(card, key, 0);
        // Ada soldayken kart kurulum panelinin yerinde durur.
        Some(if self.scenic() {
            div()
                .absolute()
                .top(px(70.))
                .bottom(px(130.))
                .right(px(84.))
                .flex()
                .items_center()
                .child(card)
                .into_any_element()
        } else {
            middle(card)
        })
    }

    /// Başlığa basınca açılan sunucu listesi.
    pub fn server_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let line = |id: SharedString| {
            div()
                .id(id)
                .relative()
                .flex()
                .items_center()
                .gap(px(13.))
                .px(px(14.))
                .py(px(12.))
                .rounded(px(18.))
                .cursor_pointer()
                .taps()
                .hover(|s| s.bg(white(0.14)))
        };
        let group = |name| {
            div()
                .relative()
                .px(px(14.))
                .pt(px(8.))
                .pb(px(4.))
                .child(soft(13.5, name))
        };
        let live = self.live.as_ref();
        let servers = live.map(|l| l.servers.clone()).unwrap_or_default();
        let rows = |game| {
            let servers = servers.clone().into_iter().filter(move |s| s.game == game);
            let rows = servers.map(|server| {
                let on = live.and_then(|l| l.current.as_ref()) == Some(&server.id);
                let id = server.id.clone();
                line(format!("server-{}", id.0).into())
                    .when(on, |d| d.bg(white(0.12)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_server(id.clone());
                        cx.notify();
                    }))
                    .child(
                        div()
                            .size(px(11.))
                            .flex_none()
                            .rounded_full()
                            .bg(c(state_color(&server.state))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(bold(17., server.name.clone()).truncate())
                            .child(soft(
                                14.,
                                format!("{}, {}", state_word(&server.state), server.version),
                            )),
                    )
            });
            rows.map(|row| row.flex_none()).collect::<Vec<_>>()
        };
        let panel = self
            .glass(26.)
            .relative()
            .w(px(330.))
            .p(px(10.))
            .when(live.is_none(), |d| {
                d.child(
                    line("own".into())
                        .child(icon("house-line", 22., gpui::white()))
                        .child(bold(16., "Kendi sunucularım"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.go_live();
                            this.picker = false;
                            cx.notify();
                        })),
                )
            })
            .child(
                div()
                    .id("servers")
                    .relative()
                    .flex()
                    .flex_col()
                    .max_h(px((self.area.1 - 420.).max(180.)))
                    .overflow_y_scroll()
                    .children([(Game::Minecraft, "Minecraft"), (Game::Rust, "Rust")].map(
                        |(game, name)| {
                            let rows = rows(game);
                            let some = !rows.is_empty();
                            div()
                                .flex_none()
                                .when(some, |d| d.child(group(name)))
                                .children(rows)
                        },
                    )),
            )
            .when(live.is_some(), |d| {
                d.child(
                    line("new".into())
                        .child(icon("plus", 22., gpui::white()))
                        .child(bold(16., "Yeni sunucu"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.picker = false;
                            if let Some(live) = &mut this.live {
                                live.setup = true;
                                live.draft = (20, 4096);
                            }
                            cx.notify();
                        })),
                )
            });
        div()
            .id("picker")
            .occlude()
            .absolute()
            .inset_0()
            .on_click(cx.listener(|this, _, _, cx| {
                this.picker = false;
                cx.notify();
            }))
            .child(
                div()
                    .absolute()
                    .left(px(28.))
                    .top(px(100.))
                    .child(rise(panel, "menu", 0)),
            )
            .into_any_element()
    }

    pub fn server_page(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(server) = self.live.as_ref().and_then(|l| l.server()) else {
            return div().into_any_element();
        };
        let accent = self.accent();
        let running = matches!(server.state, State::Running { .. });
        let closed = matches!(
            server.state,
            State::Stopped | State::Crashed { .. } | State::Failed { .. } | State::NeedsEula
        );
        let left = self
            .glass(30.)
            .relative()
            .p(px(28.))
            .flex()
            .flex_col()
            .gap(px(24.))
            .child(title(25., "Kapasite"))
            .child(self.drafts(server.game == Game::Rust, false, cx))
            .child(
                go("save", "Kaydet", accent).on_click(cx.listener(|this, _, _, cx| {
                    this.save_draft();
                    cx.notify();
                })),
            )
            .child(note(
                "Açık sunucuda değişiklik yeniden başlatınca geçerli olur.",
            ));
        // Rust'ta izin listesi eklenti ister.
        let guests = (server.game == Game::Minecraft)
            .then(|| self.guests_card(server.invite_only, window, cx));
        // Hazır haritanın tohumu yoktur.
        let made = !matches!(
            server.map,
            Some(MapChoice::Url { .. } | MapChoice::File { .. })
        );
        let seed = server.seed.clone().filter(|_| made);
        let seed = seed.map(|seed| copy_row("Tohum", seed, "Tohum kopyalandı", cx));
        let invite = self.invite_card(server, cx);
        let power = self
            .glass(30.)
            .relative()
            .p(px(30.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .justify_between()
                    .mb(px(6.))
                    .child(title(25., state_word(&server.state)))
                    .child(soft(16., format!("Port {}", server.port))),
            )
            .children(seed)
            .when(running, |d| {
                d.child(self.act(
                    calm("restart", "Yeniden başlat"),
                    |server| Ask::Restart { server },
                    cx,
                ))
                .child(self.act(
                    pill("stop", "Sunucuyu kapat", c(RED), gpui::white()).relative(),
                    |server| Ask::Stop { server },
                    cx,
                ))
            })
            .when(closed && server.state != State::NeedsEula, |d| {
                d.child(self.act(
                    go("start", "Sunucuyu aç", accent),
                    |server| Ask::Start { server },
                    cx,
                ))
            });
        let versions = self
            .live
            .as_ref()
            .and_then(|l| l.versions.get(&server.software));
        let ahead = versions
            .map(|v| newer(v, &server.minecraft))
            .unwrap_or_default();
        let target = self
            .live
            .as_ref()
            .and_then(|l| l.upgrade.clone())
            .or_else(|| suggested(ahead).map(|v| v.id.clone()));
        let move_up = target
            .filter(|_| closed && !ahead.is_empty())
            .map(|version| {
                let label = format!("{version} sürümüne geç");
                self.glass(30.)
                    .relative()
                    .p(px(30.))
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(title(25., "Sürüm"))
                    .child(self.version_picker(
                        Some(ahead),
                        Some(&version),
                        |this, id| {
                            if let Some(live) = &mut this.live {
                                live.upgrade = Some(id)
                            }
                        },
                        cx,
                    ))
                    .child(note(
                        "Önce yedek alınır. Eski sürüme ancak yedekle dönülür.",
                    ))
                    .child(
                        calm("upgrade", label).on_click(cx.listener(move |this, _, _, cx| {
                            let version = Some(version.clone());
                            this.order(|server| Ask::Update { server, version });
                            cx.notify();
                        })),
                    )
            });
        let refresh = (server.game == Game::Rust && closed).then(|| {
            self.glass(30.)
                .relative()
                .p(px(30.))
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(title(25., "Oyunu güncelle"))
                .when(server.outdated == Some(true), |d| {
                    d.child(bold(16., "Yeni sürüm çıktı!").text_color(c(AMBER)))
                })
                .when(server.outdated == Some(false), |d| {
                    d.child(bold(16., "Sunucun güncel.").text_color(c(LIME)))
                })
                .child(note(
                    "Rust güncellenince oyuncular eski sunucuya giremez. Bütün Rust sunucuların kapalı olmalı; önce hepsinin yedeği alınır.",
                ))
                .when(!self.refreshing, |d| {
                    d.child(calm("refresh", "Steam'den güncelle").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.refreshing = true;
                            cx.notify();
                        },
                    )))
                })
                .when(self.refreshing, |d| {
                    d.child(
                        bold(
                            15.5,
                            "Bazı güncellemeler dünyayı sıfırlar: evler ve eşyalar gider, eski yedek de yeni sürümde açılmaz. Bunu önceden bilemiyoruz.",
                        )
                        .text_color(c(AMBER)),
                    )
                    .child(
                        pill("refresh-now", "Anladım, güncelle", c(RED), gpui::white())
                            .relative()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.refreshing = false;
                                this.order(|server| Ask::Update {
                                    server,
                                    version: None,
                                });
                                cx.notify();
                            })),
                    )
                    .child(calm("refresh-not", "Vazgeç").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.refreshing = false;
                            cx.notify();
                        },
                    )))
                })
        });
        let wipe = (server.game == Game::Rust).then(|| self.wipe_card(window, cx));
        let staff = self.staff_card(window, cx);
        let restarts = self.restart_plan_card(server, cx);
        let plan = (server.game == Game::Rust).then(|| self.wipe_plan_card(server, cx));
        let typed = self.text(Field::Erase) == server.name;
        let erase = self
            .glass(30.)
            .relative()
            .p(px(30.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(title(25., "Sunucuyu sil"))
            .child(note(
                "Dünya ve bütün dosyalar silinir. Aldığın yedekler bilgisayarında kalır. Önce sunucu kapalı olmalı.",
            ))
            .when(closed && !self.erasing, |d| {
                d.child(calm("erase", "Silmek istiyorum").on_click(cx.listener(
                    |this, _, _, cx| {
                        this.erasing = true;
                        cx.notify();
                    },
                )))
            })
            .when(closed && self.erasing, |d| {
                d.child(note(format!(
                    "Onaylamak için sunucunun adını yaz: {}",
                    server.name
                )))
                .child(
                    div()
                        .relative()
                        .h(px(54.))
                        .px(px(20.))
                        .rounded(px(17.))
                        .bg(gpui::white())
                        .text_color(ink())
                        .text_size(px(17.))
                        .child(self.input(Field::Erase, "", window, cx)),
                )
                .child(
                    pill("erase-now", "Kalıcı olarak sil", c(RED), gpui::white())
                        .relative()
                        .when(!typed, |d| d.opacity(0.4))
                        .on_click(cx.listener(|this, _, _, cx| {
                            let name = this.text(Field::Erase).to_owned();
                            let Some(live) = &mut this.live else { return };
                            if live.server().is_some_and(|s| s.name == name) {
                                live.send(|server| Ask::Delete { server, name });
                                this.take_text(Field::Erase);
                                this.erasing = false;
                            }
                            cx.notify();
                        })),
                )
            });
        let rust = server.game == Game::Rust;
        let column = || div().flex_1().min_w_0().flex().flex_col().gap(px(16.));
        let columns = match self.section() {
            Section::General => [
                column().child(power).child(left),
                column()
                    .child(restarts)
                    .child(staff)
                    .children(move_up)
                    .children(refresh),
            ],
            Section::World => [
                column()
                    .child(self.map_card(server, window, cx))
                    .child(self.saving_card(cx)),
                column().children(plan).children(wipe),
            ],
            Section::Look => [
                column().child(self.words_card(window, cx)),
                column().child(self.preview_card(server)),
            ],
            Section::Access => [
                column().child(invite),
                column().children(guests).when(rust, |d| {
                    d.child(self.here_card(cx))
                        .child(self.plus_card(server, window, cx))
                }),
            ],
            Section::Advanced => [
                column().child(self.extra_card(server, window, cx)),
                column()
                    .when(rust, |d| d.child(self.framework_card(cx)))
                    .child(erase),
            ],
        };
        let waiting = self.restart_bar(cx).map(|bar| {
            let place = div().absolute().left_0().right_0().bottom(px(146.));
            place.flex().justify_center().child(bar.w(px(760.)))
        });
        let page = div()
            .id(("server-settings", self.section() as usize))
            .absolute()
            .top(px(112.))
            .bottom(px(if waiting.is_some() { 222. } else { 140. }))
            .left_0()
            .right_0()
            .px(px(32.))
            .overflow_y_scroll()
            .flex()
            .justify_center()
            // Uzun sütun kutuya sıkışmasın, kaysın.
            .items_start()
            .child(
                div()
                    .w_full()
                    .max_w(px(1260.))
                    .flex()
                    .items_start()
                    .gap(px(16.))
                    .child(self.section_list(cx))
                    .children(columns),
            );
        div()
            .absolute()
            .inset_0()
            .child(page)
            .children(waiting)
            .into_any_element()
    }
}
