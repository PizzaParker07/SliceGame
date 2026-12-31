//! Gerçek sunucunun eklentileri: kurulu olanlar ve Modrinth mağazası.

use std::collections::HashMap;

use gpui::{
    AnyElement, Context, Div, FontWeight, IntoElement, ObjectFit, SharedString, Window, div, img,
    prelude::*, px,
};
use slice_proto::{Ask, Channel, FoundPlugin, Plugin, PluginOffer, Software, State, Work};

use crate::{
    art::Picture,
    backups::weight,
    game::modded,
    icons::icon,
    shell::{Field, Shell},
    sound::Taps,
    ui::{AMBER, RED, bar, bold, c, pill, round, soft, switch, white},
};

#[derive(Default)]
pub struct Plugins {
    /// `None`: servis henüz söylemedi.
    pub list: Option<Vec<Plugin>>,
    pub work: Option<Work>,
    restart: bool,
    /// `None` değer: istendi ama simge yok ya da henüz gelmedi.
    pub icons: HashMap<String, Option<Picture>>,
    /// Ayrıntısı açık olan kurulu eklenti.
    picked: Option<String>,
    /// Silme onayı bekliyor.
    doubt: bool,
    /// Mağaza açık.
    pub shop: bool,
    pub found: Vec<FoundPlugin>,
    pub total: u32,
    /// Son sorulan metin.
    pub asked: Option<String>,
    pub looking: bool,
    /// Kutudaki metin ve kaç karedir değişmediği.
    typed: (String, u32),
    /// Ayrıntısı istenen proje ve gelen teklif.
    pub wanted: Option<String>,
    pub offer: Option<PluginOffer>,
}

impl Plugins {
    /// Yazı durulunca aranacak metin.
    pub fn settle(&mut self, text: &str) -> Option<String> {
        if self.typed.0 != text {
            self.typed = (text.to_owned(), 0);
        }
        self.typed.1 += 1;
        let ready = self.asked.is_none() || self.typed.1 > 10;
        if !ready || self.asked.as_deref() == Some(text.trim()) {
            return None;
        }
        self.asked = Some(text.trim().to_owned());
        self.looking = true;
        self.asked.clone()
    }

    /// Eski bir aramanın geç gelen yanıtı atılır.
    pub fn arrive(&mut self, text: &str, skip: u32, found: Vec<FoundPlugin>, total: u32) {
        if self.asked.as_deref() != Some(text) {
            return;
        }
        if skip == 0 {
            self.found.clear();
        }
        self.found.extend(found);
        self.total = total;
        self.looking = false;
    }

    pub fn fill(&mut self, list: Vec<Plugin>, restart: bool) {
        self.restart = restart;
        for found in &mut self.found {
            found.installed = list
                .iter()
                .any(|p| p.project.as_ref() == Some(&found.project));
        }
        if self
            .picked
            .as_ref()
            .is_some_and(|file| !list.iter().any(|p| p.file == *file))
        {
            self.picked = None;
            self.doubt = false;
        }
        self.list = Some(list);
    }

    /// Simgesi hiç istenmemiş projeler.
    pub fn unseen(&mut self) -> Vec<String> {
        let mine = self
            .list
            .iter()
            .flatten()
            .filter_map(|p| p.project.as_ref());
        let all = mine.chain(self.found.iter().map(|f| &f.project));
        let mut new: Vec<_> = all
            .filter(|p| !self.icons.contains_key(*p))
            .cloned()
            .collect();
        new.sort();
        new.dedup();
        self.icons.extend(new.iter().map(|p| (p.clone(), None)));
        new
    }

    fn chosen(&self) -> Option<&Plugin> {
        let list = self.list.as_ref()?;
        let picked = list.iter().find(|p| Some(&p.file) == self.picked.as_ref());
        picked.or(list.first())
    }
}

/// 118937394 → "118,9 mn"
fn amount(n: u64) -> String {
    let text = match n {
        0..1_000 => return n.to_string(),
        1_000..1_000_000 => format!("{:.1} bin", n as f64 / 1e3),
        _ => format!("{:.1} mn", n as f64 / 1e6),
    };
    text.replace(".0 ", " ").replace('.', ",")
}

fn paint(name: &str) -> u32 {
    const COLORS: [u32; 7] = [
        0x4FAE4A, 0x3F7DF0, 0xF2553D, 0x8A5CF0, 0x18A3A3, 0xF08A2C, 0xEC4F92,
    ];
    COLORS[name
        .bytes()
        .fold(3usize, |h, b| (h * 31 + b as usize) % 9973)
        % COLORS.len()]
}

