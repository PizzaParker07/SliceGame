//! Bir oyuncunun bildirilen yerlerinden akıcı yolu. 2B harita ve 3B görünüm aynı `Track`'i aynı
//! anda okur; ikisi de aynı yeri görür.
//!
//! İki kaynak vardır. *Canlı*: saniyede ~10 kez, yalnızca kıpırdarken. Yol `LAG` kadar geriden,
//! iki bildirim arasında çizilir. *Seyrek*: iki saniyede bir; sonraki bildirim gelene kadar yolda
//! kalınır.

use std::{collections::VecDeque, time::Instant};

use glam::DVec3;

/// Canlı yol bu kadar geriden gelir, saniye: bir bildirim 40 ms gecikse de eksik kalmaz.
const LAG: f64 = 0.14;
/// Geciken bildirimin yerine en çok bu kadar tahmin yürütülür.
const GUESS: f64 = 0.25;
/// Tahminden sonra da ses yoksa kişi son bildirilen yerdedir; oraya bu sürede, belli etmeden varır.
const REST_AFTER: f64 = 0.55;
const REST_TIME: f64 = 0.45;
/// Bundan yakın bildirimler aynı akışın parçasıdır.
const STREAM: f64 = 0.35;
/// Canlı akışın bilinen aralığı.
const PERIOD: f64 = 0.1;
/// Canlıda bundan uzağa *ve* bundan hızlı gidilmez: düşüş saniyede 78, roketli elytra ve buzda
/// kayık ~70 bloktur.
const LEAP: f64 = 8.0;
const FASTEST: f64 = 100.0;
/// Seyrekte hız ölçülemez; `LEAP`'i aşan ve koşudan hızlı olan ışınlanmadır.
const RUSH: f64 = 9.0;
const EASE: f64 = 0.45;
/// Canlı akış bu kadar susunca seyrek bildirimlere yeniden kulak verilir.
const DEAF: f64 = 3.0;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Mark {
    /// Akışın düzeltilmiş saati.
    when: f64,
    at: DVec3,
    /// Derece; öncekine göre açılmış, 360'ta sıçramaz.
    yaw: Option<f64>,
}

/// Seyrek bildirimin yolu: nereden, ne zaman, ne kadar sürede.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Stroll {
    from: DVec3,
    start: f64,
    span: f64,
    /// Başlangıçtaki hız farkı; `EASE` içinde söner, yürüyüş birden hızlanmaz.
    kick: DVec3,
}

/// Yolun bir anı.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Moment {
    pub at: [f64; 3],
    /// Blok / saniye.
    pub speed: [f64; 3],
    /// Bildirilen yön, derece.
    pub yaw: Option<f32>,
    /// Yeni bildirim gelmedikçe hiçbir şey değişmeyecek.
    pub still: bool,
}

#[derive(Clone, Debug)]
pub struct Track {
    /// Bütün zamanlar buna göre saniyedir.
    born: Instant,
    marks: VecDeque<Mark>,
    stroll: Option<Stroll>,
    /// Yeni bildirim çizilmekte olan yeri değiştirince aradaki fark; hızla söner.
    slip: DVec3,
    slip_at: f64,
    slip_time: f64,
    heard: f64,
    live: Option<f64>,
    leaps: u32,
    news: u64,
}

impl PartialEq for Track {
    /// Aynı yolun aynı hâli.
    fn eq(&self, other: &Self) -> bool {
        (self.born, self.news) == (other.born, other.news)
    }
}

/// Üç noktadan geçen eğrinin ortadaki eğimi. Yön değişen yerde sıfırdır: eğri bildirilen
/// noktaların dışına taşmaz, yere inen yerin altına girmez.
fn bend(before: f64, after: f64) -> f64 {
    if before * after <= 0.0 {
        0.0
    } else {
        2.0 * before * after / (before + after)
    }
}

