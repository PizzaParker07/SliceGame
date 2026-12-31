//! Minecraft oyuncusunun envanteri: oyundaki pencerenin düzeni, yanında bütün eşyaların listesi.
//! Eşya sürüklenerek ya da tıklanarak istenen yuvaya konur. Pencereyi biz çizeriz; oyunun resmi
//! kullanılmaz.

use std::collections::hash_map::Entry;

use gpui::{
    AnyElement, Context, Div, Hsla, IntoElement, ObjectFit, Render, SharedString, Stateful, Window,
    div, img, prelude::*, px,
};
use image::{RgbaImage, imageops};
use slice_proto::{Ask, ItemKind, Stack as Put};

use crate::{
    art::{Art, Icon, Picture, crisp, figure},
    data::{MODES, Person, Stack},
    icons::icon,
    live::{self, Wait},
    people::matching,
    shell::{Field, Page, Shell},
    sound::{self, Sound, Taps},
    ui::{LIME, bold, c, ink, pill, soft, tally, tip, white},
};

/// Oyundaki pencere, oyun pikseli.
const WIDE: f32 = 176.0;
const HIGH: f32 = 166.0;
const LEFT_HAND: i32 = -106;
const COUNTS: [u32; 4] = [1, 16, 32, 64];
const RUST_COUNTS: [u32; 4] = [1, 10, 100, 1000];
/// Yandaki listenin en dar hâli.
const SIDE: f32 = 270.0;

/// Eldeki eşya: listeden seçilen ya da bir yuvadan alınan.
#[derive(Clone, Debug, PartialEq)]
pub struct Carry {
    /// Geldiği yuva; listeden geldiyse `None`.
    pub from: Option<i32>,
    pub id: String,
    pub count: u32,
}

/// Sürüklerken farenin altındaki resim.
struct Ghost {
    picture: Option<Picture>,
    name: SharedString,
    side: f32,
}

impl Render for Ghost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        match &self.picture {
            Some(picture) => div().size(px(self.side)).child(
                img(picture.clone())
                    .size_full()
                    .object_fit(ObjectFit::Contain),
            ),
            None => div()
                .px(px(10.))
                .py(px(6.))
                .rounded(px(9.))
                .bg(c(0x14110F))
                .child(bold(13., self.name.clone())),
        }
    }
}

/// Oyundaki yeri; sol üst köşe, oyun pikseli.
fn place(slot: i32) -> (f32, f32) {
    let at = |column: i32, y: f32| (8.0 + column as f32 * 18.0, y);
    match slot {
        0..=8 => at(slot, 142.0),
        9..=35 => at((slot - 9) % 9, 84.0 + ((slot - 9) / 9) as f32 * 18.0),
        // 103 miğfer, en üstte.
        100..=103 => (8.0, 8.0 + (103 - slot) as f32 * 18.0),
        _ => (77.0, 62.0),
    }
}

fn slots() -> impl Iterator<Item = i32> {
    (0..36).chain(100..104).chain([LEFT_HAND])
}

impl Person {
    pub fn at_slot(&self, slot: i32) -> Option<&Stack> {
        if self.steam.is_some() {
            return self.pack.get(&slot);
        }
        match slot {
            0..=8 => self.hotbar[slot as usize].as_ref(),
            9..=35 => self.bag.get(slot as usize - 9)?.as_ref(),
            100..=103 => self.armour[103 - slot as usize].as_ref(),
            LEFT_HAND => self.left.as_ref(),
            _ => None,
        }
    }

    pub fn put(&mut self, slot: i32, stack: Option<Stack>) {
        if self.steam.is_some() {
            match stack {
                Some(stack) => self.pack.insert(slot, stack),
                None => self.pack.remove(&slot),
            };
            return;
        }
        match slot {
            0..=8 => self.hotbar[slot as usize] = stack,
            9..=35 => {
                if let Some(place) = self.bag.get_mut(slot as usize - 9) {
                    *place = stack;
                }
            }
            100..=103 => self.armour[103 - slot as usize] = stack,
            LEFT_HAND => self.left = stack,
            _ => {}
        }
    }
}

fn id_of(stack: &Stack) -> String {
    stack.id.to_string()
}

