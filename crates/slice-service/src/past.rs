//! Ölçüm geçmişi: dakikada bir nokta, yedi gün.
//!
//! Dosya sabit boylu kayıtların art arda dizilişidir, sonuna eklenir. Her kaydın kendi özeti
//! vardır: yarım kalan ya da bozulan kayıt atlanır, gerisi okunur.

use std::{
    fs::{File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
    sync::{Mutex, PoisonError},
    time::Duration,
};

use slice_proto::StatPoint;

use crate::{Result, files};

/// Sunucu klasöründe durur, yedeğe girmez.
pub const FILE: &str = "slice-olcum.bin";
const SIZE: usize = 28;
const MINUTE: u64 = 60 * 1000;
const KEPT: u64 = 7 * 24 * 60 * MINUTE;
/// Bundan uzayınca eskileri atılır; her dakika yeniden yazılmasın diye bir gün pay var.
const LONGEST: u64 = 8 * 24 * 60 * SIZE as u64;
/// Yanıttaki en çok nokta.
pub const POINTS: u64 = 720;

/// Bir dakikanın ortalaması.
#[derive(Default)]
pub struct Minute {
    since: Option<std::time::Instant>,
    tps: Mean,
    fps: Mean,
    memory: Mean,
    cpu: Mean,
    players: u32,
}

#[derive(Default)]
struct Mean {
    sum: f64,
    count: u32,
}

impl Mean {
    fn add(&mut self, value: Option<f32>) {
        if let Some(value) = value.filter(|value| value.is_finite()) {
            self.sum += f64::from(value);
            self.count += 1;
        }
    }

    fn get(&self) -> Option<f32> {
        (self.count > 0).then(|| (self.sum / f64::from(self.count)) as f32)
    }
}

impl Minute {
    /// Dakika dolduysa noktası.
    pub fn add(
        &mut self,
        stats: &slice_proto::Stats,
        players: usize,
        now: std::time::Instant,
    ) -> Option<StatPoint> {
        let since = *self.since.get_or_insert(now);
        self.tps.add(stats.tps);
        self.fps.add(stats.fps);
        self.memory.add(Some(stats.memory_mb as f32));
        self.cpu.add(Some(stats.cpu));
        self.players = self.players.max(players as u32);
        (now.duration_since(since) >= Duration::from_secs(60)).then(|| self.take())?
    }

    /// Yarım kalan dakika; hiç ölçülmediyse `None`.
    pub fn take(&mut self) -> Option<StatPoint> {
        let done = std::mem::take(self);
        done.since?;
        Some(StatPoint {
            at_ms: files::now_ms(),
            tps: done.tps.get(),
            fps: done.fps.get(),
            memory_mb: done.memory.get().map(|mb| mb.round() as u32),
            cpu: done.cpu.get(),
            players: done.players,
        })
    }
}

fn digest(bytes: &[u8]) -> u32 {
    // FNV-1a. Boş (sıfır dolu) kayıt da tutmaz.
    let step = |hash: u32, byte: &u8| (hash ^ u32::from(*byte)).wrapping_mul(0x0100_0193);
    bytes.iter().fold(0x811c_9dc5, step)
}

fn encode(point: &StatPoint) -> [u8; SIZE] {
    let mut bytes = [0; SIZE];
    let float = |value: Option<f32>| value.unwrap_or(f32::NAN).to_le_bytes();
    let fields = [
        ((point.at_ms / 1000) as u32).to_le_bytes(),
        float(point.tps),
        float(point.fps),
        point.memory_mb.unwrap_or(u32::MAX).to_le_bytes(),
        float(point.cpu),
        point.players.to_le_bytes(),
    ];
    for (place, field) in bytes.chunks_exact_mut(4).zip(fields) {
        place.copy_from_slice(&field);
    }
    let sum = digest(&bytes[..SIZE - 4]);
    bytes[SIZE - 4..].copy_from_slice(&sum.to_le_bytes());
    bytes
}

fn decode(bytes: &[u8]) -> Option<StatPoint> {
    let field = |at: usize| Some(<[u8; 4]>::try_from(bytes.get(at * 4..at * 4 + 4)?).ok()?);
    let number = |at| field(at).map(u32::from_le_bytes);
    if number(6)? != digest(&bytes[..SIZE - 4]) {
        return None;
    }
    let float = |at| Some(f32::from_le_bytes(field(at)?)).filter(|value| value.is_finite());
    Some(StatPoint {
        at_ms: u64::from(number(0)?) * 1000,
        tps: float(1),
        fps: float(2),
        memory_mb: number(3).filter(|mb| *mb != u32::MAX),
        cpu: float(4),
        players: number(5)?,
    })
}

/// Sona ekler. Klasör yoksa (sunucu silindi) yazmaz.
pub fn append(folder: &Path, point: &StatPoint) -> std::io::Result<()> {
    // Dakikanın noktasıyla kapanışınki aynı anda yazılmasın.
    static WRITING: Mutex<()> = Mutex::new(());
    let _one = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
    let path = folder.join(FILE);
    let mut file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&path)?;
    let length = file.metadata()?.len();
    // Yarım yazılmış kayıt sonrakileri kaydırmasın.
    let whole = length - length % SIZE as u64;
    if whole != length {
        file.set_len(whole)?;
    }
    if whole >= LONGEST {
        let mut fresh = Vec::new();
        for old in parse(&mut file)? {
            if old.at_ms + KEPT > point.at_ms {
                fresh.extend(encode(&old));
            }
        }
        fresh.extend(encode(point));
        drop(file);
        return files::write_atomic(&path, &fresh).map_err(std::io::Error::other);
    }
    file.seek(SeekFrom::Start(whole))?;
    file.write_all(&encode(point))
}

