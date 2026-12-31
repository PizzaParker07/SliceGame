//! Haritanın süzgeçleri. Açık olan dolu renk ve sayıyla, kapalı olan sönük ve üstü çizik durur;
//! durum renge bakmadan da anlaşılır.

use gpui::{AnyElement, Context, IntoElement, div, prelude::*, px};
use slice_proto::Thing;

use crate::{
    coast::{Group, group},
    icons::icon,
    incidents,
    shell::Shell,
    sound::Taps,
    ui::{LIME, bold, c, ink, tip, white},
};

/// Neler görünüyor? Seçim sunucu değişince de kalır.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Filters {
    pub places: bool,
    pub vehicles: bool,
    pub animals: bool,
    pub cupboards: bool,
    pub deaths: bool,
    pub ban: bool,
}

impl Default for Filters {
    fn default() -> Self {
        Self {
            places: true,
            vehicles: true,
            animals: true,
            cupboards: true,
            deaths: true,
            // Haritanın çoğunu kaplar; istenince açılır.
            ban: false,
        }
    }
}

impl Filters {
    pub fn shows(&self, group: Group) -> bool {
        match group {
            Group::Vehicle => self.vehicles,
            Group::Animal => self.animals,
            Group::Cupboard => self.cupboards,
        }
    }

    /// Servise sorulacak bir şey var mı?
    pub fn wants_things(&self) -> bool {
        self.vehicles || self.animals || self.cupboards
    }
}

struct Filter {
    id: &'static str,
    glyph: &'static str,
    name: &'static str,
    on: bool,
    /// `None`: sayılmaz.
    count: Option<usize>,
    flip: fn(&mut Filters),
}

fn counted(things: &[Thing], wanted: Group) -> Option<usize> {
    Some(things.iter().filter(|t| group(t) == Some(wanted)).count())
}

/// Dar yuvarlağa sığan sayı.
fn short(count: usize) -> String {
    if count > 999 {
        "999+".into()
    } else {
        count.to_string()
    }
}

impl Shell {
    fn filter_list(&self) -> Vec<Filter> {
        let Some(live) = &self.live else {
            return Vec::new();
        };
        let now = live.filters;
        let mut all = vec![Filter {
            id: "filter-places",
            glyph: "house-line",
            name: "Yapılar",
            on: now.places,
            count: None,
            flip: |f| f.places ^= true,
        }];
        if self.on_rust() {
            all.extend([
                Filter {
                    id: "filter-vehicles",
                    glyph: "steering-wheel",
                    name: "Araçlar ve olaylar",
                    on: now.vehicles,
                    count: counted(&live.things, Group::Vehicle),
                    flip: |f| f.vehicles ^= true,
                },
                Filter {
                    id: "filter-animals",
                    glyph: "paw-print",
                    name: "Hayvanlar",
                    on: now.animals,
                    count: counted(&live.things, Group::Animal),
                    flip: |f| f.animals ^= true,
                },
                Filter {
                    id: "filter-cupboards",
                    glyph: "toolbox",
                    name: "Alet dolapları",
                    on: now.cupboards,
                    count: counted(&live.things, Group::Cupboard),
                    flip: |f| f.cupboards ^= true,
                },
                Filter {
                    id: "filter-deaths",
                    glyph: "skull",
                    name: "Son bir saatin ölümleri",
                    on: now.deaths,
                    count: Some(incidents::recent(&live.deaths).count()),
                    flip: |f| f.deaths ^= true,
                },
            ]);
        }
        if live.bans_builds() {
            all.push(Filter {
                id: "filter-ban",
                glyph: "wall",
                name: "Ev kurulamayan yerler",
                on: now.ban,
                count: None,
                flip: |f| f.ban ^= true,
            });
        }
        all
    }

    /// Yakınlaştırma düğmelerinin solundaki süzgeçler.
    pub fn filters(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let all = self.filter_list();
        if all.is_empty() {
            return None;
        }
        let buttons = all.into_iter().map(|filter| {
            let Filter {
                id,
                glyph,
                name,
                on,
                count,
                flip,
            } = filter;
            let about = if on {
                format!("{name}: açık. Gizlemek için tıkla.")
            } else {
                format!("{name}: kapalı. Göstermek için tıkla.")
            };
            div()
                .id(id)
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .size(px(42.))
                .rounded_full()
                .cursor_pointer()
                .taps()
                .tooltip(tip(about))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(live) = &mut this.live {
                        flip(&mut live.filters);
                    }
                    cx.notify();
                }))
                .map(|d| {
                    if on {
                        d.bg(c(LIME)).hover(|s| s.opacity(0.86))
                    } else {
                        d.border_1()
                            .border_color(white(0.22))
                            .hover(|s| s.bg(white(0.12)))
                    }
                })
                .child(icon(glyph, 20., if on { ink() } else { white(0.42) }))
                .when(!on, |d| {
                    let line = icon("slash", 30., white(0.78));
                    d.child(div().absolute().left(px(5.)).top(px(5.)).child(line))
                })
                .when_some(count.filter(|count| on && *count > 0), |d, count| {
                    d.child(
                        div()
                            .absolute()
                            .right(px(-5.))
                            .top(px(-3.))
                            .min_w(px(19.))
                            .h(px(19.))
                            .px(px(4.))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(gpui::white())
                            .child(bold(11., short(count)).text_color(ink())),
                    )
                })
        });
        Some(
            self.glass(26.)
                .absolute()
                .right(px(92.))
                .bottom(px(28.))
                .p(px(5.))
                .flex()
                .flex_col()
                .gap(px(5.))
                .children(buttons)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_fit_and_nothing_is_asked_in_vain() {
        assert_eq!([0, 999, 1000].map(short), ["0", "999", "999+"]);
        let mut filters = Filters::default();
        assert!(filters.wants_things() && filters.shows(Group::Animal));
        filters.animals = false;
        assert!(!filters.shows(Group::Animal) && filters.shows(Group::Vehicle));
        (filters.vehicles, filters.cupboards) = (false, false);
        assert!(!filters.wants_things());
    }
}