fn seen(stack: &Stack) -> Put {
    Put {
        id: id_of(stack),
        count: stack.count,
    }
}

/// Listeden gelen eşya yuvaya konunca orada kaç tane olur: aynıysa eklenir, taşmaz.
fn joined(there: Option<&Stack>, id: &str, count: u32, most: u32) -> u32 {
    let same = there.filter(|s| id_of(s) == id).map_or(0, |s| s.count);
    (same + count).clamp(1, most.max(1))
}

/// Görünümün önden hâli: 16×32 piksel. `slim`: kollar üç piksel.
pub fn front(skin: &RgbaImage, slim: bool) -> RgbaImage {
    let mut out = RgbaImage::new(16, 32);
    let arm = if slim { 3 } else { 4 };
    let mut lay = |x: u32, y: u32, w: u32, h: u32, to: (i64, i64)| {
        if x + w <= skin.width() && y + h <= skin.height() {
            let part = imageops::crop_imm(skin, x, y, w, h).to_image();
            imageops::overlay(&mut out, &part, to.0, to.1);
        }
    };
    // Önce beden, sonra üst katman: başlık, ceket, kollar, paçalar.
    for (head, body, right, left, right_leg, left_leg) in [
        ((8, 8), (20, 20), (44, 20), (36, 52), (4, 20), (20, 52)),
        ((40, 8), (20, 36), (44, 36), (52, 52), (4, 36), (4, 52)),
    ] {
        lay(right_leg.0, right_leg.1, 4, 12, (4, 20));
        lay(left_leg.0, left_leg.1, 4, 12, (8, 20));
        lay(body.0, body.1, 8, 12, (4, 8));
        lay(right.0, right.1, arm, 12, (4 - i64::from(arm), 8));
        lay(left.0, left.1, arm, 12, (12, 8));
        lay(head.0, head.1, 8, 8, (4, 0));
    }
    out
}

/// Kenarı kabartmalı kutu: üst ve sol bir renk, alt ve sağ başka.
fn bevel(d: Div, thick: f32, light: Hsla, dark: Hsla) -> Div {
    let edge = |color: Hsla| div().absolute().bg(color);
    d.child(edge(light).top_0().left_0().right_0().h(px(thick)))
        .child(edge(light).top_0().left_0().bottom_0().w(px(thick)))
        .child(edge(dark).bottom_0().left_0().right_0().h(px(thick)))
        .child(edge(dark).top_0().right_0().bottom_0().w(px(thick)))
}

fn real(art: &Art, key: &SharedString) -> Option<Picture> {
    match art.icon(key) {
        Icon::Ready(picture) => Some(picture),
        _ => None,
    }
}

impl Shell {
    /// Bu sunucuda yuvaya eşya konabiliyor mu?
    pub fn bag_opens(&self) -> bool {
        self.live.is_some()
    }

    /// Önden görünüşü hiç istenmemiş oyuncunun görünümünü ister.
    pub fn want_body(&mut self) {
        let Some(i) = self.person_shown().filter(|_| !self.on_rust()) else {
            return;
        };
        let name = self.people[i].name.clone();
        let Some(live) = &self.live else { return };
        if let Entry::Vacant(empty) = self.bodies.entry(name.clone()) {
            live.link.skin(name.clone());
            let body = front(&figure(live::seed(&name)), false);
            empty.insert(crisp(&body, 12));
        }
    }

    pub fn take_body(&mut self, name: &SharedString, skin: &RgbaImage, slim: bool) {
        self.bodies
            .insert(name.clone(), crisp(&front(skin, slim), 12));
    }

    fn put_item(&mut self, i: usize, slot: i32, new: Option<Put>) {
        let was = self.people[i].at_slot(slot).map(seen);
        let Some(player) = self.player_id(i) else {
            return;
        };
        // Sunucunun doğrulaması gelene kadar beklenmesin; yanlışsa sıradaki haber düzeltir.
        let shown = new.as_ref().map(|p| Stack::from_id(&p.id, p.count));
        self.people[i].put(slot, shown);
        sound::play(Sound::Tap);
        self.bag_order(|server| Ask::PutItem {
            server,
            player,
            slot,
            item: new,
            was,
        });
    }

