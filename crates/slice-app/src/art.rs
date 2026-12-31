//! Kodla çizilen küçük resimler: oyuncu yüzleri, eşyalar, buzlu cam ve yıkık ev.
//! Oyunun hiçbir dosyası kullanılmaz.

use std::{collections::HashMap, sync::Arc};

use gpui::{RenderImage, SharedString};
use image::{RgbaImage, imageops};
use slice_proto::icons::{Icons, Rest};

pub type Picture = Arc<RenderImage>;

pub fn picture(mut pixels: RgbaImage) -> Picture {
    // GPUI mavi önce bekliyor.
    for p in pixels.pixels_mut() {
        p.0.swap(0, 2);
    }
    Arc::new(RenderImage::new([image::Frame::new(pixels)]))
}

/// Piksel resmi bulanıklaşmadan büyütür.
pub fn crisp(small: &RgbaImage, times: u32) -> Picture {
    let (w, h) = small.dimensions();
    picture(imageops::resize(
        small,
        w * times,
        h * times,
        imageops::FilterType::Nearest,
    ))
}

fn rgba(hex: u32) -> image::Rgba<u8> {
    image::Rgba([(hex >> 16) as u8, (hex >> 8) as u8, hex as u8, 255])
}

pub fn hash(a: i32, b: i32, seed: i32) -> f32 {
    let mut h = (a as u32)
        .wrapping_mul(0x8DA6_B343)
        .wrapping_add((b as u32).wrapping_mul(0xD816_3841))
        .wrapping_add((seed as u32).wrapping_mul(0x9E37_79B9));
    h = (h ^ (h >> 13)).wrapping_mul(0x5BD1_E995);
    ((h ^ (h >> 15)) & 0xFFFF) as f32 / 65535.0
}

/// Rust oyuncusunun rozeti: adından çıkan, iki yanı eş bir desen.
pub fn badge(i: usize) -> Picture {
    const COLORS: [(u32, u32); 8] = [
        (0xCE422B, 0xFFD9C2),
        (0x2C6FA8, 0xD6ECFF),
        (0x3E8E5A, 0xDCF7DF),
        (0xC9A227, 0xFFF4CC),
        (0x7B4FB5, 0xEBDCFF),
        (0x2C8FB0, 0xD3F5FF),
        (0xB5542B, 0xFFE3D1),
        (0x5B6B8C, 0xE4EAF7),
    ];
    let (ground, mark) = COLORS[i % 8];
    let grid = RgbaImage::from_fn(9, 9, |x, y| {
        let edge = !(1..8).contains(&x) || !(1..8).contains(&y);
        let on = !edge && hash(x.min(8 - x) as i32, y as i32, i as i32) > 0.52;
        rgba(if on { mark } else { ground })
    });
    crisp(&grid, 14)
}

/// Yüzünü bilmediğimiz oyuncunun simgesi.
pub fn face(i: usize) -> Picture {
    crisp(&features(i).0, 14)
}

/// Aynı oyuncunun 3B'deki görünümü: yüzü simgesindekidir, saçı ve teni ona uyar.
pub fn figure(i: usize) -> RgbaImage {
    let (face, [skin, hair], long, band) = features(i);
    let paint = |hex: u32| {
        let [r, g, b, _] = rgba(hex).0;
        [r, g, b]
    };
    let mut body = slice_3d::outfit(i, paint(skin), paint(hair));
    imageops::replace(&mut body, &face, 8, 8);
    // Başın iki yanı ve arkası: uzun saç aşağı iner, bant çepeçevre dolanır.
    for (x, y) in (8..16).flat_map(|y| (0..32).map(move |x| (x, y))) {
        let color = match (x, y) {
            (8..16, _) => continue,
            (_, 10) if band => 0xE23B3B,
            (0..8 | 16..24, _) if long && y < 15 => hair,
            _ => continue,
        };
        body.put_pixel(x, y, rgba(color));
    }
    body
}

