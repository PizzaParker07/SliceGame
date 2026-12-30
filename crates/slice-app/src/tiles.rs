//! Gerçek haritanın karoları: hangisi istenecek, hangisi çizilecek ve buzlu cam.

use std::collections::HashMap;

use image::{RgbaImage, imageops};
use slice_proto::Tile;

use crate::{
    art::{Picture, picture},
    link::{Drawn, SMALL},
    map::{Room, Spot, View},
};

/// Zoom 0'da karonun kenarı, blok.
const SIDE: f32 = 128.0;
/// Blok başına 16 piksellik yakın karo; servisteki adresi `close`. Ekranda en üstte durur.
pub const CLOSE: u8 = u8::MAX;
/// Bir blok ekranda bu kadar piksel olunca yakın karolar istenir.
const NEAR: f32 = 9.0;
/// Bellekte tutulan en çok karo.
const KEEP: usize = 96;
/// Boş alanın rengi: dünya, Nether, End.
pub const VOID: [u32; 3] = [0x18231C, 0x1E1212, 0x0C0912];
/// Rust haritasının çevresi: açık deniz.
pub const SEA: u32 = 0x11374A;

type Key = (usize, Tile);

#[derive(Default)]
struct Slot {
    drawn: Option<Drawn>,
    asked: bool,
    /// Yanıt geldi ve o günden beri değişmedi.
    fresh: bool,
    /// Yanıt yoldayken dünya değişti: gelen resim daha geldiği anda eski.
    late: bool,
    used: u64,
}

struct Frost {
    picture: Picture,
    room: Room,
    of: (usize, Tile, Tile, u64),
}

#[derive(Default)]
pub struct Tiles {
    /// Haritanın çevresi deniz (Rust).
    pub sea: bool,
    /// Tohum katmanı: yakın karosu yoktur.
    distant: bool,
    slots: HashMap<Key, Slot>,
    frost: Option<Frost>,
    clock: u64,
    /// Yeni karo geldikçe artar.
    version: u64,
    /// Ekran kartından silinecek resimler.
    trash: Vec<Picture>,
}

/// Karonun kenarı, blok.
fn side(zoom: u8) -> f32 {
    if zoom == CLOSE {
        SIDE / 4.0
    } else {
        SIDE * (1u32 << zoom) as f32
    }
}

pub fn room(tile: Tile) -> Room {
    let side = side(tile.zoom);
    let (x, z) = (tile.x as f32 * side, tile.z as f32 * side);
    [x, z, x + side, z + side]
}

/// Bir ekran pikseline yaklaşık bir karo pikseli düşen zoom.
pub fn zoom_for(scale: f32, most: u8) -> u8 {
    ((4.0 / scale.max(0.001)).log2() + 0.3).clamp(0.0, most as f32) as u8
}

fn corners(view: &View, area: Spot, zoom: u8) -> (Tile, Tile) {
    let side = side(zoom);
    let at = |px| {
        let (x, z) = view.spot(px, area);
        Tile {
            zoom,
            x: (x / side).floor() as i32,
            z: (z / side).floor() as i32,
        }
    };
    (at((0.0, 0.0)), at(area))
}

impl Tiles {
    pub fn distant() -> Self {
        Self {
            distant: true,
            ..Self::default()
        }
    }

    /// Görünen ama elde olmayan karolar, ortadan dışa. İstenmiş sayılırlar.
    pub fn want(&mut self, dim: usize, view: &View, area: Spot, most: u8) -> Vec<Tile> {
        self.clock += 1;
        let zoom = zoom_for(view.scale, most);
        let (a, b) = corners(view, area, zoom);
        let middle = ((a.x + b.x) as f32 / 2.0, (a.z + b.z) as f32 / 2.0);
        let mut wanted = Vec::new();
        for z in a.z..=b.z {
            for x in a.x..=b.x {
                let tile = Tile { zoom, x, z };
                if self.request(dim, tile) {
                    wanted.push(tile);
                }
            }
        }
        wanted.sort_by_key(|t| {
            ((t.x as f32 - middle.0).abs() + (t.z as f32 - middle.1).abs()) as i32
        });
        if view.scale >= NEAR && !self.distant {
            let (a, b) = corners(view, area, CLOSE);
            for z in a.z..=b.z {
                for x in a.x..=b.x {
                    let tile = Tile { zoom: CLOSE, x, z };
                    if self.request(dim, tile) {
                        wanted.push(tile);
                    }
                }
            }
        }
        self.trim();
        wanted
    }

