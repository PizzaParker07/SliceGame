//! Rust sunucusunun eklentileri: listesi, dosyadan ekleme ve eklentinin ayarları. Carbon ve Oxide
//! seçimi `frames.rs`'te, mağazalar `store.rs`'te.

use std::path::PathBuf;

use gpui::{AnyElement, Context, Div, FontWeight, SharedString, Window, div, prelude::*, px};
use serde_json::Value;
use slice_proto::{Ask, Framework, FrameworkKind, Plugin, Reply, State};

use crate::{
    game::modded,
    live::Wait,
    shell::{Field, Shell},
    sound::Taps,
    store::Store,
    ui::{AMBER, LIME, RED, bar, bold, c, ink, pill, round, soft, switch, white},
};

const DANGER: &str = "Bu kod sunucunda tam yetkiyle çalışır: dosyalarını okuyabilir, silebilir, internete bağlanabilir. Yalnız yazarına güvendiğin bir kaynaktan aldıysan ekle.";

#[derive(Default)]
pub struct Mods {
    pub frameworks: Option<Vec<Framework>>,
    /// Öteki çatıya geçilirse taşınacak eklenti sayısı ve Oxide'da çalışmayacakların adı.
    pub count: usize,
    pub only_carbon: Vec<String>,
    /// Üç kart açık; içteki, onayı beklenen seçim (`None`: sade).
    pub choosing: Option<Option<Option<FrameworkKind>>>,
    pub store: Option<Store>,
    /// Paketteki sıradaki eklenti: önceki eklenince sorulur.
    next: Option<(PathBuf, String)>,
    /// Seçilen dosya ve servisin içinde gördüğü eklenti; onay bekler.
    offer: Option<Offer>,
    pub path: Option<PathBuf>,
    /// Dosya kopyalanıyor.
    pub busy: bool,
    picked: Option<String>,
    settings: Option<Settings>,
    /// Silme onayı bekliyor.
    doubt: bool,
}

struct Offer {
    path: PathBuf,
    plugin: Plugin,
    replaces: Option<String>,
    sha256: String,
    inside: Option<String>,
    more: Vec<String>,
    extras: usize,
}

impl Offer {
    fn after(&self) -> Option<(PathBuf, String)> {
        Some((self.path.clone(), self.more.first()?.clone()))
    }
}

struct Settings {
    file: String,
    stamp: String,
    /// `None`: dosya düz JSON değil (açıklama satırı içeriyor olabilir).
    value: Option<Value>,
    /// Düzenlenen satır.
    editing: Option<usize>,
}

/// Ayar dosyasındaki tek bir değerin yolu (JSON pointer) ve kendisi.
#[derive(Clone, Debug, PartialEq)]
struct Leaf {
    at: String,
    value: Value,
}

fn leaves(value: &Value) -> Vec<Leaf> {
    fn walk(at: String, value: &Value, out: &mut Vec<Leaf>) {
        let step = |key: &str| format!("{at}/{}", key.replace('~', "~0").replace('/', "~1"));
        match value {
            Value::Object(all) => all.iter().for_each(|(k, v)| walk(step(k), v, out)),
            Value::Array(all) => all
                .iter()
                .enumerate()
                .for_each(|(i, v)| walk(step(&i.to_string()), v, out)),
            _ => out.push(Leaf {
                at,
                value: value.clone(),
            }),
        }
    }
    let mut out = Vec::new();
    walk(String::new(), value, &mut out);
    out
}

/// "/Genel/Hız" → ("Genel", "Hız")
fn label(at: &str) -> (String, String) {
    let clean = at
        .trim_start_matches('/')
        .replace("~1", "/")
        .replace("~0", "~");
    match at.trim_start_matches('/').rsplit_once('/') {
        Some((group, name)) => {
            let plain = |s: &str| s.replace("~1", "/").replace("~0", "~");
            (plain(&group.replace('/', " › ")), plain(name))
        }
        None => (String::new(), clean),
    }
}