/// 8×8 yüz; ten ve saç rengi, uzun saçlı mı, bantlı mı.
fn features(i: usize) -> (RgbaImage, [u32; 2], bool, bool) {
    const SKIN: [u32; 5] = [0xF0C39A, 0xD9A077, 0xB9784F, 0x8A5636, 0xF7D5B5];
    const HAIR: [u32; 8] = [
        0x3B2414, 0x1D1A1A, 0xA8642A, 0xD8B04A, 0xB8341F, 0x5F3F8F, 0x2A5F8F, 0xE6E0D6,
    ];
    const EYES: [u32; 4] = [0x2F6FD0, 0x3F8F3A, 0x5B3A1E, 0x7A3FC0];
    let skin = SKIN[(i * 3 + 1) % 5];
    let hair = HAIR[if i == 3 { 4 } else { (i * 5 + 2) % 8 }];
    let (long, beard, band) = (i.is_multiple_of(3) || i == 5, i % 4 == 1, i % 5 == 4);
    let face = RgbaImage::from_fn(8, 8, |x, y| {
        let edge = x == 0 || x == 7;
        let mut c = skin;
        if y < 2 || (y == 2 && (edge || hash(x as i32, i as i32, 3) > 0.55)) || (long && edge) {
            c = hair;
        }
        match (x, y) {
            (1 | 6, 4) => c = 0xFFFFFF,
            (2 | 5, 4) => c = EYES[i % 4],
            (3 | 4, 6) => c = if beard { hair } else { 0xA8493C },
            (2..=5, 6) | (_, 7) if beard => c = hair,
            (_, 2) if band => c = 0xE23B3B,
            _ => {}
        }
        let shade = 0.93 + hash(x as i32, y as i32, i as i32) * 0.09;
        image::Rgba(rgba(c).0.map(|v| (v as f32 * shade) as u8))
    });
    let mut face = face;
    face.pixels_mut().for_each(|p| p.0[3] = 255);
    (face, [skin, hair], long, band)
}

fn sprite(rows: &[&str], colors: &[(char, u32)]) -> Picture {
    let width = rows.iter().map(|r| r.len()).max().unwrap_or(1) as u32;
    let mut out = RgbaImage::new(width, rows.len() as u32);
    for (y, row) in rows.iter().enumerate() {
        for (x, key) in row.chars().enumerate() {
            if let Some((_, hex)) = colors.iter().find(|(c, _)| *c == key) {
                out.put_pixel(x as u32, y as u32, rgba(*hex));
            }
        }
    }
    crisp(&out, 9)
}

/// Üç yüzü görünen küp.
fn block(top: u32, left: u32, right: u32) -> Picture {
    let side = 88.0f32;
    picture(RgbaImage::from_fn(88, 88, |x, y| {
        let (u, v) = (x as f32 / side * 2.0 - 1.0, y as f32 / side * 2.0 - 1.0);
        let a = u.abs();
        if a > 0.92 {
            return image::Rgba([0; 4]);
        }
        let speck = 0.93 + hash(x as i32 / 8, y as i32 / 8, 5) * 0.12;
        let slope = a / 0.92 * 0.46;
        let face = if v > -0.92 + slope && v < -slope {
            top
        } else if v >= -slope && v < 0.92 - slope {
            if u < 0.0 { left } else { right }
        } else {
            return image::Rgba([0; 4]);
        };
        let mut c = rgba(face);
        c.0[..3]
            .iter_mut()
            .for_each(|p| *p = (*p as f32 * speck).min(255.0) as u8);
        c
    }))
}

/// Çantada görünen eşyalar.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(usize)]
pub enum Thing {
    Sword,
    Pickaxe,
    Bow,
    Bread,
    Apple,
    Diamond,
    Torch,
    Pearl,
    Stone,
    Planks,
    Log,
    Grass,
    Sand,
    Glass,
    Obsidian,
    Tnt,
}

/// Bir eşyanın simgesi.
#[derive(Clone)]
pub enum Icon {
    Ready(Picture),
    /// Yolda. Yeri boş çizilir, adı yazılmaz.
    Waiting,
    /// Bu eşyanın simgesi yok; adı yazılmalı.
    Missing,
}

#[derive(Default)]
enum Pack {
    /// Sunucu seçilmedi ya da simgesi yok.
    #[default]
    None,
    Asked,
    Here(Icons),
}

/// Seçili sunucunun simgeleri: önce tek paket, pakette olmayanlar tek tek.
#[derive(Default)]
pub struct Shelf {
    pack: Pack,
    /// Paketin gelmesi uzadı (ilk indirme); görünenler tek tek istenir.
    late: bool,
    /// Görülenlerin çizime hazır hâli; ilk görüldüğünde yapılır.
    made: std::cell::RefCell<HashMap<SharedString, Picture>>,
    /// Tek tek istenenler. `None`: yanıtı gelmedi.
    single: HashMap<SharedString, Option<Option<Picture>>>,
}

impl Shelf {
    /// Yeni sunucu. `known`: sunucu var mı? Örnek ekranın simgesi yoktur.
    /// Dönen resimler artık çizilmeyecek; ekran kartından da silinmeli.
    #[must_use]
    pub fn wait(&mut self, known: bool) -> Vec<Picture> {
        let new = Self {
            pack: if known { Pack::Asked } else { Pack::None },
            ..Self::default()
        };
        let old = std::mem::replace(self, new);
        let single = old.single.into_values().flatten().flatten();
        single.chain(old.made.into_inner().into_values()).collect()
    }

