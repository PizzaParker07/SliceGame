//! Rust eklenti mağazaları: uMod ve Codefling.
//!
//! İki sitenin koşulları da eklentilerinin bilgisini toplayıp başka yerde listelemeye izin vermiyor
//! (bkz. docs/rust.md). Bu yüzden burada yalnızca ne arandığı seçilir; sonuçlar sitenin kendi
//! sayfasında çıkar: uygulamanın içinde (`web.rs`), olmuyorsa kullanıcının tarayıcısında. İndirmeyi
//! ve satın almayı kullanıcı orada yapar, inen dosyayı biz yakalarız.

use gpui::{AnyElement, Context, Hsla, Window, div, prelude::*, px};
use slice_proto::FrameworkKind;

use crate::{
    bring::ask_address,
    icons::icon,
    shell::{Field, Shell},
    sound::Taps,
    ui::{LIME, bold, c, pill, round, soft, white},
    webview::is_here,
};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Site {
    #[default]
    Umod,
    Codefling,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Price {
    #[default]
    All,
    Free,
    Paid,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Order {
    #[default]
    Updated,
    Popular,
    New,
}

/// Ne aranacağı.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Store {
    pub site: Site,
    pub price: Price,
    pub order: Order,
}

impl Site {
    pub fn name(self) -> &'static str {
        match self {
            Self::Umod => "uMod",
            Self::Codefling => "Codefling",
        }
    }

    pub fn color(self) -> Hsla {
        c(match self {
            Self::Umod => 0xF0562D,
            Self::Codefling => 0x3B6FE0,
        })
    }

    /// İndirmek için sitenin istediği.
    pub fn terms(self) -> &'static str {
        match self {
            Self::Umod => {
                "uMod artık OxideMod'un sitesinde. Koşullarına göre indirmek için 18 yaşında olmalısın."
            }
            Self::Codefling => "Codefling indirmek için hesap ister, üyelik en az 13 yaş.",
        }
    }
}

impl Store {
    /// Sitenin kendi arama sayfası. Oxide'lı sunucuda Codefling yalnız ona uyanları gösterir;
    /// Carbon ikisini de çalıştırdığı için onda süzülmez.
    pub fn address(self, text: &str, framework: Option<FrameworkKind>) -> String {
        let text = text.trim();
        let mut parts: Vec<(&str, &str)> = Vec::new();
        match self.site {
            Site::Umod => {
                if !text.is_empty() {
                    parts.push(("q", text));
                }
                let prices: &[&str] = match self.price {
                    Price::All => &[],
                    Price::Free => &["0-0"],
                    Price::Paid => &[
                        "1-499",
                        "500-999",
                        "1000-1499",
                        "1500-2499",
                        "2500-4999",
                        "5000-",
                    ],
                };
                parts.extend(prices.iter().map(|range| ("price_ranges", *range)));
                let order = match self.order {
                    Order::Updated => None,
                    Order::Popular => Some("downloads"),
                    Order::New => Some("published_at"),
                };
                if let Some(order) = order {
                    parts.extend([("order_by", order), ("order_dir", "desc")]);
                }
                ask_address("https://oxidemod.com/marketplace/plugins", &parts)
            }
            // Sitenin yazıyla araması süzgeç almıyor.
            Site::Codefling if !text.is_empty() => {
                parts.extend([("q", text), ("type", "downloads_file")]);
                ask_address("https://codefling.com/search/", &parts)
            }
            Site::Codefling => {
                match self.price {
                    Price::All => {}
                    Price::Free => parts.push(("filter", "file_free")),
                    Price::Paid => parts.push(("filter", "file_paid")),
                }
                let order = match self.order {
                    Order::Updated => None,
                    Order::Popular => Some("file_downloads"),
                    Order::New => Some("file_submitted"),
                };
                if let Some(order) = order {
                    parts.extend([("sortby", order), ("sortdirection", "desc")]);
                }
                if framework == Some(FrameworkKind::Oxide) {
                    parts.push(("framework", "oxide"));
                }
                ask_address("https://codefling.com/mods", &parts)
            }
        }
    }
}

impl Shell {
    pub fn turn_store(&mut self, change: impl FnOnce(&mut Store)) {
        if let Some(store) = self.live.as_mut().and_then(|l| l.mods.store.as_mut()) {
            change(store);
        }
    }

