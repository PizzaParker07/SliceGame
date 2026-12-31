//! Gerçek sunucunun türü, sürümü ve oyun ayarları.

use gpui::{
    AnyElement, Context, Div, FontWeight, IntoElement, MouseButton, MouseDownEvent, SharedString,
    div, prelude::*, px,
};
use slice_proto::{Ask, Difficulty, GameSettings, GameVersion, Software, State};

use crate::{
    icons::icon,
    motion::{raised, rise, shown as fade, thumb},
    shell::{Grab, Shell},
    sound::Taps,
    sound::{self, Sound},
    ui::{AMBER, LIME, bold, c, ink, pill, soft, white},
};

pub const SOFTWARE: [(Software, &str, &str, u32); 5] = [
    (
        Software::Paper,
        "Paper",
        "Eklentiler. En hızlısı, çoğu sunucu için doğru seçim",
        0x4FAE4A,
    ),
    (
        Software::Vanilla,
        "Vanilla",
        "Oyunun kendisi. Eklenti de mod da yok",
        0x8B9096,
    ),
    (
        Software::Fabric,
        "Fabric",
        "Modlar. Hafif, yeni sürümlere çabuk gelir",
        0xC98A4B,
    ),
    (
        Software::Forge,
        "Forge",
        "Modlar. Eski ve büyük mod paketleri",
        0x3F5F8F,
    ),
    (
        Software::NeoForge,
        "NeoForge",
        "Modlar. Forge'un yeni nesli",
        0xE0662F,
    ),
];

/// Ayarlar'ın sekmeleri.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Game,
    Server,
    Files,
}

/// Kurucu programın kendi satırları kullanıcıya bir şey anlatmaz; işin adı kalır.
pub fn install_step(step: &str) -> &str {
    step.split_once(" kuruluyor: ")
        .map_or(step, |(name, _)| &step[..name.len() + " kuruluyor".len()])
}

pub fn modded(software: Software) -> bool {
    matches!(
        software,
        Software::Fabric | Software::Forge | Software::NeoForge
    )
}

/// Listenin önerilen sürümü: en yeni kararlı, yoksa en yeni.
pub fn suggested(versions: &[GameVersion]) -> Option<&GameVersion> {
    versions.iter().find(|v| v.stable).or(versions.first())
}

/// Şimdikinden yeni sürümler, yeniden eskiye.
pub fn newer<'a>(versions: &'a [GameVersion], now: &str) -> &'a [GameVersion] {
    let at = versions.iter().position(|v| v.id == now);
    &versions[..at.unwrap_or(0)]
}

/// Dikey sürgüler: görüş, büyüme, uyuyan.
fn slider_part(i: usize, game: &GameSettings) -> Option<f32> {
    Some(match i {
        0 => (game.view_distance? as f32 - 2.0) / 30.0,
        1 => game.growth? as f32 / 30.0,
        _ => game.sleepers? as f32 / 100.0,
    })
}
pub fn slider_change(i: usize, part: f32) -> GameSettings {
    let part = part.clamp(0.0, 1.0);
    let mut change = GameSettings::default();
    match i {
        0 => change.view_distance = Some(2 + (part * 30.0).round() as u32),
        // Oyunun varsayılanı 3'tür; ekranda onun katları gösterilir.
        1 => change.growth = Some((part * 10.0).round() as u32 * 3),
        _ => change.sleepers = Some((part * 20.0).round() as u32 * 5),
    }
    change
}
fn slider_text(i: usize, game: &GameSettings) -> String {
    let text = match i {
        0 => game.view_distance.map(|v| v.to_string()),
        1 => game.growth.map(|v| {
            format!("{:.1}x", v as f32 / 3.0)
                .replace(".0x", "x")
                .replace('.', ",")
        }),
        _ => game.sleepers.map(|v| format!("%{v}")),
    };
    text.unwrap_or("?".into())
}