    /// `None`: bu sunucunun simgesi yok.
    #[must_use]
    pub fn arrived(&mut self, icons: Option<Icons>) -> Vec<Picture> {
        self.pack = icons.map_or(Pack::None, Pack::Here);
        self.late = false;
        // Paket hepsinden iyidir; eksikse yalnız bulunamayanlar yeniden sorulur.
        self.single.retain(|_, got| !matches!(got, Some(None)));
        std::mem::take(self.made.get_mut()).into_values().collect()
    }

    pub fn delayed(&mut self) {
        self.late = true;
    }

    pub fn got(&mut self, name: SharedString, picture: Option<Picture>) {
        self.single.insert(name, Some(picture));
    }

    /// Paket yeniden istenmeli mi?
    pub fn is_coming(&self) -> bool {
        match &self.pack {
            Pack::None => false,
            Pack::Asked => true,
            Pack::Here(icons) => icons.rest == Rest::Coming,
        }
    }

    /// Tek tek istenmesi gerekenler; istenmiş sayılırlar.
    pub fn unasked(&mut self, mut names: Vec<SharedString>) -> Vec<SharedString> {
        let alone = match &self.pack {
            Pack::None => false,
            Pack::Asked => self.late,
            Pack::Here(icons) => icons.rest != Rest::None,
        };
        names.retain(|name| {
            let packed = matches!(&self.pack, Pack::Here(icons) if icons.get(name).is_some());
            alone && !name.is_empty() && !packed && !self.single.contains_key(name)
        });
        names.sort();
        names.dedup();
        let asked = names.iter().map(|name| (name.clone(), None));
        self.single.extend(asked);
        names
    }

    pub fn icon(&self, name: &SharedString) -> Icon {
        if let Pack::Here(icons) = &self.pack
            && let Some((width, height, rgba)) = icons.get(name)
        {
            if let Some(made) = self.made.borrow().get(name) {
                return Icon::Ready(made.clone());
            }
            let Some(image) = RgbaImage::from_raw(width, height, rgba.to_vec()) else {
                return Icon::Missing;
            };
            // Küçük dokular büyürken keskin kalsın.
            let made = crisp(&image, (64 / width.max(height).max(1)).max(1));
            self.made.borrow_mut().insert(name.clone(), made.clone());
            return Icon::Ready(made);
        }
        match (self.single.get(name), &self.pack) {
            (Some(Some(Some(picture))), _) => Icon::Ready(picture.clone()),
            (Some(Some(None)), _) | (_, Pack::None) => Icon::Missing,
            (_, Pack::Here(icons)) if icons.rest == Rest::None => Icon::Missing,
            _ => Icon::Waiting,
        }
    }
}

pub struct Art {
    /// Gerçek eşya simgeleri; [`Art::icon`] ile okunur.
    pub icons: Shelf,
    pub faces: Vec<Picture>,
    pub things: Vec<Picture>,
    pub heart: [Picture; 2],
    pub food: [Picture; 2],
    pub ruin: Picture,
}

impl Art {
    /// `Stack::key` ile sorulur.
    pub fn icon(&self, key: &SharedString) -> Icon {
        self.icons.icon(key)
    }

