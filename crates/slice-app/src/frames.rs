//! Rust sunucusunun üç hâli: sade, Carbon'lu, Oxide'lı. Kurma, kaldırma ve aralarında geçiş.

use gpui::{AnyElement, Context, Div, SharedString, div, prelude::*, px};
use slice_proto::{Ask, Framework, FrameworkKind};

use crate::{
    backups::weight,
    carbon::heading,
    icons::icon,
    shell::Shell,
    sound::Taps,
    ui::{AMBER, LIME, RED, bold, c, pill, round, soft, white},
};

/// Kartın anlattıkları.
struct Words {
    glyph: &'static str,
    name: &'static str,
    short: &'static str,
    facts: [&'static str; 3],
}

const PLAIN: Words = Words {
    glyph: "game-controller",
    name: "Sade",
    short: "Oyunun kendisi",
    facts: [
        "Sunucu listesinde \"Community\" bölümünde görünür",
        "Oyun güncellenince beklemeden açılır",
        "Eklenti çalışmaz",
    ],
};

fn words(kind: FrameworkKind) -> Words {
    match kind {
        FrameworkKind::Carbon => Words {
            glyph: "lightning",
            name: "Carbon",
            short: "Yeni ve hızlı",
            facts: [
                "2x, 5x toplama ve yığın ayarı içinde gelir",
                "Oxide için yazılmış eklentileri de çalıştırır",
                "Büyük oyun güncellemesinden sonra yenisi gerekebilir",
            ],
        },
        FrameworkKind::Oxide => Words {
            glyph: "toolbox",
            name: "Oxide",
            short: "En eskisi, eklentilerin çoğu ona yazıldı",
            facts: [
                "Yalnız Oxide'da çalışan eklentin varsa bunu seç",
                "Oyun güncellenince yenisi çıkana kadar sunucu açılmaz",
                "Bu sunucuya oyunun küçük bir kopyasını koyar (100 MB)",
            ],
        },
    }
}

/// "Carbon'u", "Oxide'ı"
fn it(kind: FrameworkKind) -> &'static str {
    match kind {
        FrameworkKind::Carbon => "Carbon'u",
        FrameworkKind::Oxide => "Oxide'ı",
    }
}

fn to(kind: FrameworkKind) -> &'static str {
    match kind {
        FrameworkKind::Carbon => "Carbon'a",
        FrameworkKind::Oxide => "Oxide'a",
    }
}

/// Geçmeden önce okunanlar.
fn warnings(
    to: Option<FrameworkKind>,
    from: Option<FrameworkKind>,
    plugins: usize,
    only_carbon: &[String],
) -> Vec<String> {
    let mut out = Vec::new();
    match (to, from) {
        (None, _) if plugins > 0 => {
            out.push(format!(
                "{plugins} eklentin ve ayarları durur ama çalışmaz."
            ));
        }
        (None, _) => {}
        (Some(_), from) => {
            if plugins > 0 {
                out.push(format!(
                    "{plugins} eklentin ayarları ve verileriyle birlikte taşınır."
                ));
            }
            if from.is_some() {
                out.push(
                    "Oyunculara verdiğin eklenti izinleri taşınmaz, yeniden vermen gerekir.".into(),
                );
            }
            if from == Some(FrameworkKind::Carbon) {
                out.push("Carbon'un 2x, 5x toplama ve yığın ayarı çalışmaz.".into());
            }
        }
    }
    if to == Some(FrameworkKind::Oxide) && !only_carbon.is_empty() {
        out.push(format!(
            "Yalnız Carbon için yazılmış, Oxide'da çalışmayacak: {}.",
            only_carbon.join(", ")
        ));
    }
    if plugins > 0 || from.is_some() {
        out.push("Önce yedek alınır.".into());
    }
    out
}

