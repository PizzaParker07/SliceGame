//! Düzenleyicinin metni: satırlar, imleç, seçim ve geri alma. Ekranı bilmez.

use std::ops::Range;

/// Satır ve o satırdaki bayt.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Spot {
    pub line: usize,
    pub at: usize,
}

impl Spot {
    pub fn new(line: usize, at: usize) -> Self {
        Self { line, at }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    Left,
    Right,
    WordLeft,
    WordRight,
    Up(usize),
    Down(usize),
    /// Satırın ilk harfi; oradaysa satır başı.
    Home,
    End,
    Top,
    Bottom,
}

/// Art arda yazılan harfler tek seferde geri alınır.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Type,
    Erase,
    Other,
}

#[derive(Clone, Debug)]
struct Step {
    at: Spot,
    old: String,
    new: String,
    before: (Spot, Spot),
    after: (Spot, Spot),
    kind: Kind,
}

/// En çok bu kadar adım geri alınır.
const STEPS: usize = 2000;

#[derive(Clone, Debug)]
pub struct Sheet {
    lines: Vec<String>,
    pub caret: Spot,
    /// Seçimin öteki ucu; seçim yoksa imleçle aynı.
    pub anchor: Spot,
    /// Yukarı aşağı giderken korunan sütun (harf).
    column: Option<usize>,
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// Kaydedilmiş hâlin geri alma sırası. `None`: o hâle artık dönülemez.
    saved: Option<usize>,
    /// Sıradaki harf yeni bir adım başlatsın.
    fresh: bool,
}

impl Default for Sheet {
    fn default() -> Self {
        Self::new("")
    }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Önündeki harfe yapışan işaretler: ayrı yazılmış nokta ve çengeller, emoji birleştiricileri.
fn joins(c: char) -> bool {
    matches!(c, '\u{300}'..='\u{36f}' | '\u{200d}' | '\u{fe00}'..='\u{fe0f}' | '\u{1f3fb}'..='\u{1f3ff}')
}

/// Büyük küçük harf ayırmayan karşılaştırma; `İ` ve `ı` da `i` sayılır.
fn plain(c: char) -> char {
    match c {
        'İ' | 'ı' | 'I' => 'i',
        c => c.to_lowercase().next().unwrap_or(c),
    }
}

impl Sheet {
    pub fn new(text: &str) -> Self {
        Self {
            lines: text.split('\n').map(str::to_owned).collect(),
            caret: Spot::default(),
            anchor: Spot::default(),
            column: None,
            undo: Vec::new(),
            redo: Vec::new(),
            saved: Some(0),
            fresh: true,
        }
    }

    /// Diskteki yeni hâli; imleç olabildiğince yerinde kalır.
    pub fn reload(&mut self, text: &str) {
        let caret = self.caret;
        *self = Self::new(text);
        self.caret = self.near(caret);
        self.anchor = self.caret;
    }

    pub fn text(&self) -> String {
        self.lines.join("\n")
    }
    pub fn count(&self) -> usize {
        self.lines.len()
    }
    pub fn line(&self, line: usize) -> &str {
        self.lines.get(line).map_or("", String::as_str)
    }
    pub fn end(&self) -> Spot {
        let line = self.lines.len() - 1;
        Spot::new(line, self.lines[line].len())
    }

    pub fn dirty(&self) -> bool {
        self.saved != Some(self.undo.len())
    }
    pub fn mark_saved(&mut self) {
        self.saved = Some(self.undo.len());
        self.fresh = true;
    }

    /// Metnin dışındaki ya da harfin ortasındaki yer en yakınına çekilir.
    pub fn near(&self, spot: Spot) -> Spot {
        let line = spot.line.min(self.lines.len() - 1);
        let text = &self.lines[line];
        let mut at = spot.at.min(text.len());
        while !text.is_char_boundary(at) {
            at -= 1;
        }
        Spot::new(line, at)
    }

    pub fn selection(&self) -> Range<Spot> {
        self.caret.min(self.anchor)..self.caret.max(self.anchor)
    }
    pub fn has_selection(&self) -> bool {
        self.caret != self.anchor
    }
    pub fn selected(&self) -> String {
        self.slice(self.selection())
    }

    fn slice(&self, range: Range<Spot>) -> String {
        let (from, to) = (range.start, range.end);
        if from.line == to.line {
            return self.lines[from.line][from.at..to.at].to_owned();
        }
        let mut text = self.lines[from.line][from.at..].to_owned();
        for line in &self.lines[from.line + 1..to.line] {
            text.push('\n');
            text.push_str(line);
        }
        text.push('\n');
        text.push_str(&self.lines[to.line][..to.at]);
        text
    }