    pub fn store_card(&self, store: Store, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let watching = self.live.as_ref().is_some_and(|l| l.watch.is_some());
        let typed = !self.text(Field::Plugin).trim().is_empty();
        // Codefling yazıyla ararken süzgeçleri dinlemez; dinlemeyen düğme sönük durur.
        let deaf = typed && store.site == Site::Codefling;
        let sites = [Site::Umod, Site::Codefling].map(|site| {
            let on = store.site == site;
            div()
                .id(site.name())
                .relative()
                .flex_1()
                .p(px(18.))
                .rounded(px(20.))
                .cursor_pointer()
                .taps()
                .bg(if on { site.color() } else { white(0.1) })
                .hover(|s| s.opacity(0.92))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.turn_store(|s| s.site = site);
                    cx.notify();
                }))
                .child(bold(20., site.name()))
                .child(
                    soft(
                        14.5,
                        match site {
                            Site::Umod => "En eski arşiv, çoğu ücretsiz",
                            Site::Codefling => "Ücretsiz ve ücretli, haritalar da var",
                        },
                    )
                    .when(on, |d| d.text_color(white(0.92))),
                )
        });
        let row = |name: &'static str, chips: Vec<gpui::AnyElement>| {
            div()
                .relative()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(soft(15., name).w(px(74.)).flex_none())
                .children(chips)
        };
        let chip = |id: &'static str, on: bool| {
            let (ground, ink) = if on {
                (gpui::white(), c(0x14181C))
            } else {
                (white(0.12), gpui::white())
            };
            pill(id, id, ground, ink).h(px(40.)).px(px(17.))
        };
        let prices = [
            (Price::All, "Hepsi"),
            (Price::Free, "Ücretsiz"),
            (Price::Paid, "Ücretli"),
        ];
        let prices = prices.map(|(price, name)| {
            chip(name, store.price == price)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.turn_store(|s| s.price = price);
                    cx.notify();
                }))
                .into_any_element()
        });
        let orders = [
            (Order::Updated, "Yeni güncellenen"),
            (Order::Popular, "Çok indirilen"),
            (Order::New, "Yeni çıkan"),
        ];
        let orders = orders.map(|(order, name)| {
            chip(name, store.order == order)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.turn_store(|s| s.order = order);
                    cx.notify();
                }))
                .into_any_element()
        });
        self.glass(26.)
            .relative()
            .flex_1()
            .min_h_0()
            .id("store")
            .overflow_y_scroll()
            .p(px(26.))
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(bold(28., "Eklenti bul"))
                    .child(
                        round("store-close", "x", "Kapat", white(0.16)).on_click(cx.listener(
                            |this, _, _, cx| {
                                if let Some(live) = &mut this.live {
                                    live.mods.store = None;
                                }
                                cx.notify();
                            },
                        )),
                    ),
            )
            .child(div().relative().flex().gap(px(12.)).children(sites))
            .child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .flex_none()
                    .h(px(58.))
                    .px(px(20.))
                    .rounded(px(19.))
                    .bg(gpui::black().opacity(0.3))
                    .text_size(px(18.))
                    .child(icon("magnifying-glass", 22., gpui::white()))
                    .child(self.input(Field::Plugin, "Ne arıyorsun? Boş da kalabilir", window, cx)),
            )
            .child(row("Fiyat", prices.into()).when(deaf, |d| d.opacity(0.4)))
            .child(row("Sıra", orders.into()).when(deaf, |d| d.opacity(0.4)))
            .when(deaf, |d| {
                d.child(soft(
                    14.5,
                    "Codefling yazıyla ararken bu süzgeçleri kullanmıyor; sitede daraltabilirsin.",
                ))
            })
            .child(
                pill(
                    "store-open",
                    format!("{}'da ara", if store.site == Site::Umod { "uMod" } else { "Codefling" })
                        .replace("Codefling'da", "Codefling'de"),
                    c(LIME),
                    c(0x10200A),
                )
                .relative()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.browse_store(cx);
                    cx.notify();
                })),
            )
            .when(!watching, |d| {
                d.child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(soft(
                        15.,
                        if is_here() {
                            "Sitenin kendi sayfası burada, uygulamanın içinde açılır. İndirdiğin .cs ya da .zip bize gelir; içinde ne olduğunu gösterip sorarım."
                        } else {
                            "Sitenin kendi sayfası tarayıcında açılır. Eklentiyi orada indir; .cs ya da .zip İndirilenler'e gelince içinde ne olduğunu gösterip sorarım."
                        },
                    ))
                    .child(soft(14.5, store.site.terms())),
            )
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_filters_reach_the_site() {
        let mut store = Store::default();
        assert_eq!(
            store.address("", None),
            "https://oxidemod.com/marketplace/plugins"
        );
        (store.price, store.order) = (Price::Free, Order::Popular);
        assert_eq!(
            store.address(" ev & kapı ", None),
            "https://oxidemod.com/marketplace/plugins?q=ev%20%26%20kap%C4%B1&price_ranges=0-0\
             &order_by=downloads&order_dir=desc"
        );
        store.site = Site::Codefling;
        assert_eq!(
            store.address("", Some(FrameworkKind::Oxide)),
            "https://codefling.com/mods?filter=file_free&sortby=file_downloads\
             &sortdirection=desc&framework=oxide"
        );
        assert!(
            !store
                .address("", Some(FrameworkKind::Carbon))
                .contains("framework")
        );
        assert_eq!(
            store.address("kits", None),
            "https://codefling.com/search/?q=kits&type=downloads_file"
        );
    }
}
