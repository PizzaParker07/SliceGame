//! Konsol seli: takılan sunucu aynı satırı saniyede yüz binlerce kez yazabilir (Paper 1.8.8
//! gerçekten yaptı: 66 saniyede 38 milyon satır). Fazlası servise ve arayüze taşınmadan sayılır.

use std::{
    collections::{HashMap, HashSet},
    hash::{DefaultHasher, Hash, Hasher},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

const WINDOW: Duration = Duration::from_secs(1);
/// Aynı satır bir saniyede en çok bu kadar geçer.
const SAME: u32 = 50;
/// Birbirinden farklı satırlar için sınır; en gevezesi bile açılışta bunun altındadır.
const ALL: u32 = 5000;
/// Bir saniyede bu kadar satır atlanınca okuma saniyenin sonuna kadar durur. Boru dolunca sunucu
/// da bekler; aynı satırı yazdığı günlük dosyası diski yüz kat yavaş doldurur.
const ENOUGH: u32 = 10_000;

/// Atlananlar; okuyan ve haber veren taraf paylaşır.
#[derive(Default)]
pub struct Skipped {
    count: AtomicU64,
    line: Mutex<String>,
}

impl Skipped {
    /// Son sorudan beri atlananların sayısı ve bir örneği.
    pub fn take(&self) -> Option<(u64, String)> {
        let count = self.count.swap(0, Ordering::Relaxed);
        let line = self.line.lock().unwrap_or_else(PoisonError::into_inner);
        (count > 0).then(|| (count, line.clone()))
    }
}

pub struct Gate {
    since: Instant,
    seen: HashMap<u64, u32>,
    all: u32,
    dropped: u32,
    /// Geçen saniyede sınırı aşanlar: sürüyorsa saniyede bir tanesi geçer.
    noisy: HashSet<u64>,
    skipped: Arc<Skipped>,
}

/// Saat değişse de aynı satır aynı sayılsın diye baştaki `[...]` atlanır.
fn key(line: &[u8]) -> u64 {
    let start = match line.first() {
        Some(b'[') => line.iter().position(|b| *b == b']').unwrap_or(0),
        _ => 0,
    };
    let mut hash = DefaultHasher::new();
    line[start..].hash(&mut hash);
    hash.finish()
}

impl Gate {
    pub fn new(skipped: Arc<Skipped>) -> Self {
        Self {
            since: Instant::now(),
            seen: HashMap::new(),
            all: 0,
            dropped: 0,
            noisy: HashSet::new(),
            skipped,
        }
    }

    /// Okumadan önce bu kadar beklenmeli.
    pub fn pause(&self, now: Instant) -> Option<Duration> {
        let left = WINDOW.checked_sub(now.duration_since(self.since))?;
        (self.dropped >= ENOUGH).then_some(left)
    }

    pub fn passes(&mut self, line: &[u8], now: Instant) -> bool {
        if now.duration_since(self.since) >= WINDOW {
            self.since = now;
            self.all = 0;
            self.dropped = 0;
            let seen = self.seen.drain();
            self.noisy = seen.filter(|(_, n)| *n > SAME).map(|(k, _)| k).collect();
        }
        let key = key(line);
        let count = self.seen.entry(key).or_default();
        *count = count.saturating_add(1);
        let most = if self.noisy.contains(&key) { 1 } else { SAME };
        if *count <= most && self.all < ALL {
            self.all += 1;
            return true;
        }
        self.dropped += 1;
        // Farklı satırların selinde bellek dolmasın.
        if self.seen.len() > 2 * ALL as usize {
            self.seen.clear();
        }
        if self.skipped.count.fetch_add(1, Ordering::Relaxed) == 0 {
            let text: String = String::from_utf8_lossy(line)
                .trim()
                .chars()
                .take(200)
                .collect();
            let line = self.skipped.line.lock();
            *line.unwrap_or_else(PoisonError::into_inner) = text;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_lines_are_counted_instead_of_carried() {
        let skipped = Arc::new(Skipped::default());
        let mut gate = Gate::new(skipped.clone());
        let start = Instant::now();
        let mut passed = 0;
        for second in 0..5 {
            let now = start + Duration::from_secs(second);
            for _ in 0..1000 {
                let line = format!("[06:12:0{second} INFO]: All chunks are saved\n");
                passed += u32::from(gate.passes(line.as_bytes(), now));
            }
            // Sel sürerken gelen başka satır kaybolmaz.
            assert!(gate.passes(b"[06:12:00 INFO]: Ali joined the game\n", now));
        }
        assert_eq!(passed, SAME + 4);
        let (count, line) = skipped.take().unwrap();
        assert_eq!(count, 5000 - u64::from(passed));
        assert!(line.ends_with("All chunks are saved"));
        assert_eq!(skipped.take(), None);
        // Durunca yeniden serbest.
        let calm = start + Duration::from_secs(20);
        assert!(gate.passes(b"[x]: baska\n", calm));
        let later = calm + Duration::from_secs(1);
        assert!((0..10).all(|_| gate.passes(b"[x]: All chunks are saved\n", later)));
    }

    #[test]
    fn different_lines_have_a_limit_too() {
        let skipped = Arc::new(Skipped::default());
        let mut gate = Gate::new(skipped.clone());
        let now = Instant::now();
        let lines = (0..20_000).map(|i| format!("satır {i}\n"));
        let passed = lines.filter(|l| gate.passes(l.as_bytes(), now)).count();
        assert_eq!(passed, ALL as usize);
        assert_eq!(skipped.take().unwrap().0, 15_000);
        assert!(gate.pause(now).is_some());
        assert_eq!(gate.pause(now + WINDOW * 2), None);
        assert!(gate.seen.len() <= 2 * ALL as usize + 1);
    }
}