    /// Metnin `from`'dan sonraki sonu.
    fn after(from: Spot, text: &str) -> Spot {
        match text.rsplit_once('\n') {
            Some((_, last)) => Spot::new(from.line + text.matches('\n').count(), last.len()),
            None => Spot::new(from.line, from.at + text.len()),
        }
    }

    fn swap(&mut self, at: Spot, old: &str, new: &str) {
        let end = Self::after(at, old);
        let tail = self.lines[end.line][end.at..].to_owned();
        let mut parts: Vec<String> = new.split('\n').map(str::to_owned).collect();
        parts[0].insert_str(0, &self.lines[at.line][..at.at]);
        if let Some(last) = parts.last_mut() {
            last.push_str(&tail);
        }
        self.lines.splice(at.line..=end.line, parts);
    }

    fn change(&mut self, range: Range<Spot>, new: &str, kind: Kind) {
        let old = self.slice(range.clone());
        if old.is_empty() && new.is_empty() {
            return;
        }
        let before = (self.anchor, self.caret);
        self.swap(range.start, &old, new);
        self.caret = Self::after(range.start, new);
        self.anchor = self.caret;
        self.column = None;
        // Kaydedilmiş hâl geri alınanların arasındaysa artık ulaşılamaz.
        if self.saved.is_some_and(|saved| saved > self.undo.len()) {
            self.saved = None;
        }
        self.redo.clear();
        let after = (self.anchor, self.caret);
        // Sözcük bitince yeni adım başlar.
        let pause = new.ends_with(char::is_whitespace) || self.saved == Some(self.undo.len());
        if let Some(last) = self.undo.last_mut()
            && !self.fresh
            && last.kind == kind
        {
            let end = Self::after(last.at, &last.new);
            if kind == Kind::Type && end == range.start && old.is_empty() {
                last.new.push_str(new);
                last.after = after;
                self.fresh = pause;
                return;
            }
            if kind == Kind::Erase && range.end == last.at && last.new.is_empty() {
                last.old.insert_str(0, &old);
                last.at = range.start;
                last.after = after;
                return;
            }
        }
        self.undo.push(Step {
            at: range.start,
            old,
            new: new.to_owned(),
            before,
            after,
            kind,
        });
        if self.undo.len() > STEPS {
            self.undo.remove(0);
            self.saved = self.saved.and_then(|saved| saved.checked_sub(1));
        }
        self.fresh = kind == Kind::Other || kind == Kind::Type && new.contains(char::is_whitespace);
    }

    pub fn undo(&mut self) -> bool {
        let Some(step) = self.undo.pop() else {
            return false;
        };
        self.swap(step.at, &step.new, &step.old);
        (self.anchor, self.caret) = step.before;
        self.column = None;
        self.fresh = true;
        self.redo.push(step);
        true
    }
    pub fn redo(&mut self) -> bool {
        let Some(step) = self.redo.pop() else {
            return false;
        };
        self.swap(step.at, &step.old, &step.new);
        (self.anchor, self.caret) = step.after;
        self.column = None;
        self.fresh = true;
        self.undo.push(step);
        true
    }

    /// Klavyeden gelen yazı; seçimin yerine geçer.
    pub fn typed(&mut self, text: &str) {
        self.change(self.selection(), &clean(text), Kind::Type);
    }
    pub fn paste(&mut self, text: &str) {
        self.fresh = true;
        self.change(self.selection(), &clean(text), Kind::Other);
    }
    pub fn replace(&mut self, range: Range<Spot>, text: &str) {
        let range = self.near(range.start)..self.near(range.end);
        if range.start <= range.end {
            self.change(range, &clean(text), Kind::Other);
        }
    }

    /// Yeni satır, üsttekinin girintisiyle başlar.
    pub fn enter(&mut self) {
        let from = self.selection().start;
        let line = &self.lines[from.line][..from.at];
        let indent = line.len() - line.trim_start_matches([' ', '\t']).len();
        let text = format!("\n{}", &line[..indent]);
        self.fresh = true;
        self.change(self.selection(), &text, Kind::Other);
    }

    pub fn erase(&mut self, way: Way) {
        let range = if self.has_selection() {
            self.fresh = true;
            self.selection()
        } else {
            let to = self.toward(way);
            self.caret.min(to)..self.caret.max(to)
        };
        let kind = if way == Way::Left {
            Kind::Erase
        } else {
            Kind::Other
        };
        self.change(range, "", kind);
    }

