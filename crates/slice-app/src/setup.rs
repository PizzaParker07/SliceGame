//! Gerçek sunucunun ekranları: kurulum, EULA, açıp kapama, sunucu seçici ve ayarlar.

use gpui::{
    AnyElement, Context, Div, FontWeight, IntoElement, MouseButton, MouseDownEvent, SharedString,
    Stateful, Window, div, prelude::*, px,
};
use slice_proto::{Ask, Game, State};

use crate::{
    icons::icon,
    live::{MEMORY, Status},
    shell::{Field, Grab, Page, Shell},
    ui::{AMBER, LIME, RED, bar, bold, c, ink, pill, soft, white},
};

const EULA: &str = "https://www.minecraft.net/eula";

pub fn state_word(state: &State) -> &'static str {
    match state {
        State::Installing { .. } => "Kuruluyor",
        State::NeedsEula => "Onayını bekliyor",
        State::Stopped => "Kapalı",
        State::Starting => "Açılıyor",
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
        let some = !live.servers.is_empty();
        let games = [
            ("Minecraft", "Paper", 0x4FAE4A, true),
            ("Rust", "Yakında", 0xCE422B, false),
        ]
        .map(|(name, about, color, on)| {
            div()
                .flex_1()
                .p(px(18.))
                .rounded(px(22.))
                .bg(c(color))
                .when(on, |d| d.border_4().border_color(gpui::white()))
                .when(!on, |d| {
                    d.opacity(0.4)
                        .border_4()
                        .border_color(gpui::transparent_black())
                })
                .child(title(22., name))
                .child(soft(15., about))
        });
        let name = div()
            .relative()
            .h(px(60.))
            .px(px(22.))
            .rounded(px(19.))
            .bg(white(0.13))
            .text_size(px(19.))
            .child(self.input(Field::Name, "Sunucunun adı", window, cx));
        let accent = c(LIME);
        let card = self
            .glass(34.)
            .relative()
            .w(px(560.))
            .p(px(34.))
            .flex()
            .flex_col()
            .gap(px(20.))
            .child(title(
                36.,
                if some {
                    "Yeni sunucu"
                } else {
                    "İlk sunucunu kur"
                },
            ))
            .child(div().relative().flex().gap(px(12.)).children(games))
            .child(name)
            .child(self.drafts(cx))
            .child(
                go(
                    "create",
                    if creating {
                        "Başlatılıyor"
                    } else {
                        "Sunucuyu kur"
                    },
                    accent,
                )
                .when(creating, |d| d.opacity(0.6))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.create_server();
                    cx.notify();
                })),
            )
            .child(if some {
                calm("back", "Vazgeç").on_click(cx.listener(|this, _, _, cx| {
                    if let Some(live) = &mut this.live {
                        live.setup = false;
                    }
                    cx.notify();
                }))
            } else {
                sample
            });
        middle(card)
    }

    /// Kişi sayısı ve bellek sürgüleri.
    fn drafts(&self, cx: &mut Context<Self>) -> Div {
        let (slots, memory) = self.live.as_ref().map_or((20, 4096), |l| l.draft);
        let part = (memory.saturating_sub(MEMORY[0])) as f32 / (MEMORY[1] - MEMORY[0]) as f32;
        let gigabytes = format!("{:.1} GB", memory as f32 / 1024.0)
            .replace(".0 ", " ")
            .replace('.', ",");
        let rows = [
            (
                "En çok kişi",
                slots.to_string(),
                slots as f32 / 100.0,
                0x7DDB4F,
            ),
            ("Bellek", gigabytes, part, 0x8FB4FF),
        ];
        div()
            .relative()
            .flex()
            .flex_col()
            .gap(px(16.))
            .children(
                rows.into_iter()
                    .enumerate()
                    .map(|(i, (label, value, part, color))| {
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
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                                            this.grab = Some(Grab::Draft(i));
                                            this.drag(e.position, cx);
                                        }),
                                    )
                                    .child(self.track(i))
                                    .child(
                                        div()
                                            .h_full()
                                            .min_w(px(24.))
                                            .rounded(px(12.))
                                            .bg(c(color))
                                            .w(gpui::relative(part.clamp(0.0, 1.0))),
                                    ),
                            )
                    }),
            )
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
            State::Running { .. } => return None,
            State::Installing { step, done } => card
                .child(title(30., format!("{} kuruluyor", server.name)))
                .child(note(step.clone()))
                .child(bar(*done, 12., accent).relative())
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
            State::Starting => card
                .child(title(30., format!("{} açılıyor", server.name)))
                .child(note("İlk açılışta dünya üretildiği için biraz uzun sürebilir."))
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
        Some(middle(card))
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
        let rows = servers
            .into_iter()
            .filter(|s| s.game == Game::Minecraft)
            .map(|server| {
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
        let panel = self
            .glass(26.)
            .absolute()
            .left(px(28.))
            .top(px(100.))
            .w(px(330.))
            .p(px(10.))
            .child(group("Minecraft"))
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
            .children(rows)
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
            })
            .child(group("Rust"))
            .child(
                div()
                    .relative()
                    .px(px(14.))
                    .pb(px(10.))
                    .child(bold(16., "Yakında").opacity(0.5)),
            );
        div()
            .id("picker")
            .occlude()
            .absolute()
            .inset_0()
            .on_click(cx.listener(|this, _, _, cx| {
                this.picker = false;
                cx.notify();
            }))
            .child(panel)
            .into_any_element()
    }

    /// Servisin henüz desteklemediği ekranlar uydurma veri göstermez.
    pub fn soon_page(&self) -> AnyElement {
        let text = match self.page {
            Page::Damage => {
                "Kimin hangi bloğu kırdığını görmek için sunucuya bir kayıt eklentisi bağlayacağız."
            }
            Page::Plugins => "Eklentileri buradan kurup kapatabileceksin.",
            _ => "Dünyanın yedeğini buradan alıp geri dönebileceksin.",
        };
        middle(
            self.glass(30.)
                .relative()
                .w(px(460.))
                .p(px(34.))
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(title(30., "Yakında"))
                .child(note(text))
                .child(note("Nasıl görüneceğini örnekte gezebilirsin.")),
        )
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
            .flex_1()
            .p(px(30.))
            .flex()
            .flex_col()
            .gap(px(24.))
            .child(title(25., "Kapasite"))
            .child(self.drafts(cx))
            .child(
                go("save", "Kaydet", accent).on_click(cx.listener(|this, _, _, cx| {
                    this.save_draft();
                    cx.notify();
                })),
            )
            .child(note(
                "Açık sunucuda değişiklik yeniden başlatınca geçerli olur.",
            ));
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
                .child(self.act(
                    calm("update", "Paper'ı güncelle"),
                    |server| Ask::Update { server },
                    cx,
                ))
            });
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
                "Dünya ve bütün dosyalar silinir, geri gelmez. Önce sunucu kapalı olmalı.",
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
        div()
            .absolute()
            .top(px(112.))
            .bottom(px(146.))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(
                div()
                    .w(px(1000.))
                    .flex()
                    .items_start()
                    .gap(px(18.))
                    .child(left)
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(18.))
                            .child(power)
                            .child(erase),
                    ),
            )
            .into_any_element()
    }
}