/// Yazılan metin eski değerin türünde kalmalı; yoksa eklenti dosyayı okuyamaz.
fn typed(old: &Value, text: &str) -> Result<Value, &'static str> {
    let text = text.trim();
    match old {
        Value::Number(old) => {
            let text = text.replace(',', ".");
            let whole = text.parse::<i64>().ok().map(Value::from);
            let part = || text.parse::<f64>().ok().filter(|v| v.is_finite());
            let new = whole.or_else(|| {
                part()
                    .filter(|_| !old.is_i64() && !old.is_u64())
                    .map(Value::from)
            });
            new.ok_or(if old.is_f64() {
                "Buraya sayı yazılmalı"
            } else {
                "Buraya tam sayı yazılmalı"
            })
        }
        _ => Ok(Value::from(text)),
    }
}

pub fn heading(size: f32, text: impl Into<SharedString>) -> Div {
    div()
        .relative()
        .text_size(px(size))
        .line_height(px(size * 1.3))
        .font_weight(FontWeight::BOLD)
        .child(text.into())
}

impl Mods {
    /// Kurulu çatı.
    pub fn installed(&self) -> Option<&Framework> {
        let mut all = self.frameworks.iter().flatten();
        all.find(|f| f.installed.is_some())
    }

    pub fn has(&self, kind: FrameworkKind) -> bool {
        self.installed().is_some_and(|f| f.kind == kind)
    }

    /// Bir dosya okunuyor ya da onay bekliyor.
    pub fn asking(&self) -> bool {
        self.busy || self.path.is_some() || self.offer.is_some() || self.next.is_some()
    }

    /// Onay kartı ekranda.
    pub fn offering(&self) -> bool {
        self.offer.is_some()
    }

    pub fn offered(&mut self, reply: Reply) {
        if let Reply::PluginFile {
            plugin,
            replaces,
            sha256,
            inside,
            more,
            extras,
        } = reply
        {
            self.offer = self.path.take().map(|path| Offer {
                path,
                plugin,
                replaces,
                sha256,
                inside,
                more,
                extras,
            });
        }
    }

    pub fn opened(&mut self, file: String, text: &str, stamp: String) {
        self.settings = Some(Settings {
            file,
            stamp,
            value: serde_json::from_str(text).ok(),
            editing: None,
        });
    }

    fn chosen<'a>(&self, list: &'a [Plugin]) -> Option<&'a Plugin> {
        let picked = list.iter().find(|p| Some(&p.file) == self.picked.as_ref());
        picked.or(list.first())
    }
}

impl Shell {
    fn mods(&mut self) -> Option<&mut Mods> {
        self.live.as_mut().map(|l| &mut l.mods)
    }

    pub fn ask_mods(&mut self) {
        let Some(live) = &mut self.live else { return };
        let Some(server) = live.current.clone() else {
            return;
        };
        live.ask(
            Ask::Framework {
                server: server.clone(),
            },
            Wait::Framework,
        );
        live.ask(Ask::Plugins { server }, Wait::Plugins);
    }

    /// Aynı paketteki sıradaki eklentiyi sorar.
    pub fn next_in_package(&mut self) {
        let Some(live) = &mut self.live else { return };
        let (Some((path, name)), Some(server)) = (live.mods.next.take(), live.current.clone())
        else {
            return;
        };
        live.mods.path = Some(path.clone());
        let inside = Some(name);
        live.ask(
            Ask::ReadPlugin {
                server,
                path,
                inside,
            },
            Wait::PluginFile,
        );
    }

    pub fn open_settings(&mut self, file: String) {
        let Some(live) = &mut self.live else { return };
        let Some(server) = live.current.clone() else {
            return;
        };
        live.ask(
            Ask::PluginSettings {
                server,
                file: file.clone(),
            },
            Wait::PluginSettings(file),
        );
    }