type Get = fn(&GameSettings) -> Option<bool>;
type Set = fn(&mut GameSettings, bool);
/// (ad, kapalıyken, açıkken, simge, renk, okuma, yazma)
const TILES: [(&str, &str, &str, &str, u32, Get, Set); 9] = [
    (
        "Eşyalar kalsın",
        "Ölünce düşer",
        "Ölünce düşmez",
        "backpack",
        0x4FAE4A,
        |g| g.keep_inventory,
        |g, v| g.keep_inventory = Some(v),
    ),
    (
        "Creeper hasarı",
        "Blok kırmaz",
        "Blok kırar",
        "bomb",
        0x17191C,
        |g| g.mob_griefing,
        |g, v| g.mob_griefing = Some(v),
    ),
    (
        "PvP",
        "Oyuncular vuramaz",
        "Oyuncular savaşır",
        "sword",
        0xF2553D,
        |g| g.pvp,
        |g, v| g.pvp = Some(v),
    ),
    (
        "Ateş yayılır",
        "Yayılmaz",
        "Yayılır",
        "fire",
        0xF08A2C,
        |g| g.fire_spreads,
        |g, v| g.fire_spreads = Some(v),
    ),
    (
        "Canavarlar",
        "Çıkmaz",
        "Gece çıkar",
        "game-controller",
        0x8A5CF0,
        |g| g.monsters,
        |g, v| g.monsters = Some(v),
    ),
    (
        "Düşme hasarı",
        "Can gitmez",
        "Can gider",
        "navigation-arrow",
        0x3F7DF0,
        |g| g.fall_damage,
        |g, v| g.fall_damage = Some(v),
    ),
    (
        "Gece gündüz",
        "Saat durdu",
        "Saat işler",
        "sun",
        0xE0A800,
        |g| g.time_passes,
        |g, v| g.time_passes = Some(v),
    ),
    (
        "Hava değişir",
        "Hep aynı",
        "Yağmur yağar",
        "arrow-clockwise",
        0x18A3A3,
        |g| g.weather_changes,
        |g, v| g.weather_changes = Some(v),
    ),
    (
        "Uçuş izni",
        "Uçan atılır",
        "Uçan atılmaz",
        "arrow-up",
        0xEC4F92,
        |g| g.allow_flight,
        |g, v| g.allow_flight = Some(v),
    ),
];

const LEVELS: [(Difficulty, &str, &str, u32); 4] = [
    (Difficulty::Peaceful, "Barışçıl", "Canavar çıkmaz", 0x4FAE4A),
    (Difficulty::Easy, "Kolay", "Canavarlar az vurur", 0x3F7DF0),
    (Difficulty::Normal, "Normal", "Alışılmış hâli", 0xF08A2C),
    (
        Difficulty::Hard,
        "Zor",
        "Canavarlar daha çok vurur",
        0xFF5A45,
    ),
];

impl Shell {
    pub fn software(&self) -> Option<Software> {
        Some(self.live.as_ref()?.server()?.software)
    }

