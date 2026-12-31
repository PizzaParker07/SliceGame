//! Eklenti sitesi uygulamanın içinde: üstte bizim çubuğumuz, altında sitenin kendi sayfası
//! (`webview.rs`). Sitenin listesi bizde gösterilmez ve toplanmaz; aranan söz ve süzgeç yalnız
//! açılacak adresi belirler. İnen dosya `bring.rs`'in onay akışına girer.
//!
//! Görünüm GPUI'nin üstünde çizilir. Üstüne bizim bir kartımız gelecekse gizlenir.

use std::{
    collections::VecDeque,
    net::{TcpStream, ToSocketAddrs},
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui::{
    AnyElement, Context, Div, IntoElement, MouseButton, SharedString, Window, canvas, div,
    prelude::*, px,
};

use crate::{
    bring::ask_address,
    icons::icon,
    link,
    shell::{Field, Page, Shell},
    sound::Taps,
    store::{Order, Price, Site},
    ui::{AMBER, LIME, RED, bold, c, pill, soft, white},
    webview::{Heard, Slot, Way, Wish, host, is_here, may_open, native},
};

/// Bu kadar süre hiçbir şey gelmezse sayfa açılamadı sayılır.
const PATIENCE: Duration = Duration::from_secs(25);
/// Ağın olup olmadığı bu kadar sonra sorulur.
const DOUBT: Duration = Duration::from_secs(5);
/// Başka sayfadayken bu kadar bekletilir, sonra belleği geri verilir.
const IDLE: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, PartialEq)]
enum State {
    /// Görünüm daha açılmadı.
    Opening,
    /// Sayfa istendi, bir şey gelmedi.
    Waiting,
    Loading,
    Ready,
    Broken(String),
}

/// Açık site.
pub struct Web {
    /// Minecraft'ta CurseForge, Rust'ta seçili mağaza.
    curse: bool,
    slot: Rc<Slot>,
    state: State,
    since: Instant,
    /// Ağ yoklaması yolda ya da bitti.
    asked: bool,
    /// Onay bekleyen indirilmiş dosyalar.
    came: VecDeque<PathBuf>,
    away: Option<Instant>,
    /// Oturumu silme onayı bekliyor.
    doubt: bool,
}

impl Web {
    fn new(curse: bool) -> Self {
        Self {
            curse,
            slot: Rc::default(),
            state: State::Opening,
            since: Instant::now(),
            asked: false,
            came: VecDeque::new(),
            away: None,
            doubt: false,
        }
    }

    fn turn(&mut self, state: State) {
        self.state = state;
        self.since = Instant::now();
        self.asked = false;
    }

    /// Haber durumu nasıl değiştirir?
    fn hear(&mut self, heard: &Heard) {
        match heard {
            Heard::Started => self.turn(State::Loading),
            Heard::Finished if !matches!(self.state, State::Broken(_)) => self.turn(State::Ready),
            Heard::Broken => self.turn(State::Broken(
                "Site açılamadı. İnternetini denetle ya da birazdan yeniden dene.".into(),
            )),
            // İndirme sayfanın yerine geçmez; bekleyen sayfa yerinde durur.
            Heard::Downloading(_) | Heard::Refused(_) if self.state == State::Waiting => {
                self.turn(State::Ready);
            }
            _ => {}
        }
    }

    fn has_page(&self) -> bool {
        matches!(self.state, State::Loading | State::Ready)
    }
}

/// Alan adına bağlanılabiliyor mu? Yalnızca açılmayan sayfanın nedeni için.
fn reachable(url: &str) -> bool {
    let Some((name, safe)) = host(url) else {
        return true;
    };
    let port = if safe { 443 } else { 80 };
    let whole = match name.rsplit_once(':') {
        Some((_, end)) if end.parse::<u16>().is_ok() => name,
        _ => format!("{name}:{port}"),
    };
    let found = whole.to_socket_addrs().into_iter().flatten();
    found
        .take(4)
        .any(|at| TcpStream::connect_timeout(&at, Duration::from_secs(4)).is_ok())
}

