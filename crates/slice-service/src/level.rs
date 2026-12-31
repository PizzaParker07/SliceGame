//! Dünyanın kendi dosyalarından doğuş noktası ve tohum.
//!
//! Dosya biçimi NBT'dir ve gzip'lidir. Dosyaya güvenilmez: boyut ve derinlik sınırlıdır.

use std::{
    collections::BTreeMap,
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

const MOST: u64 = 32 * 1024 * 1024;
const DEEP: u32 = 128;

#[derive(Clone, Debug, PartialEq)]
enum Tag {
    /// Tohum 64 bittir, ondalığa çevrilirse bozulur.
    Int(i64),
    Float,
    Text(String),
    List(Vec<Tag>),
    Map(BTreeMap<String, Tag>),
}

impl Tag {
    fn get(&self, key: &str) -> Option<&Tag> {
        match self {
            Tag::Map(map) => map.get(key),
            _ => None,
        }
    }

    fn int(&self) -> Option<i64> {
        match self {
            Tag::Int(n) => Some(*n),
            _ => None,
        }
    }
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (head, rest) = self.0.split_first_chunk::<N>()?;
        self.0 = rest;
        Some(*head)
    }

    fn text(&mut self) -> Option<String> {
        let size = usize::from(u16::from_be_bytes(self.take()?));
        let (head, rest) = self.0.split_at_checked(size)?;
        self.0 = rest;
        Some(String::from_utf8_lossy(head).into_owned())
    }

    fn count(&mut self) -> Option<usize> {
        usize::try_from(i32::from_be_bytes(self.take()?)).ok()
    }

    fn value(&mut self, kind: u8, deep: u32) -> Option<Tag> {
        if deep > DEEP {
            return None;
        }
        Some(match kind {
            1 => Tag::Int(i8::from_be_bytes(self.take()?).into()),
            2 => Tag::Int(i16::from_be_bytes(self.take()?).into()),
            3 => Tag::Int(i32::from_be_bytes(self.take()?).into()),
            4 => Tag::Int(i64::from_be_bytes(self.take()?)),
            5 => self.take::<4>().map(|_| Tag::Float)?,
            6 => self.take::<8>().map(|_| Tag::Float)?,
            8 => Tag::Text(self.text()?),
            // Sayı dizileri ve listeler; uzunluğa güvenip yer ayrılmaz.
            7 | 9 | 11 | 12 => {
                let kind = match kind {
                    7 => 1,
                    11 => 3,
                    12 => 4,
                    _ => self.take::<1>()?[0],
                };
                let count = self.count()?;
                if kind == 0 {
                    return Some(Tag::List(Vec::new()));
                }
                let mut list = Vec::new();
                for _ in 0..count {
                    list.push(self.value(kind, deep + 1)?);
                }
                Tag::List(list)
            }
            10 => {
                let mut map = BTreeMap::new();
                loop {
                    let kind = self.take::<1>()?[0];
                    if kind == 0 {
                        break Tag::Map(map);
                    }
                    let name = self.text()?;
                    map.insert(name, self.value(kind, deep + 1)?);
                }
            }
            _ => return None,
        })
    }
}

fn read(path: &Path) -> Option<Tag> {
    let file = File::open(path).ok()?;
    let mut bytes = Vec::new();
    let packed = flate2::read::GzDecoder::new(file);
    packed.take(MOST).read_to_end(&mut bytes).ok()?;
    let mut reader = Reader(&bytes);
    let kind = reader.take::<1>()?[0];
    reader.text()?;
    reader.value(kind, 0).filter(|_| kind == 10)
}

/// Dünyanın ana dosyası; varlığı dünyanın kurulduğunu gösterir.
pub fn file(world: &Path) -> PathBuf {
    world.join("level.dat")
}

/// Forge'un dünyaya kaydettiği eşya kimlikleri, 1.7 – 1.20.1. NeoForge'un yenileri ve Fabric
/// kaydetmez: boş.
pub fn forge_items(world: &Path) -> Vec<String> {
    let Some(root) = read(&file(world)) else {
        return Vec::new();
    };
    let own = root.get("fml").or_else(|| root.get("FML"));
    let table = own.and_then(|own| own.get("Registries")).and_then(|all| {
        let table = all
            .get("minecraft:item")
            .or_else(|| all.get("minecraft:items"));
        table?.get("ids")
    });
    // 1.7: bloklar ve eşyalar tek listede, başlarında `\u{1}` ya da `\u{2}`.
    let mixed = own.and_then(|own| own.get("ItemData"));
    let entries = |list: Option<&Tag>| match list {
        Some(Tag::List(list)) => list.clone(),
        _ => Vec::new(),
    };
    let old = table.is_none();
    let mut found: Vec<String> = (entries(table.or(mixed)).iter())
        .filter_map(|entry| match entry.get("K")? {
            Tag::Text(key) if old => key.strip_prefix('\u{2}').map(str::to_owned),
            Tag::Text(key) => Some(key.clone()),
            _ => None,
        })
        .filter(|id| crate::itemlist::valid_id(id))
        .collect();
    found.sort();
    found.dedup();
    found
}