    /// Değeri dosyaya yazar ve dosyayı yeniden okur (kimliği değişir).
    fn save_leaf(&mut self, at: &str, new: Value) {
        let Some(live) = &mut self.live else { return };
        let Some(server) = live.current.clone() else {
            return;
        };
        let Some(open) = &mut live.mods.settings else {
            return;
        };
        let Some(slot) = open.value.as_mut().and_then(|v| v.pointer_mut(at)) else {
            return;
        };
        *slot = new;
        open.editing = None;
        let Some(text) = open
            .value
            .as_ref()
            .and_then(|v| serde_json::to_string_pretty(v).ok())
        else {
            return;
        };
        let (file, stamp) = (open.file.clone(), open.stamp.clone());
        live.ask(
            Ask::SavePluginSettings {
                server,
                file: file.clone(),
                text,
                stamp,
            },
            Wait::SettingsSaved(file),
        );
    }

    /// Kutuda yazılan değeri kaydeder.
    pub fn save_typed(&mut self) {
        let text = self.text(Field::Value).to_owned();
        let open = self.live.as_ref().and_then(|l| l.mods.settings.as_ref());
        let leaf = open.and_then(|s| leaves(s.value.as_ref()?).get(s.editing?).cloned());
        let Some(leaf) = leaf else { return };
        match typed(&leaf.value, &text) {
            Ok(new) => {
                self.take_text(Field::Value);
                self.save_leaf(&leaf.at, new);
            }
            Err(why) => self.tell(why),
        }
    }