impl Shell {
    /// Üç kart. Biri kuruluyken geçiş için de bu açılır.
    pub fn frames_page(&self, closed: bool, cx: &mut Context<Self>) -> AnyElement {
        let Some(mods) = self.live.as_ref().map(|l| &l.mods) else {
            return div().into_any_element();
        };
        let now = mods.installed().map(|f| f.kind);
        let mut cards = vec![self.frame_card(None, now, closed, cx)];
        let all = mods.frameworks.iter().flatten();
        cards.extend(all.map(|f| self.frame_card(Some(f), now, closed, cx)));
        let note = match (closed, now) {
            (false, _) => "Değiştirmek için önce sunucuyu kapat.",
            (true, None) => {
                "Eklenti takmak için birini seç. İkisi de sunucunu \"Modded\" bölümüne geçirir; bazı oyuncular o bölüme bakmaz. İstediğin zaman geri dönersin."
            }
            (true, Some(_)) => "Aynı anda yalnız biri çalışır.",
        };
        div()
            .absolute()
            .top(px(112.))
            .bottom(px(146.))
            .left_0()
            .right_0()
            .px(px(36.))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(20.))
            .child(
                div()
                    .w_full()
                    .max_w(px(1180.))
                    .flex()
                    .gap(px(18.))
                    .children(cards),
            )
            .child(
                self.glass(22.)
                    .relative()
                    .max_w(px(1180.))
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .pl(px(24.))
                    .pr(px(if now.is_some() { 10. } else { 24. }))
                    .py(px(12.))
                    .child(
                        bold(15.5, note)
                            .relative()
                            .when(!closed, |d| d.text_color(c(AMBER))),
                    )
                    .when(now.is_some(), |d| {
                        d.child(
                            pill("frames-back", "Eklentilere dön", white(0.16), gpui::white())
                                .h(px(44.))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(live) = &mut this.live {
                                        live.mods.choosing = None;
                                    }
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .into_any_element()
    }

    /// `to`: `None` sade sunucu.
    fn frame_card(
        &self,
        to_frame: Option<&Framework>,
        now: Option<FrameworkKind>,
        closed: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let kind = to_frame.map(|f| f.kind);
        let words = kind.map_or(PLAIN, words);
        let here = kind == now;
        let mods = self.live.as_ref().map(|l| &l.mods);
        let sure = mods.is_some_and(|m| m.choosing == Some(Some(kind)));
        let id = |what: &str| SharedString::from(format!("frame-{what}-{}", words.name));
        let about = match to_frame {
            None => "Ek bir şey inmez".to_owned(),
            Some(f) => {
                let version = f.installed.clone().filter(|_| here).or(f.latest.clone());
                let size = f
                    .bytes
                    .filter(|_| !here)
                    .map(|b| format!(", {}", weight(b)));
                version.map_or("Sürümü öğrenilemedi".into(), |v| {
                    format!("{v}{}", size.unwrap_or_default())
                })
            }
        };
        let facts = words.facts.map(|fact| {
            div()
                .relative()
                .flex()
                .gap(px(11.))
                .child(
                    div()
                        .flex_none()
                        .mt(px(8.))
                        .size(px(6.))
                        .rounded_full()
                        .bg(white(0.55)),
                )
                .child(soft(15.5, fact).flex_1().min_w_0())
        });
        let plugins = mods.map_or(0, |m| m.count);
        let only_carbon = mods.map(|m| m.only_carbon.as_slice()).unwrap_or_default();
        let warnings = warnings(kind, now, plugins, only_carbon);
        // Sade başlangıçta kurmanın geri dönüşü kolaydır; taşınacak bir şey varsa önce okunur.
        let ask = now.is_some() || plugins > 0;
        let latest = to_frame.and_then(|f| f.latest.clone());
        let blocked = match to_frame {
            _ if here => None,
            Some(f) if f.misfit => Some("Yeni oyun sürümü için Oxide henüz çıkmadı"),
            Some(f) if f.latest.is_none() => Some("Sürümü öğrenilemedi, internetini denetle"),
            _ => None,
        };
        let go = cx.listener(move |this, _, _, cx| {
            if let Some(live) = &mut this.live {
                if ask && !sure {
                    live.mods.choosing = Some(Some(kind));
                    cx.notify();
                    return;
                }
                live.mods.choosing = None;
            }
            let version = latest.clone();
            this.order(|server| match kind.zip(version) {
                Some((framework, version)) => Ask::InstallFramework {
                    server,
                    framework,
                    version,
                },
                None => Ask::RemoveFramework { server },
            });
            cx.notify();
        });
        let label = match (kind, sure, now.is_some()) {
            (_, true, _) => "Eminim, geç".to_owned(),
            (None, ..) => "Sadeye dön".into(),
            (Some(kind), _, true) => format!("{} geç", to(kind)),
            (Some(kind), _, false) => format!("{} kur", it(kind)),
        };
        self.glass(30.)
            .relative()
            .flex_1()
            .min_w_0()
            .p(px(28.))
            .flex()
            .flex_col()
            .gap(px(16.))
            .when(here, |d| d.border_2().border_color(c(LIME)))
            .child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(icon(
                        words.glyph,
                        40.,
                        if here { c(LIME) } else { gpui::white() },
                    ))
                    .when(here, |d| {
                        d.child(
                            bold(13.5, "Şu an bu")
                                .px(px(12.))
                                .py(px(4.))
                                .rounded_full()
                                .bg(c(LIME))
                                .text_color(c(0x10200A)),
                        )
                    }),
            )
            .child(
                div()
                    .relative()
                    .child(heading(30., words.name))
                    .child(soft(16., words.short)),
            )
            .map(|d| {
                if sure {
                    d.child(
                        div()
                            .relative()
                            .flex_1()
                            .p(px(16.))
                            .rounded(px(18.))
                            .bg(c(AMBER).opacity(0.16))
                            .flex()
                            .flex_col()
                            .gap(px(9.))
                            .children(warnings.into_iter().map(|line| soft(15., line))),
                    )
                } else {
                    d.child(
                        div()
                            .relative()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(9.))
                            .children(facts),
                    )
                }
            })
            .child(soft(14.5, about).relative())
            .when(!here, |d| match (blocked, closed) {
                (Some(why), _) => d.child(bold(15., why).relative().text_color(c(AMBER))),
                (None, false) => d.child(
                    pill(id("wait"), label, white(0.1), white(0.45))
                        .relative()
                        .cursor_default(),
                ),
                (None, true) => {
                    let (ground, ink) = match (sure, kind) {
                        (true, None) => (c(RED), gpui::white()),
                        (_, None) => (white(0.16), gpui::white()),
                        _ => (c(LIME), c(0x10200A)),
                    };
                    d.child(
                        div()
                            .relative()
                            .flex()
                            .gap(px(10.))
                            .child(pill(id("go"), label, ground, ink).flex_1().on_click(go))
                            .when(sure, |d| {
                                d.child(round(id("no"), "x", "Vazgeç", white(0.16)).on_click(
                                    cx.listener(|this, _, _, cx| {
                                        if let Some(live) = &mut this.live {
                                            live.mods.choosing = Some(None);
                                        }
                                        cx.notify();
                                    }),
                                ))
                            }),
                    )
                }
            })
    }

    /// Kurulu çatının şeridi: sürümü, güncellemesi, değiştirmesi.
    pub fn frame_bar(&self, framework: &Framework, closed: bool, cx: &mut Context<Self>) -> Div {
        let installed = framework.installed.as_deref().unwrap_or_default();
        let newer = framework.latest.clone().filter(|v| v != installed);
        let newer = newer.filter(|_| closed && !framework.misfit);
        let kind = framework.kind;
        let about = if framework.waits && newer.is_none() {
            "Oyun güncellendi, bu sürüm ona uymuyor. Yenisi çıkana kadar sunucu açılmaz; beklemeyeceksen değiştir."
        } else if framework.waits {
            "Oyun güncellendi, bu sürüm ona uymuyor. Sunucuyu açmak için güncelle."
        } else if closed {
            "Sunucun \"Modded\" listesinde görünür"
        } else {
            "Güncellemek ya da değiştirmek için sunucuyu kapat"
        };
        self.glass(24.)
            .relative()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(12.))
            .px(px(22.))
            .py(px(13.))
            .when(framework.waits, |d| d.border_2().border_color(c(AMBER)))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .child(bold(17., format!("{} {installed}", framework.name)).truncate())
                    .child(soft(14., about).when(framework.waits, |d| d.text_color(c(AMBER)))),
            )
            .when_some(newer, |d, version| {
                d.child(
                    pill(
                        "mods-newer",
                        format!("{version} sürümüne geç"),
                        c(LIME),
                        c(0x10200A),
                    )
                    .h(px(44.))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let version = version.clone();
                        this.order(|server| Ask::InstallFramework {
                            server,
                            framework: kind,
                            version,
                        });
                        cx.notify();
                    })),
                )
            })
            .child(
                pill("mods-change", "Değiştir", white(0.16), gpui::white())
                    .h(px(44.))
                    .taps()
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(live) = &mut this.live {
                            live.mods.choosing = Some(None);
                        }
                        cx.notify();
                    })),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_lost_is_said_before_switching() {
        let (carbon, oxide) = (Some(FrameworkKind::Carbon), Some(FrameworkKind::Oxide));
        let own = ["Kapı".to_owned()];
        let said = warnings(oxide, carbon, 3, &own).join(" ");
        assert!(said.contains("3 eklentin") && said.contains("izinleri taşınmaz"));
        assert!(said.contains("Kapı") && said.contains("5x") && said.contains("yedek"));
        let said = warnings(carbon, oxide, 3, &own).join(" ");
        assert!(!said.contains("Kapı") && !said.contains("5x"));
        assert!(warnings(None, carbon, 2, &own)[0].contains("çalışmaz"));
        assert!(warnings(carbon, None, 0, &[]).is_empty());
    }
}
