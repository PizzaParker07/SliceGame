//! Çok satırlı metin düzenleyici: satır numaraları, kaydırma, fare ve klavye. Metnin kendisi
//! `sheet.rs`'tedir.
//!
//! Yazı her sistemde `EntityInputHandler`'dan gelir (AltGr'li harfler, ölü tuşlar, macOS'un harf
//! seçenekleri); buradaki tuşlar yalnızca gezinme ve kısayollardır.

use std::ops::Range;

use gpui::{
    Bounds, ClipboardItem, Context, CursorStyle, ElementInputHandler, EntityInputHandler,
    EventEmitter, FocusHandle, HitboxBehavior, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, Render, ScrollEvent, ShapedLine, SharedString,
    TextRun, UTF16Selection, UnderlineStyle, Window, bounds, canvas, div, fill, font, point,
    prelude::*, px, size,
};

use crate::{
    keys::Paste,
    sheet::{Sheet, Spot, Way},
    ui::{AMBER, LIME, c, white},
};

const LETTER: f32 = 14.5;
const LINE: f32 = 23.0;
/// Yazıyla numaralar arası.
const GAP: f32 = 18.0;
const BAR: f32 = 7.0;
/// Sekme bu kadar boşluk gibi çizilir.
const TAB: usize = 4;
const HITS: usize = 2000;

pub enum Told {
    Changed,
    Save,
    Find,
}

#[derive(Clone, Copy, PartialEq)]
enum Drag {
    Text,
    /// Kaydırma çubuğu: tutulan nokta ile çubuğun üstü arası.
    Bar(f32),
}

pub struct Editor {
    pub sheet: Sheet,
    pub focus: FocusHandle,
    pub locked: bool,
    name: String,
    /// Sağa ve aşağı kaydırma, nokta.
    scroll: (f32, f32),
    /// Sıradaki çizimde imleç görünür yere getirilsin.
    follow: bool,
    drag: Option<Drag>,
    /// Bitmemiş harfin imleç satırındaki baytları.
    marked: Option<Range<usize>>,
    needle: String,
    hits: Vec<Range<Spot>>,
    shown: Vec<(usize, ShapedLine)>,
    area: Bounds<Pixels>,
    left: f32,
    wide: f32,
}

impl EventEmitter<Told> for Editor {}