    pub fn mods_page(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(live) = &self.live else {
            return div().into_any_element();
        };
        let closed = live
            .server()
            .is_some_and(|s| matches!(s.state, State::Stopped | State::Crashed { .. }));
        let mods = &live.mods;
        if let Some(work) = &live.plugins.work {
            return self
                .mods_card()
                .child(heading(30., work.step.clone()))
                .child(bar(("mods-bar", 1_usize), work.done, 12., c(LIME)).relative())
                .into_any_element_in_middle();
        }
        if mods.frameworks.is_none() {
            return self
                .mods_card()
                .child(heading(30., "Eklentiler okunuyor"))
                .into_any_element_in_middle();
        }
        if let Some(offer) = &mods.offer {
            return self.offer_card(offer, cx);
        }
        let Some(framework) = mods.installed().filter(|_| mods.choosing.is_none()) else {
            return self.frames_page(closed, cx);
        };
        if self.browsing() {
            return self.web_page(window, cx);
        }
        let list = live.plugins.list.as_deref().unwrap_or_default();
        let chosen = mods.chosen(list);
        let rows = list.iter().enumerate().map(|(i, plugin)| {
            let on = chosen.is_some_and(|p| p.file == plugin.file);
            let (file, flip) = (plugin.file.clone(), (plugin.file.clone(), !plugin.on));
            div()
                .id(("mod", i))
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(14.))
                .h(px(66.))
                .px(px(16.))
                .rounded(px(18.))
                .cursor_pointer()
                .taps()
                .when(on, |d| d.bg(white(0.15)))
                .hover(|s| s.bg(white(0.1)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(mods) = this.mods() {
                        mods.picked = Some(file.clone());
                        mods.settings = None;
                        mods.doubt = false;
                        mods.store = None;
                    }
                    cx.notify();
                }))
                .child(div().size(px(10.)).flex_none().rounded_full().bg(c(
                    match (&plugin.trouble, plugin.on) {
                        (Some(_), _) => RED,
                        (None, true) => LIME,
                        (None, false) => 0x8B9096,
                    },
                )))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(bold(17., plugin.name.clone()).truncate())
                        .child(soft(14., plugin.version.clone())),
                )
                .child(
                    switch(("mod-on", i), plugin.on, self.accent()).on_click(cx.listener(
                        move |this, _, _, cx| {
                            let (file, on) = flip.clone();
                            this.order(|server| Ask::SwitchPlugin { server, file, on });
                            cx.stop_propagation();
                            cx.notify();
                        },
                    )),
                )
        });
        let rows: Vec<_> = rows.collect();
        let empty = rows.is_empty();
        let left = self
            .glass(26.)
            .relative()
            .w(px(470.))
            .flex_none()
            .h_full()
            .p(px(12.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .id("mods")
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .overflow_y_scroll()
                    .when(empty, |d| {
                        d.child(
                            soft(
                                16.,
                                "Henüz eklenti yok. uMod ya da Codefling'de bul, ya da bilgisayarındaki dosyayı ekle.",
                            )
                            .p(px(16.)),
                        )
                    })
                    .children(rows),
            )
            .child(
                div()
                    .relative()
                    .flex()
                    .gap(px(10.))
                    .child(
                        pill("find-mod", "Eklenti bul", c(LIME), c(0x10200A))
                            .flex_1()
                            .on_click(cx.listener(|this, _, _, cx| {
                                if !this.open_web(false, cx)
                                    && let Some(mods) = this.mods()
                                {
                                    mods.store.get_or_insert_default();
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        pill("add-mod", "Dosyadan ekle", white(0.16), gpui::white())
                            .flex_1()
                            .on_click(cx.listener(|this, _, _, cx| this.pick_plugin(cx))),
                    ),
            );
        // Eklenti yokken mağaza kendiliğinden açıktır.
        let store = mods.store.or(list.is_empty().then(Store::default));
        let right = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(self.frame_bar(framework, closed, cx))
            .children(self.watch_bar(cx))
            .map(|d| match (store, chosen) {
                (Some(store), _) => d.child(self.store_card(store, window, cx)),
                (None, chosen) => {
                    d.children(chosen.map(|plugin| self.mod_card(plugin, window, cx)))
                }
            });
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
                    .max_w(px(1300.))
                    .h_full()
                    .flex()
                    .gap(px(20.))
                    .child(left)
                    .child(right),
            )
            .into_any_element()
    }

    fn mods_card(&self) -> Div {
        self.glass(32.)
            .relative()
            .w(px(600.))
            .p(px(38.))
            .flex()
            .flex_col()
            .gap(px(18.))
    }

    /// Seçilen dosya, eklenmeden önce.
    pub fn file_offer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let offer = self.live.as_ref()?.mods.offer.as_ref()?;
        Some(self.offer_card(offer, cx))
    }

    fn offer_card(&self, offer: &Offer, cx: &mut Context<Self>) -> AnyElement {
        let plugin = &offer.plugin;
        let by = match plugin.authors.is_empty() {
            true => "Yazarı belirtilmemiş".to_string(),
            false => format!("Yazan: {}", plugin.authors.join(", ")),
        };
        let version = match &offer.replaces {
            Some(old) => format!("{old} yerine {}", plugin.version),
            None => plugin.version.clone(),
        };
        self.mods_card()
            .child(heading(32., plugin.name.clone()))
            .child(soft(17., format!("{version}. {by}.")))
            .children(plugin.about.clone().map(|about| soft(16., about)))
            .when(self.software().is_some_and(modded), |d| {
                d.child(soft(
                    16.,
                    "Oyuna blok ya da eşya ekliyorsa oyuncuların da kurması gerekir.",
                ))
            })
            .when(!offer.more.is_empty(), |d| {
                let left = offer.more.len();
                d.child(bold(
                    16.,
                    format!("Bu pakette {left} eklenti daha var, sırayla soracağım."),
                ))
            })
            .when(offer.extras > 0, |d| {
                d.child(soft(
                    16.,
                    format!(
                        "Paketteki öteki {} dosya (ayar, resim, harita) eklenmez. Gerekliyse yanındaki açıklamada yazar.",
                        offer.extras
                    ),
                ))
            })
            .child(
                div()
                    .relative()
                    .p(px(18.))
                    .rounded(px(20.))
                    .bg(c(AMBER).opacity(0.18))
                    .child(bold(16., DANGER).text_color(c(AMBER))),
            )
            .child(
                div()
                    .relative()
                    .flex()
                    .gap(px(10.))
                    .child(
                        pill("offer-yes", "Güveniyorum, ekle", c(LIME), c(0x10200A)).on_click(
                            cx.listener(|this, _, _, cx| {
                                let offer = this.mods().and_then(|m| m.offer.take());
                                if let Some(offer) = offer {
                                    if let Some(live) = &mut this.live {
                                        live.plugins.shop = false;
                                        live.mods.store = None;
                                        live.mods.next = offer.after();
                                    }
                                    this.order(|server| Ask::AddPlugin {
                                        server,
                                        path: offer.path,
                                        inside: offer.inside,
                                        sha256: offer.sha256,
                                    });
                                }
                                cx.notify();
                            }),
                        ),
                    )
                    .when(!offer.more.is_empty(), |d| {
                        d.child(
                            pill("offer-skip", "Bunu geç", white(0.16), gpui::white()).on_click(
                                cx.listener(|this, _, _, cx| {
                                    if let Some(mods) = this.mods() {
                                        let offer = mods.offer.take();
                                        mods.next = offer.and_then(|o| o.after());
                                    }
                                    this.next_in_package();
                                    cx.notify();
                                }),
                            ),
                        )
                    })
                    .child(
                        pill("offer-no", "Vazgeç", white(0.16), gpui::white()).on_click(
                            cx.listener(|this, _, _, cx| {
                                if let Some(mods) = this.mods() {
                                    mods.offer = None;
                                }
                                cx.notify();
                            }),
                        ),
                    ),
            )
            .into_any_element_in_middle()
    }

    fn mod_card(&self, plugin: &Plugin, window: &Window, cx: &mut Context<Self>) -> Div {
        let mods = self.live.as_ref().map(|l| &l.mods);
        let doubt = mods.is_some_and(|m| m.doubt);
        let open = mods
            .and_then(|m| m.settings.as_ref())
            .filter(|s| s.file == plugin.file);
        let (gone, look) = (plugin.file.clone(), plugin.file.clone());
        let by = plugin.authors.join(", ");
        self.glass(26.)
            .relative()
            .flex_1()
            .min_h_0()
            .p(px(26.))
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(heading(30., plugin.name.clone()).truncate())
                            .child(soft(15., format!("{} {by}", plugin.version))),
                    )
                    .when(plugin.settings && open.is_none(), |d| {
                        d.child(
                            pill("mod-settings", "Ayarları", white(0.16), gpui::white()).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.open_settings(look.clone());
                                    cx.notify();
                                }),
                            ),
                        )
                    })
                    .child(if doubt {
                        pill("mod-gone", "Eminim, sil", c(RED), gpui::white())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let file = gone.clone();
                                this.order(|server| Ask::DeletePlugin { server, file });
                                if let Some(mods) = this.mods() {
                                    mods.doubt = false;
                                }
                                cx.notify();
                            }))
                            .into_any_element()
                    } else {
                        round("mod-trash", "trash", "Eklentiyi sil", white(0.16))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(mods) = this.mods() {
                                    mods.doubt = true;
                                }
                                cx.notify();
                            }))
                            .into_any_element()
                    }),
            )
            .children(plugin.about.clone().map(|about| soft(16., about)))
            .children(plugin.trouble.clone().map(|why| {
                div()
                    .relative()
                    .p(px(16.))
                    .rounded(px(18.))
                    .bg(c(RED).opacity(0.18))
                    .child(bold(15., "Çalışmıyor"))
                    .child(soft(14.5, why))
            }))
            .children(open.map(|open| self.settings_list(open, window, cx)))
    }

    fn settings_list(
        &self,
        open: &Settings,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(value) = &open.value else {
            return soft(
                16.,
                "Bu ayar dosyası buradan düzenlenemiyor (içinde açıklama satırı olabilir).",
            )
            .relative()
            .into_any_element();
        };
        let mut last = String::new();
        let mut rows = Vec::new();
        for (i, leaf) in leaves(value).into_iter().enumerate() {
            let (group, name) = label(&leaf.at);
            if group != last {
                rows.push(
                    soft(14., group.clone())
                        .px(px(16.))
                        .pt(px(12.))
                        .into_any_element(),
                );
                last = group;
            }
            let editing = open.editing == Some(i);
            let row = div()
                .id(("leaf", i))
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(16.))
                .min_h(px(50.))
                .px(px(16.))
                .rounded(px(15.))
                .hover(|s| s.bg(white(0.08)))
                .child(bold(15.5, name).flex_1().min_w_0().truncate());
            let row = match leaf.value.clone() {
                Value::Bool(on) => row.child(switch(("leaf-on", i), on, self.accent()).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.save_leaf(&leaf.at, Value::Bool(!on));
                        cx.notify();
                    }),
                )),
                _ if editing => row
                    .child(
                        div()
                            .w(px(260.))
                            .h(px(40.))
                            .px(px(14.))
                            .rounded(px(13.))
                            .bg(gpui::white())
                            .text_color(ink())
                            .text_size(px(16.))
                            .child(self.input(Field::Value, "Yeni değer", window, cx)),
                    )
                    .child(
                        pill("leaf-save", "Kaydet", c(LIME), c(0x10200A))
                            .h(px(40.))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.save_typed();
                                cx.notify();
                            })),
                    ),
                other => {
                    let shown = match other {
                        Value::String(text) => text,
                        Value::Null => "boş".into(),
                        other => other.to_string(),
                    };
                    let start = shown.clone();
                    row.cursor_pointer()
                        .taps()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.texts[Field::Value as usize] = start.clone();
                            if let Some(open) = this.mods().and_then(|m| m.settings.as_mut()) {
                                open.editing = Some(i);
                            }
                            cx.notify();
                        }))
                        .child(soft(15.5, shown).max_w(px(320.)).truncate())
                }
            };
            rows.push(row.into_any_element());
        }
        div()
            .id("mod-leaves")
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .rounded(px(20.))
            .bg(gpui::black().opacity(0.18))
            .p(px(6.))
            .children(rows)
            .into_any_element()
    }
}

