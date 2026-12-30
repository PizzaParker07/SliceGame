//! LZ4'ün .NET'teki eski akış biçimi (lz4net `LZ4Stream`).
//!
//! Akış art arda parçadır: bayraklar, açılmış boy, sıkışıksa sıkışmış boy (üçü de protobuf'taki
//! gibi değişken uzunlukta sayı), sonra düz LZ4 bloğu. Parçalar birbirine bakmaz. Resmî "LZ4 Frame"
//! biçimi değildir.

/// Tek parçanın açılmışı. Oyun 1 MB yazar.
const CHUNK: usize = 1 << 26;
const COMPRESSED: u64 = 1;

/// Bozuksa, yarımsa ya da açılmışı `most` baytı aşıyorsa `None`.
pub fn unpack(mut input: &[u8], most: usize) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    while !input.is_empty() {
        let flags = number(&mut input)?;
        let size = usize::try_from(number(&mut input)?).ok()?;
        if size > CHUNK || size > most - out.len() {
            return None;
        }
        if flags & COMPRESSED == 0 {
            out.extend(input.split_off(..size)?);
            continue;
        }
        let packed = usize::try_from(number(&mut input)?).ok()?;
        block(input.split_off(..packed)?, size, &mut out)?;
    }
    Some(out)
}

/// Yedi bitlik gruplar, küçükten büyüğe.
pub fn number(input: &mut &[u8]) -> Option<u64> {
    let mut value = 0;
    for shift in (0..64).step_by(7) {
        let byte = *input.split_off_first()?;
        value |= u64::from(byte & 0x7f) << shift;
        if byte < 0x80 {
            return Some(value);
        }
    }
    None
}

/// Uzunluğun 15'ten sonrası: 255'ten küçük bayta kadar toplanır.
fn length(short: u8, input: &mut &[u8]) -> Option<usize> {
    let mut length = usize::from(short);
    if short == 15 {
        loop {
            let byte = *input.split_off_first()?;
            length = length.checked_add(usize::from(byte))?;
            if byte < 255 {
                break;
            }
        }
    }
    Some(length)
}

/// Tam `size` bayt ekler. Yer önceden ayrılmaz: bozuk dosyanın yazdığı boya güvenilmez.
fn block(mut input: &[u8], size: usize, out: &mut Vec<u8>) -> Option<()> {
    let start = out.len();
    let end = start + size;
    while !input.is_empty() {
        let token = *input.split_off_first()?;
        let plain = length(token >> 4, &mut input)?;
        if plain > end - out.len() {
            return None;
        }
        out.extend(input.split_off(..plain)?);
        // Son dizide kopya yoktur.
        if input.is_empty() {
            break;
        }
        let back = u16::from_le_bytes(input.split_off(..2)?.try_into().ok()?) as usize;
        let mut copy = length(token & 15, &mut input)?.checked_add(4)?;
        if back == 0 || back > out.len() - start || copy > end - out.len() {
            return None;
        }
        // Kopya kendi yazdığını da okuyabilir: her turda en çok `back` bayt.
        while copy > 0 {
            let from = out.len() - back;
            let step = copy.min(back);
            out.extend_from_within(from..from + step);
            copy -= step;
        }
    }
    (out.len() == end).then_some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_and_packed_chunks_follow_each_other() {
        // Düz "ab", sonra "xyz" ve 3 geriden 9 baytlık kopya, sonra "son".
        let stream = [
            &[0, 2, b'a', b'b'][..],
            &[1, 15, 10, 0x35, b'x', b'y', b'z', 3, 0, 0x30],
            b"son",
        ];
        let stream = stream.concat();
        assert_eq!(unpack(&stream, 100).unwrap(), b"abxyzxyzxyzxyzson");
        assert_eq!(unpack(&stream, 16), None);
        for cut in [1, 3, 5, 9, stream.len() - 1] {
            assert_eq!(unpack(&stream[..cut], 100), None, "{cut}");
        }
    }

    #[test]
    fn lies_do_not_take_memory() {
        // 64 MB diyen iki baytlık parça ve sonsuz sayı.
        assert_eq!(unpack(&[1, 0x80, 0x80, 0x80, 0x20, 1, 0], usize::MAX), None);
        assert_eq!(unpack(&[0xff; 40], usize::MAX), None);
        // Başlangıcın gerisine bakan kopya.
        assert_eq!(unpack(&[1, 8, 4, 0x10, b'a', 9, 0], 100), None);
    }
}