/// Çizilen satır: sekmeler boşluk olur.
fn drawn(line: &str) -> String {
    line.replace('\t', &" ".repeat(TAB))
}
fn to_drawn(line: &str, at: usize) -> usize {
    at + line[..at].matches('\t').count() * (TAB - 1)
}
fn to_real(line: &str, at: usize) -> usize {
    let mut seen = 0;
    for (i, letter) in line.char_indices() {
        let wide = if letter == '\t' {
            TAB
        } else {
            letter.len_utf8()
        };
        if at < seen + wide.div_ceil(2) || at == seen {
            return i;
        }
        seen += wide;
    }
    line.len()
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tint {
    Plain,
    Key,
    Note,
}

/// Ayar dosyalarında adlar ve açıklamalar ayrı renktedir.
fn tints(name: &str, line: &str) -> Vec<(usize, Tint)> {
    let end = name.rsplit_once('.').map_or("", |(_, end)| end);
    let end = end.to_ascii_lowercase();
    let text = line.trim_start();
    let start = line.len() - text.len();
    let notes: &[&str] = match end.as_str() {
        "properties" => &["#", "!"],
        "yml" | "yaml" | "toml" | "sh" | "py" => &["#"],
        "cfg" | "conf" | "ini" => &["#", "//", ";"],
        "json" | "json5" | "cs" | "js" | "java" => &["//"],
        _ => &[],
    };
    if notes.iter().any(|mark| text.starts_with(mark)) {
        return vec![(line.len(), Tint::Note)];
    }
    let split = match end.as_str() {
        "properties" => text.find(['=', ':']),
        "toml" | "ini" | "conf" => text.find('='),
        "yml" | "yaml" => text.find(": ").or(text.strip_suffix(':').map(str::len)),
        "json" | "json5" => text
            .starts_with('"')
            .then(|| text.find("\":"))
            .flatten()
            .map(|i| i + 1),
        "cfg" => text.find(' '),
        _ => None,
    };
    match split {
        Some(key) if key > 0 => vec![(start + key, Tint::Key), (line.len(), Tint::Plain)],
        _ => vec![(line.len(), Tint::Plain)],
    }
}

/// Bitişik harfler kapalı: `...` ve `!=` tek şekil olunca hem kayık çizilir hem de imleç
/// aralarına giremez.
pub fn plain_font() -> gpui::Font {
    let mut font = font("Geist Mono");
    let off = ["calt", "liga"].map(|name| (name.to_owned(), 0));
    font.features = gpui::FontFeatures(std::sync::Arc::new(off.into()));
    font
}

fn units(text: &str) -> usize {
    text.encode_utf16().count()
}
fn byte_at(text: &str, wanted: usize) -> usize {
    let mut seen = 0;
    for (at, letter) in text.char_indices() {
        if seen >= wanted {
            return at;
        }
        seen += letter.len_utf16();
    }
    text.len()
}

impl Editor {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            sheet: Sheet::default(),
            focus: cx.focus_handle(),
            locked: false,
            name: String::new(),
            scroll: (0.0, 0.0),
            follow: false,
            drag: None,
            marked: None,
            needle: String::new(),
            hits: Vec::new(),
            shown: Vec::new(),
            area: Bounds::default(),
            left: 0.0,
            wide: 0.0,
        }
    }

    pub fn open(&mut self, name: &str, text: &str, locked: bool) {
        self.sheet = Sheet::new(text);
        self.name = name.to_owned();
        self.locked = locked;
        self.scroll = (0.0, 0.0);
        self.marked = None;
        self.drag = None;
        self.needle.clear();
        self.refresh();
    }

    /// Dosya dışarıda değişti ve burada değişiklik yok.
    pub fn reload(&mut self, text: &str) {
        self.sheet.reload(text);
        self.marked = None;
        self.refresh();
    }

    /// Metne bağlı ölçüler.
    fn refresh(&mut self) {
        let lines = (0..self.sheet.count()).map(|i| {
            let line = self.sheet.line(i);
            line.chars().count() + line.matches('\t').count() * (TAB - 1)
        });
        self.wide = lines.max().unwrap_or(0) as f32;
        self.hits = self.sheet.find(&self.needle, HITS);
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.follow = true;
        self.refresh();
        cx.emit(Told::Changed);
        cx.notify();
    }

    fn moved(&mut self, cx: &mut Context<Self>) {
        self.marked = None;
        self.follow = true;
        cx.notify();
    }

    pub fn seek(&mut self, needle: &str) {
        if self.needle != needle {
            self.needle = needle.to_owned();
            self.hits = self.sheet.find(needle, HITS);
            // Yazdıkça imleçten sonraki ilk yere gidilir.
            let from = self.sheet.selection().start;
            if let Some(hit) = self
                .hits
                .iter()
                .find(|hit| hit.start >= from)
                .or(self.hits.first())
            {
                self.sheet.select(hit.clone());
                self.follow = true;
            }
        }
    }
    pub fn next_hit(&mut self, back: bool) {
        let now = self.sheet.selection();
        let hit = if back {
            let before = self.hits.iter().rev().find(|hit| hit.start < now.start);
            before.or(self.hits.last())
        } else {
            let after = self.hits.iter().find(|hit| hit.start >= now.end);
            after.or(self.hits.first())
        };
        if let Some(hit) = hit.cloned() {
            self.sheet.select(hit);
            self.follow = true;
        }
    }
    /// Kaçıncı bulunan seçili ve kaç tane var.
    pub fn hits(&self) -> (usize, usize) {
        let now = self.sheet.selection();
        let at = self.hits.iter().position(|hit| *hit == now);
        (at.map_or(0, |i| i + 1), self.hits.len())
    }

    fn copy(&self, cx: &mut Context<Self>) {
        if self.sheet.has_selection() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.sheet.selected()));
        }
    }

    fn page(&self) -> usize {
        ((f32::from(self.area.size.height) / LINE) as usize)
            .saturating_sub(2)
            .max(1)
    }

    fn on_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        let mods = key.modifiers;
        let mac = cfg!(target_os = "macos");
        // AltGr, Windows'ta Ctrl ve Alt birlikte basılmış görünür; o yazıdır.
        let order = if mac {
            mods.platform
        } else {
            mods.control && !mods.alt
        };
        let word = if mac { mods.alt } else { mods.control };
        let shift = mods.shift;
        let far = mac && mods.platform;
        let way = match key.key.as_str() {
            "left" if far => Some(Way::Home),
            "right" if far => Some(Way::End),
            "up" if far => Some(Way::Top),
            "down" if far => Some(Way::Bottom),
            "left" if word => Some(Way::WordLeft),
            "right" if word => Some(Way::WordRight),
            "left" => Some(Way::Left),
            "right" => Some(Way::Right),
            "up" => Some(Way::Up(1)),
            "down" => Some(Way::Down(1)),
            "pageup" => Some(Way::Up(self.page())),
            "pagedown" => Some(Way::Down(self.page())),
            "home" if word => Some(Way::Top),
            "end" if word => Some(Way::Bottom),
            "home" => Some(Way::Home),
            "end" => Some(Way::End),
            _ => None,
        };
        if let Some(way) = way {
            self.sheet.go(way, shift);
            self.moved(cx);
            return cx.stop_propagation();
        }
        let free = !self.locked;
        match key.key.as_str() {
            "backspace" if free => {
                self.sheet
                    .erase(if word { Way::WordLeft } else { Way::Left });
                self.marked = None;
                self.changed(cx);
            }
            "delete" if free => {
                self.sheet
                    .erase(if word { Way::WordRight } else { Way::Right });
                self.marked = None;
                self.changed(cx);
            }
            "enter" if free => {
                self.sheet.enter();
                self.changed(cx);
            }
            "tab" if free && !mods.control && !mods.alt && !mods.platform => {
                self.sheet.indent(shift);
                self.changed(cx);
            }
            "a" if order => {
                self.sheet.select_all();
                cx.notify();
            }
            "c" if order => self.copy(cx),
            "x" if order => {
                self.copy(cx);
                if free && self.sheet.has_selection() {
                    self.sheet.erase(Way::Left);
                    self.changed(cx);
                }
            }
            "z" if order && free => {
                if shift {
                    self.sheet.redo()
                } else {
                    self.sheet.undo()
                };
                self.marked = None;
                self.changed(cx);
            }
            "y" if order && free => {
                self.sheet.redo();
                self.changed(cx);
            }
            "s" if order => cx.emit(Told::Save),
            "f" if order => cx.emit(Told::Find),
            _ => return,
        }
        cx.stop_propagation();
    }

    /// Ekrandaki noktaya en yakın yer. Dışarı taşan fare en yakın satıra gider.
    fn spot_at(&self, at: Point<Pixels>) -> Spot {
        let y = f32::from(at.y - self.area.top()) + self.scroll.1;
        let line = ((y / LINE).max(0.0) as usize).min(self.sheet.count() - 1);
        let x = f32::from(at.x - self.area.left()) - self.left + self.scroll.0;
        let text = self.sheet.line(line);
        let shaped = self.shown.iter().find(|(i, _)| *i == line);
        // Görünmeyen satıra sürükleniyorsa ucu yeter.
        let at = shaped.map_or(0, |(_, shaped)| shaped.closest_index_for_x(px(x.max(0.0))));
        Spot::new(line, to_real(text, at))
    }

    fn most(&self) -> (f32, f32) {
        let (w, h) = (
            f32::from(self.area.size.width),
            f32::from(self.area.size.height),
        );
        let letter = LETTER * 0.6;
        (
            (self.left + self.wide * letter + 60.0 - w).max(0.0),
            (self.sheet.count() as f32 * LINE + 40.0 - h).max(0.0),
        )
    }

    /// Kaydırma çubuğunun üstü ve boyu.
    fn thumb(&self) -> Option<(f32, f32)> {
        let h = f32::from(self.area.size.height);
        let most = self.most().1;
        if most <= 0.0 || h <= 0.0 {
            return None;
        }
        let tall = (h * h / (most + h)).max(36.0);
        Some((self.scroll.1 / most * (h - tall), tall))
    }

    fn on_wheel(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let delta = event.delta.pixel_delta(px(LINE));
        let (mut dx, mut dy) = (f32::from(delta.x), f32::from(delta.y));
        if event.modifiers.shift && dx == 0.0 {
            (dx, dy) = (dy, 0.0);
        }
        let most = self.most();
        self.scroll.0 = (self.scroll.0 - dx).clamp(0.0, most.0);
        self.scroll.1 = (self.scroll.1 - dy).clamp(0.0, most.1);
        cx.stop_propagation();
        cx.notify();
    }

    fn on_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.marked = None;
        let y = f32::from(event.position.y - self.area.top());
        let bar = f32::from(self.area.right() - event.position.x) < BAR + 8.0;
        if let Some((top, tall)) = self.thumb().filter(|_| bar) {
            let hold = if (top..top + tall).contains(&y) {
                y - top
            } else {
                tall / 2.0
            };
            self.drag = Some(Drag::Bar(hold));
            self.pull(event.position);
            return cx.notify();
        }
        let spot = self.spot_at(event.position);
        let number = f32::from(event.position.x - self.area.left()) < self.left - GAP / 2.0;
        match event.click_count {
            _ if number => self.sheet.select(self.sheet.line_at(spot.line)),
            2 => self.sheet.select(self.sheet.word_at(spot)),
            3.. => self.sheet.select(self.sheet.line_at(spot.line)),
            _ => {
                self.sheet.put(spot, event.modifiers.shift);
                self.drag = Some(Drag::Text);
            }
        }
        cx.notify();
    }

    fn pull(&mut self, at: Point<Pixels>) {
        match self.drag {
            Some(Drag::Text) => {
                let spot = self.spot_at(at);
                self.sheet.put(spot, true);
                self.follow = true;
            }
            Some(Drag::Bar(hold)) => {
                let h = f32::from(self.area.size.height);
                let Some((_, tall)) = self.thumb() else {
                    return;
                };
                let y = f32::from(at.y - self.area.top()) - hold;
                let most = self.most().1;
                self.scroll.1 = (y / (h - tall).max(1.0) * most).clamp(0.0, most);
            }
            None => {}
        }
    }

    /// Görünen satırları hazırlar.
    fn lay(&mut self, area: Bounds<Pixels>, window: &mut Window) {
        self.area = area;
        let digits = self.sheet.count().to_string().len().max(2);
        self.left = digits as f32 * LETTER * 0.6 + 16.0 + GAP;
        let caret = self.sheet.caret;
        let h = f32::from(area.size.height);
        if std::mem::take(&mut self.follow) {
            let y = caret.line as f32 * LINE;
            self.scroll.1 = self.scroll.1.min(y).max(y + LINE * 2.0 - h);
        }
        let most = self.most();
        self.scroll = (
            self.scroll.0.clamp(0.0, most.0),
            self.scroll.1.clamp(0.0, most.1),
        );
        let first = (self.scroll.1 / LINE) as usize;
        let last = (first + (h / LINE) as usize + 2).min(self.sheet.count());
        self.shown = (first..last).map(|i| (i, self.shape(i, window))).collect();
    }

    fn shape(&self, i: usize, window: &Window) -> ShapedLine {
        let line = self.sheet.line(i);
        let text = drawn(line);
        let marked = self.marked.as_ref().filter(|_| i == self.sheet.caret.line);
        let marked = marked.map(|m| to_drawn(line, m.start)..to_drawn(line, m.end));
        let mut runs = Vec::new();
        let mut from = 0;
        for (end, tint) in tints(&self.name, line) {
            let end = to_drawn(line, end);
            let mut cuts = vec![from, end];
            if let Some(m) = &marked {
                cuts.extend(
                    [m.start, m.end]
                        .into_iter()
                        .filter(|at| (from..end).contains(at)),
                );
                cuts.sort_unstable();
            }
            for pair in cuts.windows(2).filter(|pair| pair[0] < pair[1]) {
                let color = match tint {
                    Tint::Plain => white(0.95),
                    Tint::Key => c(0xA9D8FF),
                    Tint::Note => white(0.5),
                };
                let under = marked.as_ref().is_some_and(|m| m.contains(&pair[0]));
                runs.push(TextRun {
                    len: pair[1] - pair[0],
                    font: plain_font(),
                    color,
                    background_color: None,
                    underline: under.then_some(UnderlineStyle {
                        color: Some(color),
                        thickness: px(1.),
                        wavy: false,
                    }),
                    strikethrough: None,
                });
            }
            from = end;
        }
        let text = SharedString::from(text);
        window
            .text_system()
            .shape_line(text, px(LETTER), &runs, None)
    }

    /// Yatayda imleç görünsün; satır biçimlendikten sonra bilinir.
    fn follow_across(&mut self) {
        let caret = self.sheet.caret;
        let Some((_, shaped)) = self.shown.iter().find(|(i, _)| *i == caret.line) else {
            return;
        };
        let at = to_drawn(self.sheet.line(caret.line), caret.at);
        let x = f32::from(shaped.x_for_index(at));
        let room = f32::from(self.area.size.width) - self.left - 40.0;
        self.scroll.0 = self
            .scroll
            .0
            .min((x - 30.0).max(0.0))
            .max(x - room)
            .max(0.0);
    }

    fn paint(&self, focused: bool, window: &mut Window, cx: &mut gpui::App) {
        let area = self.area;
        let (sx, sy) = self.scroll;
        let line_top = |i: usize| area.top() + px(i as f32 * LINE - sy);
        let text_left = area.left() + px(self.left - sx);
        let caret = self.sheet.caret;
        let chosen = self.sheet.selection();
        let body = bounds(
            point(area.left() + px(self.left - 6.0), area.top()),
            size(area.size.width - px(self.left - 6.0), area.size.height),
        );
        let spans = |range: &Range<Spot>, i: usize, shaped: &ShapedLine| {
            if i < range.start.line || i > range.end.line || range.start == range.end {
                return None;
            }
            let line = self.sheet.line(i);
            let from = if i == range.start.line {
                range.start.at
            } else {
                0
            };
            let to = if i == range.end.line {
                range.end.at
            } else {
                line.len()
            };
            let x = |at| shaped.x_for_index(to_drawn(line, at));
            // Satır sonu da seçiliyse biraz taşar.
            let more = if i < range.end.line { px(7.) } else { px(0.) };
            let wide = x(to) + more - x(from);
            (wide > px(0.)).then(|| {
                bounds(
                    point(text_left + x(from), line_top(i)),
                    size(wide, px(LINE)),
                )
            })
        };
        let mask = gpui::ContentMask { bounds: body };
        window.with_content_mask(Some(mask), |window| {
            for (i, shaped) in &self.shown {
                if *i == caret.line && focused && !self.sheet.has_selection() {
                    let whole = bounds(
                        point(body.left(), line_top(*i)),
                        size(body.size.width, px(LINE)),
                    );
                    window.paint_quad(fill(whole, white(0.06)).corner_radii(px(6.)));
                }
                let first = self.hits.partition_point(|hit| hit.end.line < *i);
                for hit in self.hits[first..]
                    .iter()
                    .take_while(|hit| hit.start.line == *i)
                {
                    if let Some(at) = spans(hit, *i, shaped) {
                        window.paint_quad(fill(at, c(AMBER).opacity(0.35)).corner_radii(px(4.)));
                    }
                }
                if let Some(at) = spans(&chosen, *i, shaped) {
                    let tone = if focused { 0.38 } else { 0.22 };
                    window.paint_quad(fill(at, c(LIME).opacity(tone)).corner_radii(px(4.)));
                }
                let origin = point(text_left, line_top(*i));
                let _ = shaped.paint(origin, px(LINE), gpui::TextAlign::Left, None, window, cx);
                if *i == caret.line && focused {
                    let at = to_drawn(self.sheet.line(*i), caret.at);
                    let place = point(
                        text_left + shaped.x_for_index(at) - px(1.),
                        line_top(*i) + px(2.),
                    );
                    window.paint_quad(fill(bounds(place, size(px(2.), px(LINE - 4.0))), c(LIME)));
                }
            }
        });
        for (i, _) in &self.shown {
            let text = SharedString::from((i + 1).to_string());
            let run = TextRun {
                len: text.len(),
                font: plain_font(),
                color: white(if *i == caret.line { 0.85 } else { 0.4 }),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let number = window.text_system().shape_line(text, px(13.), &[run], None);
            let x = area.left() + px(self.left - GAP) - number.width;
            let _ = number.paint(
                point(x, line_top(*i)),
                px(LINE),
                gpui::TextAlign::Left,
                None,
                window,
                cx,
            );
        }
        if let Some((top, tall)) = self.thumb() {
            let held = matches!(self.drag, Some(Drag::Bar(_)));
            let at = bounds(
                point(area.right() - px(BAR + 3.0), area.top() + px(top)),
                size(px(BAR), px(tall)),
            );
            let tone = white(if held { 0.5 } else { 0.26 });
            window.paint_quad(fill(at, tone).corner_radii(px(BAR / 2.0)));
        }
    }
}