trait Middle {
    fn into_any_element_in_middle(self) -> AnyElement;
}

impl Middle for Div {
    fn into_any_element_in_middle(self) -> AnyElement {
        div()
            .absolute()
            .inset_0()
            .pb(px(90.))
            .flex()
            .items_center()
            .justify_center()
            .child(self)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn every_value_of_a_settings_file_can_be_found_again() {
        let file = json!({"Genel": {"a/b": 2, "Açık": true}, "Liste": ["x"], "Hız": 1.5});
        let all = leaves(&file);
        assert_eq!(all.len(), 4);
        for leaf in &all {
            assert_eq!(file.pointer(&leaf.at), Some(&leaf.value), "{}", leaf.at);
        }
        assert_eq!(label("/Genel/a~1b"), ("Genel".into(), "a/b".into()));
        assert_eq!(label("/Hız"), (String::new(), "Hız".into()));
    }

    #[test]
    fn a_number_stays_a_number() {
        assert_eq!(typed(&json!(2), "5"), Ok(json!(5)));
        assert_eq!(typed(&json!(1.5), "2,5"), Ok(json!(2.5)));
        assert!(typed(&json!(2), "2,5").is_err());
        assert!(typed(&json!(2), "çok").is_err());
        assert!(typed(&json!(1.5), "inf").is_err());
        assert_eq!(typed(&json!("a"), "5"), Ok(json!("5")));
    }
}