    /// Eklentiler ekranının bu sunucudaki adı.
    pub fn addons(&self) -> &'static str {
        if self.software().is_some_and(modded) {
            "Modlar"
        } else {
            "Eklentiler"
        }
    }

    pub fn addon(&self) -> &'static str {
        if self.software().is_some_and(modded) {
            "mod"
        } else {
            "eklenti"
        }
    }

    pub fn set_game(&mut self, change: GameSettings) {
        self.order(|server| Ask::SetGame { server, change });
    }

    /// Ayarlar'ın üstündeki sekmeler.
    pub fn settings_tabs(&self, cx: &mut Context<Self>) -> Div {
        let tab = self.live.as_ref().map_or(Tab::Game, |l| l.tab);
        // Kaydedilmemiş dosya başka sekmedeyken de unutulmasın.
        let waits = self.files.dirty && tab != Tab::Files;
        let part = |label: &'static str, value: Tab, cx: &mut Context<Self>| {
            div()
                .id(label)
                .relative()
                .w(px(106.))
                .flex()
                .justify_center()
                .py(px(9.))
                .rounded(px(17.))
                .cursor_pointer()
                .taps()
                .when(tab == value, |d| d.text_color(ink()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(live) = &mut this.live {
                        live.tab = value;
                    }
                    cx.notify();
                }))
                .child(bold(16., label))
        };
        div()
            .absolute()
            .top(px(28.))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(
                self.glass(22.).relative().p(px(5.)).child(
                    div()
                        .relative()
                        .flex()
                        .child(thumb("tabs", tab as usize, 3, gpui::white(), 17.))
                        .child(part("Oyun", Tab::Game, cx))
                        .child(part("Sunucu", Tab::Server, cx))
                        .child(part("Dosyalar", Tab::Files, cx).when(waits, |d| {
                            d.child(
                                div()
                                    .absolute()
                                    .top(px(7.))
                                    .right(px(10.))
                                    .size(px(8.))
                                    .rounded_full()
                                    .bg(c(AMBER)),
                            )
                        })),
                ),
            )
    }

    /// Yeniden başlatmayı bekleyen ayar varsa şeridi.
    pub fn restart_bar(&self, cx: &mut Context<Self>) -> Option<Div> {
        let live = self.live.as_ref()?;
        let running = live
            .server()
            .is_some_and(|s| matches!(s.state, State::Running { .. }));
        (live.game_restart && running).then(|| {
            let button = pill("game-restart", "Yeniden başlat", c(LIME), c(0x10200A))
                .h(px(44.))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.order(|server| Ask::Restart { server });
                    cx.notify();
                }));
            self.glass(22.)
                .relative()
                .flex_none()
                .flex()
                .items_center()
                .justify_between()
                .pl(px(24.))
                .pr(px(10.))
                .py(px(10.))
                .child(
                    bold(
                        16.,
                        "Bazı değişiklikler sunucu yeniden başlayınca geçerli olur",
                    )
                    .relative(),
                )
                .child(div().relative().child(button))
        })
    }

    pub fn game_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(live) = &self.live else {
            return div().into_any_element();
        };
        let running = live
            .server()
            .is_some_and(|s| matches!(s.state, State::Running { .. }));
        let mut game = live.game.unwrap_or_default();
        // Sürüklenirken bırakılacak değer görünür.
        if let Some((i, part)) = live.game_drag {
            let change = slider_change(i, part);
            game.view_distance = change.view_distance.or(game.view_distance);
            game.growth = change.growth.or(game.growth);
            game.sleepers = change.sleepers.or(game.sleepers);
        }
        let missing = match (running, game.keep_inventory) {
            (false, _) => "Sunucu açılınca",
            (true, None) => "Okunuyor",
            (true, Some(_)) => "Bu sürümde yok",
        };
        let bars = [
            ("Görüş", "eye", 0x8FB4FF),
            ("Büyüme", "plant", 0xFFC83D),
            ("Uyuyan", "moon", 0xC9A4FF),
        ];
        let bars = bars
            .into_iter()
            .enumerate()
            .map(|(i, (label, glyph, color))| {
                let part = slider_part(i, &game);
                let shown = part.unwrap_or(0.0).clamp(0.0, 1.0);
                // Yazı, altındaki dolu kısma göre okunur renkte dursun.
                let over = |least: f32| if shown > least { ink() } else { gpui::white() };
                div()
                    .id(("game-bar", i))
                    .relative()
                    .flex_1()
                    .h_full()
                    .rounded(px(30.))
                    .overflow_hidden()
                    .bg(white(0.12))
                    .when(part.is_none(), |d| d.opacity(0.4))
                    .when(part.is_some(), |d| {
                        d.cursor_pointer().taps().on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                                this.grab = Some(Grab::Game(i));
                                this.drag(e.position, cx);
                            }),
                        )
                    })
                    .child(self.track(i))
                    .child(raised(
                        div()
                            .absolute()
                            .left_0()
                            .right_0()
                            .bottom_0()
                            .rounded(px(30.))
                            .bg(c(color)),
                        "level",
                        shown,
                    ))
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .right_0()
                            .top(px(20.))
                            .flex()
                            .justify_center()
                            .child(bold(30., slider_text(i, &game)).text_color(over(0.86))),
                    )
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .right_0()
                            .bottom(px(18.))
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(6.))
                            .child(icon(glyph, 32., over(0.2)))
                            .child(bold(15., label).text_color(over(0.07))),
                    )
            });
        let bars: Vec<_> = bars.collect();
        let levels = LEVELS.map(|(level, label, _, _)| {
            div()
                .id(label)
                .flex_1()
                .flex()
                .justify_center()
                .py(px(14.))
                .rounded(px(16.))
                .cursor_pointer()
                .taps()
                .relative()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set_game(GameSettings {
                        difficulty: Some(level),
                        ..GameSettings::default()
                    });
                    cx.notify();
                }))
                .child(bold(16.5, label))
        });
        let about = LEVELS
            .iter()
            .find(|l| game.difficulty == Some(l.0))
            .map_or(missing, |l| l.2);
        let left = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(
                self.glass(30.)
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .p(px(18.))
                    .flex()
                    .gap(px(12.))
                    .children(bars),
            )
            .child(
                self.glass(26.)
                    .relative()
                    .flex_none()
                    .p(px(22.))
                    .flex()
                    .flex_col()
                    .gap(px(18.))
                    .child(
                        div()
                            .relative()
                            .flex()
                            .justify_between()
                            .child(bold(19., "Zorluk"))
                            .child(soft(16., about)),
                    )
                    .child(
                        div()
                            .relative()
                            .flex()
                            .p(px(6.))
                            .rounded(px(21.))
                            .bg(white(0.11))
                            .when(game.difficulty.is_none(), |d| d.opacity(0.4))
                            .child(
                                div()
                                    .relative()
                                    .flex()
                                    .flex_1()
                                    .children(
                                        LEVELS
                                            .iter()
                                            .position(|l| game.difficulty == Some(l.0))
                                            .map(|i| thumb("level", i, 4, c(LEVELS[i].3), 16.)),
                                    )
                                    .children(levels),
                            ),
                    ),
            );
        let tile = |i: usize, cx: &mut Context<Self>| {
            let (label, no, yes, glyph, color, get, set) = TILES[i];
            let value = get(&game);
            let on = value == Some(true);
            let text = match value {
                Some(true) => yes,
                Some(false) => no,
                None => missing,
            };
            let card = self
                .glass(24.)
                .id(("game-tile", i))
                .relative()
                .flex_1()
                .min_w_0()
                .h_full()
                .p(px(16.))
                .flex()
                .flex_col()
                .justify_between()
                .when(value.is_none(), |d| d.opacity(0.5))
                .when(value.is_some(), |d| {
                    d.cursor_pointer()
                        .taps()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            sound::play(if on { Sound::Off } else { Sound::On });
                            let mut change = GameSettings::default();
                            set(&mut change, !on);
                            this.set_game(change);
                            cx.notify();
                        }))
                })
                .when(on, |d| d.text_color(ink()))
                .child(fade(
                    div().absolute().inset_0().rounded(px(24.)).bg(white(0.93)),
                    "lit",
                    on,
                ))
                .child(
                    div()
                        .relative()
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(44.))
                        .rounded_full()
                        .bg(if on { c(color) } else { white(0.15) })
                        .child(icon(glyph, 24., gpui::white())),
                )
                .child(
                    div().relative().child(bold(16.5, label)).child(
                        div()
                            .opacity(0.72)
                            .text_size(px(13.5))
                            .font_weight(FontWeight::MEDIUM)
                            .child(text),
                    ),
                );
            rise(card, ("tile", self.visit * 16 + i), i).into_any_element()
        };
        let rows: Vec<Div> = (0..3)
            .map(|row| {
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .gap(px(14.))
                    .children((0..3).map(|i| tile(row * 3 + i, cx)).collect::<Vec<_>>())
            })
            .collect();
        let right = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .gap(px(14.))
            .children(rows);
        let restart = self.restart_bar(cx);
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
                    .max_w(px(1120.))
                    .h_full()
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_h_0()
                            .gap(px(16.))
                            .child(left)
                            .child(right),
                    )
                    .children(restart),
            )
            .into_any_element()
    }

    /// Kurulumda sunucu türü: yan yana beş kare, arkalarında kayan zemin.
    pub fn software_picker(&self, now: Software, cx: &mut Context<Self>) -> Div {
        let index = SOFTWARE.iter().position(|s| s.0 == now).unwrap_or(0);
        let cells = SOFTWARE.map(|(software, name, _, color)| {
            let on = software == now;
            div()
                .id(name)
                .relative()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(8.))
                .py(px(12.))
                .rounded(px(19.))
                .cursor_pointer()
                .taps()
                .when(on, |d| d.text_color(ink()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.pick_software(software);
                    cx.notify();
                }))
                .child(
                    div()
                        .size(px(38.))
                        .rounded(px(12.))
                        .bg(c(color))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(
                            if modded(software) {
                                "puzzle-piece"
                            } else {
                                "game-controller"
                            },
                            21.,
                            gpui::white(),
                        )),
                )
                .child(bold(14., name))
        });
        div()
            .relative()
            .p(px(5.))
            .rounded(px(24.))
            .bg(white(0.12))
            .child(
                div()
                    .relative()
                    .flex()
                    .child(thumb("software", index, SOFTWARE.len(), gpui::white(), 19.))
                    .children(cells),
            )
    }

    /// Sürüm düğmeleri. `picked` boşsa önerilen seçilidir.
    pub fn version_picker(
        &self,
        versions: Option<&[GameVersion]>,
        picked: Option<&str>,
        act: fn(&mut Shell, String),
        cx: &mut Context<Self>,
    ) -> Div {
        let Some(versions) = versions else {
            return div().relative().child(soft(15., "Sürümler alınıyor"));
        };
        if versions.is_empty() {
            let again = pill("versions-again", "Yeniden dene", white(0.14), gpui::white())
                .h(px(38.))
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(live) = &mut this.live {
                        live.versions.retain(|_, list| !list.is_empty());
                    }
                    cx.notify();
                }));
            return div()
                .relative()
                .flex()
                .items_center()
                .gap(px(12.))
                .child(soft(15., "Sürüm listesi alınamadı"))
                .child(again);
        }
        let best = suggested(versions).map(|v| v.id.as_str());
        let now = picked.or(best);
        let chips = versions.iter().map(|version| {
            let on = now == Some(version.id.as_str());
            let id = version.id.clone();
            div()
                .id(SharedString::from(format!("version-{id}")))
                .flex()
                .flex_none()
                .items_center()
                .gap(px(7.))
                .h(px(38.))
                .px(px(14.))
                .rounded(px(13.))
                .cursor_pointer()
                .taps()
                .bg(if on { gpui::white() } else { white(0.13) })
                .when(on, |d| d.text_color(ink()))
                .hover(|s| s.opacity(0.85))
                .on_click(cx.listener(move |this, _, _, cx| {
                    act(this, id.clone());
                    cx.notify();
                }))
                .child(bold(15., version.id.clone()))
                .when(!version.stable, |d| {
                    d.child(div().size(px(8.)).rounded_full().bg(c(AMBER)))
                })
        });
        let trial = versions
            .iter()
            .find(|v| now == Some(v.id.as_str()))
            .is_some_and(|v| !v.stable);
        div()
            .relative()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .id("versions")
                    .max_h(px(84.))
                    .overflow_y_scroll()
                    .flex()
                    .flex_wrap()
                    .gap(px(7.))
                    .children(chips),
            )
            .when(trial, |d| {
                d.child(
                    soft(14., "Bu sürüm henüz deneme aşamasında, hata çıkabilir")
                        .text_color(c(AMBER)),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn versions(list: &[(&str, bool)]) -> Vec<GameVersion> {
        list.iter()
            .map(|(id, stable)| GameVersion {
                id: (*id).into(),
                stable: *stable,
            })
            .collect()
    }

    #[test]
    fn the_newest_stable_version_is_suggested() {
        let list = versions(&[("26.4.1", false), ("26.3", true), ("26.2", true)]);
        assert_eq!(suggested(&list).unwrap().id, "26.3");
        assert_eq!(
            suggested(&versions(&[("26.4.1", false)])).unwrap().id,
            "26.4.1"
        );
        assert!(suggested(&[]).is_none());
    }

    #[test]
    fn installer_chatter_is_hidden() {
        assert_eq!(
            install_step("NeoForge kuruluyor: load patch bundle [412ms]"),
            "NeoForge kuruluyor"
        );
        assert_eq!(install_step("Java 21 indiriliyor"), "Java 21 indiriliyor");
    }

    #[test]
    fn a_server_only_moves_forward() {
        let list = versions(&[("26.4.1", false), ("26.3", true), ("26.2", true)]);
        assert_eq!(newer(&list, "26.2").len(), 2);
        assert!(newer(&list, "26.4.1").is_empty());
        // Listede olmayan sürüm için bir şey önerilmez.
        assert!(newer(&list, "1.8.9").is_empty());
    }

    #[test]
    fn sliders_land_on_real_values() {
        assert_eq!(slider_change(0, 0.0).view_distance, Some(2));
        assert_eq!(slider_change(0, 9.0).view_distance, Some(32));
        assert_eq!(slider_change(1, 0.1).growth, Some(3));
        assert_eq!(slider_change(2, 0.51).sleepers, Some(50));
        let game = GameSettings {
            growth: Some(3),
            ..GameSettings::default()
        };
        assert_eq!(
            (slider_text(1, &game), slider_text(0, &game)),
            ("1x".into(), "?".into())
        );
    }
}
