//! Gerçek sunucuda "kim yıktı?": olaylar, önce/sonra resmi, oynatma ve yerinde geri alma.

use std::collections::{HashMap, HashSet};

use gpui::{
    AnyElement, Bounds, Context, Corners, Div, FontWeight, IntoElement, MouseButton,
    MouseDownEvent, Pixels, SharedString, canvas, div, fill, point, prelude::*, px, size,
};
use slice_proto::{Ask, Cause, Culprit, Goods, Harm, HarmState, Recorder, State, Work};

use crate::{
    art::Picture,
    backups::when,
    data::Stack,
    icons::icon,
    map::Spot,
    shell::{Grab, Page, Shell},
    sound::Taps,
    ui::{RED, bar, bold, c, head, ink, pill, slot, soft, white},
};

/// CoreProtect'in Modrinth kimliği.
const RECORDER: &str = "Lu3KuzdV";

/// Olayın bir resmi. `None`: dünyanın şu anki hâli.
pub type Shot = (String, Option<u8>);

#[derive(Default)]
pub struct Harms {
    pub recorder: Option<Recorder>,
    pub list: Vec<Harm>,
    pub work: Option<Work>,
    /// `None` değer: istendi ama henüz gelmedi ya da çizilemedi.
    pub shots: HashMap<Shot, Option<Picture>>,
    pub picked: Option<String>,
    /// Yasaklama onayı bekliyor.
    doubt: bool,
    banned: HashSet<String>,
}

impl Harms {
    /// Yeni listeyi alır, artık yanlış olan resimleri döner.
    pub fn fill(&mut self, recorder: Recorder, list: Vec<Harm>) -> Vec<Picture> {
        let old = std::mem::replace(&mut self.list, list);
        self.recorder = Some(recorder);
        let same = |(id, step): &Shot| {
            let new = self.list.iter().find(|h| h.id == *id);
            let was = old.iter().find(|h| h.id == *id);
            match (was, new) {
                (Some(was), Some(new)) if step.is_none() => was.state == new.state,
                (Some(was), Some(new)) => was.to_ms == new.to_ms && was.view == new.view,
                _ => new.is_some(),
            }
        };
        let gone: Vec<_> = self
            .shots
            .keys()
            .filter(|shot| !same(shot))
            .cloned()
            .collect();
        gone.iter()
            .filter_map(|shot| self.shots.remove(shot)?)
            .collect()
    }

    pub fn chosen(&self) -> Option<&Harm> {
        let picked = self
            .list
            .iter()
            .find(|h| Some(&h.id) == self.picked.as_ref());
        picked.or(self.list.first())
    }

    pub fn open(&self) -> usize {
        self.list
            .iter()
            .filter(|h| h.state == HarmState::Open)
            .count()
    }

    /// Ekrandaki olayın hiç istenmemiş resimleri, önce görünenler.
    pub fn unseen(&mut self) -> Vec<Shot> {
        let Some(harm) = self.chosen() else {
            return Vec::new();
        };
        let steps = [Some(0), None]
            .into_iter()
            .chain((1..=harm.steps).map(Some));
        let all: Vec<Shot> = steps.map(|step| (harm.id.clone(), step)).collect();
        let new: Vec<_> = all
            .into_iter()
            .filter(|s| !self.shots.contains_key(s))
            .collect();
        self.shots.extend(new.iter().map(|s| (s.clone(), None)));
        new
    }

    /// Çubuğun yerine göre sağda görünecek resim; gelmediyse en yakın öncekisi.
    fn right(&self, harm: &Harm, time: f32) -> Option<Picture> {
        let get = |step| self.shots.get(&(harm.id.clone(), step)).cloned().flatten();
        if time >= 0.999 {
            // Güncel resim gelene kadar en yakın hâli: geri alındıysa zarardan öncesi.
            let near = if harm.state == HarmState::Undone {
                0
            } else {
                harm.steps
            };
            return get(None).or_else(|| get(Some(near)));
        }
        let step = step_at(time, harm.steps);
        (0..=step).rev().find_map(|step| get(Some(step)))
    }

    fn turn(&mut self, by: isize) {
        let at = self
            .chosen()
            .and_then(|h| self.list.iter().position(|o| o.id == h.id));
        let Some(at) = at else { return };
        let next = (at as isize + by).clamp(0, self.list.len() as isize - 1) as usize;
        self.picked = Some(self.list[next].id.clone());
        self.doubt = false;
    }
}

