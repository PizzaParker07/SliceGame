//! Çalışan sunucunun ölçümleri: arayüze, geçmişe ([`crate::past`]) ve uyarılara.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use slice_proto::{AlarmKind, Alarms, Event, Reply, ServerId, State, Stats};

use crate::{
    Result,
    files::now_ms,
    past::{self, Minute},
    service::{Data, Instance, Service},
};

/// Açılışın ilk dakikasında hız düşük, bellek oynaktır.
const CALM: u64 = 60 * 1000;
const USUAL_WAIT: u32 = 30;
/// Arayüz yokken hız bu arayla sorulur.
const SLOW: Duration = Duration::from_secs(60);
/// Uyarı eşiğine yaklaşınca.
const CLOSER: Duration = Duration::from_secs(10);

#[derive(Default)]
pub struct Gauge {
    minute: Minute,
    speed: Watch,
    memory: Watch,
    /// Son bilinen hız.
    last_speed: Option<f32>,
}

/// Tek bir eşiğin durumu.
#[derive(Default)]
struct Watch {
    /// Değerin öteki tarafa geçtiği an; orada yeterince kalırsa haber olur.
    since: Option<Instant>,
    on: bool,
    value: f32,
}

impl Watch {
    /// `crossed`: eşik aşıldı. `back`: eşikten belirgin uzaklaşıldı. İkisi de değilse değer
    /// arada geziniyordur, hiçbir şey değişmez.
    fn step(&mut self, crossed: bool, back: bool, wait: Duration, now: Instant) -> Option<bool> {
        let leaving = if self.on { back } else { crossed };
        if !leaving {
            self.since = None;
            return None;
        }
        if now.duration_since(*self.since.get_or_insert(now)) < wait {
            return None;
        }
        self.since = None;
        self.on = !self.on;
        Some(self.on)
    }

    /// Eşik kaldırıldı.
    fn drop(&mut self) -> Option<bool> {
        self.since = None;
        std::mem::take(&mut self.on).then_some(false)
    }
}

impl Gauge {
    /// Değişen uyarılar. `calm`: açılışın ilk anları, yeni uyarı verilmez.
    fn judge(
        &mut self,
        alarms: &Alarms,
        stats: &Stats,
        calm: bool,
        now: Instant,
    ) -> Vec<(AlarmKind, bool, f32)> {
        let wait = match alarms.after_seconds {
            0 => USUAL_WAIT,
            seconds => seconds,
        };
        let wait = Duration::from_secs(wait.into());
        let mut news = Vec::new();
        let speed = stats.tps.or(stats.fps);
        self.last_speed = speed;
        match (alarms.speed_below, speed) {
            (None, _) => {
                if let Some(on) = self.speed.drop() {
                    news.push((AlarmKind::Speed, on, self.speed.value));
                }
            }
            // Bilinmiyor: ne uyar ne düzeldi de.
            (Some(_), None) => self.speed.since = None,
            (Some(least), Some(speed)) => {
                self.speed.value = speed;
                let back = speed >= least + (least * 0.05).max(0.5);
                let crossed = speed < least && !calm;
                if let Some(on) = self.speed.step(crossed, back, wait, now) {
                    news.push((AlarmKind::Speed, on, speed));
                }
            }
        }
        let memory = stats.memory_mb as f32;
        self.memory.value = memory;
        let change = match alarms.memory_above_mb.map(|mb| mb as f32) {
            None => self.memory.drop(),
            Some(most) => {
                let crossed = memory > most && !calm;
                (self.memory).step(crossed, memory < most * 0.95, wait, now)
            }
        };
        news.extend(change.map(|on| (AlarmKind::Memory, on, memory)));
        news
    }

    /// Yeni bağlanan arayüze süren uyarılar.
    pub fn active(&self, server: &ServerId) -> Vec<Event> {
        [
            (AlarmKind::Speed, &self.speed),
            (AlarmKind::Memory, &self.memory),
        ]
        .into_iter()
        .filter(|(_, watch)| watch.on)
        .map(|(kind, watch)| Event::Alarm {
            server: server.clone(),
            kind,
            on: true,
            value: watch.value,
        })
        .collect()
    }

    fn near(&self, alarms: &Alarms) -> bool {
        let low = |least: f32| self.last_speed.is_some_and(|speed| speed < least * 1.1);
        self.speed.on || alarms.speed_below.is_some_and(low)
    }
}

fn check(alarms: &Alarms) -> Result<()> {
    if (alarms.speed_below).is_some_and(|n| !(0.1..=1000.0).contains(&n)) {
        return Err("Hız eşiği 0,1 ile 1000 arasında olmalı.".into());
    }
    if alarms.memory_above_mb == Some(0) {
        return Err("Bellek eşiği 0 olamaz.".into());
    }
    if alarms.after_seconds > 3600 {
        return Err("Süre en çok 3600 saniye olabilir.".into());
    }
    Ok(())
}

impl Instance {
    /// Yeni ölçüm; iki saniyede bir gelir.
    pub fn measured(self: &Arc<Self>, stats: Stats) {
        let point = {
            let mut data = self.lock();
            let data: &mut Data = &mut data;
            data.tps = stats.tps;
            let State::Running { since_ms } = data.state else {
                self.send_stats(stats);
                return;
            };
            let calm = now_ms().saturating_sub(since_ms) < CALM;
            let now = Instant::now();
            let news = (data.gauge).judge(&data.record.upkeep.alarms, &stats, calm, now);
            self.send_stats(stats);
            for (kind, on, value) in news {
                self.send(Event::Alarm {
                    server: self.id.clone(),
                    kind,
                    on,
                    value,
                });
            }
            data.gauge.minute.add(&stats, data.players.len(), now)
        };
        self.keep(point);
    }