    fn move_item(&mut self, i: usize, from: i32, to: i32) {
        if from == to {
            return;
        }
        let Some(player) = self.player_id(i) else {
            return;
        };
        let person = &mut self.people[i];
        let (one, other) = (person.at_slot(from).cloned(), person.at_slot(to).cloned());
        person.put(from, other);
        person.put(to, one);
        sound::play(Sound::Tap);
        self.bag_order(|server| Ask::MoveItem {
            server,
            player,
            from,
            to,
        });
    }

    pub fn bag_order(&mut self, ask: impl FnOnce(slice_proto::ServerId) -> Ask) {
        let Some(live) = &mut self.live else { return };
        if let Some(server) = live.current.clone() {
            live.ask(ask(server), Wait::BagSet);
        }
    }

    /// Eldekini yuvaya bırakır.
    fn drop_on(&mut self, i: usize, carry: &Carry, slot: i32) {
        self.carry = None;
        if let Some(from) = carry.from {
            self.move_item(i, from, slot);
            return;
        }
        let most = self.kind(&carry.id).map_or(64, |k| k.stack);
        let count = joined(self.people[i].at_slot(slot), &carry.id, carry.count, most);
        let id = carry.id.clone();
        self.put_item(i, slot, Some(Put { id, count }));
    }

    fn kind(&self, id: &str) -> Option<&ItemKind> {
        let items = self.live.as_ref()?.items.as_ref()?;
        items.iter().find(|k| k.id == id)
    }

    fn name_of(&self, stack: &Stack) -> SharedString {
        let kind = self.kind(&id_of(stack));
        kind.map_or(stack.name.clone(), |k| k.name.clone().into())
    }

