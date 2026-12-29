//! Yazı girişinin işletim sistemiyle konuşan yarısı. macOS'ta ölü tuşlar (ˆ + a = â), basılı
//! tutunca çıkan harf seçenekleri, emoji penceresi ve Çince gibi diller yazıyı tuş olarak değil
//! buradan verir. Öteki sistemlerde yazı `Shell::on_key` ile gelir.

use std::ops::Range;

use gpui::{Bounds, Context, EntityInputHandler, Pixels, Point, UTF16Selection, Window};

use crate::shell::Shell;

/// macOS yazıyı UTF-16 birimiyle sayar. Metnin dışı ya da harfin ortası en yakın yere çekilir.
fn byte_at(text: &str, wanted: usize) -> usize {
    let mut units = 0;
    for (at, letter) in text.char_indices() {
        if units >= wanted {
            return at;
        }
        units += letter.len_utf16();
    }
    text.len()
}

fn units(text: &str) -> usize {
    text.encode_utf16().count()
}

/// Alanlar tek satırdır; yapıştırılan satır sonları boşluk olur.
pub fn one_line(text: &str) -> String {
    text.trim_matches(['\r', '\n'])
        .replace("\r\n", " ")
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

/// `range` (UTF-16) yerine, o yoksa henüz bitmemiş harfin yerine, o da yoksa sona yazar.
/// Yeni yazının bayt aralığını döndürür.
fn put(
    text: &mut String,
    range: Option<Range<usize>>,
    marked: Option<Range<usize>>,
    new: &str,
) -> Range<usize> {
    let end = text.len();
    let place = range
        .map(|r| byte_at(text, r.start)..byte_at(text, r.end.max(r.start)))
        .or(marked.filter(|m| text.get(m.clone()).is_some()))
        .unwrap_or(end..end);
    text.replace_range(place.clone(), new);
    place.start..place.start + new.len()
}

impl EntityInputHandler for Shell {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        window: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let text = &self.texts[self.focused(window)?];
        let bytes = byte_at(text, range.start)..byte_at(text, range.end.max(range.start));
        *adjusted = Some(units(&text[..bytes.start])..units(&text[..bytes.end]));
        Some(text[bytes].to_owned())
    }

    /// İmleç hep sondadır.
    fn selected_text_range(
        &mut self,
        _: bool,
        window: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let end = units(&self.texts[self.focused(window)?]);
        Some(UTF16Selection {
            range: end..end,
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        window: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        let text = &self.texts[self.focused(window)?];
        let marked = self.marked.clone()?;
        Some(units(text.get(..marked.start)?)..units(text.get(..marked.end)?))
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.marked = None;
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(field) = self.focused(window) else {
            return;
        };
        let marked = self.marked.take();
        put(&mut self.texts[field], range, marked, &one_line(text));
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(field) = self.focused(window) else {
            return;
        };
        let marked = self.marked.take();
        let new = put(&mut self.texts[field], range, marked, text);
        self.marked = (!new.is_empty()).then_some(new);
        cx.notify();
    }

    /// Seçenek penceresi alanın altında açılır.
    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        element: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(element)
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dead_key_replaces_its_mark() {
        let mut text = String::from("k");
        let mark = put(&mut text, None, None, "ˆ");
        assert_eq!(text, "kˆ");
        put(&mut text, None, Some(mark), "â");
        assert_eq!(text, "kâ");
    }

    #[test]
    fn held_key_replaces_the_letter() {
        // Emoji iki UTF-16 birimidir.
        let mut text = String::from("😀şa");
        put(&mut text, Some(3..4), None, "ä");
        assert_eq!(text, "😀şä");
        put(&mut text, Some(50..60), None, "!");
        assert_eq!(text, "😀şä!");
    }

    #[test]
    fn stale_mark_is_ignored() {
        let mut text = String::new();
        put(&mut text, None, Some(4..6), "a");
        assert_eq!(text, "a");
    }

    #[test]
    fn pasted_lines_become_one() {
        assert_eq!(one_line("say a\r\nb\n"), "say a b");
    }
}