    /// Seçili satırları (seçim yoksa imlecin yerini) iki boşluk iter ya da çeker.
    pub fn indent(&mut self, out: bool) {
        let range = self.selection();
        if range.start.line == range.end.line && !out {
            return self.typed("  ");
        }
        // Son satırın başında biten seçim o satırı saymaz.
        let last = if range.end.at == 0 && range.end.line > range.start.line {
            range.end.line - 1
        } else {
            range.end.line
        };
        let (from, to) = (
            Spot::new(range.start.line, 0),
            Spot::new(last, self.lines[last].len()),
        );
        let moved = self.lines[from.line..=last].iter().map(|line| {
            if !out {
                return if line.is_empty() {
                    String::new()
                } else {
                    format!("  {line}")
                };
            }
            let cut = line.strip_prefix("  ").or(line.strip_prefix([' ', '\t']));
            cut.unwrap_or(line).to_owned()
        });
        let text = moved.collect::<Vec<_>>().join("\n");
        if text == self.slice(from..to) {
            return;
        }
        self.fresh = true;
        self.change(from..to, &text, Kind::Other);
        self.anchor = from;
        if let Some(step) = self.undo.last_mut() {
            step.after = (self.anchor, self.caret);
        }
    }

    fn toward(&self, way: Way) -> Spot {
        let Spot { line, at } = self.caret;
        let text = &self.lines[line];
        let last = self.lines.len() - 1;
        match way {
            Way::Left | Way::WordLeft if at == 0 => {
                if line == 0 {
                    self.caret
                } else {
                    Spot::new(line - 1, self.lines[line - 1].len())
                }
            }
            Way::Right | Way::WordRight if at == text.len() => {
                if line == last {
                    self.caret
                } else {
                    Spot::new(line + 1, 0)
                }
            }
            Way::Left => {
                let mut back = text[..at].char_indices().rev();
                let mut to = at;
                let mut glue = true;
                while glue && let Some((i, c)) = back.next() {
                    to = i;
                    // Birleştirici iki yanındaki harfi tek harf yapar.
                    let before = text[..i].chars().next_back();
                    glue = joins(c) || before == Some('\u{200d}');
                }
                Spot::new(line, to)
            }
            Way::Right => {
                let mut all = text[at..].char_indices().skip(1).peekable();
                let mut last = text[at..].chars().next();
                let mut to = text.len();
                for (i, c) in all.by_ref() {
                    if !joins(c) && last != Some('\u{200d}') {
                        to = at + i;
                        break;
                    }
                    last = Some(c);
                }
                Spot::new(line, to)
            }
            Way::WordLeft => {
                let rest = text[..at].trim_end();
                let word = rest.chars().next_back().is_some_and(is_word);
                let rest =
                    rest.trim_end_matches(|c: char| !c.is_whitespace() && is_word(c) == word);
                Spot::new(line, rest.len())
            }
            Way::WordRight => {
                let rest = &text[at..];
                let word = rest.chars().next().is_some_and(is_word);
                let rest =
                    rest.trim_start_matches(|c: char| !c.is_whitespace() && is_word(c) == word);
                Spot::new(line, text.len() - rest.trim_start().len())
            }
            Way::Up(_) | Way::Down(_) => {
                let to = match way {
                    Way::Up(n) if line == 0 && n > 0 => return Spot::default(),
                    Way::Down(n) if line == last && n > 0 => return self.end(),
                    Way::Up(n) => line.saturating_sub(n),
                    Way::Down(n) => (line + n).min(last),
                    _ => line,
                };
                let column = self.column.unwrap_or_else(|| text[..at].chars().count());
                let at = self.lines[to].char_indices().nth(column);
                Spot::new(to, at.map_or(self.lines[to].len(), |(i, _)| i))
            }
            Way::Home => {
                let first = text.len() - text.trim_start().len();
                Spot::new(line, if at == first { 0 } else { first })
            }
            Way::End => Spot::new(line, text.len()),
            Way::Top => Spot::default(),
            Way::Bottom => self.end(),
        }
    }

    pub fn go(&mut self, way: Way, select: bool) {
        self.fresh = true;
        let range = self.selection();
        let steps = matches!(way, Way::Left | Way::Right);
        let to = if self.has_selection() && !select && steps {
            // Seçimden çıkarken imleç seçimin ucuna gider.
            if way == Way::Left {
                range.start
            } else {
                range.end
            }
        } else {
            self.toward(way)
        };
        let column = matches!(way, Way::Up(_) | Way::Down(_)).then(|| {
            let line = &self.lines[self.caret.line];
            let now = || line[..self.caret.at].chars().count();
            self.column.unwrap_or_else(now)
        });
        self.caret = to;
        if !select {
            self.anchor = to;
        }
        self.column = column;
    }