/// Doğuş noktası, blok. Dünya henüz yoksa ya da okunamıyorsa `None`.
pub fn spawn(world: &Path) -> Option<[i32; 2]> {
    let root = read(&file(world))?;
    let data = root.get("Data")?;
    let narrow = |tag: &Tag| i32::try_from(tag.int()?).ok();
    // 1.21.9'dan beri `spawn: {pos: [x, y, z], dimension: ...}`, öncesinde SpawnX ve SpawnZ.
    if let Some(Tag::List(pos)) = data.get("spawn").and_then(|s| s.get("pos"))
        && let [x, _, z] = pos.as_slice()
    {
        return Some([narrow(x)?, narrow(z)?]);
    }
    Some([narrow(data.get("SpawnX")?)?, narrow(data.get("SpawnZ")?)?])
}

/// Dünyanın tohumu.
pub fn seed(world: &Path) -> Option<i64> {
    // 26.x'te ayrı dosyada, öncesinde level.dat'ın içinde.
    let own = read(&world.join("data/minecraft/world_gen_settings.dat"));
    let new = || own.as_ref()?.get("data")?.get("seed")?.int();
    let root = read(&file(world));
    let old = || {
        let data = root.as_ref()?.get("Data")?;
        let settings = data.get("WorldGenSettings").and_then(|s| s.get("seed"));
        // 1.15 ve öncesi.
        settings.or_else(|| data.get("RandomSeed"))?.int()
    };
    new().or_else(old)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::files;
    use std::io::Write;

    /// Tek bileşiklik NBT kurar: `[(ad, tür, baytlar)]`.
    pub fn compound(fields: &[(&str, u8, Vec<u8>)]) -> Vec<u8> {
        let mut out = Vec::new();
        for (name, kind, bytes) in fields {
            out.push(*kind);
            out.extend((name.len() as u16).to_be_bytes());
            out.extend(name.as_bytes());
            out.extend(bytes);
        }
        out.push(0);
        out
    }

    pub fn write(path: &Path, body: &[u8]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let out = File::create(path).unwrap();
        let mut out = flate2::write::GzEncoder::new(out, flate2::Compression::fast());
        out.write_all(&[10, 0, 0]).unwrap();
        out.write_all(body).unwrap();
        out.finish().unwrap();
    }

    #[test]
    fn spawn_and_seed_are_read_from_both_layouts() {
        let name = format!("slice-dunya-{}", files::random_hex(8).unwrap());
        let dir = files::Temporary(std::env::temp_dir().join(name));
        assert_eq!(spawn(&dir.0), None);
        let int = |n: i32| n.to_be_bytes().to_vec();
        let old = compound(&[
            (
                "Uzun",
                9,
                [&[8u8][..], &1i32.to_be_bytes(), &[0, 1, b'x']].concat(),
            ),
            ("Hava", 6, vec![0; 8]),
            ("SpawnX", 3, int(-160)),
            ("SpawnY", 3, int(70)),
            ("SpawnZ", 3, int(48)),
        ]);
        write(&file(&dir.0), &compound(&[("Data", 10, old)]));
        assert_eq!(spawn(&dir.0), Some([-160, 48]));
        let pos = [3, 320, 64, -5].map(i32::to_be_bytes).concat();
        let new = compound(&[("spawn", 10, compound(&[("pos", 11, pos)]))]);
        write(&file(&dir.0), &compound(&[("Data", 10, new)]));
        assert_eq!(spawn(&dir.0), Some([320, -5]));

        assert_eq!(seed(&dir.0), None);
        let settings = |seed: i64| compound(&[("seed", 4, seed.to_be_bytes().to_vec())]);
        let old = compound(&[("WorldGenSettings", 10, settings(-7))]);
        write(&file(&dir.0), &compound(&[("Data", 10, old)]));
        assert_eq!(seed(&dir.0), Some(-7));
        let oldest = compound(&[("RandomSeed", 4, 9i64.to_be_bytes().to_vec())]);
        write(&file(&dir.0), &compound(&[("Data", 10, oldest)]));
        assert_eq!(seed(&dir.0), Some(9));
        // Ondalığa çevrilse son haneleri bozulurdu.
        let big = -4_172_144_997_902_289_642;
        let own = dir.0.join("data/minecraft/world_gen_settings.dat");
        write(&own, &compound(&[("data", 10, settings(big))]));
        assert_eq!(seed(&dir.0), Some(big));

        // Bozuk dosya: yalan uzunluk, yarım veri, düz yazı.
        let lie = [&i32::MAX.to_be_bytes()[..], &[0; 8]].concat();
        write(&file(&dir.0), &compound(&[("Data", 12, lie)]));
        assert_eq!(spawn(&dir.0), None);
        std::fs::write(file(&dir.0), "duz yazi").unwrap();
        assert_eq!(spawn(&dir.0), None);
    }
}