impl Render for Editor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (first, second) = (cx.entity(), cx.entity());
        let focus = self.focus.clone();
        div()
            .id("editor")
            .size_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event, _, cx| this.on_key(event, cx)))
            .on_action(cx.listener(|this, _: &Paste, _, cx| {
                let text = cx.read_from_clipboard().and_then(|item| item.text());
                if let Some(text) = text.filter(|_| !this.locked) {
                    this.marked = None;
                    this.sheet.paste(&text);
                    this.changed(cx);
                }
            }))
            .on_scroll(cx.listener(|this, event, _, cx| this.on_wheel(event, cx)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event, window, cx| this.on_down(event, window, cx)),
            )
            .child(
                canvas(
                    move |area, window, cx| {
                        first.update(cx, |this, _| {
                            let follow = this.follow;
                            this.lay(area, window);
                            if follow {
                                this.follow_across();
                            }
                        });
                        window.insert_hitbox(area, HitboxBehavior::Normal)
                    },
                    move |area, hitbox, window, cx| {
                        window.set_cursor_style(CursorStyle::IBeam, &hitbox);
                        let handler = ElementInputHandler::new(area, second.clone());
                        window.handle_input(&focus, handler, cx);
                        let focused = focus.is_focused(window);
                        second.clone().update(cx, |this, cx| {
                            window.with_content_mask(
                                Some(gpui::ContentMask { bounds: area }),
                                |window| this.paint(focused, window, cx),
                            );
                        });
                        // Fare alanın dışına çıkınca da seçim sürer.
                        let moving = second.downgrade();
                        window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                            if phase.bubble() {
                                let _ = moving.update(cx, |this, cx| {
                                    if this.drag.is_none() {
                                        return;
                                    }
                                    if event.pressed_button.is_none() {
                                        this.drag = None;
                                    }
                                    this.pull(event.position);
                                    cx.notify();
                                });
                            }
                        });
                        let done = second.downgrade();
                        window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                            if phase.bubble() {
                                let _ = done.update(cx, |this, cx| {
                                    if this.drag.take().is_some() {
                                        cx.notify();
                                    }
                                });
                            }
                        });
                    },
                )
                .absolute()
                .size_full(),
            )
    }
}