fn parse(file: &mut File) -> std::io::Result<Vec<StatPoint>> {
    let mut bytes = Vec::new();
    file.seek(SeekFrom::Start(0))?;
    file.read_to_end(&mut bytes)?;
    Ok(bytes.chunks_exact(SIZE).filter_map(decode).collect())
}

/// Son `hours` saat, eskiden yeniye, en çok [`POINTS`] nokta.
pub fn read(folder: &Path, hours: u32, now: u64) -> Result<Vec<StatPoint>> {
    let points = match File::open(folder.join(FILE)) {
        Ok(mut file) => parse(&mut file).map_err(|e| format!("Ölçümler okunamadı: {e}"))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(format!("Ölçümler okunamadı: {e}")),
    };
    Ok(thin(points, hours, now))
}

/// Aynı aralığa düşenleri birleştirir. Kötü an kaybolmasın: hızın en düşüğü, ötekilerin en
/// yükseği kalır.
fn thin(mut points: Vec<StatPoint>, hours: u32, now: u64) -> Vec<StatPoint> {
    let span = u64::from(hours) * 60 * MINUTE;
    let from = now.saturating_sub(span);
    let width = (span / POINTS).max(MINUTE);
    points.retain(|point| point.at_ms > from && point.at_ms <= now);
    // Saat geri alınmış olabilir.
    points.sort_by_key(|point| point.at_ms);
    let slot = |point: &StatPoint| (point.at_ms - from - 1) / width;
    let mut thinned: Vec<StatPoint> = Vec::new();
    for point in points {
        match thinned.last_mut() {
            Some(last) if slot(last) == slot(&point) => {
                last.tps = least(last.tps, point.tps);
                last.fps = least(last.fps, point.fps);
                last.memory_mb = last.memory_mb.max(point.memory_mb);
                last.cpu = most(last.cpu, point.cpu);
                last.players = last.players.max(point.players);
            }
            _ => thinned.push(point),
        }
    }
    thinned
}

fn least(a: Option<f32>, b: Option<f32>) -> Option<f32> {
    a.into_iter().chain(b).reduce(f32::min)
}

fn most(a: Option<f32>, b: Option<f32>) -> Option<f32> {
    a.into_iter().chain(b).reduce(f32::max)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(std::path::PathBuf);

    impl Folder {
        fn new() -> Self {
            let name = format!("slice-olcum-{}", files::random_hex(8).unwrap());
            let path = std::env::temp_dir().join(name);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const NOW: u64 = 1_798_700_000_000;

    fn point(ago: u64) -> StatPoint {
        StatPoint {
            at_ms: NOW - ago * MINUTE,
            tps: Some(20.0),
            fps: None,
            memory_mb: Some(1000),
            cpu: Some(5.5),
            players: 3,
        }
    }

    #[test]
    fn broken_records_do_not_hide_the_rest() {
        let folder = Folder::new();
        let path = folder.0.join(FILE);
        assert_eq!(read(&folder.0, 1, NOW).unwrap(), []);
        let empty = StatPoint {
            tps: None,
            memory_mb: None,
            cpu: None,
            ..point(3)
        };
        append(&folder.0, &empty).unwrap();
        append(&folder.0, &point(2)).unwrap();
        // Yazarken kesildi.
        let mut bytes = std::fs::read(&path).unwrap();
        bytes.extend([7; 11]);
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(read(&folder.0, 1, NOW).unwrap(), [empty, point(2)]);
        append(&folder.0, &point(1)).unwrap();
        assert_eq!(
            read(&folder.0, 1, NOW).unwrap(),
            [empty, point(2), point(1)]
        );
        // Ortadaki sıfırla dolmuş (elektrik kesintisi).
        let mut bytes = std::fs::read(&path).unwrap();
        bytes[SIZE..2 * SIZE].fill(0);
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(read(&folder.0, 1, NOW).unwrap(), [empty, point(1)]);
    }

    #[test]
    fn the_file_does_not_grow_forever() {
        let folder = Folder::new();
        let minutes = LONGEST / SIZE as u64;
        let old: Vec<u8> = (1..=minutes)
            .rev()
            .flat_map(|n| encode(&point(n)))
            .collect();
        std::fs::write(folder.0.join(FILE), old).unwrap();
        append(&folder.0, &point(0)).unwrap();
        let length = std::fs::metadata(folder.0.join(FILE)).unwrap().len();
        assert_eq!(length, KEPT / MINUTE * SIZE as u64);
        let week = read(&folder.0, 168, NOW).unwrap();
        assert_eq!(week.len() as u64, POINTS);
        assert_eq!(week.last().unwrap().players, 3);
    }

    #[test]
    fn dips_and_peaks_survive() {
        for (hours, most) in [(1, 60), (12, 720), (13, 720), (168, 720)] {
            let mut points: Vec<_> = (0..u64::from(hours) * 60).map(point).collect();
            points[33].tps = Some(4.0);
            points[34].memory_mb = Some(9000);
            points[35].tps = None;
            let thin = thin(points, hours, NOW);
            assert_eq!(thin.len(), most, "{hours}");
            assert_eq!(thin.iter().filter(|p| p.tps == Some(4.0)).count(), 1);
            assert_eq!(thin.iter().filter(|p| p.memory_mb == Some(9000)).count(), 1);
            assert!(thin.is_sorted_by_key(|p| p.at_ms));
        }
    }
}