    pub fn new(faces: usize) -> Self {
        const HEART: [&str; 7] = [
            ".11.11.", "1221221", "1322221", "1222221", ".12221.", "..121..", "...1...",
        ];
        const LEG: [&str; 7] = [
            "...111.", "..12221", ".122321", ".122221", ".12221.", "4.111..", "44.....",
        ];
        let teal = [
            ('1', 0x25A89F),
            ('2', 0xA4F7F0),
            ('3', 0x17615D),
            ('4', 0x6B4A26),
        ];
        let faint = [
            ('1', 0x1A1F18),
            ('2', 0x4A5147),
            ('3', 0x4A5147),
            ('4', 0x1A1F18),
        ];
        let things = vec![
            sprite(
                &[
                    "........11",
                    ".......121",
                    "......121.",
                    ".....121..",
                    "3...121...",
                    "33.121....",
                    ".3321.....",
                    "..33......",
                    ".4.33.....",
                    "4...3.....",
                ],
                &teal,
            ),
            sprite(
                &[
                    "..11111...",
                    ".1222221..",
                    "1.....421.",
                    ".....4.121",
                    "....4...21",
                    "...4....21",
                    "..4.....21",
                    ".4......1.",
                    "4.........",
                ],
                &teal,
            ),
            sprite(
                &[
                    "...4444...",
                    "..4...14..",
                    ".4.....14.",
                    ".......1.4",
                    "......1..4",
                    ".....1...4",
                    "....1....4",
                    ".1.1...4..",
                    "..1..44...",
                    "4444......",
                ],
                &[('1', 0xE8E8E8), ('4', 0x8A6234)],
            ),
            sprite(
                &[
                    "......111.",
                    "....112221",
                    "..11222321",
                    ".122232221",
                    "122322221.",
                    "12222221..",
                    ".111111...",
                ],
                &[('1', 0x7A4A18), ('2', 0xD1953F), ('3', 0xEDC27A)],
            ),
            sprite(
                &[
                    "....44....",
                    "...45.....",
                    ".111.111..",
                    "1232122211",
                    "1322222221",
                    "1222222221",
                    "1222222221",
                    ".12222221.",
                    "..111111..",
                ],
                &[
                    ('1', 0x8F1717),
                    ('2', 0xE02C2C),
                    ('3', 0xFF9A8A),
                    ('4', 0x6B4A26),
                    ('5', 0x4F9C34),
                ],
            ),
            sprite(
                &[
                    "..111111..",
                    ".12233221.",
                    "1223322221",
                    "1233222221",
                    ".12222221.",
                    "..122221..",
                    "...1221...",
                    "....11....",
                ],
                &[('1', 0x1E9FA6), ('2', 0x54E0DC), ('3', 0xD8FFFB)],
            ),
            sprite(
                &[
                    "..33..", ".3223.", ".3223.", "..33..", "..44..", "..45..", "..44..", "..45..",
                ],
                &[
                    ('2', 0xFFF3A8),
                    ('3', 0xFFB12E),
                    ('4', 0x8A6234),
                    ('5', 0x6B4A26),
                ],
            ),
            sprite(
                &[
                    "..1111..", ".123321.", "12332221", "13322221", "12222221", "12222121",
                    ".122221.", "..1111..",
                ],
                &[('1', 0x0C4A44), ('2', 0x1F8F80), ('3', 0x8FE8D4)],
            ),
            block(0xA3A3A3, 0x7D7D7D, 0x5F5F5F),
            block(0xC99B5A, 0xA57A42, 0x805B2E),
            block(0xB08A55, 0x5D4527, 0x463318),
            block(0x7CBA45, 0x7A5534, 0x5F4027),
            block(0xEADFAA, 0xCDBF86, 0xAA9C68),
            block(0xD8F0F5, 0xA9D3DE, 0x8BBCCB),
            block(0x3A2C55, 0x1F1633, 0x140D24),
            block(0xF0DDC8, 0xD8392B, 0xA82318),
        ];
        Self {
            icons: Shelf::default(),
            faces: (0..faces).map(face).collect(),
            things,
            heart: [
                sprite(&HEART, &[('1', 0x5A0F0F), ('2', 0xF0302A), ('3', 0xFFB0A4)]),
                sprite(&HEART, &faint),
            ],
            food: [
                sprite(
                    &LEG,
                    &[
                        ('1', 0x5C3312),
                        ('2', 0xB9692A),
                        ('3', 0xE8A35E),
                        ('4', 0xEFE3CC),
                    ],
                ),
                sprite(&LEG, &faint),
            ],
            ruin: ruin(),
        }
    }

    pub fn thing(&self, thing: Thing) -> &Picture {
        &self.things[thing as usize]
    }
}

/// Yıkılan evin yerinde kalan çukur; blok başına 6 piksel, kenarları saydam.
fn ruin() -> Picture {
    let small = RgbaImage::from_fn(RUIN.0 * 6, RUIN.1 * 6, |px, py| {
        let (i, j) = (
            px as i32 / 6 - RUIN.0 as i32 / 2,
            py as i32 / 6 - RUIN.1 as i32 / 2,
        );
        let d = (i as f32 / 10.0).hypot(j as f32 / 7.0) + hash(i, j, 1) * 0.42;
        if d > 1.05 {
            return image::Rgba([0; 4]);
        }
        let (lx, ly) = (px % 6, py % 6);
        if hash(i, j, 5) > 0.93 && d < 0.9 && (1..5).contains(&lx) && (1..5).contains(&ly) {
            let core = (2..4).contains(&lx) && (2..4).contains(&ly);
            return rgba(if core { 0xFFE07A } else { 0xFF8A2A });
        }
        let mix = match d {
            d if d < 0.42 => [0x3D3A38, 0x4A4643, 0x2F2C2A],
            d if d < 0.8 => [0x6B4A2C, 0x7D5836, 0x59401F],
            _ => [0x8B8B8B, 0x6F4D2D, 0x5F8F36],
        };
        let c = rgba(mix[(hash(px as i32, py as i32, 3) * 2.99) as usize]);
        let dark = if hash(i, j, 7) > 0.5 && ly < 2 {
            0.7
        } else {
            1.0
        };
        image::Rgba([
            (c.0[0] as f32 * dark) as u8,
            (c.0[1] as f32 * dark) as u8,
            (c.0[2] as f32 * dark) as u8,
            255,
        ])
    });
    crisp(&small, 5)
}
/// Çukurun kapladığı alan, blok.
pub const RUIN: (u32, u32) = (26, 20);