impl Shell {
    fn web(&mut self) -> Option<&mut Web> {
        self.live.as_mut()?.web.as_mut()
    }

    /// Sitenin aranacağı adres.
    fn web_address(&self) -> Option<String> {
        // Deneme sayfası; yalnız paket denemesi verir.
        if let Ok(url) = std::env::var("SLICE_DENEME_SITE") {
            let text = self.text(Field::Plugin).trim();
            return may_open(&url).then(|| ask_address(&url, &[("q", text)]));
        }
        match self.live.as_ref()?.web.as_ref()?.curse {
            true => self.curseforge_address(),
            false => Some(self.store_address()),
        }
    }

    /// Siteyi uygulamanın içinde açar. Görünüm yoksa `false`: tarayıcı yolu kalır.
    pub fn open_web(&mut self, curse: bool, cx: &mut Context<Self>) -> bool {
        if !is_here() {
            return false;
        }
        self.close_web(cx);
        let Some(live) = &mut self.live else {
            return false;
        };
        live.watch = None;
        live.mods.store.get_or_insert_default();
        live.web = Some(Web::new(curse));
        true
    }

    /// Görünümü bırakır.
    pub fn close_web(&mut self, cx: &mut Context<Self>) {
        if let Some(web) = self.live.as_mut().and_then(|l| l.web.take()) {
            outside(cx, move || web.slot.close());
        }
    }

    /// Eklentiler ekranında site mi duruyor? Onay kartı, iş ve seçim kartları onun yerine geçer.
    pub fn browsing(&self) -> bool {
        let Some(live) = &self.live else { return false };
        let rust = self.on_rust();
        self.page == Page::Plugins
            && live.web.is_some()
            && live.plugins.work.is_none()
            && !live.mods.offering()
            && (!rust || live.mods.installed().is_some() && live.mods.choosing.is_none())
    }

    /// Üstüne bizim bir şeyimiz binmiyorsa görünür.
    fn web_clear(&self) -> bool {
        let live = self.live.as_ref();
        self.browsing()
            && !self.listing()
            && live.is_some_and(|l| {
                l.knocks.is_empty()
                    && l.web
                        .as_ref()
                        .is_some_and(|web| web.has_page() && !web.doubt)
            })
    }

    /// Sayfayı aranan sözle ve süzgeçle yeniden açar.
    pub fn web_go(&mut self, cx: &mut Context<Self>) {
        let Some(url) = self.web_address() else {
            return;
        };
        let Some(web) = self.web() else { return };
        if web.state == State::Opening {
            return;
        }
        web.turn(State::Waiting);
        let slot = web.slot.clone();
        outside(cx, move || slot.go(&url));
        cx.notify();
    }