fn step_at(time: f32, steps: u8) -> u8 {
    (time.clamp(0.0, 1.0) * steps as f32).floor() as u8
}

fn total(goods: &[Goods]) -> u32 {
    goods.iter().map(|g| g.count).sum()
}

fn deed(culprit: &Culprit) -> String {
    let taken = total(&culprit.taken);
    match (culprit.broken, taken) {
        (broken, 0) => format!("{broken} blok kırdı"),
        (0, taken) => format!("Sandıktan {taken} eşya aldı"),
        (broken, taken) => format!("{broken} blok kırdı, {taken} eşya aldı"),
    }
}

fn culprit_name(culprit: &Culprit) -> SharedString {
    match culprit.cause {
        Cause::Player => culprit.name.clone().into(),
        Cause::Tnt => "TNT".into(),
        Cause::Creeper => "Creeper".into(),
        Cause::Fire => "Yangın".into(),
        Cause::Other => culprit.name.trim_start_matches('#').to_owned().into(),
    }
}

/// Resmi, oranını bozmadan pencereyi dolduracak yere koyar.
fn cover(picture: &Picture, area: Spot) -> Bounds<Pixels> {
    let real = picture.size(0);
    let (w, h) = (real.width.0.max(1) as f32, real.height.0.max(1) as f32);
    let scale = (area.0 / w).max(area.1 / h);
    let (w, h) = (w * scale, h * scale);
    bounds_at((area.0 - w) * 0.5, (area.1 - h) * 0.5, w, h)
}
fn bounds_at(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
    gpui::bounds(point(px(x), px(y)), size(px(w), px(h)))
}

fn headline(size: f32, text: impl Into<SharedString>) -> Div {
    div()
        .relative()
        .text_size(px(size))
        .line_height(px(size * 1.15))
        .font_weight(FontWeight::BOLD)
        .child(text.into())
}
fn words(text: impl Into<SharedString>) -> Div {
    div()
        .relative()
        .text_size(px(16.))
        .line_height(px(23.))
        .text_color(white(0.82))
        .child(text.into())
}

impl Shell {
    fn harms_mut(&mut self) -> Option<&mut Harms> {
        self.live.as_mut().map(|l| &mut l.harms)
    }

    pub fn harm_titles(&self) -> (SharedString, SharedString) {
        let harm = self.live.as_ref().and_then(|l| l.harms.chosen());
        let Some(harm) = harm else {
            return ("Zararlar".into(), "Kim, neyi, ne zaman kırdı?".into());
        };
        let taken: u32 = harm.culprits.iter().map(|c| total(&c.taken)).sum();
        let about = match (harm.broken, taken) {
            (broken, 0) => format!("{}, {broken} blok kırılmış", when(harm.from_ms)),
            (0, taken) => format!("{}, {taken} eşya alınmış", when(harm.from_ms)),
            (broken, taken) => format!(
                "{}, {broken} blok kırılmış, {taken} eşya alınmış",
                when(harm.from_ms)
            ),
        };
        (format!("{} zarar görmüş", harm.victim).into(), about.into())
    }

    pub fn quiet_card(
        &self,
        title: &'static str,
        text: impl Into<SharedString>,
        button: Option<AnyElement>,
    ) -> AnyElement {
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .child(
                self.glass(30.)
                    .relative()
                    .w(px(480.))
                    .p(px(34.))
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .child(headline(30., title))
                    .child(words(text))
                    .children(
                        button.map(|b| div().relative().mt(px(4.)).flex().flex_col().child(b)),
                    ),
            )
            .into_any_element()
    }