fn heading(size: f32, text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(size))
        .line_height(px(size * 1.12))
        .font_weight(FontWeight::BOLD)
        .child(text.into())
}
fn words(text: impl Into<SharedString>) -> Div {
    div()
        .relative()
        .text_size(px(16.))
        .line_height(px(23.))
        .text_color(white(0.86))
        .child(text.into())
}
fn fact(name: &'static str, value: impl Into<SharedString>) -> Div {
    div()
        .relative()
        .flex()
        .justify_between()
        .gap(px(14.))
        .px(px(17.))
        .py(px(13.))
        .rounded(px(16.))
        .bg(white(0.12))
        .child(bold(15.5, name).flex_none())
        .child(soft(15.5, value).min_w_0().truncate())
}

impl Shell {
    fn plugins_mut(&mut self) -> Option<&mut Plugins> {
        self.live.as_mut().map(|l| &mut l.plugins)
    }

    fn badge(&self, project: Option<&String>, name: &str, side: f32) -> AnyElement {
        let icons = self.live.as_ref().map(|l| &l.plugins.icons);
        let picture = project.and_then(|p| icons?.get(p)?.clone());
        let round = px(side * 0.3);
        match picture {
            Some(picture) => img(picture)
                .size(px(side))
                .flex_none()
                .rounded(round)
                .bg(c(0xE8ECE3))
                .object_fit(ObjectFit::Cover)
                .into_any_element(),
            None => div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(side))
                .rounded(round)
                .bg(c(paint(name)))
                .child(icon("puzzle-piece", side * 0.52, gpui::white()))
                .into_any_element(),
        }
    }

    pub fn real_plugins_page(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        if self.software() == Some(Software::Vanilla) {
            return self.quiet_card("Vanilla sunucu", "Oyunun kendi sunucusu eklenti de mod da çalıştırmaz. Eklenti için Paper, mod için Fabric, Forge ya da NeoForge sunucusu kur.", None);
        }
        let Some(live) = &self.live else {
            return div().into_any_element();
        };
        let plugins = &live.plugins;
        if plugins.work.is_none()
            && let Some(offer) = self.file_offer(cx)
        {
            return offer;
        }
        if self.browsing() {
            return self.web_page(window, cx);
        }
        let running = live
            .server()
            .is_some_and(|s| matches!(s.state, State::Running { .. }));
        let waits = plugins.restart;
        let (left, right) = if plugins.shop {
            self.shop(window, cx)
        } else {
            self.shelf(cx)
        };
        let foot = match &plugins.work {
            Some(work) => Some(
                self.glass(22.)
                    .relative()
                    .px(px(24.))
                    .py(px(15.))
                    .child(
                        div()
                            .relative()
                            .flex()
                            .justify_between()
                            .mb(px(9.))
                            .child(bold(16., work.step.clone()))
                            .child(bold(16., format!("%{:.0}", work.done * 100.0))),
                    )
                    .child(bar(("plugin-bar", 1_usize), work.done, 9., self.accent()).relative()),
            ),
            None if waits && running => {
                let restart = pill("reload", "Yeniden başlat", self.accent(), c(0x10200A))
                    .h(px(44.))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.order(|server| Ask::Restart { server });
                        cx.notify();
                    }));
                Some(
                    self.glass(22.)
                        .relative()
                        .flex()
                        .items_center()
                        .justify_between()
                        .pl(px(24.))
                        .pr(px(10.))
                        .py(px(10.))
                        .child(
                            bold(16., "Değişiklikler sunucu yeniden başlayınca geçerli olur")
                                .relative(),
                        )
                        .child(div().relative().child(restart)),
                )
            }
            None => None,
        };
        div()
            .absolute()
            .top(px(112.))
            .bottom(px(146.))
            .left_0()
            .right_0()
            .px(px(36.))
            .flex()
            .justify_center()
            .child(
                div()
                    .w_full()
                    .max_w(px(1200.))
                    .h_full()
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_h_0()
                            .gap(px(22.))
                            .child(left)
                            .child(div().flex_none().w(px(388.)).children(right)),
                    )
                    .children(foot)
                    .children(self.watch_bar(cx)),
            )
            .into_any_element()
    }

    /// Kurulu eklentiler.
    fn shelf(&self, cx: &mut Context<Self>) -> (AnyElement, Option<AnyElement>) {
        let Some(live) = &self.live else {
            return (div().into_any_element(), None);
        };
        let plugins = &live.plugins;
        let chosen = plugins.chosen();
        let cell = || {
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(9.))
                .w(px(172.))
                .cursor_pointer()
                .taps()
        };
        let tiles = plugins
            .list
            .iter()
            .flatten()
            .enumerate()
            .map(|(i, plugin)| {
                let picked = chosen.is_some_and(|p| p.file == plugin.file);
                let file = plugin.file.clone();
                cell()
                    .id(("own", i))
                    .when(!plugin.on, |d| d.opacity(0.45))
                    .hover(|s| s.opacity(0.85))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(plugins) = this.plugins_mut() {
                            plugins.picked = Some(file.clone());
                            plugins.doubt = false;
                        }
                        cx.notify();
                    }))
                    .child(
                        div()
                            .relative()
                            .p(px(5.))
                            .rounded(px(38.))
                            .when(picked, |d| d.bg(self.accent()))
                            .child(self.badge(plugin.project.as_ref(), &plugin.name, 108.))
                            .when(plugin.newer.is_some(), |d| {
                                d.child(
                                    div()
                                        .absolute()
                                        .right(px(-3.))
                                        .top(px(-3.))
                                        .size(px(30.))
                                        .rounded_full()
                                        .bg(c(AMBER))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(icon("arrow-up", 17., c(0x2A1A00))),
                                )
                            }),
                    )
                    .child(bold(15.5, plugin.name.clone()).max_w(px(160.)).truncate())
            });
        let tiles: Vec<_> = tiles.collect();
        let add = cell()
            .id("add")
            .hover(|s| s.opacity(0.85))
            .on_click(cx.listener(|this, _, _, cx| {
                if let Some(plugins) = this.plugins_mut() {
                    plugins.shop = true;
                }
                cx.notify();
            }))
            .child(
                div().p(px(5.)).child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(108.))
                        .rounded(px(33.))
                        .border_2()
                        .border_dashed()
                        .border_color(white(0.6))
                        .child(icon("plus", 44., gpui::white())),
                ),
            )
            .child(bold(15.5, "Yeni ekle"));
        let grid = div()
            .id("own-plugins")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .flex()
            .flex_wrap()
            .content_start()
            .gap_y(px(28.))
            .pt(px(10.))
            .children(tiles)
            .when(plugins.list.is_some(), |d| d.child(add));
        let detail = chosen.map(|plugin| {
            let busy = plugins.work.is_some();
            let (file, on) = (plugin.file.clone(), plugin.on);
            let toggle = switch("own-on", on, self.accent())
                .when(busy, |d| d.opacity(0.5))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let file = file.clone();
                    this.order(|server| Ask::SwitchPlugin {
                        server,
                        file,
                        on: !on,
                    });
                    cx.notify();
                }));
            let from = if plugin.project.is_some() {
                "Modrinth'ten"
            } else {
                "Elle konmuş"
            };
            let card = self
                .glass(26.)
                .relative()
                .p(px(28.))
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(
                    div()
                        .relative()
                        .flex()
                        .items_center()
                        .gap(px(16.))
                        .child(self.badge(plugin.project.as_ref(), &plugin.name, 78.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(heading(24., plugin.name.clone()))
                                .child(soft(15., from)),
                        )
                        .child(toggle),
                )
                .children(
                    plugin
                        .about
                        .clone()
                        .map(|text| words(text).max_h(px(140.)).overflow_hidden()),
                )
                .child(fact("Sürüm", plugin.version.clone()))
                .when(!plugin.authors.is_empty(), |d| {
                    d.child(fact("Geliştirici", plugin.authors.join(", ")))
                });
            let file = plugin.file.clone();
            let card = match (&plugin.newer, plugins.doubt) {
                (_, true) => {
                    let yes = pill("yes-bin", "Sil", c(RED), gpui::white())
                        .flex_1()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let file = file.clone();
                            this.order(|server| Ask::DeletePlugin { server, file });
                            if let Some(plugins) = this.plugins_mut() {
                                plugins.doubt = false;
                            }
                            cx.notify();
                        }));
                    let no = pill("no-bin", "Vazgeç", white(0.14), gpui::white())
                        .flex_1()
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(plugins) = this.plugins_mut() {
                                plugins.doubt = false;
                            }
                            cx.notify();
                        }));
                    card.child(words(format!(
                        "Önce yedek alınır, sonra {} silinir. Ayarları yerinde kalır.",
                        self.addon()
                    )))
                    .child(div().relative().flex().gap(px(9.)).child(no).child(yes))
                }
                (newer, false) => {
                    let bin = round("bin-own", "trash", "Sil", white(0.14)).on_click(cx.listener(
                        |this, _, _, cx| {
                            if let Some(plugins) = this.plugins_mut() {
                                plugins.doubt = true;
                            }
                            cx.notify();
                        },
                    ));
                    let update = newer.as_ref().map(|version| {
                        pill(
                            "newer",
                            format!("{version} sürümüne geç"),
                            c(AMBER),
                            c(0x2A1A00),
                        )
                        .flex_1()
                        .min_w_0()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let file = file.clone();
                            this.order(|server| Ask::UpdatePlugin { server, file });
                            cx.notify();
                        }))
                    });
                    card.when(!busy, |d| {
                        d.child(
                            div()
                                .relative()
                                .flex()
                                .gap(px(9.))
                                .when(newer.is_none(), |d| d.justify_end())
                                .children(update)
                                .child(bin),
                        )
                    })
                }
            };
            card.into_any_element()
        });
        (grid.into_any_element(), detail)
    }

    /// Modrinth araması.
    fn shop(&self, window: &Window, cx: &mut Context<Self>) -> (AnyElement, Option<AnyElement>) {
        let Some(live) = &self.live else {
            return (div().into_any_element(), None);
        };
        let plugins = &live.plugins;
        let back = round("back-shop", "x", "Kurulu olanlara dön", white(0.14))
            .size(px(46.))
            .on_click(cx.listener(|this, _, _, cx| {
                if let Some(plugins) = this.plugins_mut() {
                    plugins.shop = false;
                }
                cx.notify();
            }));
        let field = self
            .glass(24.)
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(14.))
            .h(px(66.))
            .pl(px(24.))
            .pr(px(10.))
            .text_size(px(18.))
            .child(
                div()
                    .relative()
                    .child(icon("magnifying-glass", 22., gpui::white())),
            )
            .child(
                self.input(
                    Field::Plugin,
                    if self.software().is_some_and(modded) {
                        "Modrinth'te mod ara"
                    } else {
                        "Modrinth'te eklenti ara"
                    },
                    window,
                    cx,
                )
                .relative(),
            )
            .child(div().relative().child(back));
        let cards = plugins.found.iter().enumerate().map(|(i, found)| {
            let on = plugins.wanted.as_ref() == Some(&found.project);
            let project = found.project.clone();
            div()
                .id(("found-plugin", i))
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(16.))
                .p(px(14.))
                .rounded(px(22.))
                .cursor_pointer()
                .taps()
                .bg(gpui::black().opacity(if on { 0.62 } else { 0.4 }))
                .border_2()
                .border_color(if on {
                    self.accent()
                } else {
                    gpui::transparent_black()
                })
                .hover(|s| s.bg(gpui::black().opacity(0.55)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.want_offer(project.clone());
                    cx.notify();
                }))
                .child(self.badge(Some(&found.project), &found.name, 64.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.))
                                .child(bold(17., found.name.clone()).min_w_0().truncate())
                                .when(found.installed, |d| {
                                    d.child(
                                        bold(12.5, "Kurulu")
                                            .flex_none()
                                            .px(px(9.))
                                            .py(px(2.))
                                            .rounded(px(9.))
                                            .bg(self.accent())
                                            .text_color(c(0x10200A)),
                                    )
                                }),
                        )
                        .child(soft(14.5, found.about.clone()).truncate())
                        .child(
                            soft(
                                13.5,
                                format!(
                                    "{}, {} indirme{}",
                                    found.author,
                                    amount(found.downloads),
                                    if found.players_too {
                                        ", oyuncular da kurmalı"
                                    } else {
                                        ""
                                    }
                                ),
                            )
                            .text_color(white(0.55)),
                        ),
                )
        });
        let cards: Vec<_> = cards.collect();
        let left = (plugins.total as usize).saturating_sub(plugins.found.len());
        let more = (left > 0 && !plugins.looking).then(|| {
            pill("more", "Daha fazla göster", white(0.14), gpui::white()).on_click(cx.listener(
                |this, _, _, cx| {
                    this.find_more();
                    cx.notify();
                },
            ))
        });
        let note = if plugins.looking {
            Some("Aranıyor")
        } else if plugins.found.is_empty() {
            Some("Bu sürüme uyan bir şey bulunamadı")
        } else {
            None
        };
        let list = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(field)
            .child(self.other_ways(cx))
            .child(
                div()
                    .id("shop")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(px(9.))
                    .children(cards)
                    .children(
                        note.map(|text| soft(17., text).flex_none().py(px(16.)).text_center()),
                    )
                    .children(more),
            );
        let offer = plugins.wanted.as_ref().map(|project| match &plugins.offer {
            Some(offer) if offer.project == *project => self.offer(offer, plugins, cx),
            _ => self
                .glass(26.)
                .relative()
                .p(px(28.))
                .child(soft(17., "Ayrıntılar alınıyor").relative())
                .into_any_element(),
        });
        (list.into_any_element(), offer)
    }

    fn offer(&self, offer: &PluginOffer, plugins: &Plugins, cx: &mut Context<Self>) -> AnyElement {
        let installed = plugins
            .list
            .iter()
            .flatten()
            .any(|p| p.project.as_ref() == Some(&offer.project));
        let busy = plugins.work.is_some();
        let page: SharedString = offer.page.clone().into();
        let (project, release) = (offer.project.clone(), offer.release.clone());
        let trial = match offer.channel {
            Channel::Release => None,
            Channel::Beta => Some("Kararlı sürümü yok, bu bir beta."),
            Channel::Alpha => Some("Kararlı sürümü yok, bu bir alfa. Hata çıkabilir."),
        };
        let install = pill(
            "install",
            if installed { "Kurulu" } else { "Kur" },
            self.accent(),
            c(0x10200A),
        )
        .flex_1()
        .when(installed || busy, |d| d.opacity(0.5))
        .when(!installed && !busy, |d| {
            d.on_click(cx.listener(move |this, _, _, cx| {
                let (project, release) = (project.clone(), release.clone());
                this.order(|server| Ask::InstallPlugin {
                    server,
                    project,
                    release,
                });
                cx.notify();
            }))
        });
        self.glass(26.)
            .relative()
            .p(px(28.))
            .flex()
            .flex_col()
            .gap(px(11.))
            .child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .child(self.badge(Some(&offer.project), &offer.name, 78.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(heading(24., offer.name.clone()))
                            .child(soft(15., offer.author.clone())),
                    ),
            )
            .child(fact("İndirilme", amount(offer.downloads)))
            .child(fact("Sürüm", offer.version.clone()))
            .child(fact("Boyut", weight(offer.bytes)))
            .when(!offer.needs.is_empty(), |d| {
                d.child(words(format!(
                    "Birlikte kurulacak: {}",
                    offer.needs.join(", ")
                )))
            })
            .when(!offer.players_too.is_empty(), |d| {
                d.child(
                    words(format!(
                        "Oyuncuların da bilgisayarına kurması gerekenler: {}",
                        offer.players_too.join(", ")
                    ))
                    .text_color(c(AMBER)),
                )
            })
            .when(!offer.off.is_empty(), |d| {
                d.child(
                    words(format!(
                        "Çalışması için önce şunu aç: {}",
                        offer.off.join(", ")
                    ))
                    .text_color(c(AMBER)),
                )
            })
            .children(trial.map(|text| words(text).text_color(c(AMBER))))
            .child(words(format!(
                "{} sunucunda her şeyi yapabilir. Yalnızca güvendiğin geliştiricilerinkini kur.",
                self.addons()
            )))
            .child(
                div().relative().flex().gap(px(9.)).child(install).child(
                    pill("page", "Sayfası", white(0.14), gpui::white())
                        .on_click(move |_, _, cx| cx.open_url(&page)),
                ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(project: &str) -> FoundPlugin {
        FoundPlugin {
            project: project.into(),
            name: project.into(),
            about: String::new(),
            author: String::new(),
            downloads: 0,
            installed: false,
            players_too: false,
        }
    }

    #[test]
    fn a_search_waits_for_the_typing_to_stop() {
        let mut p = Plugins::default();
        assert_eq!(p.settle("").as_deref(), Some(""));
        for text in ["c", "ch", "chu"] {
            assert_eq!(p.settle(text), None);
        }
        let asked: Vec<_> = (0..40).filter_map(|_| p.settle("chu ")).collect();
        assert_eq!(asked, ["chu"]);
    }

    #[test]
    fn late_answers_do_not_replace_newer_ones() {
        let mut p = Plugins {
            asked: Some("yeni".into()),
            ..Plugins::default()
        };
        p.arrive("eski", 0, vec![found("a")], 1);
        assert!(p.found.is_empty());
        p.arrive("yeni", 0, vec![found("b")], 2);
        p.arrive("yeni", 1, vec![found("c")], 2);
        assert_eq!(p.found.len(), 2);
        assert_eq!(p.unseen(), ["b", "c"]);
        assert!(p.unseen().is_empty());
    }

    #[test]
    fn amounts_are_short() {
        assert_eq!(
            [950, 1_000, 22_005_107].map(amount),
            ["950", "1 bin", "22 mn"]
        );
        assert_eq!(amount(118_937_394), "118,9 mn");
    }
}
