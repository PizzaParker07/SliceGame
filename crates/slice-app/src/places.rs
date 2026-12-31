//! Haritadaki yapılar: köyler, tapınaklar, kaleler. Dünya dosyasındaki gerçek kayıtlardır.

use gpui::{AnyElement, Context, IntoElement, SharedString, div, prelude::*, px};
use slice_proto::Place;

use crate::{
    coast::MONUMENTS,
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

/// Haritadaki iğne.
#[derive(Clone, Debug, PartialEq)]
struct Pin {
    /// Küçük olan önemlidir.
    rank: usize,
    at: Spot,
    /// Tohumdan hesaplandı.
    guess: bool,
    name: SharedString,
    /// Üstüne gelince yazan.
    about: SharedString,
    glyph: &'static str,
    color: u32,
}

/// Tanınmayan yer haritada gösterilmez.
fn pin(place: &Place, at: Spot) -> Option<Pin> {
    let id = place.kind.rsplit(':').next().unwrap_or_default();
    let (rank, name, glyph, color) = if place.kind.starts_with("rust:") {
        let rank = MONUMENTS.iter().position(|m| id.contains(m.0))?;
        let (_, glyph, color) = MONUMENTS[rank];
        // Oyuncular bu yerleri oyundaki adıyla bilir.
        let name: SharedString = place.name.clone()?.into();
        (rank, name, glyph, color)
    } else {
        let rank = KINDS.iter().position(|k| id.contains(k.0))?;
        let (_, name, glyph, color) = KINDS[rank];
        (rank, name.into(), glyph, color)
    };
    Some(Pin {
        rank,
        at,
        guess: place.guess,
        about: name.clone(),
        name,
        glyph,
        color,
    })
}

/// Ekranda üst üste binenlerden ilki kalır; liste önem sırasındadır.
fn spread(mut all: Vec<Pin>) -> Vec<Pin> {
    // Aynı yapının hesaplananı, kayıtlı olanının altında kalır.
    all.sort_by_key(|p| (p.rank, p.guess));
    let mut kept: Vec<Pin> = Vec::new();
    for new in all {
        let far = |o: &Pin| (o.at.0 - new.at.0).hypot(o.at.1 - new.at.1) > 34.0;
        if kept.len() < 80 && kept.iter().all(far) {
            kept.push(new);
        }
    }
    kept
}

impl Shell {
    pub fn place_pins(&self, _: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(live) = self.live.as_ref().filter(|l| l.filters.places) else {
            return Vec::new();
        };
        let (area, deep) = (self.area, self.deep().is_some());
        // Çok uzaktan bakınca yapılar sorulmaz; eskiler de ortada tek tük kalmasın.
        if !deep && area.0 / self.view().scale > 16_000.0 {
            return Vec::new();
        }
        let grid = self.grid();
        let seen = live.places[self.dim].iter().filter_map(|place| {
            // Yapının yüksekliği kayıtta yok; 3B'de yere yakın bir yer yeterli.
            let at = self.spot_of((place.x as f32, place.z as f32), 74.0)?;
            let inside = (-20.0..area.0 + 20.0).contains(&at.0) && (-20.0..area.1).contains(&at.1);
            let mut pin = pin(place, at).filter(|_| inside)?;
            let cell = grid.and_then(|g| g.name((place.x as f32, place.z as f32)));
            if let Some(cell) = cell {
                pin.about = format!("{}, {cell}", pin.name).into();
            }
            Some(pin)
        });
        let pins = spread(seen.collect());
        let named = pins.len() < 14 && !deep;
        pins.into_iter()
            .enumerate()
            .map(|(i, pin)| {
                let Pin {
                    at: (x, y),
                    guess,
                    name,
                    about,
                    glyph,
                    color,
                    ..
                } = pin;
                div()
                    .absolute()
                    .left(px(x - 80.))
                    .top(px(y - 17.))
                    .w(px(160.))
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
                            .tooltip(tip(about))
                            .child(icon(glyph, 18., gpui::white())),
                    )
                    .when(named, |d| {
                        d.child(
                            bold(12.5, name)
                                .px(px(7.))
                                .whitespace_nowrap()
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

    fn place(kind: &str, name: Option<&str>) -> Place {
        Place {
            kind: kind.into(),
            x: 0,
            z: 0,
            guess: false,
            name: name.map(Into::into),
        }
    }

    #[test]
    fn known_places_have_names_and_strangers_are_skipped() {
        let name = |kind, name| pin(&place(kind, name), (0.0, 0.0)).map(|p| p.name.to_string());
        let vanilla = |kind| name(kind, None);
        assert_eq!(vanilla("minecraft:village_plains").as_deref(), Some("Köy"));
        let bastion = vanilla("minecraft:bastion_remnant");
        assert_eq!(bastion.as_deref(), Some("Kale kalıntısı"));
        assert_eq!(vanilla("minecraft:mineshaft"), None);
        // Minecraft'ın "monument"ı Rust'takilere karışmaz.
        let harbor = name("rust:harbor_1", Some("Harbor"));
        assert_eq!(harbor.as_deref(), Some("Harbor"));
        assert_eq!(name("rust:cave_small_easy", Some("Cave")), None);
    }

    #[test]
    fn crowded_pins_are_thinned() {
        let make = |kind, at, guess| {
            let place = Place {
                guess,
                ..place(kind, None)
            };
            pin(&place, at).unwrap()
        };
        let far = make("minecraft:monument", (200.0, 0.0), true);
        let saved = make("minecraft:village", (22.0, 10.0), false);
        let pins = spread(vec![
            make("minecraft:shipwreck", (10.0, 10.0), false),
            make("minecraft:village", (20.0, 10.0), true),
            saved.clone(),
            far.clone(),
        ]);
        assert_eq!(pins, [saved, far]);
    }
}