/// Sistem yalnızca imlecin satırını görür; büyük dosyada her tuşta bütün metni saymak gerekmez.
impl EntityInputHandler for Editor {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let line = self.sheet.line(self.sheet.caret.line);
        let bytes = byte_at(line, range.start)..byte_at(line, range.end.max(range.start));
        *adjusted = Some(units(&line[..bytes.start])..units(&line[..bytes.end]));
        Some(line[bytes].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let (caret, range) = (self.sheet.caret, self.sheet.selection());
        let line = self.sheet.line(caret.line);
        let at = |spot: Spot, edge: usize| {
            let at = if spot.line == caret.line {
                spot.at
            } else {
                edge
            };
            units(&line[..at])
        };
        Some(UTF16Selection {
            range: at(range.start, 0)..at(range.end, line.len()),
            reversed: caret == range.start && self.sheet.has_selection(),
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        let line = self.sheet.line(self.sheet.caret.line);
        let marked = self.marked.clone()?;
        Some(units(line.get(..marked.start)?)..units(line.get(..marked.end)?))
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.marked = None;
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.locked {
            return;
        }
        // Enter ve Sekme tuştan gelir; bazı sistemler harfini de yollar.
        let letters: String = text.chars().filter(|c| !c.is_control()).collect();
        if letters.is_empty() && !text.is_empty() {
            return;
        }
        self.write(range, &letters);
        self.marked = None;
        self.changed(cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.locked {
            return;
        }
        self.write(range, text);
        let end = self.sheet.caret.at;
        self.marked = (!text.is_empty()).then(|| end.saturating_sub(text.len())..end);
        self.changed(cx);
    }

    /// Seçenek penceresi imlecin altında açılır.
    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        area: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let i = self.sheet.caret.line;
        let (_, shaped) = self.shown.iter().find(|(line, _)| *line == i)?;
        let line = self.sheet.line(i);
        let x = |at| shaped.x_for_index(to_drawn(line, byte_at(line, at)));
        let left = area.left() + px(self.left - self.scroll.0);
        let top = area.top() + px(i as f32 * LINE - self.scroll.1);
        Some(Bounds::from_corners(
            point(left + x(range.start), top),
            point(left + x(range.end), top + px(LINE)),
        ))
    }

    fn character_index_for_point(
        &mut self,
        at: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let spot = self.spot_at(at);
        let line = self.sheet.line(spot.line);
        (spot.line == self.sheet.caret.line).then(|| units(&line[..spot.at]))
    }
}

impl Editor {
    /// `range` (UTF-16, imlecin satırında) yerine, o yoksa bitmemiş harfin, o da yoksa seçimin.
    fn write(&mut self, range: Option<Range<usize>>, text: &str) {
        let i = self.sheet.caret.line;
        let line = self.sheet.line(i);
        let place = range
            .map(|r| byte_at(line, r.start)..byte_at(line, r.end.max(r.start)))
            .or(self
                .marked
                .clone()
                .filter(|m| line.get(m.clone()).is_some()));
        match place {
            Some(place) => self
                .sheet
                .replace(Spot::new(i, place.start)..Spot::new(i, place.end), text),
            None => self.sheet.typed(text),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabs_are_wide_only_on_screen() {
        let line = "\tş\tb";
        assert_eq!(drawn(line), "    ş    b");
        for (real, seen) in [(0, 0), (1, 4), (3, 6), (4, 10), (5, 11)] {
            assert_eq!(to_drawn(line, real), seen);
            assert_eq!(to_real(line, seen), real);
        }
    }

    #[test]
    fn settings_are_tinted_and_lengths_add_up() {
        let key = |name, line: &str| {
            let all = tints(name, line);
            assert_eq!(all.last().unwrap().0, line.len(), "{line}");
            all.first()
                .filter(|(_, tint)| *tint == Tint::Key)
                .map(|(end, _)| line[..*end].to_owned())
        };
        assert_eq!(key("server.properties", "motd=ş").as_deref(), Some("motd"));
        assert_eq!(key("a.yml", "  ışık: 1").as_deref(), Some("  ışık"));
        assert_eq!(key("a.json", " \"a\": \"b: c\"").as_deref(), Some(" \"a\""));
        assert_eq!(key("a.txt", "a=b"), None);
        assert_eq!(key("a.yml", ""), None);
        assert_eq!(tints("a.yml", "  # not: a"), [(10, Tint::Note)]);
    }
}