    pub fn put(&mut self, spot: Spot, select: bool) {
        self.fresh = true;
        self.column = None;
        self.caret = self.near(spot);
        if !select {
            self.anchor = self.caret;
        }
    }

    pub fn select(&mut self, range: Range<Spot>) {
        self.put(range.start, false);
        self.put(range.end, true);
    }
    pub fn select_all(&mut self) {
        self.select(Spot::default()..self.end());
    }

    /// Çift tıklanan sözcük.
    pub fn word_at(&self, spot: Spot) -> Range<Spot> {
        let spot = self.near(spot);
        let text = &self.lines[spot.line];
        let next = text[spot.at..].chars().next();
        let class = |c: char| (c.is_whitespace(), is_word(c));
        let Some(kind) = next.or(text[..spot.at].chars().next_back()).map(class) else {
            return spot..spot;
        };
        let from = text[..spot.at].trim_end_matches(|c| class(c) == kind).len();
        let rest = text[spot.at..].trim_start_matches(|c| class(c) == kind);
        Spot::new(spot.line, from)..Spot::new(spot.line, text.len() - rest.len())
    }
    pub fn line_at(&self, line: usize) -> Range<Spot> {
        let line = line.min(self.lines.len() - 1);
        let end = if line + 1 < self.lines.len() {
            Spot::new(line + 1, 0)
        } else {
            Spot::new(line, self.lines[line].len())
        };
        Spot::new(line, 0)..end
    }