    pub fn request(&mut self, dim: usize, tile: Tile) -> bool {
        let slot = self.slots.entry((dim, tile)).or_default();
        slot.used = self.clock;
        let ask = !slot.asked && !slot.fresh;
        slot.asked |= ask;
        ask
    }

    pub fn arrive(&mut self, dim: usize, tile: Tile, got: Result<Option<Drawn>, ()>) {
        let slot = self.slots.entry((dim, tile)).or_default();
        slot.asked = false;
        let late = std::mem::take(&mut slot.late);
        // Alınamadıysa eldeki durur, bir sonraki turda yeniden istenir.
        let Ok(drawn) = got else { return };
        slot.fresh = !late;
        if let Some(old) = std::mem::replace(&mut slot.drawn, drawn) {
            self.trash.push(old.picture);
        }
        self.version += 1;
    }

    pub fn stale(&mut self, dim: usize, tile: Tile) {
        let mut old = |tile| {
            if let Some(slot) = self.slots.get_mut(&(dim, tile)) {
                slot.fresh = false;
                slot.late = slot.asked;
            }
        };
        old(tile);
        // İçindeki yakın karolar için ayrı haber gelmez.
        if tile.zoom == 0 {
            for i in 0..16 {
                old(Tile {
                    zoom: CLOSE,
                    x: tile.x * 4 + i % 4,
                    z: tile.z * 4 + i / 4,
                });
            }
        }
    }

    /// Bağlantı koptu: yoldaki istekler gelmeyecek, eldekiler de eskimiş olabilir.
    pub fn forget_asks(&mut self) {
        for slot in self.slots.values_mut() {
            slot.asked = false;
            slot.fresh = false;
            slot.late = false;
        }
    }

    pub fn clear(&mut self) {
        self.trash.extend(
            self.slots
                .drain()
                .filter_map(|(_, s)| s.drawn)
                .map(|d| d.picture),
        );
        self.trash.extend(self.frost.take().map(|f| f.picture));
        self.version += 1;
    }

    /// Başka yerden gelen, artık kullanılmayan resimler.
    pub fn discard(&mut self, pictures: impl IntoIterator<Item = Picture>) {
        self.trash.extend(pictures);
    }

    pub fn take_trash(&mut self) -> Vec<Picture> {
        std::mem::take(&mut self.trash)
    }

    fn trim(&mut self) {
        while self.slots.len() > KEEP {
            let oldest = self
                .slots
                .iter()
                .filter(|(_, s)| !s.asked && s.used < self.clock);
            let Some(key) = oldest.min_by_key(|(_, s)| s.used).map(|(k, _)| *k) else {
                return;
            };
            self.trash.extend(
                self.slots
                    .remove(&key)
                    .and_then(|s| s.drawn)
                    .map(|d| d.picture),
            );
        }
    }

    pub fn get(&self, dim: usize, tile: Tile) -> Option<Picture> {
        Some(
            self.slots
                .get(&(dim, tile))?
                .drawn
                .as_ref()?
                .picture
                .clone(),
        )
    }