/// Haritanın bulanık kopyası. Küçük tutulur, ekrana gerilince kendiliğinden yumuşar.
pub fn frosted(map: &RgbaImage) -> Picture {
    let small = imageops::resize(map, 150, 95, imageops::FilterType::Triangle);
    picture(imageops::blur(&small, 1.6))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_body_wears_the_face_of_the_icon() {
        for i in 0..40 {
            let (body, (face, [skin, hair], ..)) = (figure(i), features(i));
            assert_eq!(body.dimensions(), (64, 64));
            assert_eq!(*imageops::crop_imm(&body, 8, 8, 8, 8).to_image(), *face);
            // Tepesi saç, eli ten renginde (hafif tonla).
            let near = |x: u32, y: u32, hex: u32| {
                let (a, b) = (body.get_pixel(x, y).0, rgba(hex).0);
                (0..3).all(|c| a[c].abs_diff(b[c]) < 16)
            };
            assert!(near(12, 4, hair) && near(45, 30, skin), "{i}");
        }
    }

    #[test]
    fn every_thing_has_a_picture() {
        let art = Art::new(3);
        assert_eq!(art.things.len(), Thing::Tnt as usize + 1);
        assert_eq!(art.faces.len(), 3);
        assert!(art.thing(Thing::Tnt).size(0).width.0 > 0);
    }
}

#[cfg(test)]
mod shelf_tests {
    use slice_proto::icons;

    use super::*;

    #[test]
    fn a_name_is_written_only_when_there_is_no_picture() {
        let name = |text: &str| SharedString::from(text.to_owned());
        let icon = |text: &str| icons::Icon {
            name: text.into(),
            width: 1,
            height: 1,
            rgba: vec![1, 2, 3, 255],
        };
        let pack = |rest| Icons::read(icons::write(&[icon("stone")], rest));
        let (stone, chest) = (name("stone"), name("chest"));
        let all = || vec![name("stone"), name("chest"), name("chest"), name("")];
        let mut shelf = Shelf::default();
        // Örnek ekranın simgesi yok; kimseye sorulmaz.
        assert!(matches!(shelf.icon(&stone), Icon::Missing));
        assert!(shelf.unasked(all()).is_empty() && !shelf.is_coming());

        let _ = shelf.wait(true);
        assert!(matches!(shelf.icon(&stone), Icon::Waiting));
        assert!(shelf.unasked(all()).is_empty(), "paket yolda");
        shelf.delayed();
        assert_eq!(shelf.unasked(all()), [chest.clone(), stone.clone()]);
        assert!(shelf.unasked(all()).is_empty(), "bir kez sorulur");

        let _ = shelf.arrived(pack(Rest::Coming));
        assert!(shelf.is_coming());
        assert!(matches!(shelf.icon(&stone), Icon::Ready(_)));
        assert!(matches!(shelf.icon(&chest), Icon::Waiting));
        shelf.got(chest.clone(), None);
        assert!(matches!(shelf.icon(&chest), Icon::Missing));
        let _ = shelf.arrived(pack(Rest::None));
        assert!(!shelf.is_coming());
        assert!(matches!(shelf.icon(&chest), Icon::Missing));
        assert!(shelf.unasked(all()).is_empty());
        // Rust: paket tamdır ama görülmemiş eşya tek tek sorulur.
        let _ = shelf.wait(true);
        let _ = shelf.arrived(pack(Rest::Ask));
        assert!(!shelf.is_coming());
        assert_eq!(shelf.unasked(all()), std::slice::from_ref(&chest));
        assert!(matches!(shelf.icon(&chest), Icon::Waiting));
        let _ = shelf.arrived(None);
        assert!(matches!(shelf.icon(&stone), Icon::Missing));
    }
}