    pub fn real_damage_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(live) = &self.live else {
            return div().into_any_element();
        };
        let harms = &live.harms;
        let accent = c(crate::ui::LIME);
        if let Some(harm) = harms.chosen() {
            return self.harm(harm, cx);
        }
        match &harms.recorder {
            None => self.quiet_card("Kayıtlar okunuyor", "Kimin neyi kırdığına bakılıyor.", None),
            Some(Recorder::Unsupported) => self.quiet_card("Bu sunucuda yok", "Kimin neyi kırdığını şimdilik yalnızca Paper sunucularında gösterebiliyoruz.", None),
            Some(Recorder::Missing) => {
                let install = pill("recorder", "Kayıt eklentisine bak", accent, c(0x10200A)).h(px(58.)).on_click(cx.listener(|this, _, _, cx| {
                    this.page = Page::Plugins;
                    if let Some(live) = &mut this.live {
                        live.plugins.shop = true;
                    }
                    this.want_offer(RECORDER.into());
                    cx.notify();
                }));
                self.quiet_card(
                    "Kim yıktı, görelim",
                    "Bunun için CoreProtect eklentisi gerekiyor. Kırılan her bloğu ve sandıktan alınan her eşyayı yazar. Kayıt kurulduktan sonra başlar, öncesini gösteremez.",
                    Some(install.into_any_element()),
                )
            }
            Some(Recorder::Waits) => {
                let running = live.server().is_some_and(|s| matches!(s.state, State::Running { .. }));
                let restart = pill("record", if running { "Yeniden başlat" } else { "Sunucuyu aç" }, accent, c(0x10200A)).h(px(58.)).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.order(|server| if running { Ask::Restart { server } } else { Ask::Start { server } });
                        cx.notify();
                    }),
                );
                self.quiet_card("Kayıt henüz başlamadı", "Kayıt eklentisi kurulu. Sunucu yeniden başlayınca kaydetmeye başlar.", Some(restart.into_any_element()))
            }
            Some(Recorder::Ready) => self.quiet_card("Zarar yok", "Kayıt açık. Biri başkasının yaptığı yeri kırarsa ya da sandığından bir şey alırsa burada görünür.", None),
            Some(Recorder::Broken { reason }) => self.quiet_card("Kayıtlar okunamıyor", reason.clone(), None),
        }
    }

    fn harm(&self, harm: &Harm, cx: &mut Context<Self>) -> AnyElement {
        let Some(live) = &self.live else {
            return div().into_any_element();
        };
        let harms = &live.harms;
        let (area, split, time) = (self.area, self.split, self.time);
        let before = harms
            .shots
            .get(&(harm.id.clone(), Some(0)))
            .cloned()
            .flatten();
        let after = harms.right(harm, time);
        let cut = area.0 * split;
        let ready = before.is_some() && after.is_some();
        let picture = canvas(
            |_, _, _| (),
            move |room, _, window, _| {
                // Aynı oranda ve aynı yerdeler; soldaki çizgiye kadar, sağdaki ondan sonra.
                for (picture, x0, x1) in [(before, 0.0, cut), (after, cut, area.0)] {
                    let Some(picture) = picture else { continue };
                    let at = cover(&picture, area);
                    let clip = bounds_at(x0, 0.0, x1 - x0, area.1).intersect(&at);
                    if clip.size.width > px(0.) {
                        let _ = window.paint_image(clip, at, Corners::default(), picture, 0, false);
                    }
                }
                let mut shade = |y: f32, h: f32, a: f32, b: f32| {
                    let paint = gpui::linear_gradient(
                        180.,
                        gpui::linear_color_stop(gpui::black().opacity(a), 0.),
                        gpui::linear_color_stop(gpui::black().opacity(b), 1.),
                    );
                    window.paint_quad(fill(bounds_at(0., y, f32::from(room.size.width), h), paint));
                };
                shade(0., 190., 0.6, 0.);
                shade(area.1 - 300., 300., 0., 0.62);
            },
        )
        .absolute()
        .size_full();
        let label = |value: &'static str, color| {
            bold(16., value)
                .px(px(20.))
                .py(px(8.))
                .rounded(px(19.))
                .bg(color)
                .whitespace_nowrap()
        };
        let now = match (harm.state, time >= 0.999) {
            (HarmState::Undone, true) => ("Geri geldi", c(0x4FAE4A)),
            (_, true) => ("Şimdi", c(RED)),
            _ => ("O sırada", c(RED)),
        };
        let handle = div()
            .id("harm-split")
            .absolute()
            .left(px(cut - 30.))
            .top(px(area.1 * 0.5 - 78.))
            .flex()
            .items_center()
            .justify_center()
            .size(px(60.))
            .rounded_full()
            .bg(gpui::white())
            .shadow_lg()
            .cursor_pointer()
            .taps()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.grab = Some(Grab::Split)),
            )
            .child(
                div()
                    .flex()
                    .gap(px(5.))
                    .child(bold(22., "‹").text_color(ink()))
                    .child(bold(22., "›").text_color(ink())),
            );
        div()
            .absolute()
            .size_full()
            .child(picture)
            .when(!ready, |d| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            bold(19., "Resim çiziliyor")
                                .px(px(24.))
                                .py(px(13.))
                                .rounded(px(22.))
                                .bg(gpui::black().opacity(0.55)),
                        ),
                )
            })
            .when(ready, |d| {
                d.child(
                    div()
                        .absolute()
                        .left(px(cut - 2.))
                        .top_0()
                        .bottom_0()
                        .w(px(4.))
                        .bg(gpui::white()),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(cut - 110.))
                        .top(px(120.))
                        .w(px(92.))
                        .flex()
                        .justify_end()
                        .child(label("Önce", gpui::black().opacity(0.6))),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(cut + 18.))
                        .top(px(120.))
                        .flex()
                        .child(label(now.0, now.1)),
                )
                .child(handle)
            })
            .child(self.harm_people(harm))
            .child(self.harm_acts(harm, cx))
            .children((harms.list.len() > 1).then(|| self.harm_turner(harm, cx)))
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom(px(158.))
                    .flex()
                    .justify_center()
                    .child(self.harm_player(harm, cx)),
            )
            .into_any_element()
    }

    /// Olaylar arasında gezinme.
    fn harm_turner(&self, harm: &Harm, cx: &mut Context<Self>) -> Div {
        let list = self.live.as_ref().map(|l| &l.harms.list);
        let (at, all) = list.map_or((0, 0), |l| {
            (l.iter().position(|h| h.id == harm.id).unwrap_or(0), l.len())
        });
        let turn =
            |id: &'static str, sign: &'static str, by: isize, on: bool, cx: &mut Context<Self>| {
                div()
                    .id(id)
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(42.))
                    .rounded_full()
                    .text_size(px(24.))
                    .when(!on, |d| d.opacity(0.3))
                    .when(on, |d| {
                        d.cursor_pointer()
                            .taps()
                            .hover(|s| s.bg(white(0.16)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(harms) = this.harms_mut() {
                                    harms.turn(by);
                                }
                                this.time = 1.0;
                                this.playing = false;
                                cx.notify();
                            }))
                    })
                    .child(sign)
            };
        div()
            .absolute()
            .top(px(28.))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(
                self.glass(26.)
                    .relative()
                    .flex()
                    .items_center()
                    .h(px(52.))
                    .px(px(6.))
                    .child(turn("newer", "‹", -1, at > 0, cx))
                    .child(
                        bold(16., format!("{} / {all}", at + 1))
                            .relative()
                            .px(px(10.)),
                    )
                    .child(turn("older", "›", 1, at + 1 < all, cx)),
            )
    }

    fn harm_people(&self, harm: &Harm) -> Div {
        let most = harm
            .culprits
            .iter()
            .map(|c| c.broken + total(&c.taken))
            .max()
            .unwrap_or(1)
            .max(1) as f32;
        let rows = harm.culprits.iter().take(4).map(|culprit| {
            let known = self.people.iter().position(|p| p.name == culprit.name);
            let face = match known.filter(|_| culprit.cause == Cause::Player) {
                Some(i) => head(&self.art.faces[i], 46.).into_any_element(),
                None => {
                    let glyph = if culprit.cause == Cause::Fire {
                        "fire"
                    } else {
                        "bomb"
                    };
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .size(px(46.))
                        .rounded(px(9.))
                        .bg(c(0x2A2E28))
                        .child(icon(glyph, 26., gpui::white()))
                        .into_any_element()
                }
            };
            div()
                .relative()
                .flex()
                .gap(px(13.))
                .mb(px(17.))
                .child(face)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(bold(15.5, culprit_name(culprit)))
                        .child(soft(14.5, deed(culprit)))
                        .child(
                            bar(
                                ("harm-bar", 1_usize),
                                (culprit.broken + total(&culprit.taken)) as f32 / most,
                                6.,
                                c(0xFF6B57),
                            )
                            .mt(px(7.)),
                        ),
                )
        });
        self.glass(26.)
            .absolute()
            .left(px(36.))
            .top(px(196.))
            .w(px(330.))
            .p(px(22.))
            .child(headline(23., "Kim ne yaptı").mb(px(16.)))
            .children(rows)
            .when(!harm.lost.is_empty(), |d| {
                d.child(div().relative().h(px(1.)).bg(white(0.17)).mb(px(14.)))
                    .child(soft(15., "Gidenler").relative())
                    .child(div().relative().flex().gap(px(6.)).mt(px(11.)).children(
                        harm.lost.iter().take(5).map(|g| {
                            slot(&self.art, Some(&Stack::from_id(&g.id, g.count)), 52., 0.11)
                        }),
                    ))
            })
    }

    fn harm_acts(&self, harm: &Harm, cx: &mut Context<Self>) -> Div {
        let live = self.live.as_ref();
        let running = live
            .and_then(|l| l.server())
            .is_some_and(|s| matches!(s.state, State::Running { .. }));
        let harms = live.map(|l| &l.harms);
        let work = harms.and_then(|h| h.work.as_ref());
        let accent = c(crate::ui::LIME);
        let card = self
            .glass(26.)
            .absolute()
            .right(px(28.))
            .top(px(196.))
            .w(px(268.))
            .p(px(14.))
            .flex()
            .flex_col()
            .gap(px(9.));
        if let Some(work) = work {
            return card
                .child(words(work.step.clone()).px(px(8.)).pt(px(6.)))
                .child(
                    bar(("harm-bar", 2_usize), work.done, 9., accent)
                        .relative()
                        .mb(px(6.)),
                );
        }
        if !running {
            let open = pill("harm-start", "Sunucuyu aç", accent, c(0x10200A))
                .relative()
                .h(px(58.))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.order(|server| Ask::Start { server });
                    cx.notify();
                }));
            return card
                .child(
                    words("Geri almak için sunucu açık olmalı.")
                        .px(px(8.))
                        .pt(px(6.)),
                )
                .child(open);
        }
        let undo = |id: &'static str, items_only: bool, cx: &mut Context<Self>| {
            let harm = harm.id.clone();
            let button = if items_only {
                pill(id, "Yalnız eşyaları geri koy", white(0.14), gpui::white()).relative()
            } else {
                pill(id, "Yerine geri koy", accent, c(0x10200A))
                    .relative()
                    .h(px(92.))
                    .rounded(px(22.))
                    .text_size(px(21.))
            };
            button.on_click(cx.listener(move |this, _, _, cx| {
                let harm = harm.clone();
                this.order(|server| Ask::UndoHarm {
                    server,
                    harm,
                    items_only,
                });
                this.time = 1.0;
                cx.notify();
            }))
        };
        let id = harm.id.clone();
        let redo = pill("harm-redo", "Geri aldığını boz", white(0.14), gpui::white())
            .relative()
            .on_click(cx.listener(move |this, _, _, cx| {
                let harm = id.clone();
                this.order(|server| Ask::RedoHarm { server, harm });
                cx.notify();
            }));
        let taken = harm.culprits.iter().any(|c| !c.taken.is_empty());
        let card = match harm.state {
            HarmState::Open => card
                .child(undo("harm-all", false, cx))
                .when(taken && harm.broken > 0, |d| {
                    d.child(undo("harm-items", true, cx))
                }),
            HarmState::ItemsBack => card
                .when(harm.broken > 0, |d| d.child(undo("harm-all", false, cx)))
                .child(redo),
            HarmState::Undone => card.child(redo),
        };
        let first = harm.culprits.iter().find(|c| c.cause == Cause::Player);
        card.when_some(first, |d, culprit| {
            let name = culprit.name.clone();
            let (done, doubt) =
                harms.map_or((false, false), |h| (h.banned.contains(&name), h.doubt));
            let label = match (done, doubt) {
                (true, _) => format!("{name} yasaklandı"),
                (false, true) => "Eminim, yasakla".into(),
                (false, false) => format!("Yasakla: {name}"),
            };
            d.child(
                pill("harm-ban", label, c(RED), gpui::white())
                    .relative()
                    .when(done, |d| d.opacity(0.5))
                    .when(!done, |d| {
                        d.on_click(cx.listener(move |this, _, _, cx| {
                            let Some(harms) = this.harms_mut() else {
                                return;
                            };
                            // İlk basış sorar, ikincisi yasaklar.
                            harms.doubt ^= true;
                            if !harms.doubt {
                                harms.banned.insert(name.clone());
                                this.run(&format!("ban {name}"));
                            }
                            cx.notify();
                        }))
                    }),
            )
        })
    }

    fn harm_player(&self, harm: &Harm, cx: &mut Context<Self>) -> Div {
        let span = harm.to_ms.saturating_sub(harm.from_ms);
        let at = harm.from_ms + (span as f64 * self.time as f64) as u64;
        let step = |id: &'static str, by: f32, cx: &mut Context<Self>| {
            div()
                .id(id)
                .relative()
                .cursor_pointer()
                .taps()
                .child(icon(id, 25., gpui::white()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.time = (this.time + by).clamp(0.0, 1.0);
                    this.playing = false;
                    cx.notify();
                }))
        };
        let marks = harm.marks.iter().take(40).map(|at| {
            div()
                .absolute()
                .left(gpui::relative(at.clamp(0.0, 1.0)))
                .ml(px(-6.))
                .top(px(-3.))
                .size(px(13.))
                .rounded_full()
                .bg(gpui::white())
                .border_3()
                .border_color(c(RED))
        });
        self.glass(26.)
            .relative()
            .w(px(660.))
            .h(px(104.))
            .px(px(24.))
            .py(px(15.))
            .flex()
            .flex_col()
            .justify_between()
            .child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(20.))
                    .child(bold(16., crate::live::exact(at)).absolute().left_0())
                    .child(step("rewind", -0.1, cx))
                    .child(
                        div()
                            .id("harm-play")
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(44.))
                            .rounded_full()
                            .bg(gpui::white())
                            .cursor_pointer()
                            .taps()
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.time >= 0.999 {
                                    this.time = 0.0;
                                }
                                this.playing ^= true;
                                cx.notify();
                            }))
                            .child(icon(
                                if self.playing { "pause" } else { "play" },
                                22.,
                                ink(),
                            )),
                    )
                    .child(step("fast-forward", 0.1, cx))
                    .child(
                        soft(16., crate::live::exact(harm.to_ms))
                            .absolute()
                            .right_0(),
                    ),
            )
            .child(
                div()
                    .id("harm-time")
                    .relative()
                    .h(px(7.))
                    .mb(px(8.))
                    .rounded_full()
                    .bg(white(0.19))
                    .cursor_pointer()
                    .taps()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, e: &MouseDownEvent, _, cx| {
                            this.grab = Some(Grab::Time);
                            this.drag(e.position, cx);
                        }),
                    )
                    .child(self.track(4))
                    .child(
                        div()
                            .h_full()
                            .rounded_full()
                            .bg(c(0xFF6B57))
                            .w(gpui::relative(self.time)),
                    )
                    .children(marks),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::art::picture;

    fn harm(id: &str, state: HarmState) -> Harm {
        Harm {
            id: id.into(),
            world: slice_proto::World::Overworld,
            victim: "Baran".into(),
            from_ms: 1,
            to_ms: 9,
            view: [0, 0, 48, 32],
            culprits: Vec::new(),
            broken: 3,
            lost: Vec::new(),
            marks: Vec::new(),
            steps: 4,
            state,
        }
    }
    fn dot() -> Option<Picture> {
        Some(picture(image::RgbaImage::new(3, 2)))
    }

    #[test]
    fn undoing_only_redraws_the_present() {
        let mut all = Harms::default();
        all.fill(
            Recorder::Ready,
            vec![harm("a", HarmState::Open), harm("b", HarmState::Open)],
        );
        assert_eq!(all.unseen().len(), 6);
        assert!(all.unseen().is_empty());
        all.shots.values_mut().for_each(|s| *s = dot());
        let old = all.fill(
            Recorder::Ready,
            vec![harm("a", HarmState::Undone), harm("b", HarmState::Open)],
        );
        assert_eq!(old.len(), 1);
        assert_eq!(all.unseen(), [("a".to_owned(), None)]);
        assert_eq!(
            all.fill(Recorder::Ready, vec![harm("b", HarmState::Open)])
                .len(),
            5
        );
    }

    #[test]
    fn the_film_never_shows_the_future() {
        let mut all = Harms::default();
        all.fill(Recorder::Ready, vec![harm("a", HarmState::Open)]);
        let (first, third) = (dot().unwrap(), dot().unwrap());
        all.shots.insert(("a".into(), Some(0)), Some(first.clone()));
        all.shots.insert(("a".into(), Some(3)), Some(third.clone()));
        let harm = harm("a", HarmState::Open);
        assert!(std::sync::Arc::ptr_eq(
            &all.right(&harm, 0.6).unwrap(),
            &first
        ));
        assert!(std::sync::Arc::ptr_eq(
            &all.right(&harm, 0.8).unwrap(),
            &third
        ));
        assert_eq!(
            (step_at(0.0, 4), step_at(1.0, 4), step_at(7.0, 4)),
            (0, 4, 4)
        );
    }

    #[test]
    fn turning_stops_at_both_ends() {
        let mut all = Harms::default();
        all.fill(
            Recorder::Ready,
            vec![harm("a", HarmState::Open), harm("b", HarmState::Undone)],
        );
        all.turn(-1);
        assert_eq!(all.chosen().unwrap().id, "a");
        (0..3).for_each(|_| all.turn(1));
        assert_eq!(all.chosen().unwrap().id, "b");
        assert_eq!(all.open(), 1);
    }
}