    /// Her adımda: haberler, yer, süreler.
    pub fn web_tick(&mut self, frame: u32, cx: &mut Context<Self>) {
        let left = self.live.as_mut().map(|l| std::mem::take(&mut l.left));
        for web in left.unwrap_or_default() {
            outside(cx, move || web.slot.close());
        }
        let clear = self.web_clear();
        let browsing = self.browsing();
        let address = self.web_address();
        let ends = self.plugin_files();
        let Some(web) = self.web() else { return };
        let slot = web.slot.clone();
        if web.state == State::Opening {
            // Yeri belli olunca açılır; ekran bir kez çizilmiş olmalı.
            let (Some(url), Some(home)) = (address, link::home()) else {
                return;
            };
            let Some(parent) = slot.parent.take() else {
                return;
            };
            web.turn(State::Waiting);
            let wish = Wish {
                url,
                ends,
                inbox: home.join("gelen"),
                data: home.join("tarayici"),
            };
            cx.spawn(async move |this, cx| {
                let opened = slot.open(parent, wish);
                if let Err(why) = opened {
                    let _ = this.update(cx, |this, cx| {
                        if let Some(web) = this.web() {
                            web.turn(State::Broken(why));
                        }
                        cx.notify();
                    });
                }
            })
            .detach();
            return;
        }

        let heard: Vec<_> = slot.heard.borrow_mut().drain(..).collect();
        let changed = !heard.is_empty();
        let mut say = None;
        for heard in heard {
            web.hear(&heard);
            match heard {
                Heard::Open(url) => {
                    web.turn(State::Waiting);
                    let slot = slot.clone();
                    outside(cx, move || slot.go(&url));
                }
                Heard::Downloading(name) => say = Some(format!("{name} iniyor")),
                Heard::Downloaded(path) => web.came.push_back(path),
                Heard::Refused(name) => {
                    let ends = ends.join(" ve .");
                    say = Some(format!("{name} alınmadı: burada yalnız .{ends} iner"));
                }
                Heard::Lost(name) => say = Some(format!("{name} inemedi, yeniden dene")),
                Heard::Started | Heard::Finished | Heard::Broken => {}
            }
        }

        // Sessiz kalan sayfa: önce ağa bakılır, çok uzarsa vazgeçilir.
        if web.state == State::Waiting {
            let long = web.since.elapsed();
            if long > PATIENCE {
                web.hear(&Heard::Broken);
                cx.notify();
            } else if long > DOUBT
                && !web.asked
                && let Some(url) = address
            {
                web.asked = true;
                let since = web.since;
                let look = cx.background_spawn(async move { reachable(&url) });
                cx.spawn(async move |this, cx| {
                    let fine = look.await;
                    let _ = this.update(cx, |this, cx| {
                        let same = |w: &&mut Web| w.state == State::Waiting && w.since == since;
                        if !fine && let Some(web) = this.web().filter(same) {
                            web.hear(&Heard::Broken);
                            cx.notify();
                        }
                    });
                })
                .detach();
            }
        }

        web.away = match browsing {
            true => None,
            false => web.away.or_else(|| Some(Instant::now())),
        };
        let idle = web.away.is_some_and(|since| since.elapsed() > IDLE);
        let next = web.came.front().cloned();
        if slot.shown.replace(clear) != clear {
            let slot = slot.clone();
            outside(cx, move || slot.settle());
        }
        if changed || clear && frame.is_multiple_of(15) {
            let (slot, before) = (slot.clone(), slot.at.borrow().clone());
            cx.spawn(async move |this, cx| {
                let steps = (slot.back.get(), slot.forward.get());
                slot.look();
                let moved =
                    *slot.at.borrow() != before || (slot.back.get(), slot.forward.get()) != steps;
                if moved {
                    let _ = this.update(cx, |_, cx| cx.notify());
                }
            })
            .detach();
        }
        if let Some(text) = say {
            self.tell(text);
        }
        // Biri sorulurken gelenler sırasını bekler.
        if let Some(path) = next
            && !self.asking_file()
        {
            if let Some(web) = self.web() {
                web.came.pop_front();
            }
            // "iniyor" yazısı onay kartının altında kalmasın.
            self.notice = None;
            self.ask_file(path);
        }
        if idle {
            self.close_web(cx);
        }
        if changed {
            cx.notify();
        }
    }

