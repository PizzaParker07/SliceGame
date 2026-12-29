//! Yalnızca ileri giden, kopyasız NBT okuyucu.
//!
//! Dosya güvenilmezdir: her uzunluk kalan bayta göre denetlenir, dosyadaki bir sayıya bakılarak
//! bellek ayrılmaz ve iç içelik sınırlıdır.

#[derive(Debug, PartialEq, Eq)]
pub struct Broken;
pub type Result<T> = std::result::Result<T, Broken>;

pub const END: u8 = 0;
pub const BYTE: u8 = 1;
pub const SHORT: u8 = 2;
pub const INT: u8 = 3;
pub const LONG: u8 = 4;
pub const FLOAT: u8 = 5;
pub const DOUBLE: u8 = 6;
pub const BYTES: u8 = 7;
pub const STRING: u8 = 8;
pub const LIST: u8 = 9;
pub const COMPOUND: u8 = 10;
pub const INTS: u8 = 11;
pub const LONGS: u8 = 12;

/// Oyunun kendi sınırı.
const MAX_DEPTH: u32 = 512;

pub struct Reader<'a> {
    rest: &'a [u8],
}

impl<'a> Reader<'a> {
    /// Kök bileşiğin içinde başlar.
    pub fn root(bytes: &'a [u8]) -> Result<Self> {
        let mut reader = Self { rest: bytes };
        if reader.byte()? != COMPOUND {
            return Err(Broken);
        }
        reader.string()?;
        Ok(reader)
    }

    /// Daha önce `rest` ile işaretlenmiş yerden okur.
    pub fn at(bytes: &'a [u8]) -> Self {
        Self { rest: bytes }
    }

    /// Henüz okunmamış baytlar.
    pub fn rest(&self) -> &'a [u8] {
        self.rest
    }

    pub fn bytes(&mut self) -> Result<&'a [u8]> {
        let length = self.length()?;
        self.take(length)
    }

    fn take(&mut self, count: usize) -> Result<&'a [u8]> {
        let (head, rest) = self.rest.split_at_checked(count).ok_or(Broken)?;
        self.rest = rest;
        Ok(head)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        self.take(N)?.try_into().map_err(|_| Broken)
    }

    fn byte(&mut self) -> Result<u8> {
        Ok(self.array::<1>()?[0])
    }

    fn length(&mut self) -> Result<usize> {
        usize::try_from(i32::from_be_bytes(self.array()?)).map_err(|_| Broken)
    }

    /// UTF-8 olmayan ad hiçbir blokla eşleşmeyeceği için boş sayılır.
    pub fn string(&mut self) -> Result<&'a str> {
        let length = u16::from_be_bytes(self.array()?) as usize;
        Ok(std::str::from_utf8(self.take(length)?).unwrap_or(""))
    }

    pub fn integer(&mut self, tag: u8) -> Result<i64> {
        Ok(match tag {
            BYTE => self.array::<1>()?[0] as i8 as i64,
            SHORT => i16::from_be_bytes(self.array()?) as i64,
            INT => i32::from_be_bytes(self.array()?) as i64,
            LONG => i64::from_be_bytes(self.array()?),
            _ => return Err(Broken),
        })
    }

    /// Uzun dizisinin ham (büyük uçlu) baytları.
    pub fn longs(&mut self) -> Result<&'a [[u8; 8]]> {
        let length = self.length()?;
        let bytes = self.take(length.checked_mul(8).ok_or(Broken)?)?;
        Ok(bytes.as_chunks::<8>().0)
    }

    /// Sayı dizisinin ham (büyük uçlu) baytları.
    pub fn ints(&mut self) -> Result<&'a [[u8; 4]]> {
        let length = self.length()?;
        let bytes = self.take(length.checked_mul(4).ok_or(Broken)?)?;
        Ok(bytes.as_chunks::<4>().0)
    }

    /// Her alan için `each(okuyucu, tür, ad)`; `each` alanı okumak ya da `skip` etmek zorundadır.
    pub fn compound(
        &mut self,
        mut each: impl FnMut(&mut Self, u8, &'a str) -> Result<()>,
    ) -> Result<()> {
        loop {
            let tag = self.byte()?;
            if tag == END {
                return Ok(());
            }
            let name = self.string()?;
            each(self, tag, name)?;
        }
    }

    pub fn list(&mut self, mut each: impl FnMut(&mut Self, u8) -> Result<()>) -> Result<()> {
        let (tag, length) = self.list_head()?;
        for _ in 0..length {
            each(self, tag)?;
        }
        Ok(())
    }

    /// Boş türden dolu liste bozuktur: öğesi bayt tüketmediği için döngü neredeyse sonsuz olurdu.
    fn list_head(&mut self) -> Result<(u8, usize)> {
        let tag = self.byte()?;
        let length = self.length()?;
        if tag == END && length > 0 {
            return Err(Broken);
        }
        Ok((tag, length))
    }

    pub fn skip(&mut self, tag: u8) -> Result<()> {
        self.skip_at(tag, 0)
    }

    fn skip_at(&mut self, tag: u8, depth: u32) -> Result<()> {
        if depth > MAX_DEPTH {
            return Err(Broken);
        }
        let fixed = |tag| match tag {
            BYTE => Some(1),
            SHORT => Some(2),
            INT | FLOAT => Some(4),
            LONG | DOUBLE => Some(8),
            _ => None,
        };
        if let Some(size) = fixed(tag) {
            self.take(size)?;
            return Ok(());
        }
        match tag {
            BYTES | INTS | LONGS => {
                let size = [1, 4, 8][[BYTES, INTS, LONGS].iter().position(|t| *t == tag).unwrap()];
                let length = self.length()?.checked_mul(size).ok_or(Broken)?;
                self.take(length)?;
            }
            STRING => {
                self.string()?;
            }
            LIST => {
                let (tag, length) = self.list_head()?;
                if let Some(size) = fixed(tag) {
                    self.take(length.checked_mul(size).ok_or(Broken)?)?;
                } else {
                    for _ in 0..length {
                        self.skip_at(tag, depth + 1)?;
                    }
                }
            }
            COMPOUND => loop {
                let tag = self.byte()?;
                if tag == END {
                    break;
                }
                self.string()?;
                self.skip_at(tag, depth + 1)?;
            },
            _ => return Err(Broken),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(body: &[u8]) -> Result<()> {
        let mut bytes = vec![COMPOUND, 0, 0];
        bytes.extend(body);
        Reader::root(&bytes)?.compound(|r, tag, _| r.skip(tag))
    }

    #[test]
    fn lying_lengths_are_errors() {
        assert_eq!(read(&[END]), Ok(()));
        // 2 milyar öğelik boş liste, eksi uzunluk, dosyadan uzun dizi, bilinmeyen tür, eksik son.
        assert_eq!(
            read(&[LIST, 0, 0, END, 127, 255, 255, 255, END]),
            Err(Broken)
        );
        assert_eq!(read(&[LONGS, 0, 0, 255, 255, 255, 255, END]), Err(Broken));
        assert_eq!(read(&[LONGS, 0, 0, 127, 255, 255, 255, END]), Err(Broken));
        assert_eq!(read(&[77, 0, 0, END]), Err(Broken));
        assert_eq!(read(&[]), Err(Broken));
    }

    #[test]
    fn deep_nesting_does_not_overflow_the_stack() {
        let mut body = vec![LIST, 0, 0];
        for _ in 0..200_000 {
            body.extend([LIST, 0, 0, 0, 1]);
        }
        assert_eq!(read(&body), Err(Broken));
    }
}