impl Track {
    pub fn new(at: [f64; 3], yaw: Option<f32>, now: Instant) -> Self {
        let first = Mark {
            when: 0.0,
            at: at.into(),
            yaw: yaw.map(f64::from),
        };
        Self {
            born: now,
            marks: [first].into(),
            stroll: None,
            slip: DVec3::ZERO,
            slip_at: 0.0,
            slip_time: 1.0,
            heard: 0.0,
            live: None,
            leaps: 0,
            news: 0,
        }
    }

    fn clock(&self, now: Instant) -> f64 {
        now.saturating_duration_since(self.born).as_secs_f64()
    }

    fn last(&self) -> Mark {
        *self.marks.back().expect("hiç boşalmaz")
    }

    /// Işınlanma sayısı; değişince gövde yeniden belirir, iz silinir.
    pub fn leaps(&self) -> (Instant, u32) {
        (self.born, self.leaps)
    }

    fn hears(&self, now: f64) -> bool {
        self.live.is_some_and(|live| now - live < DEAF)
    }

    /// Yer canlı akıştan biliniyor; seyrek bildirimin yeri de dünyası da daha eskidir.
    pub fn is_live(&self, now: Instant) -> bool {
        self.hears(self.clock(now))
    }

    /// Son bildirilen yer.
    pub fn told(&self) -> [f64; 3] {
        self.last().at.into()
    }

    fn mark(&self, when: f64, at: DVec3, yaw: Option<f32>) -> Mark {
        let last = self.last().yaw;
        let yaw = yaw.map(f64::from).map(|yaw| match last {
            Some(last) => last + (yaw - last + 180.0).rem_euclid(360.0) - 180.0,
            None => yaw,
        });
        Mark {
            when,
            at,
            yaw: yaw.or(last),
        }
    }

    fn leap(&mut self, when: f64, at: DVec3, yaw: Option<f32>) {
        let mark = self.mark(when, at, yaw);
        self.marks.clear();
        self.marks.push_back(mark);
        self.stroll = None;
        self.slip = DVec3::ZERO;
        self.leaps += 1;
    }

    /// Yolu değiştirir; çizilmekte olan yer sıçramasın diye farkı `slip`e yazar.
    fn change(&mut self, now: f64, edit: impl FnOnce(&mut Self)) {
        let before = self.place(now);
        self.slip = DVec3::ZERO;
        edit(self);
        self.slip = before - self.place(now);
        self.slip_at = now;
        self.slip_time = 0.22 + 0.08 * self.slip.length().min(8.0);
    }

    /// Canlı bildirim.
    pub fn go(&mut self, at: [f64; 3], yaw: Option<f32>, now: Instant) {
        let now = self.clock(now);
        let (at, last) = (DVec3::from(at), self.last());
        let gap = now - self.heard;
        let streaming = self.live.is_some() && gap < STREAM;
        self.news += 1;
        let far = at.distance(last.at);
        // Kayıp bildirimlerden sonra da uzağa düşülebilir; hız aradaki süreye göre ölçülür.
        if far > LEAP && far / gap.max(PERIOD) > FASTEST {
            (self.heard, self.live) = (now, Some(now));
            self.leap(now, at, yaw);
            return;
        }
        self.change(now, |s| {
            s.stroll = None;
            // Akışın saati: geliş anı sarsaktır (arayüz 33 ms'de bir bakar), aralık ise bellidir.
            let when = if streaming {
                let due = last.when + PERIOD * (gap / PERIOD).round().max(1.0);
                (due + (now - due) * 0.2)
                    .min(now + 0.05)
                    .max(last.when + 0.02)
            } else {
                // Uzun duruştan sonraki ilk adım: bir aralık önce hâlâ yerindeydi.
                let still = Mark {
                    when: (now - PERIOD).max(last.when),
                    ..last
                };
                s.marks.push_back(still);
                now.max(still.when + 0.02)
            };
            let mark = s.mark(when, at, yaw);
            s.marks.push_back(mark);
            while s.marks.len() > 12 {
                s.marks.pop_front();
            }
        });
        (self.heard, self.live) = (now, Some(now));
    }