    /// Çubuk ve altındaki site.
    pub fn web_page(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(live) = &self.live else {
            return div().into_any_element();
        };
        let Some(web) = &live.web else {
            return div().into_any_element();
        };
        let store = live.mods.store.unwrap_or_default();
        let name = if web.curse {
            "CurseForge"
        } else {
            store.site.name()
        };

        let sites = (!web.curse).then(|| {
            let one = |site: Site| {
                let on = store.site == site;
                pill(
                    site.name(),
                    site.name(),
                    if on { site.color() } else { white(0.12) },
                    gpui::white(),
                )
                .h(px(44.))
                .px(px(17.))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.turn_store(|s| s.site = site);
                    this.web_go(cx);
                }))
            };
            div()
                .flex()
                .flex_none()
                .gap(px(8.))
                .children([one(Site::Umod), one(Site::Codefling)])
        });
        let field = div()
            .flex_1()
            .min_w(px(160.))
            .flex()
            .items_center()
            .gap(px(12.))
            .h(px(44.))
            .px(px(16.))
            .rounded(px(15.))
            .bg(gpui::black().opacity(0.3))
            .text_size(px(16.5))
            .child(icon("magnifying-glass", 19., gpui::white()))
            .child(self.input(Field::Plugin, "Ara, sonra Enter'a bas", window, cx));
        let first = bar()
            .children(sites)
            .child(field)
            .child(
                pill("web-out", "Tarayıcıda aç", white(0.16), gpui::white())
                    .h(px(44.))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.leave_web(cx);
                        cx.notify();
                    })),
            )
            .child(
                small("web-close", "x", true).on_click(cx.listener(|this, _, _, cx| {
                    this.close_web(cx);
                    if let Some(live) = &mut this.live {
                        live.mods.store = None;
                    }
                    cx.notify();
                })),
            );

        let step = |id: &'static str, glyph: &'static str, way: Way, on: bool| {
            small(id, glyph, on).when(on, |d| {
                d.on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(web) = this.web() {
                        let slot = web.slot.clone();
                        outside(cx, move || slot.step(way));
                    }
                }))
            })
        };
        let at = web.slot.at.borrow().clone();
        let place = host(&at).map(|(name, safe)| {
            let (glyph, color) = if safe {
                ("lock", c(LIME))
            } else {
                ("shield-warning", c(AMBER))
            };
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .h(px(40.))
                .px(px(14.))
                .rounded(px(14.))
                .bg(gpui::black().opacity(0.3))
                .child(icon(glyph, 16., color))
                .child(bold(15., name).max_w(px(300.)).truncate())
        });
        let busy = matches!(web.state, State::Opening | State::Waiting | State::Loading);
        let forget =
            small("web-forget", "sign-out", true).on_click(cx.listener(|this, _, _, cx| {
                if let Some(web) = this.web() {
                    web.doubt ^= true;
                }
                cx.notify();
            }));
        let second = bar()
            .child(step(
                "web-back",
                "arrow-left",
                Way::Back,
                web.slot.back.get(),
            ))
            .child(step(
                "web-next",
                "arrow-right",
                Way::Forward,
                web.slot.forward.get(),
            ))
            .child(step(
                "web-again",
                "arrow-clockwise",
                Way::Again,
                web.has_page(),
            ))
            .children(place)
            .child(div().flex_1())
            .when(!web.curse, |d| d.children(self.web_filters(cx)))
            .child(forget);

        // Bildirim sitenin altında kalırdı; burada söylenir.
        let told = self.notice.as_ref().map(|(text, _)| text.clone());
        let google = host(&at).is_some_and(|(name, _)| name.ends_with("accounts.google.com"));
        let line = match told {
            Some(text) => bold(14.5, text).truncate(),
            None if google => bold(
                14.5,
                "Google uygulama içinden girişe izin vermiyor. Başka yolla gir ya da \"Tarayıcıda aç\"ı kullan.",
            )
            .text_color(c(AMBER))
            .truncate(),
            None if busy => soft(14., format!("{name} yükleniyor")).truncate(),
            None => soft(14., self.web_note(name, web.curse, store.site)).truncate(),
        };
        let bars = self
            .glass(24.)
            .relative()
            .flex_none()
            .p(px(12.))
            .flex()
            .flex_col()
            .gap(px(9.))
            // Windows'ta odak sayfada kalabiliyor; çubuğa basınca yazı bize gelsin.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if let Some(web) = this.web() {
                        let slot = web.slot.clone();
                        outside(cx, move || slot.give_focus_back());
                    }
                }),
            )
            .child(first)
            .child(second)
            .child(line.relative().px(px(4.)));

        div()
            .absolute()
            .top(px(108.))
            .bottom(px(24.))
            .left_0()
            .right_0()
            .px(px(28.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(bars)
            .child(self.web_area(web, name, cx))
            .into_any_element()
    }

    /// Sitenin duracağı yer; görünüm gizliyken burada bizim yazımız okunur.
    fn web_area(&self, web: &Web, name: &str, cx: &mut Context<Self>) -> Div {
        let slot = web.slot.clone();
        let hole = canvas(
            |_, _, _| (),
            move |area, _, window, cx| {
                if slot.place.get().is_none() {
                    *slot.parent.borrow_mut() = native::Parent::of(window);
                }
                let [x, y] = [area.origin.x, area.origin.y].map(f32::from);
                let [wide, high] = [area.size.width, area.size.height].map(f32::from);
                let place = Some([x, y, wide, high].map(f32::round));
                if slot.place.replace(place) != place {
                    let slot = slot.clone();
                    cx.spawn(async move |_| slot.settle()).detach();
                }
            },
        )
        .absolute()
        .size_full();
        let inside = match &web.state {
            State::Broken(why) => div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(16.))
                .child(bold(22., format!("{name} açılamadı")))
                .child(soft(16., why.clone()).max_w(px(520.)).text_center())
                .child(
                    div()
                        .flex()
                        .gap(px(10.))
                        .child(
                            pill("web-retry", "Yeniden dene", c(LIME), c(0x10200A)).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.retry_web(cx);
                                    cx.notify();
                                }),
                            ),
                        )
                        .child(
                            pill("web-browser", "Tarayıcıda aç", white(0.16), gpui::white())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.leave_web(cx);
                                    cx.notify();
                                })),
                        ),
                ),
            _ if web.doubt => div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(16.))
                .child(bold(22., "Oturum silinsin mi?"))
                .child(soft(
                    16.,
                    "Uygulamanın içinde açtığın sitelerdeki girişlerin silinir. Tarayıcındakiler durur.",
                ))
                .child(
                    div()
                        .flex()
                        .gap(px(10.))
                        .child(
                            pill("web-gone", "Oturumu sil", c(RED), gpui::white()).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.forget_web(cx);
                                    cx.notify();
                                }),
                            ),
                        )
                        .child(
                            pill("web-keep", "Vazgeç", white(0.16), gpui::white()).on_click(
                                cx.listener(|this, _, _, cx| {
                                    if let Some(web) = this.web() {
                                        web.doubt = false;
                                    }
                                    cx.notify();
                                }),
                            ),
                        ),
                ),
            // Yalnızca üstüne bir kartımız geldi; açılmıyor.
            State::Loading | State::Ready => div(),
            _ => bold(20., format!("{name} açılıyor")),
        };
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .rounded(px(14.))
            .bg(c(0x14181C))
            .flex()
            .items_center()
            .justify_center()
            .child(hole)
            .child(inside.relative())
    }

    fn web_note(&self, name: &str, curse: bool, site: Site) -> SharedString {
        if curse {
            return "Bu CurseForge'un kendi sayfası. İndirdiğin .jar bize gelir, eklemeden önce sorarım.".into();
        }
        format!(
            "Bu {name} sitesinin kendi sayfası. İndirdiğin .cs ya da .zip bize gelir, eklemeden önce sorarım. {}",
            site.terms()
        )
        .into()
    }

    fn web_filters(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let store = self.live.as_ref().and_then(|l| l.mods.store);
        let store = store.unwrap_or_default();
        // Codefling yazıyla ararken süzgeçleri dinlemez.
        let deaf = store.site == Site::Codefling && !self.text(Field::Plugin).trim().is_empty();
        let chip = |name: &'static str, on: bool| {
            let (ground, ink) = if on {
                (gpui::white(), c(0x14181C))
            } else {
                (white(0.12), gpui::white())
            };
            pill(name, name, ground, ink)
                .h(px(36.))
                .px(px(if self.area.0 < 1200. { 11. } else { 13. }))
                .when(deaf, |d| d.opacity(0.4))
        };
        let prices = [
            (Price::All, "Hepsi"),
            (Price::Free, "Ücretsiz"),
            (Price::Paid, "Ücretli"),
        ];
        let prices = prices.map(|(price, name)| {
            chip(name, store.price == price).on_click(cx.listener(move |this, _, _, cx| {
                this.turn_store(|s| s.price = price);
                this.web_go(cx);
            }))
        });
        let orders = [
            (Order::Updated, "Güncellenen"),
            (Order::Popular, "Çok indirilen"),
            (Order::New, "Yeni"),
        ];
        let orders = orders.map(|(order, name)| {
            chip(name, store.order == order).on_click(cx.listener(move |this, _, _, cx| {
                this.turn_store(|s| s.order = order);
                this.web_go(cx);
            }))
        });
        let gap = div().w(px(6.)).into_any_element();
        let prices = prices.into_iter().map(IntoElement::into_any_element);
        let orders = orders.into_iter().map(IntoElement::into_any_element);
        prices.chain([gap]).chain(orders).collect()
    }

    fn retry_web(&mut self, cx: &mut Context<Self>) {
        let curse = self.web().is_some_and(|web| web.curse);
        self.open_web(curse, cx);
    }

    /// Bulunulan sayfayı kullanıcının tarayıcısında açar, inecek dosyayı İndirilenler'de bekler.
    fn leave_web(&mut self, cx: &mut Context<Self>) {
        let Some(web) = self.web() else { return };
        let (curse, at) = (web.curse, web.slot.at.borrow().clone());
        let url = match host(&at) {
            Some(_) => Some(at),
            None => self.web_address(),
        };
        let store = self.live.as_ref().and_then(|l| l.mods.store);
        let name = match curse {
            true => "CurseForge",
            false => store.unwrap_or_default().site.name(),
        };
        self.close_web(cx);
        if let Some(live) = &mut self.live {
            live.mods.store = None;
        }
        if let Some(url) = url {
            self.browse(name, url, cx);
        }
    }

    fn forget_web(&mut self, cx: &mut Context<Self>) {
        let Some(web) = self.web() else { return };
        web.doubt = false;
        let slot = web.slot.clone();
        outside(cx, move || slot.forget());
        web.turn(State::Waiting);
        self.tell("Oturum silindi");
        // Silmenin bittiği söylenmiyor; sayfa hemen istenirse eski oturumla gidebilir.
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let _ = this.update(cx, |this, cx| this.web_go(cx));
        })
        .detach();
    }
}