    /// Aranan yazının geçtiği yerler, en çok `most`. Tek satırda aranır.
    pub fn find(&self, needle: &str, most: usize) -> Vec<Range<Spot>> {
        let wanted: Vec<char> = needle.chars().map(plain).collect();
        let mut found = Vec::new();
        if wanted.is_empty() {
            return found;
        }
        for (i, line) in self.lines.iter().enumerate() {
            let letters: Vec<(usize, char)> = line.char_indices().collect();
            let mut at = 0;
            while at + wanted.len() <= letters.len() {
                let here = &letters[at..at + wanted.len()];
                if here.iter().zip(&wanted).all(|((_, c), w)| plain(*c) == *w) {
                    let end = letters.get(at + wanted.len()).map_or(line.len(), |l| l.0);
                    found.push(Spot::new(i, here[0].0)..Spot::new(i, end));
                    if found.len() == most {
                        return found;
                    }
                    at += wanted.len();
                } else {
                    at += 1;
                }
            }
        }
        found
    }
}

/// Satır sonları `\n` olur, görünmeyen denetim harfleri atılır.
fn clean(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    text.chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn type_in(sheet: &mut Sheet, text: &str) {
        for c in text.chars() {
            sheet.typed(&c.to_string());
        }
    }

    #[test]
    fn turkish_letters_are_typed_and_erased_whole() {
        let mut s = Sheet::default();
        type_in(&mut s, "şığ İÜ");
        assert_eq!(s.text(), "şığ İÜ");
        s.erase(Way::Left);
        s.erase(Way::Left);
        assert_eq!(s.text(), "şığ ");
        s.go(Way::Home, false);
        s.erase(Way::Right);
        assert_eq!(s.text(), "ığ ");
        // Ayrı işaretli harf ve birleşik emoji tek harftir.
        let mut s = Sheet::new("g\u{306}x👨\u{200d}👩");
        s.go(Way::Right, false);
        assert_eq!(s.caret.at, 3);
        s.go(Way::End, false);
        s.go(Way::Left, false);
        assert_eq!(s.caret.at, 4);
    }

    #[test]
    fn undo_goes_back_word_by_word_and_knows_the_saved_text() {
        let mut s = Sheet::new("a=1");
        s.go(Way::End, false);
        type_in(&mut s, "23 ab");
        assert!(s.dirty());
        assert!(s.undo());
        assert_eq!(s.text(), "a=123 ");
        assert!(s.undo());
        assert_eq!((s.text().as_str(), s.dirty()), ("a=1", false));
        assert!(!s.undo());
        assert!(s.redo() && s.redo() && !s.redo());
        assert_eq!(s.text(), "a=123 ab");
        s.mark_saved();
        type_in(&mut s, "c");
        assert!(s.dirty());
        s.undo();
        assert!(!s.dirty());
        s.undo();
        type_in(&mut s, "z");
        assert!(s.dirty(), "kaydedilmiş hâle artık dönülemez");
        s.undo();
        assert!(s.dirty());
    }

    #[test]
    fn many_lines_are_cut_and_pasted() {
        let mut s = Sheet::new("bir\niki\nüç");
        s.select(Spot::new(0, 1)..Spot::new(2, 2));
        assert_eq!(s.selected(), "ir\niki\nü");
        s.erase(Way::Left);
        assert_eq!((s.text().as_str(), s.caret), ("bç", Spot::new(0, 1)));
        s.paste("x\r\ny\rz\u{7}");
        assert_eq!((s.text().as_str(), s.caret), ("bx\ny\nzç", Spot::new(2, 1)));
        s.undo();
        s.undo();
        assert_eq!(s.text(), "bir\niki\nüç");
        assert_eq!(s.selected(), "ir\niki\nü");
        s.select_all();
        s.typed("ş");
        assert_eq!(s.text(), "ş");
    }

    #[test]
    fn the_caret_keeps_its_column() {
        let mut s = Sheet::new("uzun satır\nkı\nşşşşşşşş");
        s.put(Spot::new(0, 6), false);
        s.go(Way::Down(1), false);
        assert_eq!(s.caret, Spot::new(1, 3));
        s.go(Way::Down(1), false);
        assert_eq!(s.caret, Spot::new(2, 12));
        s.go(Way::Down(1), false);
        assert_eq!(s.caret, s.end());
        s.go(Way::Up(10), true);
        assert_eq!((s.caret.line, s.anchor), (0, s.end()));
        s.go(Way::WordRight, false);
        s.go(Way::Top, false);
        s.go(Way::WordRight, false);
        assert_eq!(s.caret, Spot::new(0, 5));
        s.go(Way::WordRight, false);
        s.go(Way::WordLeft, false);
        assert_eq!(s.caret, Spot::new(0, 5));
    }

    #[test]
    fn indenting_moves_whole_lines() {
        let mut s = Sheet::new("a:\n  b: 1");
        s.go(Way::Bottom, false);
        s.enter();
        assert_eq!(s.text(), "a:\n  b: 1\n  ");
        s.select(Spot::new(0, 1)..Spot::new(1, 2));
        s.indent(false);
        assert_eq!(s.text(), "  a:\n    b: 1\n  ");
        s.indent(true);
        s.indent(true);
        assert_eq!(s.text(), "a:\nb: 1\n  ");
        s.undo();
        assert_eq!(s.text(), "a:\n  b: 1\n  ");
    }

    #[test]
    fn words_are_found_whatever_their_case() {
        let s = Sheet::new("IŞIK ışık\nMOTD=Işık İnci");
        assert_eq!(s.find("ışık", 10).len(), 3);
        assert_eq!(s.find("inci", 10), [Spot::new(1, 12)..Spot::new(1, 17)]);
        assert_eq!(s.find("ışık", 2).len(), 2);
        assert!(s.find("", 5).is_empty());
        let word = s.word_at(Spot::new(1, 2));
        assert_eq!(word, Spot::new(1, 0)..Spot::new(1, 4));
        assert_eq!(s.line_at(0), Spot::new(0, 0)..Spot::new(1, 0));
    }

    /// Rastgele düzenlemelerden sonra hepsi geri alınınca metin ilk hâlidir.
    #[test]
    fn everything_can_be_undone() {
        let first = "motd=Köy\n\nseed=ışık\n  a: 'ş'";
        let mut s = Sheet::new(first);
        let mut n = 7u32;
        let mut next = |most: u32| {
            n = n.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (n >> 16) % most
        };
        let ways = [
            Way::Left,
            Way::Right,
            Way::WordLeft,
            Way::WordRight,
            Way::Up(1),
            Way::Down(2),
            Way::Home,
            Way::End,
        ];
        for _ in 0..1500 {
            let way = ways[next(8) as usize];
            match next(9) {
                0..=2 => s.go(way, next(2) == 0),
                3 => s.typed("ğ"),
                4 => s.typed(" "),
                5 => s.enter(),
                6 => s.erase(Way::Left),
                7 => s.indent(next(2) == 0),
                _ => s.paste("bir\nİKİ"),
            }
        }
        let last = s.text();
        while s.undo() {}
        assert_eq!((s.text().as_str(), s.dirty()), (first, false));
        while s.redo() {}
        assert_eq!(s.text(), last);
    }
}