    /// Canlı akış sürüyor ama bu kişi listede yok: olduğu yerde duruyor.
    pub fn stay(&mut self, now: Instant) {
        let at = self.clock(now);
        let count = self.marks.len();
        let done = count < 2 || self.marks[count - 1].at == self.marks[count - 2].at;
        if self.live.is_some() && !done && at - self.heard > PERIOD * 0.5 {
            let last = self.last();
            self.go(last.at.into(), last.yaw.map(|y| y as f32), now);
        }
    }

    /// Seyrek bildirim. Canlı akış sürerken duyulmaz: geriden gelir, kişiyi geri çekerdi.
    pub fn report(&mut self, at: [f64; 3], yaw: Option<f32>, now: Instant) {
        let now = self.clock(now);
        if self.hears(now) {
            return;
        }
        let (at, last) = (DVec3::from(at), self.last());
        if at == last.at {
            let mark = self.mark(last.when, at, yaw);
            if mark.yaw != last.yaw {
                *self.marks.back_mut().expect("hiç boşalmaz") = mark;
                self.news += 1;
            }
            return;
        }
        self.news += 1;
        // Uzun bekleyişten sonraki ilk adım bekleyiş kadar sürmesin.
        let gap = (now - self.heard).clamp(0.25, 2.2);
        self.heard = now;
        let far = at.distance(last.at);
        if far > LEAP && far / gap > RUSH {
            self.leap(now, at, yaw);
            return;
        }
        let (from, pace) = (self.place(now), self.pace(now));
        self.slip = DVec3::ZERO;
        let mark = self.mark(now, at, yaw);
        self.marks.clear();
        self.marks.push_back(mark);
        // Varış sonraki bildirimden biraz sonraya düşer: durup kalkmaz.
        let (start, span) = (now, gap * 1.15);
        self.stroll = Some(Stroll {
            from,
            start,
            span,
            kick: pace - (at - from) / span,
        });
    }

    /// `slip`siz yer ve yön.
    fn path(&self, now: f64) -> (DVec3, Option<f64>) {
        let last = self.last();
        if let Some(stroll) = self.stroll {
            let part = ((now - stroll.start) / stroll.span).clamp(0.0, 1.0);
            let s = ((now - stroll.start) / EASE.min(stroll.span)).clamp(0.0, 1.0);
            let ease = stroll.kick * EASE.min(stroll.span) * s * (1.0 - s) * (1.0 - s);
            return (stroll.from.lerp(last.at, part) + ease, last.yaw);
        }
        let t = now - LAG;
        let count = self.marks.len();
        if count < 2 || t <= self.marks[0].when {
            let first = self.marks[0];
            return (first.at, first.yaw);
        }
        let slope = |i: usize| {
            let (a, b) = (self.marks[i], self.marks[i + 1]);
            (b.at - a.at) / (b.when - a.when).max(1e-3)
        };
        if t >= last.when {
            // Yatayda sönen bir hızla sürer; düşeyde tahmin yok, düşen yere gömülmesin.
            let over = t - last.when;
            let part = over.min(GUESS);
            let mut ahead = slope(count - 2) * (part - part * part / (2.0 * GUESS));
            ahead.y = 0.0;
            let back = ((over - REST_AFTER) / REST_TIME).clamp(0.0, 1.0);
            let kept = 1.0 - back * back * (3.0 - 2.0 * back);
            return (last.at + ahead * kept, last.yaw);
        }
        let i = (0..count - 1)
            .rev()
            .find(|i| self.marks[*i].when <= t)
            .unwrap_or(0);
        let (a, b) = (self.marks[i], self.marks[i + 1]);
        let long = (b.when - a.when).max(1e-3);
        let u = ((t - a.when) / long).clamp(0.0, 1.0);
        let here = slope(i);
        let before = if i > 0 { slope(i - 1) } else { here };
        let after = if i + 2 < count { slope(i + 1) } else { here };
        let (u2, u3) = (u * u, u * u * u);
        let mut at = DVec3::ZERO;
        for axis in 0..3 {
            let from = bend(before[axis], here[axis]) * long;
            let to = bend(here[axis], after[axis]) * long;
            at[axis] = (2.0 * u3 - 3.0 * u2 + 1.0) * a.at[axis]
                + (u3 - 2.0 * u2 + u) * from
                + (3.0 * u2 - 2.0 * u3) * b.at[axis]
                + (u3 - u2) * to;
        }
        let yaw = match (a.yaw, b.yaw) {
            (Some(a), Some(b)) => Some(a + (b - a) * u),
            (a, b) => b.or(a),
        };
        (at, yaw)
    }