    /// Altta kalandan üsttekine. Beklenen karonun yerini öteki zoom'lar doldurur.
    pub fn layers(&self, dim: usize, view: &View, area: Spot, most: u8) -> Vec<(Picture, Room)> {
        let zoom = zoom_for(view.scale, most);
        let mut seen: Vec<_> = self
            .slots
            .iter()
            .filter(|((d, tile), _)| {
                let (a, b) = corners(view, area, tile.zoom);
                *d == dim && (a.x..=b.x).contains(&tile.x) && (a.z..=b.z).contains(&tile.z)
            })
            .filter_map(|((_, tile), slot)| Some((*tile, slot.drawn.as_ref()?.picture.clone())))
            .collect();
        // Uzaktan bakınca yakın karolar küçülüp karıncalanır; o zaman çizilmezler.
        seen.retain(|(t, _)| t.zoom != CLOSE || view.scale >= NEAR * 0.7);
        seen.sort_by_key(|(t, _)| {
            let near = t.zoom == CLOSE;
            (near, t.zoom == zoom, std::cmp::Reverse(t.zoom), t.x, t.z)
        });
        seen.into_iter()
            .map(|(tile, picture)| (picture, room(tile)))
            .collect()
    }

    /// Görünen yerin ve bir karo çevresinin bulanık kopyasını günceller.
    pub fn freeze(&mut self, dim: usize, view: &View, area: Spot, most: u8, under: &Self) {
        let zoom = zoom_for(view.scale, most);
        let (mut a, mut b) = corners(view, area, zoom);
        a = Tile {
            x: a.x - 1,
            z: a.z - 1,
            ..a
        };
        b = Tile {
            x: b.x + 1,
            z: b.z + 1,
            ..b
        };
        let of = (dim, a, b, self.version + under.version);
        if self.frost.as_ref().is_some_and(|f| f.of == of) {
            return;
        }
        let void = if self.sea { SEA } else { VOID[dim] };
        let [r, g, bl] = [16, 8, 0].map(|s| (void >> s) as u8);
        let (w, h) = ((b.x - a.x + 1) as u32, (b.z - a.z + 1) as u32);
        let mut whole = RgbaImage::from_pixel(w * SMALL, h * SMALL, image::Rgba([r, g, bl, 255]));
        for z in a.z..=b.z {
            for x in a.x..=b.x {
                let key = (dim, Tile { zoom, x, z });
                let drawn = |tiles: &Self| {
                    tiles
                        .slots
                        .get(&key)?
                        .drawn
                        .as_ref()
                        .map(|d| d.small.clone())
                };
                for small in [under, &*self].into_iter().filter_map(drawn) {
                    let to = ((x - a.x) as u32 * SMALL, (z - a.z) as u32 * SMALL);
                    imageops::overlay(&mut whole, &small, to.0.into(), to.1.into());
                }
            }
        }
        // Bulanıklık ekranda hep aynı genişlikte dursun.
        let dot = SIDE * (1u32 << zoom) as f32 / SMALL as f32 * view.scale;
        let picture = picture(imageops::blur(&whole, (34.0 / dot).clamp(0.6, 5.0)));
        let (first, last) = (room(a), room(b));
        let room = [first[0], first[1], last[2], last[3]];
        self.trash.extend(
            self.frost
                .replace(Frost { picture, room, of })
                .map(|f| f.picture),
        );
    }