/// Görünüme giden iş, arayüzün kilidi bırakıldıktan sonra yapılır.
fn outside(cx: &mut Context<Shell>, act: impl FnOnce() + 'static) {
    cx.spawn(async move |_, _| act()).detach();
}

fn bar() -> Div {
    div().relative().flex().items_center().gap(px(9.))
}

fn small(id: &'static str, glyph: &'static str, on: bool) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(40.))
        .rounded(px(14.))
        .bg(white(0.12))
        .when(!on, |d| d.opacity(0.35))
        .when(on, |d| {
            d.cursor_pointer().taps().hover(|s| s.bg(white(0.22)))
        })
        .child(icon(glyph, 19., gpui::white()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_is_shown_only_when_something_came() {
        let mut web = Web::new(false);
        assert!(!web.has_page());
        web.turn(State::Waiting);
        web.hear(&Heard::Finished);
        assert!(web.has_page());
        web.turn(State::Waiting);
        web.hear(&Heard::Started);
        assert_eq!(web.state, State::Loading);
        web.hear(&Heard::Broken);
        // Windows açılamayan sayfa için de "bitti" der.
        web.hear(&Heard::Finished);
        assert!(matches!(web.state, State::Broken(_)));
        // İndirme bağlantısı sayfayı değiştirmez, beklemede kalmasın.
        web.turn(State::Waiting);
        web.hear(&Heard::Downloading("a.cs".into()));
        assert_eq!(web.state, State::Ready);
    }

    #[test]
    fn a_missing_network_is_noticed() {
        let open = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = open.local_addr().unwrap();
        assert!(reachable(&format!("http://{at}/a")));
        drop(open);
        assert!(!reachable(&format!("http://{at}/a")));
        assert!(!reachable("https://yok.invalid/"));
    }
}
