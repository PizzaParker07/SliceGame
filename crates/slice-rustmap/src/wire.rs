//! Protobuf'un okumak için gereken kadarı.

use crate::lz4::number;

pub enum Value<'a> {
    Number(u64),
    Bytes(&'a [u8]),
    /// Dört baytlık; bu dosyada hep ondalık sayı.
    Float(f32),
    /// Sekiz baytlık; bu dosyada görülmedi, atlanır.
    Eight,
}

/// Alanlar yazıldığı sırayla. Bozulduğu yerde `None` verir ve biter.
pub struct Fields<'a>(pub &'a [u8]);

impl<'a> Iterator for Fields<'a> {
    type Item = Option<(u64, Value<'a>)>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.0.is_empty() {
            return None;
        }
        let field = self.read();
        if field.is_none() {
            self.0 = &[];
        }
        Some(field)
    }
}

impl<'a> Fields<'a> {
    fn read(&mut self) -> Option<(u64, Value<'a>)> {
        let key = number(&mut self.0)?;
        let value = match key & 7 {
            0 => Value::Number(number(&mut self.0)?),
            1 => {
                self.0.split_off(..8)?;
                Value::Eight
            }
            2 => {
                let length = usize::try_from(number(&mut self.0)?).ok()?;
                Value::Bytes(self.0.split_off(..length)?)
            }
            5 => Value::Float(f32::from_le_bytes(self.0.split_off(..4)?.try_into().ok()?)),
            _ => return None,
        };
        Some((key >> 3, value))
    }
}
