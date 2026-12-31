//! Arkadaşını çağır: sunucunun adresleri ve modemdeki kapı.

use gpui::{
    AnyElement, Context, Div, FontWeight, IntoElement, SharedString, Stateful, div, prelude::*, px,
};
use slice_proto::{Ask, Game, Gate, Reach, Server, State};

use crate::{
    icons::icon,
    live::Wait,
    motion::rise,
    shell::{Page, Shell},
    sound::Taps,
    ui::{AMBER, LIME, bold, c, soft, switch, tip, white},
};

/// Oyuncunun yapıştıracağı metin. Minecraft'ın kendi portu yazılmaz, Rust'ta konsol komutudur.
fn line(game: Game, host: &str, port: u16) -> String {
    match game {
        Game::Rust => format!("connect {host}:{port}"),
        _ if port == 25565 => host.to_owned(),
        _ => format!("{host}:{port}"),
    }
}

/// Kapının anlatımı ve dikkat isteyip istemediği.
fn told(gate: &Gate, game: Game, port: u16) -> (String, bool) {
    let kind = match game {
        Game::Rust => "UDP",
        _ => "TCP",
    };
    match gate {
        Gate::Shut => ("Açarsan SliceGame modemden bu sunucunun kapısını açmasını ister. Sunucu kapanınca kapı da kapanır.".into(), false),
        Gate::Waiting => ("Sunucu açılınca kapı da açılacak.".into(), false),
        Gate::Opening => ("Modeme soruluyor".into(), false),
        Gate::Open => ("Modem kapıyı açtı. Uzaktan girilebildiğini bir arkadaşınla dene; giremezse bilgisayarının güvenlik duvarına bak.".into(), false),
        Gate::NoAnswer => (format!("Modem yanıt vermedi. Modem ayarlarından UPnP'yi aç ya da {port} numaralı {kind} portunu bu bilgisayara elle yönlendir."), true),
        Gate::Shared => ("İnternet sağlayıcın seni ortak bir adresin arkasına koymuş (CGNAT); kapı açmak yetmez. Sağlayıcından sana özel bir IP iste ya da Tailscale gibi bir sanal ağ kullan.".into(), true),
        Gate::Refused { reason } => (reason.clone(), true),
    }
}

impl Shell {
    pub fn ask_reach(&mut self) {
        let Some(live) = &mut self.live else { return };
        if let Some(server) = live.current.clone() {
            let ask = Ask::Reach {
                server,
                ask_router: false,
            };
            live.ask(ask, Wait::Reach);
        }
    }

    /// Ayarlar'daki kartı açar.
    pub fn open_invite(&mut self) {
        self.page = Page::Settings;
        if let Some(live) = &mut self.live {
            live.tab = crate::game::Tab::Server;
        }
        self.ask_reach();
    }

    fn open_gate(&mut self, on: bool) {
        // Yanıt gelene kadar anahtar eski yerinde kalmasın.
        if let Some(reach) = self.live.as_mut().and_then(|l| l.reach.as_mut()) {
            reach.gate = if on { Gate::Opening } else { Gate::Shut };
        }
        self.order(|server| Ask::OpenGate { server, on });
    }

    /// Haritada kimse yokken, oyuncu şeridinin yerinde.
    pub fn invite_pill(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let server = self.live.as_ref()?.server()?;
        let open = matches!(server.state, State::Running { .. });
        if !open || !self.people.is_empty() {
            return None;
        }
        let pill = self
            .glass(22.)
            .id("invite")
            .relative()
            .flex()
            .items_center()
            .gap(px(11.))
            .h(px(56.))
            .px(px(20.))
            .cursor_pointer()
            .taps()
            .on_click(cx.listener(|this, _, _, cx| {
                this.open_invite();
                cx.notify();
            }))
            .child(icon("megaphone", 20., c(LIME)))
            .child(bold(16., "Arkadaşını çağır").relative());
        let place = div()
            .absolute()
            .top(px(24.))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(rise(div().child(pill), "invite-pill", 0));
        Some(place.into_any_element())
    }

