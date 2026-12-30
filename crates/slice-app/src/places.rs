//! Haritadaki yapılar: köyler, tapınaklar, kaleler. Dünya dosyasındaki gerçek kayıtlardır.

use gpui::{AnyElement, Context, IntoElement, div, prelude::*, px};
use slice_proto::Place;

use crate::{
    icons::icon,
    map::Spot,
    shell::Shell,
    ui::{bold, c, tip},
};

/// Kimlikte geçen söz, Türkçe adı, simge, renk. Önce yazılan kazanır.
const KINDS: [(&str, &str, &str, u32); 17] = [
    ("village", "Köy", "house-line", 0x4FAE4A),
    ("pillager_outpost", "Yağmacı karakolu", "shield", 0x7A8188),
    ("mansion", "Orman konağı", "crown", 0x8A5CF0),
    ("monument", "Okyanus anıtı", "eye", 0x18A3A3),
    ("stronghold", "Kale", "wall", 0x5B6B8C),
    ("ancient_city", "Antik şehir", "moon", 0x1F4E5F),
    (
        "trial_chambers",
        "Sınav odaları",
        "treasure-chest",
        0xD9825B,
    ),
    ("desert_pyramid", "Çöl tapınağı", "sun", 0xE0A800),
    ("jungle_pyramid", "Orman tapınağı", "plant", 0x2F8F4E),
    ("swamp_hut", "Cadı kulübesi", "plant", 0x6B4E8C),
    ("igloo", "İglo", "house-line", 0x6FA8DC),
    ("shipwreck", "Gemi enkazı", "archive", 0x8A6242),
    ("ruined_portal", "Yıkık geçit", "fire", 0x7B2FBE),
    ("trail_ruins", "Patika kalıntısı", "scroll", 0xB0743A),
    ("fortress", "Nether kalesi", "wall", 0x8C2A2A),
    ("bastion", "Kale kalıntısı", "shield", 0x4A4650),
    ("end_city", "End şehri", "crown", 0xB565D9),
];

fn kind(place: &Place) -> Option<usize> {
    let id = place.kind.rsplit(':').next().unwrap_or_default();
    KINDS.iter().position(|k| id.contains(k.0))
}

/// Türü, ekrandaki yeri, tohumdan mı hesaplandı?
type Pin = (usize, Spot, bool);

/// Ekranda üst üste binenlerden ilki kalır; liste önem sırasındadır.
fn spread(mut all: Vec<Pin>) -> Vec<Pin> {
    // Aynı yapının hesaplananı, kayıtlı olanının altında kalır.
    all.sort_by_key(|(kind, _, guess)| (*kind, *guess));
    let mut kept: Vec<Pin> = Vec::new();
    for (kind, at, guess) in all {
        let far = |o: &Pin| (o.1.0 - at.0).hypot(o.1.1 - at.1) > 34.0;
        if kept.len() < 80 && kept.iter().all(far) {
            kept.push((kind, at, guess));
        }
    }
    kept
}

impl Shell {
    pub fn place_pins(&self, _: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(live) = self.live.as_ref().filter(|l| l.show_places) else {
            return Vec::new();
        };
        let (area, deep) = (self.area, self.deep().is_some());
        // Çok uzaktan bakınca yapılar sorulmaz; eskiler de ortada tek tük kalmasın.
        if !deep && area.0 / self.view().scale > 16_000.0 {
            return Vec::new();
        }
        let seen = live.places[self.dim].iter().filter_map(|place| {
            // Yapının yüksekliği kayıtta yok; 3B'de yere yakın bir yer yeterli.
            let at = self.spot_of((place.x as f32, place.z as f32), 74.0)?;
            let inside = (-20.0..area.0 + 20.0).contains(&at.0) && (-20.0..area.1).contains(&at.1);
            inside.then_some((kind(place)?, at, place.guess))
        });
        let pins = spread(seen.collect());
        let named = pins.len() < 14 && !deep;
        pins.into_iter()
            .enumerate()
            .map(|(i, (kind, (x, y), guess))| {
                let (_, name, glyph, color) = KINDS[kind];
                div()
                    .absolute()
                    .left(px(x - 60.))
                    .top(px(y - 17.))
                    .w(px(120.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(3.))
                    .child(
                        div()
                            .id(("place", i))
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(34.))
                            .rounded(px(12.))
                            .border_2()
                            .border_color(gpui::white().opacity(if guess { 0.45 } else { 1.0 }))
                            .bg(c(color))
                            .shadow_md()
                            .tooltip(tip(name))
                            .child(icon(glyph, 18., gpui::white())),
                    )
                    .when(named, |d| {
                        d.child(
                            bold(12.5, name)
                                .px(px(7.))
                                .rounded(px(7.))
                                .bg(gpui::black().opacity(0.45)),
                        )
                    })
                    .into_any_element()
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_places_have_names_and_strangers_are_skipped() {
        let name = |id: &str| {
            let place = Place {
                kind: id.into(),
                x: 0,
                z: 0,
                guess: false,
                name: None,
            };
            kind(&place).map(|k| KINDS[k].1)
        };
        assert_eq!(name("minecraft:village_plains"), Some("Köy"));
        assert_eq!(name("minecraft:bastion_remnant"), Some("Kale kalıntısı"));
        assert_eq!(name("minecraft:mineshaft"), None);
    }

    #[test]
    fn crowded_pins_are_thinned() {
        let pins = spread(vec![
            (11, (10.0, 10.0), false),
            (0, (20.0, 10.0), true),
            (0, (22.0, 10.0), false),
            (3, (200.0, 0.0), true),
        ]);
        let kept = vec![(0, (22.0, 10.0), false), (3, (200.0, 0.0), true)];
        assert_eq!(pins, kept);
    }
}
