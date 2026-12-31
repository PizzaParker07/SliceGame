//! Anvil bölge dosyası (`r.X.Z.mca`): 32×32 chunk. Dosyalar yalnızca okumak için açılır.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const SECTOR: u64 = 4096;
/// Sıkıştırılmış ve açılmış chunk için üst sınır. Gerçek chunk'lar 1 MB'ı seyrek geçer.
const MAX_PACKED: u64 = 16 << 20;
const MAX_UNPACKED: u64 = 48 << 20;
/// Dünya sınırı ±30 milyon blok.
const MAX_REGION: i32 = 30_000_000 / 512 + 1;

/// Chunk başına `konum << 32 | zaman damgası`; 0 ise chunk yok. Chunk her kaydedilişinde değişir.
pub type Header = [u64; 1024];

#[derive(Debug)]
pub enum ReadError {
    /// Dosyaya şu an ulaşılamadı; sonra düzelebilir.
    Io,
    /// İçerik bozuk ya da desteklenmiyor.
    Broken,
}

impl From<io::Error> for ReadError {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::UnexpectedEof
            | io::ErrorKind::InvalidData
            | io::ErrorKind::InvalidInput => Self::Broken,
            _ => Self::Io,
        }
    }
}

/// Dosyanın değişip değişmediğini ucuza anlamak için.
pub type Stamp = (Option<SystemTime>, u64);

/// Az önce yazılmış dosyaya aynı saat adımında bir daha yazılırsa damgası değişmez. Böyle dosyanın
/// damgasına güvenilmez, başlığı sonraki yenilemede yeniden okunur.
pub fn settled((time, size): Stamp) -> Stamp {
    const FRESH: Duration = Duration::from_secs(2);
    let old = |at: &SystemTime| at.elapsed().is_ok_and(|age| age > FRESH);
    (time.filter(old), size)
}

pub struct Found {
    pub at: (i32, i32),
    pub path: PathBuf,
    pub stamp: Stamp,
}

/// Klasördeki bölge dosyaları. Klasör yoksa boş liste.
pub fn scan(dir: &Path) -> io::Result<Vec<Found>> {
    let entries = match std::fs::read_dir(dir) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        entries => entries?,
    };
    let mut found = Vec::new();
    for entry in entries {
        let entry = entry?;
        let Some(at) = entry.file_name().to_str().and_then(parse_name) else {
            continue;
        };
        let path = entry.path();
        // Boru ya da aygıt gibi, açınca bekletecek şeyleri ele.
        if let Ok(meta) = std::fs::metadata(&path)
            && meta.is_file()
        {
            let stamp = (meta.modified().ok(), meta.len());
            found.push(Found { at, path, stamp });
        }
    }
    Ok(found)
}

/// Klasördeki bölge dosyalarının en yenisinin zamanı; hiç yoksa `None`.
pub fn newest(dir: &Path) -> Option<SystemTime> {
    let found = scan(dir).ok()?;
    let times = found
        .iter()
        .map(|f| f.stamp.0.unwrap_or(SystemTime::UNIX_EPOCH));
    times.max()
}

/// Klasörde en az bir bölge dosyası var mı?
pub fn any(dir: &Path) -> bool {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    let mut names = entries.map(|entry| entry.file_name());
    names.any(|name| name.to_str().and_then(parse_name).is_some())
}

pub fn file_name((x, z): (i32, i32)) -> String {
    format!("r.{x}.{z}.mca")
}

fn parse_name(name: &str) -> Option<(i32, i32)> {
    let (x, z) = name
        .strip_prefix("r.")?
        .strip_suffix(".mca")?
        .split_once('.')?;
    let at = (x.parse().ok()?, z.parse().ok()?);
    let near = |v: i32| (-MAX_REGION..=MAX_REGION).contains(&v);
    // "r.+1.0.mca" gibi ikinci yazılışlar aynı bölgeyi iki kez saydırmasın.
    (near(at.0) && near(at.1) && file_name(at) == name).then_some(at)
}

pub struct Region {
    file: File,
    path: PathBuf,
    pub header: Box<Header>,
}

impl Region {
    pub fn open(path: &Path) -> io::Result<Self> {
        let mut file = File::open(path)?;
        let mut bytes = Vec::with_capacity(2 * SECTOR as usize);
        (&mut file).take(2 * SECTOR).read_to_end(&mut bytes)?;
        let mut header = Box::new([0; 1024]);
        // Sunucu dosyayı yeni açtıysa başlık eksik olabilir: bölge boş sayılır.
        if bytes.len() == 2 * SECTOR as usize {
            let (words, _) = bytes.as_chunks::<4>();
            for (i, entry) in header.iter_mut().enumerate() {
                let place = u32::from_be_bytes(words[i]);
                if place != 0 {
                    *entry = (place as u64) << 32 | u32::from_be_bytes(words[1024 + i]) as u64;
                }
            }
        }
        Ok(Self {
            file,
            path: path.to_owned(),
            header,
        })
    }

    /// Chunk'ın açılmış NBT'si. `chunk` dünya chunk konumudur ve bu bölgede olmalıdır.
    pub fn chunk(&mut self, chunk: (i32, i32)) -> Result<Option<Vec<u8>>, ReadError> {
        let entry = self.header[index(chunk)];
        if entry == 0 {
            return Ok(None);
        }
        let (offset, sectors) = (entry >> 40, entry >> 32 & 0xff);
        if offset < 2 || sectors == 0 {
            return Err(ReadError::Broken);
        }
        self.file.seek(SeekFrom::Start(offset * SECTOR))?;
        let mut head = [0; 5];
        self.file.read_exact(&mut head)?;
        let length = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as u64;
        let kind = head[4];
        if length == 0 || length + 4 > sectors * SECTOR {
            return Err(ReadError::Broken);
        }
        let packed = if kind & 0x80 != 0 {
            // 1 MB'ı aşan chunk ayrı dosyadadır.
            let name = format!("c.{}.{}.mcc", chunk.0, chunk.1);
            read_limited(File::open(self.path.with_file_name(name))?, MAX_PACKED)?
        } else {
            let packed = read_limited((&mut self.file).take(length - 1), MAX_PACKED)?;
            if packed.len() as u64 != length - 1 {
                return Err(ReadError::Broken);
            }
            packed
        };
        unpack(kind & 0x7f, packed).map(Some)
    }
}

