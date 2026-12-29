//! Hangi chunk'ların üretimi bitmiş ve diske yazılmış? Oyuna sormadan, dosyadan bakılır:
//! Vanilla'da `execute if block` yüklenmekte olan chunk'ı ana iş parçacığında bekler.

use std::{
    collections::{HashMap, HashSet},
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

use slice_proto::World;

pub type Chunk = (i32, i32);

const SECTOR: u64 = 4096;
const MOST: u64 = 16 << 20;

/// Sürüme ve türe göre dünyanın bölge dosyalarının durabileceği yerler.
fn places(world: &Path, kind: World) -> Vec<PathBuf> {
    let beside = |end: &str| {
        let mut name = world.as_os_str().to_owned();
        name.push(end);
        PathBuf::from(name)
    };
    let (new, rest) = match kind {
        World::Overworld => ("overworld", vec![world.to_owned()]),
        World::Nether => (
            "the_nether",
            vec![world.join("DIM-1"), beside("_nether").join("DIM-1")],
        ),
        World::End => (
            "the_end",
            vec![world.join("DIM1"), beside("_the_end").join("DIM1")],
        ),
    };
    let new = world.join("dimensions/minecraft").join(new);
    let all = [new].into_iter().chain(rest);
    all.map(|dir| dir.join("region")).collect()
}

/// `chunks` içinden bitmiş ve kaydedilmiş olanlar. Yarım yazılmış kayıt bitmemiş sayılır.
pub fn finished(world: &Path, kind: World, chunks: &[Chunk]) -> HashSet<Chunk> {
    let mut regions: HashMap<Chunk, Vec<Chunk>> = HashMap::new();
    for chunk in chunks {
        let region = (chunk.0 >> 5, chunk.1 >> 5);
        regions.entry(region).or_default().push(*chunk);
    }
    let mut found = HashSet::new();
    for dir in places(world, kind) {
        for ((x, z), chunks) in &regions {
            let Ok(mut file) = File::open(dir.join(format!("r.{x}.{z}.mca"))) else {
                continue;
            };
            let mut header = [0; SECTOR as usize];
            if file.read_exact(&mut header).is_err() {
                continue;
            }
            for chunk in chunks {
                let at = ((chunk.1 & 31) * 32 + (chunk.0 & 31)) as usize * 4;
                let entry = [header[at], header[at + 1], header[at + 2]];
                let sector = u64::from(u32::from_be_bytes([0, entry[0], entry[1], entry[2]]));
                if sector != 0 && is_full(&mut file, sector * SECTOR).unwrap_or(false) {
                    found.insert(*chunk);
                }
            }
        }
    }
    found
}

fn is_full(file: &mut File, at: u64) -> Option<bool> {
    file.seek(SeekFrom::Start(at)).ok()?;
    let mut head = [0; 5];
    file.read_exact(&mut head).ok()?;
    let size = u64::from(u32::from_be_bytes([head[0], head[1], head[2], head[3]]));
    let packed = file.take(size.checked_sub(1)?);
    let mut bytes = Vec::new();
    match head[4] {
        1 => flate2::read::GzDecoder::new(packed)
            .take(MOST)
            .read_to_end(&mut bytes),
        2 => flate2::read::ZlibDecoder::new(packed)
            .take(MOST)
            .read_to_end(&mut bytes),
        3 => packed.take(MOST).read_to_end(&mut bytes),
        // LZ4 (kullanıcı ayarlamışsa) ya da ayrı dosyadaki dev chunk: varlığı yeter sayılır.
        _ => return Some(true),
    }
    .ok()?;
    Some(says_full(&bytes))
}

/// NBT'de `Status: "minecraft:full"`. Alanın yeri ve adının ilk harfi sürüme göre değişir.
fn says_full(nbt: &[u8]) -> bool {
    let mut rest = nbt;
    while let Some(at) = rest.windows(5).position(|w| w == b"tatus") {
        let (before, after) = rest.split_at(at);
        let named = before.ends_with(&[8, 0, 6, b'S']) || before.ends_with(&[8, 0, 6, b's']);
        rest = &after[5..];
        let full = |text: &[u8]| {
            let size = (text.len() as u16).to_be_bytes();
            rest.strip_prefix(&size)
                .is_some_and(|r| r.starts_with(text))
        };
        if named && (full(b"minecraft:full") || full(b"full")) {
            return true;
        }
    }
    false
}

#[cfg(test)]
#[path = "../../slice-mcmap/tests/synth/mod.rs"]
mod synth;

#[cfg(test)]
mod tests {
    use super::{synth::*, *};
    use crate::files;

    #[test]
    fn only_finished_chunks_count() {
        let name = format!("slice-bolge-{}", files::random_hex(8).unwrap());
        let dir = files::Temporary(std::env::temp_dir().join(name));
        let world = dir.0.join("world");
        let ask = [(-1, 0), (0, 0), (1, 0), (40, 0)];
        assert_eq!(finished(&world, World::Overworld, &ask), HashSet::new());
        let mut land = Synth::new();
        for x in [-16, 0, 16] {
            land.set(x, 64, 0, "stone");
        }
        land.proto.push((1, 0));
        let done = HashSet::from([(-1, 0), (0, 0)]);
        for (place, kind, format) in [
            (
                "world/dimensions/minecraft/overworld",
                World::Overworld,
                Format::New,
            ),
            ("world_nether/DIM-1", World::Nether, Format::Old),
            ("world/DIM1", World::End, Format::Level),
        ] {
            let region = dir.0.join(place).join("region");
            land.write(&region, format);
            assert_eq!(finished(&world, kind, &ask), done, "{place}");
            // Yarım yazılmış dosya.
            let file = region.join("r.0.0.mca");
            let bytes = std::fs::read(&file).unwrap();
            std::fs::write(&file, &bytes[..8192 + 100]).unwrap();
            assert_eq!(finished(&world, kind, &ask), HashSet::from([(-1, 0)]));
        }
    }
}