    fn place(&self, now: f64) -> DVec3 {
        let left = 1.0 - ((now - self.slip_at) / self.slip_time).clamp(0.0, 1.0);
        self.path(now).0 + self.slip * left * left * (3.0 - 2.0 * left)
    }

    fn pace(&self, now: f64) -> DVec3 {
        const BIT: f64 = 1.0 / 60.0;
        (self.place(now + BIT) - self.place(now)) / BIT
    }

    /// O anki yer, hız ve yön.
    pub fn at(&self, now: Instant) -> Moment {
        let now = self.clock(now);
        let (at, speed) = (self.place(now), self.pace(now));
        let settled = match self.stroll {
            Some(stroll) => now >= stroll.start + stroll.span,
            None => {
                let count = self.marks.len();
                let quiet = now - LAG - self.last().when;
                let resting = count < 2 || self.marks[count - 1].at == self.marks[count - 2].at;
                quiet > if resting { 0.0 } else { REST_AFTER + REST_TIME }
            }
        };
        let slipping = self.slip != DVec3::ZERO && now < self.slip_at + self.slip_time;
        Moment {
            at: at.into(),
            speed: speed.into(),
            yaw: self.path(now).1.map(|y| y.rem_euclid(360.0) as f32),
            still: settled && !slipping && speed.length() < 0.01,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// Yolu `step` ms'de bir izler: yer ve o adımdaki yatay hız (doğuya artı).
    fn watch(track: &Track, from: Instant, to: Instant, mut each: impl FnMut(DVec3, f64)) {
        let mut at = from;
        while at < to {
            let now = track.at(at);
            each(now.at.into(), now.speed[0]);
            at += ms(8);
        }
    }

    /// Doğuya 4,3 blok/sn yürüyenin bildirimleri; geliş anları `arrive` ile bozulur.
    fn walk(count: u64, arrive: impl Fn(u64) -> Option<u64>) -> Vec<(f64, f64)> {
        let start = Instant::now();
        let mut track = Track::new([0.0, 64.0, 0.0], Some(270.0), start);
        let mut seen = Vec::new();
        let mut last = start;
        for i in 1..=count {
            let Some(late) = arrive(i) else { continue };
            let now = start + ms(1000 + i * 100 + late);
            watch(&track, last, now, |at, speed| seen.push((at.x, speed)));
            track.go([i as f64 * 0.43, 64.0, 0.0], Some(270.0), now);
            last = now;
        }
        watch(&track, last, last + ms(2500), |at, speed| {
            seen.push((at.x, speed))
        });
        assert!(track.at(last + ms(2500)).still);
        assert_eq!(track.at(last + ms(2500)).at[0], count as f64 * 0.43);
        seen
    }

    /// Yürüyüşün ortası: hızlanma ve durma dışındaki adımlar.
    fn cruise(seen: &[(f64, f64)]) -> impl Iterator<Item = f64> {
        let middle = seen.iter().filter(|(x, _)| (1.5..10.0).contains(x));
        middle.map(|(_, speed)| *speed)
    }

    /// Yolda geri giden adım var mı? Bitişteki yerine oturma sayılmaz.
    fn pulled_back(seen: &[(f64, f64)]) -> bool {
        let mut steps = seen.windows(2).filter(|w| w[0].0 < 12.0);
        steps.any(|w| w[1].0 < w[0].0 - 1e-9)
    }

    #[test]
    fn a_steady_stream_is_a_steady_walk() {
        let seen = walk(30, |_| Some(0));
        assert!(cruise(&seen).all(|v| (4.1..4.5).contains(&v)));
        // Hiçbir adım geri gitmez.
        assert!(!pulled_back(&seen));
    }

    #[test]
    fn uneven_arrivals_do_not_shake_the_walk() {
        let seen = walk(30, |i| Some([0, 33, 12, 28, 5, 40][i as usize % 6]));
        let (low, high) = cruise(&seen).fold((99.0, 0.0_f64), |(a, b), v| (v.min(a), v.max(b)));
        assert!(low > 2.6 && high < 6.2, "{low} {high}");
        assert!(!pulled_back(&seen));
    }

    #[test]
    fn lost_reports_are_bridged_without_a_pull_back() {
        // İki bildirim üst üste kayıp: 300 ms ses yok.
        let seen = walk(30, |i| (i % 10 != 5 && i % 10 != 6).then_some(0));
        assert!(cruise(&seen).all(|v| v > 1.0), "durmadı");
        assert!(!pulled_back(&seen));
    }

    #[test]
    fn a_told_stop_is_exact() {
        let start = Instant::now();
        let mut track = Track::new([0.0; 3], None, start);
        for i in 1..=10 {
            track.go(
                [i as f64 * 0.43, 0.0, 0.0],
                None,
                start + ms(1000 + i * 100),
            );
        }
        // Başkasının bildirimi gelmiş, bu kişi listede yok.
        let end = start + ms(2100);
        track.stay(end);
        track.stay(end + ms(100));
        let mut most = 0.0_f64;
        watch(&track, end, end + ms(1500), |at, _| most = most.max(at.x));
        assert!(most <= 4.3 + 1e-9, "durduğu yeri aştı: {most}");
        assert!(track.at(end + ms(400)).still);
    }

    #[test]
    fn jumps_land_on_the_ground() {
        let start = Instant::now();
        let mut track = Track::new([0.0, 64.0, 0.0], None, start);
        // Oyunun zıplayışı: 1,25 blok, 0,6 sn; sonra düz yer.
        let heights = [0.0, 0.75, 1.17, 1.25, 0.99, 0.41, 0.0, 0.0, 0.0];
        let mut all = Vec::new();
        for (i, h) in heights.into_iter().enumerate() {
            let now = start + ms(500 + i as u64 * 100);
            track.go([i as f64 * 0.4, 64.0 + h, 0.0], None, now);
            watch(&track, now, now + ms(100), |at, _| all.push(at.y));
        }
        assert!(all.iter().all(|y| (64.0..=65.2501).contains(y)));
        assert!(all.iter().any(|y| *y > 65.2));
        // Düşerken ses kesilirse yere gömülmez.
        let mut fall = Track::new([0.0, 100.0, 0.0], None, start);
        for i in 1..=8 {
            fall.go(
                [0.0, 100.0 - i as f64 * 3.0, 0.0],
                None,
                start + ms(500 + i * 100),
            );
        }
        watch(&fall, start + ms(1300), start + ms(3000), |at, _| {
            assert!(at.y >= 76.0)
        });
    }

    #[test]
    fn turning_takes_the_short_way() {
        let start = Instant::now();
        let mut track = Track::new([0.0; 3], Some(350.0), start);
        let yaws = [355.0, 5.0, 15.0];
        for (i, yaw) in yaws.into_iter().enumerate() {
            let now = start + ms(1000 + i as u64 * 100);
            track.go([i as f64 * 0.1, 0.0, 0.0], Some(yaw), now);
            let mut at = now;
            while at < now + ms(100) {
                let yaw = track.at(at).yaw.unwrap();
                assert!(!(20.0..340.0).contains(&yaw), "{yaw}");
                at += ms(5);
            }
        }
    }

    #[test]
    fn a_burst_of_reports_is_taken_in_order() {
        // Arayüz takılmış: bir saniyelik bildirim aynı anda geliyor.
        let start = Instant::now();
        let mut track = Track::new([0.0; 3], None, start);
        let now = start + ms(2000);
        (1..=10).for_each(|i| track.go([i as f64 * 0.5, 0.0, 0.0], None, now));
        assert!(track.at(now).at[0] < 0.01);
        assert_eq!(track.at(now + ms(2500)).at[0], 5.0);
    }

    #[test]
    fn only_impossible_speeds_are_leaps() {
        let start = Instant::now();
        let mut track = Track::new([0.0, 90.0, 0.0], None, start);
        let born = track.leaps();
        // Roketli elytra: saniyede 70 blok; arada üç bildirim kayıp.
        for i in [1, 2, 3, 7, 8] {
            track.go(
                [i as f64 * 7.0, 90.0, 0.0],
                None,
                start + ms(1000 + i * 100),
            );
        }
        assert_eq!(track.leaps(), born);
        track.go([500.0, 64.0, 0.0], None, start + ms(1900));
        assert_ne!(track.leaps(), born);
        assert_eq!(track.at(start + ms(1900)).at, [500.0, 64.0, 0.0]);
        // Kısa ışınlanma (kapı, ender incisi) hızlı bir kayma olur.
        let near = track.leaps();
        track.go([506.0, 64.0, 0.0], None, start + ms(2000));
        assert_eq!(track.leaps(), near);
    }

    #[test]
    fn rare_reports_walk_until_the_next_one() {
        let start = Instant::now();
        let mut track = Track::new([0.0, 64.0, 0.0], None, start);
        let mut slowest = f64::MAX;
        for i in 1..=10 {
            let now = start + ms(i * 2000);
            track.report([i as f64 * 8.6, 64.0, 0.0], None, now);
            if i > 2 {
                watch(&track, now, now + ms(2000), |_, v| slowest = slowest.min(v));
            }
        }
        assert!(slowest > 2.5, "{slowest}");
        let far = track.leaps();
        track.report([900.0, 64.0, 0.0], None, start + ms(22_000));
        assert_ne!(track.leaps(), far);
    }

    #[test]
    fn rare_reports_do_not_disturb_the_live_stream() {
        let start = Instant::now();
        let mut track = Track::new([0.0; 3], None, start);
        for i in 1..=10 {
            track.go([i as f64, 0.0, 0.0], None, start + ms(1000 + i * 100));
        }
        let now = start + ms(2010);
        let before = track.at(now);
        track.report([6.0, 0.0, 0.0], None, now);
        assert_eq!(track.at(now), before);
        // Aracı sustu: iki saniyede bir gelen yeniden geçerlidir, geçiş sıçramasızdır.
        let later = start + ms(6000);
        let from = track.at(later).at;
        track.report([14.0, 0.0, 0.0], None, later);
        assert_eq!(track.at(later).at, from);
        assert_eq!(track.at(later + ms(3000)).at[0], 14.0);
    }

    #[test]
    fn sudden_news_never_jerks_the_picture() {
        // Rastgele gecikme ve kayıplarla: ardışık iki kare arası, en hızlı koşudan fazlası olmaz.
        let start = Instant::now();
        let mut track = Track::new([0.0; 3], None, start);
        let (mut luck, mut clock, mut last) = (7_u64, 1000, 0.0);
        for i in 1..400_u64 {
            luck = luck.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            let roll = luck >> 33;
            let next = 1000 + i * 100 + roll % 60;
            while clock < next {
                let x = track.at(start + ms(clock)).at[0];
                assert!((x - last).abs() < 0.16, "{i}: {last} → {x}");
                last = x;
                clock += 8;
            }
            if roll % 9 != 0 {
                let way = (i as f64 * 0.05).sin() * 60.0;
                track.go([way * 0.14, 0.0, 0.0], None, start + ms(next));
            }
        }
    }
}
