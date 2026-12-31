//! Bir sunucunun bütün eşya simgeleri tek parçada. Servis hazırlar, arayüz bir kez alır.
//!
//! Sıkıştırılmaz: iki süreç aynı bilgisayardadır, açmak taşımaktan uzun sürer.

use std::collections::HashMap;

const MARK: &[u8; 4] = b"SLS1";

/// En çok 255 piksel kenarlı RGBA resim.
pub struct Icon {
    /// Arayüzün anahtarı: oyununkiler "oak_log", modlarınki "create:cogwheel".
    pub name: String,
    pub width: u8,
    pub height: u8,
    pub rgba: Vec<u8>,
}

/// Pakette olmayan eşya için ne yapılmalı?
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rest {
    /// Birkaç simge daha gelecek; paket biraz sonra yeniden istenir.
    Coming,
    /// Simgesi yoktur.
    None,
    /// Görünen eşya tek tek istenir.
    Ask,
}

pub struct Icons {
    bytes: Vec<u8>,
    index: HashMap<String, (u8, u8, usize)>,
    pub rest: Rest,
}

pub fn write(icons: &[Icon], rest: Rest) -> Vec<u8> {
    let size = icons.iter().map(|i| 4 + i.name.len() + i.rgba.len());
    let mut out = Vec::with_capacity(9 + size.sum::<usize>());
    out.extend(MARK);
    out.push(rest as u8);
    out.extend((icons.len() as u32).to_le_bytes());
    for icon in icons {
        debug_assert_eq!(
            icon.rgba.len(),
            usize::from(icon.width) * usize::from(icon.height) * 4
        );
        out.extend((icon.name.len() as u16).to_le_bytes());
        out.extend([icon.width, icon.height]);
        out.extend(icon.name.as_bytes());
        out.extend(&icon.rgba);
    }
    out
}

impl Icons {
    /// Bozuk ya da yarım paket `None`.
    pub fn read(bytes: Vec<u8>) -> Option<Self> {
        let mut rest = bytes.strip_prefix(MARK)?;
        let mut take = |count: usize| {
            let (head, tail) = rest.split_at_checked(count)?;
            rest = tail;
            Some(head)
        };
        let rest_of = match take(1)?[0] {
            0 => Rest::Coming,
            1 => Rest::None,
            2 => Rest::Ask,
            _ => return None,
        };
        let count = u32::from_le_bytes(take(4)?.try_into().ok()?);
        let mut index = HashMap::new();
        let mut at = 9;
        for _ in 0..count {
            let head = take(4)?;
            let long = usize::from(u16::from_le_bytes([head[0], head[1]]));
            let (width, height) = (head[2], head[3]);
            let name = std::str::from_utf8(take(long)?).ok()?.to_owned();
            let size = usize::from(width) * usize::from(height) * 4;
            take(size)?;
            index.insert(name, (width, height, at + 4 + long));
            at += 4 + long + size;
        }
        Some(Self {
            bytes,
            index,
            rest: rest_of,
        })
    }

    /// Genişlik, yükseklik ve RGBA pikseller.
    pub fn get(&self, name: &str) -> Option<(u32, u32, &[u8])> {
        let (width, height, at) = *self.index.get(name)?;
        let size = usize::from(width) * usize::from(height) * 4;
        let rgba = self.bytes.get(at..at + size)?;
        Some((width.into(), height.into(), rgba))
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.index.keys().map(String::as_str)
    }

    pub fn len(&self) -> usize {
        self.index.len()
    }

    pub fn is_empty(&self) -> bool {
        self.index.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_survive_the_trip() {
        let icon = |name: &str, width, height, fill| Icon {
            name: name.into(),
            width,
            height,
            rgba: vec![fill; usize::from(width) * usize::from(height) * 4],
        };
        let bytes = write(&[icon("stone", 2, 1, 7), icon("a:b", 1, 3, 9)], Rest::None);
        let icons = Icons::read(bytes.clone()).unwrap();
        assert!(icons.rest == Rest::None && icons.len() == 2);
        assert_eq!(icons.get("stone"), Some((2, 1, &[7; 8][..])));
        assert_eq!(icons.get("a:b"), Some((1, 3, &[9; 12][..])));
        assert_eq!(icons.get("yok"), None);
        for end in 0..bytes.len() {
            assert!(Icons::read(bytes[..end].to_vec()).is_none(), "{end}");
        }
        assert!(
            Icons::read(write(&[], Rest::Ask)).is_some_and(|i| i.is_empty() && i.rest == Rest::Ask)
        );
    }
}
