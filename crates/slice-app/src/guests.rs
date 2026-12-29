//! Sunucuya kim girebilir: izin listesi ve kapıda bekleyenler.

use gpui::{AnyElement, Context, Div, IntoElement, SharedString, Window, div, prelude::*, px};
use slice_proto::{Ask, Change};

use crate::{
    icons::icon,
    motion::thumb,
    shell::{Field, Page, Shell},
    sound::Taps,
    ui::{LIME, bold, c, ink, pill, soft, white},
};

/// Oyunun kabul ettiği oyuncu adı.
pub fn valid_name(name: &str) -> bool {
    (1..=16).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

impl Shell {
    pub fn allow(&mut self, name: String, on: bool) {
        if let Some(live) = &mut self.live {
            live.knocks.retain(|k| *k != name);
        }
        self.order(|server| Ask::Allow { server, name, on });
    }

    pub fn allow_typed(&mut self) {
        let name = self.text(Field::Guest).trim().to_owned();
        if !valid_name(&name) {
            self.tell("Oyuncu adı 1-16 harf, rakam ya da alt çizgi olmalı");
            return;
        }
        self.take_text(Field::Guest);
        self.allow(name, true);
    }

    /// Girmek isteyip geri çevrilen oyuncu. Hangi ekran açık olursa olsun görünür.
    pub fn knock(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let name = self.live.as_ref()?.knocks.first()?.clone();
        let (yes, no) = (name.clone(), name.clone());
        // Haritada üstte durur; öbür ekranlarda içeriği örtmesin diye sağ alt köşede.
        let corner = self.page != Page::Map;
        let card = self
            .glass(24.)
            .relative()
            .flex()
            .gap(px(if corner { 12. } else { 18. }))
            .pl(px(24.))
            .pr(px(12.))
            .py(px(12.))
            .when(corner, |d| d.flex_col().max_w(px(330.)).p(px(16.)))
            .when(!corner, |d| d.items_center())
            .child(
                div()
                    .relative()
                    .child(bold(17., format!("{name} girmek istiyor")).truncate())
                    .child(soft(14.5, "İzin listende yok")),
            )
            .child(
                div()
                    .relative()
                    .flex()
                    .gap(px(8.))
                    .child(
                        pill("knock-no", "Yok say", white(0.14), gpui::white())
                            .h(px(44.))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(live) = &mut this.live {
                                    live.knocks.retain(|k| *k != no);
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        pill("knock-yes", "İzin ver", c(LIME), c(0x10200A))
                            .h(px(44.))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.allow(yes.clone(), true);
                                this.tell(format!("{yes} artık girebilir, tekrar denesin"));
                                cx.notify();
                            })),
                    ),
            );
        Some(
            div()
                .absolute()
                .when(corner, |d| d.right(px(28.)).bottom(px(24.)))
                .when(!corner, |d| {
                    d.left_0().right_0().top(px(104.)).flex().justify_center()
                })
                .child(crate::motion::rise(
                    card,
                    SharedString::from(format!("knock-{name}")),
                    0,
                ))
                .into_any_element(),
        )
    }

    /// "İzin verdiklerim / Herkes" seçimi.
    pub fn door(
        &self,
        invite_only: bool,
        act: fn(&mut Shell, bool),
        cx: &mut Context<Self>,
    ) -> Div {
        let part = |label: &'static str, value: bool, cx: &mut Context<Self>| {
            let on = invite_only == value;
            div()
                .id(label)
                .flex_1()
                .flex()
                .justify_center()
                .py(px(11.))
                .rounded(px(15.))
                .cursor_pointer()
                .taps()
                .relative()
                .when(on, |d| d.text_color(ink()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    act(this, value);
                    cx.notify();
                }))
                .child(bold(15.5, label))
        };
        div()
            .relative()
            .child(bold(16., "Kimler girebilir?").mb(px(9.)))
            .child(
                div().p(px(5.)).rounded(px(19.)).bg(white(0.12)).child(
                    div()
                        .relative()
                        .flex()
                        .child(thumb(
                            "door",
                            usize::from(!invite_only),
                            2,
                            gpui::white(),
                            15.,
                        ))
                        .child(part("İzin verdiklerim", true, cx))
                        .child(part("Herkes", false, cx)),
                ),
            )
    }

    /// Ayarlardaki kart.
    pub fn guests_card(&self, invite_only: bool, window: &Window, cx: &mut Context<Self>) -> Div {
        let names = self
            .live
            .as_ref()
            .map(|l| l.allowed.clone())
            .unwrap_or_default();
        let switch = self.door(
            invite_only,
            |this, value| {
                this.order(|server| Ask::Configure {
                    server,
                    change: Change {
                        invite_only: Some(value),
                        ..Change::default()
                    },
                })
            },
            cx,
        );
        let chips = names.into_iter().map(|name| {
            let out = name.clone();
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(7.))
                .h(px(38.))
                .pl(px(15.))
                .pr(px(8.))
                .rounded(px(13.))
                .bg(white(0.14))
                .child(bold(15., name.clone()))
                .child(
                    div()
                        .id(gpui::ElementId::Name(format!("guest-{name}").into()))
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(24.))
                        .rounded(px(8.))
                        .cursor_pointer()
                        .taps()
                        .hover(|s| s.bg(white(0.2)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.allow(out.clone(), false);
                            cx.notify();
                        }))
                        .child(icon("x", 14., gpui::white())),
                )
        });
        let chips: Vec<_> = chips.collect();
        let field = div()
            .relative()
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(54.))
            .pl(px(18.))
            .pr(px(7.))
            .rounded(px(17.))
            .bg(white(0.12))
            .text_size(px(17.))
            .child(self.input(Field::Guest, "Oyuncu adı", window, cx))
            .child(
                pill("guest-add", "Ekle", c(LIME), c(0x10200A))
                    .h(px(40.))
                    .rounded(px(12.))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.allow_typed();
                        cx.notify();
                    })),
            );
        self.glass(30.)
            .relative()
            .p(px(30.))
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(switch)
            .when(invite_only, |d| {
                d.child(field)
                    .when(chips.is_empty(), |d| {
                        d.child(
                            soft(
                                15.,
                                "Listede kimse yok. Kendi adını ekle, yoksa sen de giremezsin.",
                            )
                            .relative(),
                        )
                    })
                    .child(
                        div()
                            .id("guests")
                            .relative()
                            .max_h(px(130.))
                            .overflow_y_scroll()
                            .flex()
                            .flex_wrap()
                            .gap(px(8.))
                            .children(chips),
                    )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_real_player_names_pass() {
        assert!(valid_name("Mehmet_42") && valid_name("a"));
        for bad in ["", "iki kelime", "şakir", "on_yedi_harfli_ad", "a;stop"] {
            assert!(!valid_name(bad), "{bad}");
        }
    }
}