    pub fn invite_card(&self, server: &Server, cx: &mut Context<Self>) -> Div {
        let game = server.game;
        let empty = Reach {
            home: None,
            internet: None,
            port: server.port,
            gate: Gate::Shut,
            companion: None,
        };
        let reach = self.live.as_ref().and_then(|l| l.reach.as_ref());
        let reach = reach.unwrap_or(&empty);
        let row = |name: &'static str, host: &str, hidden: bool, cx: &mut Context<Self>| {
            let text = line(game, host, reach.port);
            // İnternet adresi yayında ya da ekran görüntüsünde görünmesin.
            let shown: SharedString = match hidden {
                true => "Gizli, tıkla ve kopyala".into(),
                false => text.clone().into(),
            };
            div()
                .id(name)
                .relative()
                .flex()
                .items_center()
                .gap(px(12.))
                .px(px(16.))
                .py(px(10.))
                .rounded(px(15.))
                .bg(white(0.1))
                .cursor_pointer()
                .taps()
                .hover(|s| s.bg(white(0.18)))
                .tooltip(tip("Kopyala"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let text = gpui::ClipboardItem::new_string(text.clone());
                    cx.write_to_clipboard(text);
                    this.tell(match game {
                        Game::Rust => "Kopyalandı. Oyunda F1'e basıp yapıştır",
                        _ => "Kopyalandı. Oyunda Çok Oyunculu > Doğrudan Bağlan'a yapıştır",
                    });
                    cx.notify();
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(soft(13.5, name))
                        .child(bold(16.5, shown).truncate()),
                )
        };
        let here = row("Bu bilgisayardan", "localhost", false, cx);
        let home = reach.home.as_deref();
        let home = home.map(|host| row("Aynı evden", host, false, cx));
        let open = reach.gate == Gate::Open;
        let far = reach.internet.as_deref().filter(|_| open);
        let far = far.map(|host| row("Uzaktan", host, true, cx));
        let on = reach.gate != Gate::Shut;
        let (about, alert) = told(&reach.gate, game, reach.port);
        let known = self.live.as_ref().is_some_and(|l| l.reach.is_some());
        let anyone = on && !server.invite_only && game == Game::Minecraft;
        let gate: Stateful<Div> = div()
            .id("gate")
            .relative()
            .flex()
            .items_center()
            .gap(px(14.))
            .mt(px(4.))
            .cursor_pointer()
            .taps()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open_gate(!on);
                cx.notify();
            }))
            .child(div().flex_1().child(bold(16., "İnternetten girilsin")))
            .child(switch("gate-switch", on, c(LIME)));
        self.glass(30.)
            .relative()
            .p(px(28.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .relative()
                    .text_size(px(25.))
                    .font_weight(FontWeight::BOLD)
                    .mb(px(4.))
                    .child("Arkadaşını çağır"),
            )
            .child(here)
            .children(home)
            .children(far)
            .when(known, |d| {
                d.child(gate).child(
                    div()
                        .relative()
                        .flex()
                        .gap(px(9.))
                        .when(alert, |d| {
                            d.child(icon("shield-warning", 18., c(AMBER)).flex_none())
                        })
                        .child(soft(14., about).flex_1().min_w_0()),
                )
            })
            .when(anyone, |d| {
                d.child(
                    div()
                        .relative()
                        .flex()
                        .gap(px(9.))
                        .child(icon("shield-warning", 18., c(AMBER)).flex_none())
                        .child(
                            soft(
                                14.,
                                "Adresi bilen herkes girebilir. Yalnız arkadaşların girsin istiyorsan \"İzin verdiklerim\"i seç.",
                            )
                            .flex_1()
                            .min_w_0(),
                        ),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_ready_to_paste() {
        let home = "192.168.1.20";
        assert_eq!(line(Game::Minecraft, home, 25565), home);
        assert_eq!(line(Game::Minecraft, home, 25570), "192.168.1.20:25570");
        assert_eq!(line(Game::Rust, home, 28015), "connect 192.168.1.20:28015");
    }

    #[test]
    fn a_silent_router_names_the_port_to_open() {
        let (text, alert) = told(&Gate::NoAnswer, Game::Minecraft, 25570);
        assert!(alert && text.contains("25570 numaralı TCP"), "{text}");
        assert!(told(&Gate::NoAnswer, Game::Rust, 28015).0.contains("UDP"));
        assert!(!told(&Gate::Shut, Game::Rust, 28015).1);
    }
}