    fn send_stats(&self, stats: Stats) {
        self.send(Event::Stats {
            server: self.id.clone(),
            stats,
        });
    }

    /// Sunucu kapandı: yarım dakika da yazılır, uyarılar unutulur.
    pub fn stop_measuring(self: &Arc<Self>) {
        let point = std::mem::take(&mut self.lock().gauge).minute.take();
        self.keep(point);
    }

    fn keep(self: &Arc<Self>, point: Option<slice_proto::StatPoint>) {
        let Some(point) = point else { return };
        let instance = self.clone();
        tokio::task::spawn_blocking(move || {
            if let Err(e) = past::append(instance.folder(), &point) {
                eprintln!("{}: ölçüm yazılamadı: {e}", instance.id.0);
            }
        });
    }

    /// Arayüz kapalıyken hızın sorulma aralığı.
    pub fn slow_pace(&self) -> Duration {
        let data = self.lock();
        match data.gauge.near(&data.record.upkeep.alarms) {
            true => CLOSER,
            false => SLOW,
        }
    }
}

impl Service {
    pub(crate) async fn stats_past(&self, server: &ServerId, hours: u32) -> Result<Reply> {
        if !(1..=168).contains(&hours) {
            return Err("1 ile 168 saat arasında istenebilir.".into());
        }
        let instance = self.instance(server)?;
        let read = move || past::read(instance.folder(), hours, now_ms());
        let points = tokio::task::spawn_blocking(read).await;
        Ok(Reply::StatsPast {
            points: points.map_err(|_| "Ölçümler okunamadı.")??,
        })
    }

    pub(crate) fn set_alarms(&self, server: &ServerId, alarms: Alarms) -> Result<Reply> {
        check(&alarms)?;
        let instance = self.instance(server)?;
        let mut data = instance.lock();
        data.record.upkeep.alarms = alarms;
        instance.save(&data.record)?;
        let state = data.state.clone();
        instance.set(&mut data, state);
        Ok(Reply::Done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alarms_do_not_flutter() {
        let alarms = Alarms {
            speed_below: Some(15.0),
            memory_above_mb: Some(1000),
            after_seconds: 10,
        };
        let start = Instant::now();
        let mut gauge = Gauge::default();
        let mut feed = |second: u64, tps: Option<f32>, memory_mb, calm| {
            let stats = Stats {
                tps,
                memory_mb,
                ..Stats::default()
            };
            let news = gauge.judge(&alarms, &stats, calm, start + Duration::from_secs(second));
            news.iter().map(|(k, on, _)| (*k, *on)).collect::<Vec<_>>()
        };
        let speed = AlarmKind::Speed;
        // Açılış ve bilinmeyen hız.
        assert!(feed(0, Some(2.0), 2000, true).is_empty());
        assert!(feed(20, None, 500, false).is_empty());
        assert!(feed(40, None, 500, false).is_empty());
        // Kısa düşüş sayılmaz.
        assert!(feed(50, Some(10.0), 500, false).is_empty());
        assert!(feed(58, Some(16.0), 500, false).is_empty());
        assert!(feed(60, Some(10.0), 500, false).is_empty());
        assert_eq!(feed(70, Some(10.0), 500, false), [(speed, true)]);
        // Eşiğin hemen üstü düzelme değil; kısa düzelme de.
        for second in 72..90 {
            assert!(feed(second, Some(15.3), 500, false).is_empty());
        }
        assert!(feed(90, Some(20.0), 500, false).is_empty());
        assert!(feed(95, Some(14.0), 500, false).is_empty());
        assert!(feed(96, Some(20.0), 500, false).is_empty());
        assert!(feed(100, None, 500, false).is_empty());
        assert!(feed(107, Some(20.0), 500, false).is_empty());
        assert_eq!(feed(117, Some(20.0), 500, false), [(speed, false)]);

        assert!(feed(200, Some(20.0), 1001, false).is_empty());
        let memory = AlarmKind::Memory;
        assert_eq!(feed(210, Some(20.0), 1001, false), [(memory, true)]);
        assert!(feed(250, Some(20.0), 960, false).is_empty());
        assert!(feed(260, Some(20.0), 940, false).is_empty());
        assert_eq!(feed(270, Some(20.0), 940, false), [(memory, false)]);
    }

    #[test]
    fn a_removed_threshold_ends_its_alarm() {
        let mut gauge = Gauge::default();
        let stats = Stats {
            fps: Some(3.0),
            ..Stats::default()
        };
        let alarms = Alarms {
            speed_below: Some(20.0),
            ..Alarms::default()
        };
        let start = Instant::now();
        gauge.judge(&alarms, &stats, false, start);
        // 0 saniye 30 sayılır.
        let early = start + Duration::from_secs(29);
        assert!(gauge.judge(&alarms, &stats, false, early).is_empty());
        let late = start + Duration::from_secs(30);
        let news = gauge.judge(&alarms, &stats, false, late);
        assert_eq!(news, [(AlarmKind::Speed, true, 3.0)]);
        assert_eq!(gauge.active(&ServerId("x".into())).len(), 1);
        let news = gauge.judge(&Alarms::default(), &stats, false, late);
        assert_eq!(news, [(AlarmKind::Speed, false, 3.0)]);
        assert!(check(&alarms).is_ok());
        for bad in [Some(f32::NAN), Some(-1.0), Some(0.0)] {
            let bad = Alarms {
                speed_below: bad,
                ..alarms
            };
            assert!(check(&bad).is_err());
        }
    }
}