    pub fn frost(&self, dim: usize) -> Option<(Picture, Room)> {
        let frost = self.frost.as_ref().filter(|f| f.of.0 == dim)?;
        Some((frost.picture.clone(), frost.room))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::link::drawn;

    const AREA: Spot = (1440.0, 900.0);

    fn view(center: Spot, scale: f32) -> View {
        View {
            center,
            scale,
            room: [-512.0, -512.0, 512.0, 512.0],
            loose: true,
            near: 40.0,
        }
    }

    #[test]
    fn zoom_follows_the_scale() {
        assert_eq!(zoom_for(9.6, 8), 0);
        assert_eq!(zoom_for(4.0, 8), 0);
        assert_eq!(zoom_for(1.0, 8), 2);
        assert_eq!(zoom_for(0.0001, 8), 8);
    }

    #[test]
    fn tiles_are_asked_once_until_they_change() {
        let (mut tiles, view) = (Tiles::default(), view((0.0, 0.0), 6.0));
        let first = tiles.want(0, &view, AREA, 8);
        // Eksi koordinatlar da var; ortadaki önce gelir.
        assert!(first.iter().any(|t| t.x < 0) && first.iter().any(|t| t.x == 0));
        assert!(tiles.want(0, &view, AREA, 8).is_empty());
        for tile in &first {
            let image = RgbaImage::from_pixel(64, 64, image::Rgba([9, 99, 9, 255]));
            tiles.arrive(0, *tile, Ok(Some(drawn(image, 0))));
        }
        assert!(tiles.want(0, &view, AREA, 8).is_empty());
        assert_eq!(tiles.layers(0, &view, AREA, 8).len(), first.len());
        tiles.stale(0, first[0]);
        assert_eq!(tiles.want(0, &view, AREA, 8), vec![first[0]]);
        // Eskisi, yenisi gelene kadar ekranda kalır.
        assert_eq!(tiles.layers(0, &view, AREA, 8).len(), first.len());
        tiles.arrive(0, first[0], Err(()));
        assert_eq!(tiles.want(0, &view, AREA, 8), vec![first[0]]);
        tiles.arrive(0, first[0], Ok(None));
        assert_eq!(tiles.layers(0, &view, AREA, 8).len(), first.len() - 1);
        assert_eq!(tiles.take_trash().len(), 1);
    }

    #[test]
    fn a_change_during_the_trip_is_not_lost() {
        let (mut tiles, view) = (Tiles::default(), view((0.0, 0.0), 6.0));
        let first = tiles.want(0, &view, AREA, 8)[0];
        tiles.stale(0, first);
        tiles.arrive(0, first, Ok(None));
        assert_eq!(tiles.want(0, &view, AREA, 8), vec![first]);
        tiles.arrive(0, first, Ok(None));
        assert!(tiles.want(0, &view, AREA, 8).is_empty());
    }

    #[test]
    fn close_tiles_come_when_near_and_lie_on_top() {
        let mut tiles = Tiles::default();
        assert!(
            tiles
                .want(0, &view((0.0, 0.0), 6.0), AREA, 8)
                .iter()
                .all(|t| t.zoom != CLOSE)
        );
        let near = view((0.0, 0.0), 20.0);
        let asked = tiles.want(0, &near, AREA, 8);
        assert!(asked.iter().any(|t| t.zoom == CLOSE));
        for tile in asked {
            let image = RgbaImage::from_pixel(64, 64, image::Rgba([9, 99, 9, 255]));
            tiles.arrive(0, tile, Ok(Some(drawn(image, tile.zoom))));
        }
        let (_, last) = tiles.layers(0, &near, AREA, 8).pop().unwrap();
        assert_eq!(last[2] - last[0], 32.0);
        tiles.stale(
            0,
            Tile {
                zoom: 0,
                x: -1,
                z: 0,
            },
        );
        let again = tiles.want(0, &near, AREA, 8);
        assert!(again.contains(&Tile {
            zoom: CLOSE,
            x: -1,
            z: 0
        }));
    }

    #[test]
    fn frost_covers_the_window_and_is_reused() {
        let (mut tiles, view) = (Tiles::default(), view((-300.0, 40.0), 3.0));
        tiles.freeze(1, &view, AREA, 8, &Tiles::default());
        let (picture, room) = tiles.frost(1).unwrap();
        let (a, b) = (view.spot((0.0, 0.0), AREA), view.spot(AREA, AREA));
        assert!(room[0] < a.0 && room[1] < a.1 && room[2] > b.0 && room[3] > b.1);
        tiles.freeze(1, &view, AREA, 8, &Tiles::default());
        assert!(std::sync::Arc::ptr_eq(&picture, &tiles.frost(1).unwrap().0));
        assert!(tiles.frost(0).is_none());
    }

    #[test]
    fn old_tiles_are_let_go() {
        let mut tiles = Tiles::default();
        for step in 0..60 {
            for tile in tiles.want(0, &view((step as f32 * 400.0, 0.0), 6.0), AREA, 8) {
                tiles.arrive(0, tile, Ok(None));
            }
        }
        assert!(tiles.slots.len() <= KEEP);
    }
}