    fn ghost(&self, stack: &Stack, side: f32) -> impl Fn() -> Ghost + 'static {
        let picture = real(&self.art, &stack.key);
        let name = self.name_of(stack);
        move || Ghost {
            picture: picture.clone(),
            name: name.clone(),
            side,
        }
    }

    /// Yuvanın içi: resim ve sayı. Resmi henüz gelmeyen eşya soluk bir karedir.
    fn piece(&self, stack: &Stack, side: f32) -> Div {
        let d = div()
            .relative()
            .size(px(side))
            .flex()
            .items_center()
            .justify_center();
        let d = match self.art.icon(&stack.key) {
            Icon::Ready(picture) => {
                d.child(img(picture).size_full().object_fit(ObjectFit::Contain))
            }
            // Birazdan gelir; ad yazıp sonra resme dönmesin.
            Icon::Waiting => d.child(
                div()
                    .size(px(side * 0.62))
                    .rounded(px(side * 0.12))
                    .bg(white(0.2)),
            ),
            Icon::Missing => d.child(
                bold(side * 0.22, self.name_of(stack))
                    .w_full()
                    .text_center()
                    .line_height(px(side * 0.26)),
            ),
        };
        d.when(stack.count > 1, |d| d.child(tally(stack.count)))
    }

    fn slot_box(&self, i: usize, slot: i32, s: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        let (x, y) = place(slot);
        let stack = self.people[i].at_slot(slot);
        let back = div()
            .absolute()
            .left(px((x - 1.0) * s))
            .top(px((y - 1.0) * s))
            .size(px(18.0 * s))
            .bg(c(0x8B8B8B));
        let back = bevel(back, s, c(0x373737), c(0xFFFFFF));
        let glyph = match slot {
            103 => Some("crown"),
            102 => Some("t-shirt"),
            101 => Some("navigation-arrow"),
            100 => Some("caret-down"),
            LEFT_HAND => Some("shield"),
            _ => None,
        };
        let glyph = glyph.filter(|_| stack.is_none());
        self.armed(back, i, slot, 16.0 * s, c(0xB9B9B9), c(0xA8D98A), cx)
            .children(glyph.map(|g| icon(g, 9.0 * s, c(0x6E6E6E))))
    }

    /// Yuvanın davranışı: sürükle, bırak, tıkla. `side`: içindeki resmin boyu.
    #[allow(clippy::too_many_arguments)]
    fn armed(
        &self,
        back: Div,
        i: usize,
        slot: i32,
        side: f32,
        light: Hsla,
        chosen: Hsla,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let stack = self.people[i].at_slot(slot);
        let held = self.carry.as_ref().is_some_and(|c| c.from == Some(slot));
        let aimed = self.aim == Some(slot);
        back.id(("slot", (slot + 200) as usize))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(move |d| d.bg(light))
            .drag_over::<Carry>(move |d, _, _, _| d.bg(chosen))
            .when(held || aimed, |d| d.bg(chosen))
            .on_drop(cx.listener(move |this, carry: &Carry, _, cx| {
                this.drop_on(i, carry, slot);
                cx.notify();
            }))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.touch_slot(i, slot);
                cx.notify();
            }))
            .when(aimed, |d| d.child(icon("plus", side * 0.5, gpui::white())))
            .when_some(stack, |d, stack| {
                let carry = Carry {
                    from: Some(slot),
                    id: id_of(stack),
                    count: stack.count,
                };
                let ghost = self.ghost(stack, side);
                d.tooltip(tip(self.name_of(stack)))
                    .on_drag(carry, move |_, _, _, cx| cx.new(|_| ghost()))
                    .child(self.piece(stack, side))
            })
    }

    /// Yuvaya tıklandı: elde bir şey varsa bırakılır; doluysa alınır; boşsa listeden seçilecek
    /// eşya buraya gelecek diye işaretlenir.
    fn touch_slot(&mut self, i: usize, slot: i32) {
        match self.carry.clone() {
            Some(carry) if carry.from == Some(slot) => self.carry = None,
            Some(carry) => {
                // Listeden seçilen elde kalır, art arda konabilsin.
                let again = carry.from.is_none().then(|| carry.clone());
                self.drop_on(i, &carry, slot);
                self.carry = again;
            }
            None => {
                sound::play(Sound::Tick);
                self.carry = self.people[i].at_slot(slot).map(|stack| Carry {
                    from: Some(slot),
                    id: id_of(stack),
                    count: stack.count,
                });
                let empty = self.carry.is_none() && self.aim != Some(slot);
                self.aim = empty.then_some(slot);
                // Haritadaki kartta eşya listesi yok; seçim Oyuncular'da sürer.
                if empty && self.page == Page::Map {
                    self.selected = Some(i);
                    self.page = Page::Players;
                }
                return;
            }
        }
        self.aim = None;
    }

    /// Listeden bir eşya seçildi. İşaretli yuva varsa doğrudan oraya gider.
    fn choose(&mut self, i: usize, carry: Carry) {
        if let Some(slot) = self.aim.take() {
            self.drop_on(i, &carry, slot);
            return;
        }
        let same = self.carry.as_ref() == Some(&carry);
        self.carry = (!same).then_some(carry);
    }

    /// Pencerenin sağ üstü: oyunda üretim kutusu, burada eldeki eşya ve çöp.
    fn hand_box(&self, i: usize, s: f32, cx: &mut Context<Self>) -> Div {
        let stack = self.carry.as_ref().map(|carry| {
            let stack = Stack::from_id(&carry.id, carry.count);
            (self.name_of(&stack), stack)
        });
        let dark = c(0x404040);
        let words = |size: f32, text: SharedString| bold(size, text).text_color(dark);
        let trash = div()
            .absolute()
            .left(px(55.0 * s))
            .top(px(53.0 * s))
            .size(px(18.0 * s))
            .bg(c(0x8B8B8B));
        let trash = bevel(trash, s, c(0x373737), c(0xFFFFFF))
            .id("bag-trash")
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(|d| d.bg(c(0xE07A6E)))
            .drag_over::<Carry>(|d, _, _, _| d.bg(c(0xE05A4A)))
            .tooltip(tip("Çöp: buraya bırakılan silinir"))
            .on_drop(cx.listener(move |this, carry: &Carry, _, cx| {
                this.discard(i, carry.from);
                cx.notify();
            }))
            .on_click(cx.listener(move |this, _, _, cx| {
                let from = this.carry.as_ref().and_then(|c| c.from);
                this.discard(i, from);
                cx.notify();
            }))
            .child(icon("trash", 9.5 * s, c(0x4A2A26)));
        let d = div()
            .absolute()
            .left(px(98.0 * s))
            .top(px(7.0 * s))
            .w(px(73.0 * s))
            .h(px(72.0 * s));
        match stack {
            Some((name, stack)) => d
                .child(
                    div()
                        .flex()
                        .gap(px(3.0 * s))
                        .child(self.piece(&stack, 16.0 * s).flex_none())
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(words(5.6 * s, name).line_height(px(7.0 * s))),
                        ),
                )
                .child(
                    words(4.6 * s, "Koyacağın yuvaya tıkla".into())
                        .mt(px(5.0 * s))
                        .font_weight(gpui::FontWeight::NORMAL),
                ),
            None => d.child(words(6.0 * s, "Envanter".into())).child(
                words(4.6 * s, "Eşyaları sürükle ya da tıklayıp yuva seç".into())
                    .mt(px(4.0 * s))
                    .line_height(px(6.0 * s))
                    .font_weight(gpui::FontWeight::NORMAL),
            ),
        }
        .child(trash)
    }

    /// Oyundaki envanter penceresi; `s` bir oyun pikselinin boyu.
    fn chest(&self, i: usize, s: f32, cx: &mut Context<Self>) -> Div {
        let window = div()
            .relative()
            .flex_none()
            .w(px(WIDE * s))
            .h(px(HIGH * s))
            .rounded(px(2.0 * s))
            .overflow_hidden()
            .bg(c(0xC6C6C6));
        let window = bevel(window, 2.0 * s, c(0xFFFFFF), c(0x555555));
        let body = self.bodies.get(&self.people[i].name).cloned();
        let mirror = div()
            .absolute()
            .left(px(25.0 * s))
            .top(px(7.0 * s))
            .w(px(51.0 * s))
            .h(px(72.0 * s))
            .bg(gpui::black())
            .flex()
            .items_center()
            .justify_center();
        let mirror = bevel(mirror, s, c(0x373737), c(0xFFFFFF)).children(body.map(|body| {
            img(body)
                .w(px(32.0 * s))
                .h(px(64.0 * s))
                .object_fit(ObjectFit::Contain)
        }));
        let all: Vec<_> = slots().map(|slot| self.slot_box(i, slot, s, cx)).collect();
        window
            .child(mirror)
            .child(self.hand_box(i, s, cx))
            .children(all)
    }

    /// Bütün eşyalar: ara, seç ya da sürükle.
    fn wares(&self, i: usize, window: &Window, cx: &mut Context<Self>) -> Div {
        let all = self.live.as_ref().and_then(|l| l.items.as_deref());
        let found = matching(all.unwrap_or_default(), self.text(Field::Item));
        let note = match all {
            None => Some("Eşyalar okunuyor"),
            Some([]) => Some("Bu sunucunun eşyaları okunamadı"),
            Some(_) if found.is_empty() => Some("Bu adla bir eşya yok"),
            _ => None,
        };
        let count = self.handful;
        let held = self.carry.as_ref().filter(|c| c.from.is_none());
        let cells = found.iter().enumerate().map(|(n, kind)| {
            let on = held.is_some_and(|c| c.id == kind.id);
            let stack = Stack::from_id(&kind.id, 1);
            let carry = Carry {
                from: None,
                id: kind.id.clone(),
                count: count.min(kind.stack.max(1)),
            };
            let about = match kind.id.split_once(':') {
                Some((from, _)) if from != "minecraft" => format!("{} ({from})", kind.name),
                _ => kind.name.clone(),
            };
            let (picked, ghost) = (carry.clone(), self.ghost(&stack, 44.));
            div()
                .id(("shop", n))
                .size(px(48.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(11.))
                .bg(white(if on { 0.34 } else { 0.1 }))
                .cursor_pointer()
                .taps()
                .hover(|d| d.bg(white(0.24)))
                .tooltip(tip(about))
                .on_drag(carry, move |_, _, _, cx| cx.new(|_| ghost()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.choose(i, picked.clone());
                    cx.notify();
                }))
                .child(self.piece(&stack, 36.))
        });
        let cells: Vec<_> = cells.collect();
        let amounts = if self.on_rust() { RUST_COUNTS } else { COUNTS };
        let counts = amounts.map(|n| {
            let on = n == count;
            let (back, front) = if on {
                (gpui::white(), ink())
            } else {
                (white(0.14), gpui::white())
            };
            pill(("handful", n as usize), n.to_string(), back, front)
                .flex_1()
                .h(px(38.))
                .px(px(6.))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.handful = n;
                    if let Some(carry) = this.carry.as_mut().filter(|c| c.from.is_none()) {
                        carry.count = n;
                    }
                    cx.notify();
                }))
        });
        div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .gap(px(11.))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(10.))
                    .h(px(46.))
                    .px(px(15.))
                    .rounded(px(16.))
                    .bg(white(0.13))
                    .text_size(px(15.5))
                    .child(icon("magnifying-glass", 18., gpui::white()))
                    .child(self.input(Field::Item, "Eşya ara", window, cx))
                    .when(!self.text(Field::Item).is_empty(), |d| {
                        d.child(
                            div()
                                .id("wares-clear")
                                .flex_none()
                                .p(px(6.))
                                .rounded_full()
                                .cursor_pointer()
                                .taps()
                                .hover(|s| s.bg(white(0.2)))
                                .tooltip(tip("Temizle"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.take_text(Field::Item);
                                    cx.notify();
                                }))
                                .child(icon("x", 14., gpui::white())),
                        )
                    }),
            )
            .child(
                div()
                    .id("shop")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(div().flex().flex_wrap().gap(px(5.)).children(cells))
                    .children(note.map(|text| soft(15., text).py(px(12.)))),
            )
            .child(div().flex().flex_none().gap(px(6.)).children(counts))
    }

    /// Oyun kipi, ikişerli.
    fn mode_box(&self, i: usize, cx: &mut Context<Self>) -> Div {
        let now = self.people[i].mode;
        let part = |m: usize, cx: &mut Context<Self>| {
            let on = now == Some(m);
            div()
                .id(MODES[m])
                .flex_1()
                .flex()
                .justify_center()
                .py(px(8.))
                .rounded(px(13.))
                .cursor_pointer()
                .taps()
                .bg(if on { c(LIME) } else { white(0.12) })
                .when(on, |d| d.text_color(c(0x10200A)))
                .when(!on, |d| d.hover(|s| s.bg(white(0.2))))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set_mode(i, m);
                    cx.notify();
                }))
                .child(bold(14.5, MODES[m]))
        };
        let row = |a: usize, b: usize, cx: &mut Context<Self>| {
            let (a, b) = (part(a, cx), part(b, cx));
            div().flex().gap(px(6.)).child(a).child(b)
        };
        let (top, bottom) = (row(0, 1, cx), row(2, 3, cx));
        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(top)
            .child(bottom)
    }

    /// Rust'ın bir yuvası. `glyph`: boşken görünen iz.
    fn pocket(
        &self,
        i: usize,
        slot: i32,
        q: f32,
        glyph: Option<&'static str>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let empty = self.people[i].at_slot(slot).is_none() && self.aim != Some(slot);
        let belt = (0..6).contains(&slot);
        let back = div()
            .relative()
            .flex_none()
            .size(px(q))
            .rounded(px(q * 0.16))
            .border_1()
            .border_color(white(if belt { 0.22 } else { 0.07 }))
            .bg(white(if belt { 0.13 } else { 0.075 }));
        self.armed(back, i, slot, q * 0.76, white(0.24), white(0.42), cx)
            .when_some(glyph.filter(|_| empty), |d, g| {
                d.child(icon(g, q * 0.36, white(0.17)))
            })
    }

    /// Haritadaki kart için: çanta ve kemer, `wide` genişliğe yayılmış. `short`: yalnız kemer.
    pub fn pockets(&self, i: usize, wide: f32, short: bool, cx: &mut Context<Self>) -> Div {
        const GAP: f32 = 5.0;
        let q = (wide - 5.0 * GAP) / 6.0;
        let line = |from: i32, cx: &mut Context<Self>| {
            let cells: Vec<_> = (from..from + 6)
                .map(|slot| self.pocket(i, slot, q, None, cx))
                .collect();
            div().flex().gap(px(GAP)).children(cells)
        };
        let rows: Vec<_> = (0..if short { 0 } else { 4 })
            .map(|row| line(10 + row * 6, cx))
            .collect();
        let belt = line(0, cx);
        div()
            .relative()
            .flex()
            .flex_col()
            .gap(px(GAP))
            .children(rows)
            .child(belt.when(!short, |d| d.mt(px(6.))))
    }

    /// Rust oyuncusunun üstündekiler: giyilenler, çanta, kemer. `q` bir yuvanın boyu.
    fn rucksack(&self, i: usize, q: f32, cx: &mut Context<Self>) -> Div {
        const GAP: f32 = 6.0;
        const WORN: [&str; 8] = [
            "baseball-cap",
            "hoodie",
            "t-shirt",
            "pants",
            "sneaker-move",
            "shield",
            "backpack",
            "plus",
        ];
        let cell = |slot: i32, glyph: Option<&'static str>, cx: &mut Context<Self>| {
            self.pocket(i, slot, q, glyph, cx)
        };
        let title = |text: &'static str, note: String| {
            div()
                .flex()
                .items_end()
                .justify_between()
                .h(px(24.))
                .mb(px(7.))
                .child(bold(15.5, text))
                .child(soft(13.5, note))
        };
        let count = |from: i32, to: i32| {
            let full = (from..to).filter(|s| self.people[i].at_slot(*s).is_some());
            format!("{}/{}", full.count(), to - from)
        };
        let mut grid = div().flex().flex_col().gap(px(GAP));
        for row in 0..4 {
            let cells: Vec<_> = (0..6).map(|n| cell(10 + row * 6 + n, None, cx)).collect();
            grid = grid.child(div().flex().gap(px(GAP)).children(cells));
        }
        let belt: Vec<_> = (0..6).map(|n| cell(n, None, cx)).collect();
        let mut worn = div().flex().flex_col().gap(px(GAP));
        for row in 0..4_usize {
            let pair = [row * 2, row * 2 + 1];
            let cells: Vec<_> = pair
                .map(|n| cell(100 + n as i32, Some(WORN[n]), cx))
                .into_iter()
                .collect();
            worn = worn.child(div().flex().gap(px(GAP)).children(cells));
        }
        let trash = div()
            .id("bag-trash")
            .flex()
            .items_center()
            .justify_center()
            .gap(px(9.))
            .w_full()
            .h(px(q))
            .rounded(px(q * 0.16))
            .border_1()
            .border_dashed()
            .border_color(white(0.2))
            .cursor_pointer()
            .hover(|d| d.bg(c(0xB5402F)))
            .drag_over::<Carry>(|d, _, _, _| d.bg(c(0xE0523F)))
            .tooltip(tip("Buraya bırakılan silinir"))
            .on_drop(cx.listener(move |this, carry: &Carry, _, cx| {
                this.discard(i, carry.from);
                cx.notify();
            }))
            .on_click(cx.listener(move |this, _, _, cx| {
                let from = this.carry.as_ref().and_then(|c| c.from);
                this.discard(i, from);
                cx.notify();
            }))
            .child(icon("trash", q * 0.32, white(0.7)))
            .child(soft(14., "Sil"));
        div()
            .relative()
            .flex()
            .flex_none()
            .gap(px(24.))
            .child(
                div()
                    .child(title("Giyilen", count(100, 108)))
                    .child(worn)
                    .child(div().h(px(24. + 7. + 14.)))
                    .child(trash),
            )
            .child(
                div()
                    .child(title("Çanta", count(10, 34)))
                    .child(grid)
                    .child(title("Kemer", count(0, 6)).mt(px(14.)))
                    .child(div().flex().gap(px(GAP)).children(belt)),
            )
    }

    fn discard(&mut self, i: usize, from: Option<i32>) {
        self.carry = None;
        if let Some(slot) = from {
            self.put_item(i, slot, None);
        }
    }

    /// Envanter ve eşya listesi yan yana; pencere büyüdükçe envanter de büyür.
    pub fn bag_page(&self, i: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let rust = self.on_rust();
        let (wide, high) = (self.area.0, self.area.1);
        // Kenarlar, oyuncu listesi ve kartların boşlukları çıkınca kalan yer.
        let desk = if self.desk.is_some() { 92.0 } else { 0.0 };
        let room = (wide - 64.0).min(1500.0) - 312.0 - 14.0 - 14.0 - 44.0 - 40.0;
        let tall = high - 108.0 - 142.0 - 136.0 - 14.0 - 44.0 - desk;
        let known = self.people[i].searched;
        let left = if !known {
            self.unsearched(cx)
        } else if rust {
            let q = ((room - SIDE - 24.0 - 6.0 * 6.0) / 8.0).min((tall - 94.0) / 5.0);
            self.rucksack(i, q.clamp(38.0, 78.0), cx)
        } else {
            let s = ((room - SIDE) / WIDE).min(tall / HIGH);
            self.chest(i, s.clamp(1.4, 3.6), cx)
        };
        let modes = (!rust).then(|| self.mode_box(i, cx));
        let aimed = self.aim.is_some().then(|| {
            soft(14.5, "Boş yuvayı seçtin. Şimdi koyacağın eşyaya tıkla.").text_color(c(LIME))
        });
        let wares = self.wares(i, window, cx);
        let card = |d: Div| d.relative().p(px(22.));
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .gap(px(14.))
            .child(
                card(self.glass(28.))
                    .flex_none()
                    .when(!known, |d| d.flex_1())
                    .child(left),
            )
            .child(
                card(self.glass(28.))
                    .flex_1()
                    .min_w_0()
                    .p(px(18.))
                    .flex()
                    .flex_col()
                    .gap(px(11.))
                    .children(modes.map(|m| m.relative()))
                    .children(aimed.map(|a| a.relative()))
                    .child(wares.min_h_0()),
            )
            .into_any_element()
    }

    /// Üstündekiler henüz okunmadı: boş yuva göstermek yanıltırdı.
    fn unsearched(&self, _: &mut Context<Self>) -> Div {
        let text = if self.on_rust() {
            "Envanter oyunun içinden gelir. Sunucu bu SliceGame sürümünden önce açıldıysa yeniden başlatınca görünür."
        } else {
            "Envanter okunuyor"
        };
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(12.))
            .child(icon("backpack", 46., white(0.35)))
            .child(soft(15.5, text).max_w(px(330.)).text_center())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_slot_has_its_own_place() {
        let all: std::collections::HashSet<_> = slots()
            .map(place)
            .map(|(x, y)| (x as i32, y as i32))
            .collect();
        assert_eq!(all.len(), 41);
        assert_eq!(
            (place(0), place(9), place(35)),
            ((8., 142.), (8., 84.), (152., 120.))
        );
        assert_eq!((place(103), place(100)), ((8., 8.), (8., 62.)));
        let mut person = Person::stranger("Ada");
        for slot in slots() {
            person.put(slot, Some(Stack::from_id("minecraft:apple", 2)));
        }
        assert!(slots().all(|slot| person.at_slot(slot).is_some()));
    }

    #[test]
    fn the_same_item_piles_up_but_never_spills() {
        let apples = Stack::from_id("minecraft:apple", 40);
        assert_eq!(joined(Some(&apples), "minecraft:apple", 16, 64), 56);
        assert_eq!(joined(Some(&apples), "minecraft:apple", 64, 64), 64);
        assert_eq!(joined(Some(&apples), "minecraft:diamond", 16, 64), 16);
        assert_eq!(joined(None, "minecraft:diamond_sword", 64, 1), 1);
        assert_eq!(
            id_of(&Stack::from_id("create:cogwheel", 1)),
            "create:cogwheel"
        );
    }

    #[test]
    fn a_skin_is_seen_from_the_front() {
        let mut skin = RgbaImage::new(64, 64);
        let (red, blue) = (image::Rgba([200, 0, 0, 255]), image::Rgba([0, 0, 200, 255]));
        (8..16).for_each(|x| (8..16).for_each(|y| skin.put_pixel(x, y, red)));
        (44..48).for_each(|x| (20..32).for_each(|y| skin.put_pixel(x, y, blue)));
        let wide = front(&skin, false);
        assert_eq!((wide.get_pixel(4, 0), wide.get_pixel(0, 8)), (&red, &blue));
        // İnce kolda en dıştaki sütun boştur.
        assert_eq!(front(&skin, true).get_pixel(0, 8).0[3], 0);
        assert_eq!(front(&skin, true).get_pixel(1, 8), &blue);
    }
}
