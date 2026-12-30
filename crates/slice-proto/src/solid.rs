//! 3B haritanın parçaları: servis örer, arayüz çizer.
//!
//! Parça 2×2 chunk'tır (32×32 blok), zeminden göğe tek dosya. Adresi
//! `/v1/servers/{server}/worlds/{world}/solid/{x}/{z}.bin`, dokusu
//! `/v1/servers/{server}/atlas.png`. Dokular hazır değilken atlas düz renklerden oluşur.

/// Parçanın kenarı, blok.
pub const SIDE: i32 = 32;
/// Konum birimi: bloğun on altıda biri.
pub const UNIT: i16 = 16;
/// Bir parçada en çok köşe; bozuk dosya belleği doldurmasın.
const MOST: usize = 4_000_000;
const MAGIC: [u8; 4] = *b"SLC1";

/// Dört ardışık köşe bir dörtgendir: 0-1-2, 0-2-3. Dışarıdan bakınca saat yönünün tersine.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Vertex {
    /// Parçanın köşesine göre; `y` dünyanın gerçek yüksekliği.
    pub at: [i16; 3],
    /// Atlastaki yer, piksel.
    pub uv: [u16; 2],
    /// Biyom rengi; dokuyla çarpılır.
    pub tint: [u8; 3],
    /// Alt 3 bit yön (0 -x, 1 +x, 2 -y, 3 +y, 4 -z, 5 +z, 6 çapraz bitki: tek yüz, iki yandan görünür), sonraki 2 bit köşe
    /// gölgesi (3 açık, 0 en koyu).
    pub face: u8,
    /// Gök ışığı üst 4 bit, blok ışığı alt 4 bit.
    pub light: u8,
    /// Yüzün türü; yalnızca alt iki bit okunur.
    ///
    /// - 0: olağan yüz.
    /// - 1: su yüzeyi (akan ve duran).
    /// - 2: ışık yayan yüz (lav, ateş, meşale, fener...).
    /// - 3: üstüne 2B harita karosu serilen zemin. Yalnızca `solid` listesinde. Karo uzak
    ///   parçayla aynı 128 blokluk alandır; yakın parça onun on altıda biridir. `uv` okunmaz,
    ///   karodaki yer köşenin `x` ve `z`'sidir; `tint` karo gelene
    ///   kadar görünür.
    pub spare: u8,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Piece {
    /// Saydam pikselleri atılarak çizilenler de burada.
    pub solid: Vec<Vertex>,
    /// Su, buz, renkli cam: ayrı ve en son çizilir.
    pub clear: Vec<Vertex>,
}

impl Piece {
    pub fn write(&self) -> Vec<u8> {
        let count = self.solid.len() + self.clear.len();
        let mut out = Vec::with_capacity(12 + count * 16);
        out.extend(MAGIC);
        out.extend((self.solid.len() as u32).to_le_bytes());
        out.extend((self.clear.len() as u32).to_le_bytes());
        for v in self.solid.iter().chain(&self.clear) {
            v.at.iter().for_each(|n| out.extend(n.to_le_bytes()));
            v.uv.iter().for_each(|n| out.extend(n.to_le_bytes()));
            out.extend(v.tint);
            out.extend([v.face, v.light, v.spare]);
        }
        out
    }

    /// Bozuk ya da başka sürümden dosyada `None`.
    pub fn read(bytes: &[u8]) -> Option<Self> {
        let word = |at: usize| {
            let four = bytes.get(at..at + 4)?.try_into().ok()?;
            Some(u32::from_le_bytes(four) as usize)
        };
        if bytes.get(..4)? != MAGIC {
            return None;
        }
        let (solid, clear) = (word(4)?, word(8)?);
        let count = solid.checked_add(clear)?;
        let whole = count <= MOST && solid % 4 == 0 && clear % 4 == 0;
        if !whole || bytes.len() != 12 + count * 16 {
            return None;
        }
        let two = |b: &[u8], i: usize| [b[i], b[i + 1]];
        let mut all = bytes[12..].as_chunks::<16>().0.iter().map(|b| Vertex {
            at: [0, 2, 4].map(|i| i16::from_le_bytes(two(b, i))),
            uv: [6, 8].map(|i| u16::from_le_bytes(two(b, i))),
            tint: [b[10], b[11], b[12]],
            face: b[13],
            light: b[14],
            spare: b[15],
        });
        let solid = all.by_ref().take(solid).collect();
        Some(Self {
            solid,
            clear: all.collect(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pieces_survive_the_trip() {
        let v = Vertex {
            at: [-3, 5120, 512],
            uv: [1023, 7],
            tint: [1, 2, 3],
            face: 0b11_101,
            light: 0xF4,
            spare: 0,
        };
        let piece = Piece {
            solid: vec![v; 8],
            clear: vec![v; 4],
        };
        let bytes = piece.write();
        assert_eq!(Piece::read(&bytes), Some(piece));
        assert_eq!(Piece::read(&bytes[..bytes.len() - 1]), None);
        assert_eq!(Piece::read(b"SLC1"), None);
        let mut huge = bytes;
        huge[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(Piece::read(&huge), None);
    }
}
