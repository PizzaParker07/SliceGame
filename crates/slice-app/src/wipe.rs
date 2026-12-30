//! Rust sunucusunu sıfırlama: yeni harita, istenirse öğrenilen planlar da.

use gpui::{Context, Div, Window, div, prelude::*, px};
use slice_proto::Ask;

use crate::{
    motion::thumb,
    shell::{Field, Shell},
    sound::Taps,
    ui::{AMBER, LIME, RED, bar, bold, c, ink, pill, soft, switch, white},
};

/// Onay bekleyen sıfırlama.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Draft {
    /// 0: rastgele harita, 1: aynı harita, 2: yazılan tohum.
    pub map: usize,
    pub plans: bool,
    /// Kullanıcı düğmeye bir kez bastı.
    pub sure: bool,
}

/// `None`: aynı harita, boş yazı: rastgele (sözleşmedeki anlamıyla).
fn chosen(map: usize, typed: &str) -> Result<Option<String>, &'static str> {
    let typed = typed.trim();
    match map {
        0 => Ok(Some(String::new())),
        1 => Ok(None),
        _ if typed.parse::<u32>().is_ok_and(|n| n <= i32::MAX as u32) => Ok(Some(typed.into())),
        _ => Err("Tohum 0 ile 2147483647 arasında bir sayı olmalı"),
    }
}

impl Shell {
    fn wipe_server(&mut self) {
        let draft = self.wipe_draft;
        let seed = match chosen(draft.map, self.text(Field::Seed)) {
            Ok(seed) => seed,
            Err(why) => {
                self.tell(why);
                return;
            }
        };
        self.take_text(Field::Seed);
        self.wipe_draft = Draft::default();
        self.order(|server| Ask::Wipe {
            server,
            blueprints: draft.plans,
            seed,
            world_size: None,
        });
    }

    pub fn wipe_card(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let draft = self.wipe_draft;
        let work = self.live.as_ref().and_then(|l| l.backups.work.as_ref());
        let maps = ["Yeni harita", "Aynı harita", "Tohum yaz"];
        let parts = maps.into_iter().enumerate().map(|(i, label)| {
            div()
                .id(label)
                .relative()
                .flex_1()
                .flex()
                .justify_center()
                .py(px(11.))
                .rounded(px(15.))
                .cursor_pointer()
                .taps()
                .when(draft.map == i, |d| d.text_color(ink()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.wipe_draft.map = i;
                    this.wipe_draft.sure = false;
                    cx.notify();
                }))
                .child(bold(15., label))
        });
        let goes = if draft.plans {
            "Silinir: harita, evler, eşyalar, ölümler, tabela resimleri ve öğrenilen planlar."
        } else {
            "Silinir: harita, evler, eşyalar, ölümler ve tabela resimleri."
        };
        let card = self
            .glass(30.)
            .relative()
            .p(px(30.))
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(
                div()
                    .relative()
                    .text_size(px(25.))
                    .font_weight(gpui::FontWeight::BOLD)
                    .child("Wipe"),
            );
        if let Some(work) = work {
            return card
                .child(soft(16., work.step.clone()))
                .child(bar(("wipe-bar", 1_usize), work.done, 12., c(LIME)).relative());
        }
        card.child(
            div()
                .relative()
                .p(px(5.))
                .rounded(px(19.))
                .bg(white(0.12))
                .child(
                    div()
                        .relative()
                        .flex()
                        .child(thumb("wipe-map", draft.map, 3, gpui::white(), 15.))
                        .children(parts),
                ),
        )
        .when(draft.map == 2, |d| {
            d.child(
                div()
                    .relative()
                    .h(px(50.))
                    .px(px(18.))
                    .rounded(px(16.))
                    .bg(white(0.13))
                    .text_size(px(16.))
                    .child(self.input(Field::Seed, "Haritanın tohumu", window, cx)),
            )
        })
        .child(
            div()
                .relative()
                .flex()
                .items_center()
                .justify_between()
                .child(bold(16., "Öğrenilen planlar da silinsin"))
                .child(
                    switch("wipe-plans", draft.plans, c(LIME)).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.wipe_draft.plans ^= true;
                            this.wipe_draft.sure = false;
                            cx.notify();
                        },
                    )),
                ),
        )
        .child(soft(15., goes))
        .child(soft(15., "Durur: klanlar, yasaklar ve sunucu ayarları."))
        .when(draft.sure, |d| {
            d.child(
                bold(
                    15.5,
                    "Önce yedek alınır. Sunucu açıksa oyunculara duyurulur, kapanıp yeni dünyayla açılır.",
                )
                .text_color(c(AMBER)),
            )
        })
        .child(
            pill(
                "wipe",
                if draft.sure {
                    "Eminim, sıfırla"
                } else {
                    "Sunucuyu sıfırla"
                },
                if draft.sure { c(RED) } else { white(0.16) },
                gpui::white(),
            )
            .relative()
            .on_click(cx.listener(|this, _, _, cx| {
                if this.wipe_draft.sure {
                    this.wipe_server();
                } else {
                    this.wipe_draft.sure = true;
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
    fn a_wrong_seed_never_wipes() {
        assert_eq!(chosen(0, "çöp"), Ok(Some(String::new())));
        assert_eq!(chosen(1, "777"), Ok(None));
        assert_eq!(chosen(2, " 777 "), Ok(Some("777".into())));
        for bad in ["", "abc", "-1", "2147483648"] {
            assert!(chosen(2, bad).is_err(), "{bad}");
        }
    }
}