pub fn index((x, z): (i32, i32)) -> usize {
    (z.rem_euclid(32) * 32 + x.rem_euclid(32)) as usize
}

fn read_limited(source: impl Read, limit: u64) -> Result<Vec<u8>, ReadError> {
    let mut bytes = Vec::new();
    source.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(ReadError::Broken);
    }
    Ok(bytes)
}

fn unpack(kind: u8, packed: Vec<u8>) -> Result<Vec<u8>, ReadError> {
    let open = |source: &mut dyn Read| {
        // Bellekten okunuyor: buradaki her hata içerik hatasıdır.
        read_limited(source, MAX_UNPACKED).map_err(|_| ReadError::Broken)
    };
    match kind {
        1 => open(&mut flate2::bufread::GzDecoder::new(&packed[..])),
        2 => open(&mut flate2::bufread::ZlibDecoder::new(&packed[..])),
        3 => Ok(packed),
        4 => lz4_stream(&packed).ok_or(ReadError::Broken),
        _ => Err(ReadError::Broken),
    }
}

/// `region-file-compression=lz4`: lz4-java'nın blok akışı. Sağlama toplamına bakılmaz,
/// bozukluk NBT okunurken yakalanır.
fn lz4_stream(mut rest: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    while !rest.is_empty() {
        let head;
        (head, rest) = rest.split_at_checked(21)?;
        if &head[..8] != b"LZ4Block" {
            return None;
        }
        let word = |at: usize| u32::from_le_bytes(head[at..at + 4].try_into().unwrap()) as usize;
        let (packed, size) = (word(9), word(13));
        if size == 0 {
            break;
        }
        let end = out.len().checked_add(size)?;
        if end as u64 > MAX_UNPACKED {
            return None;
        }
        let block;
        (block, rest) = rest.split_at_checked(packed)?;
        match head[8] & 0xf0 {
            0x10 => out.extend(block),
            0x20 => lz4_block(block, &mut out, end)?,
            _ => return None,
        }
        if out.len() != end {
            return None;
        }
    }
    Some(out)
}

fn lz4_block(mut rest: &[u8], out: &mut Vec<u8>, end: usize) -> Option<()> {
    fn length(rest: &mut &[u8], first: u8) -> Option<usize> {
        let mut total = first as usize;
        if first == 15 {
            loop {
                let more = *rest.split_off_first()?;
                total = total.checked_add(more as usize)?;
                if more != 255 {
                    break;
                }
            }
        }
        Some(total)
    }
    let start = out.len();
    loop {
        let token = *rest.split_off_first()?;
        let count = length(&mut rest, token >> 4)?;
        let literals;
        (literals, rest) = rest.split_at_checked(count)?;
        if out.len() + count > end {
            return None;
        }
        out.extend(literals);
        if rest.is_empty() {
            return Some(());
        }
        let back = u16::from_le_bytes([*rest.split_off_first()?, *rest.split_off_first()?]);
        let count = length(&mut rest, token & 15)?.checked_add(4)?;
        let from = out.len().checked_sub(back as usize)?;
        if back == 0 || from < start || count > end - out.len() {
            return None;
        }
        for i in 0..count {
            out.push(out[from + i]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn region_names() {
        assert_eq!(parse_name("r.-3.12.mca"), Some((-3, 12)));
        for bad in [
            "r.1.mca",
            "r.a.b.mca",
            "r.+1.0.mca",
            "r.1.2.3.mca",
            "r.999999.0.mca",
            "r.0.0.mca.tmp",
        ] {
            assert_eq!(parse_name(bad), None, "{bad}");
        }
    }

    #[test]
    fn chunk_index_wraps_negatives() {
        assert_eq!(index((-1, -1)), 1023);
        assert_eq!(index((33, -32)), 1);
    }

    #[test]
    fn lz4_blocks() {
        // "abc" + 9 baytlık geri kopya + "xyz"
        let block = [0x35, b'a', b'b', b'c', 3, 0, 0x30, b'x', b'y', b'z'];
        let frame = |size: u32, block: &[u8]| {
            let mut bytes = b"LZ4Block\x20".to_vec();
            bytes.extend((block.len() as u32).to_le_bytes());
            bytes.extend(size.to_le_bytes());
            bytes.extend([0; 4]);
            bytes.extend(block);
            bytes
        };
        assert_eq!(lz4_stream(&frame(15, &block)).unwrap(), b"abcabcabcabcxyz");
        assert_eq!(lz4_stream(&frame(14, &block)), None);
        assert_eq!(lz4_stream(&frame(u32::MAX, &block)), None);
        // Başlangıçtan önceye giden kopya.
        assert_eq!(lz4_stream(&frame(8, &[0x10, b'a', 9, 0, 0])), None);
    }

    #[test]
    fn zip_bombs_stop_at_the_limit() {
        use std::io::Write;
        let mut zip = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
        for _ in 0..(MAX_UNPACKED >> 20) + 1 {
            zip.write_all(&vec![0; 1 << 20]).unwrap();
        }
        assert!(unpack(2, zip.finish().unwrap()).is_err());
    }
}
