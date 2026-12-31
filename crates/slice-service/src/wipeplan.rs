//! Sıfırlama takvimi: ne zaman, hangi tohumla; yaklaşınca sohbete duyuru.
//!
//! Saat bu bilgisayarın saatidir, yaz saati dahil. Tek ayrık durum `Forced`: Facepunch zorunlu
//! güncellemeyi ayın ilk perşembesi 19.00'da, Londra saatiyle çıkarır.

use std::{sync::Arc, time::Duration};

use jiff::{
    Timestamp, ToSpan,
    civil::{Date, Weekday},
    tz::TimeZone,
};
use slice_proto::{Game, LineKind, Reply, ServerId, State, WipeEvery, WipePlan, WipeSeed};

use crate::{
    Result, facepunch,
    files::now_ms,
    process::Running,
    service::{Instance, Record, Service},
    steam,
    wipe::Intent,
};

const TICK: Duration = Duration::from_secs(10);
const MINUTE: u64 = 60 * 1000;
const HOUR: u64 = 60 * MINUTE;
/// Sohbete bunlar kala yazılır.
const NOTICES: [u64; 4] = [24 * HOUR, HOUR, 10 * MINUTE, MINUTE];
/// Olmayan sıfırlama (yedek alınamadı gibi) bu kadar sonra yeniden denenir.
const RETRY: Duration = Duration::from_secs(30 * 60);
/// Zorunlu güncelleme bu kadar süre çıkmazsa beklenmez.
const LATE_UPDATE: u64 = 6 * HOUR;
/// Bundan yeni yayımlanan yapı, beklenen zorunlu güncellemedir.
const EARLY_UPDATE: u64 = 24 * HOUR;
/// Beklerken Steam'e bakma aralığı.
const LOOK: Duration = Duration::from_secs(5 * 60);

/// O günün o saati. Yaz saatine geçerken olmayan saat bir saat ileri kayar.
pub(crate) fn moment(date: Date, hour: u8, minute: u8, zone: &TimeZone) -> Option<Timestamp> {
    let at = date.at(hour as i8, minute as i8, 0, 0);
    Some(at.to_zoned(zone.clone()).ok()?.timestamp())
}

/// `after`'dan sonraki ilk sıfırlama, ms. `zone`: bu bilgisayarın saat dilimi.
fn next(plan: &WipePlan, after: u64, zone: &TimeZone) -> Option<u64> {
    let forced = plan.every == WipeEvery::Forced;
    let london = || TimeZone::get("Europe/London").ok();
    let (zone, weekday, hour, minute) = if forced {
        (london()?, Weekday::Thursday, 19, 0)
    } else {
        let day = Weekday::from_monday_one_offset(plan.day as i8).ok()?;
        (zone.clone(), day, plan.hour, plan.minute)
    };
    let after = Timestamp::from_millisecond(after as i64).ok()?;
    let mut date = after.to_zoned(zone.clone()).date();
    // En uzun ara: ayın ilk gününden sonraki ayınkine, beş hafta.
    for _ in 0..45 {
        let fits = match plan.every {
            WipeEvery::Weekly => true,
            // Oyunun kendi sayacındaki gibi: ayın birinci, üçüncü ve varsa beşinci haftası.
            WipeEvery::Biweekly => matches!(date.day(), 1..=7 | 15..=21 | 29..),
            WipeEvery::Monthly | WipeEvery::Forced => date.day() <= 7,
        };
        if fits && date.weekday() == weekday {
            let at = moment(date, hour, minute, &zone)?;
            if at > after {
                return at.as_millisecond().try_into().ok();
            }
        }
        date = date.checked_add(1.day()).ok()?;
    }
    None
}

pub fn next_here(plan: &WipePlan, after: u64) -> Option<u64> {
    next(plan, after, &TimeZone::system())
}

/// Oyunun sunucu listesindeki etiketi.
pub fn tag(plan: &WipePlan) -> &'static str {
    match plan.every {
        WipeEvery::Weekly => "weekly",
        WipeEvery::Biweekly => "biweekly",
        WipeEvery::Monthly | WipeEvery::Forced => "monthly",
    }
}

fn check(plan: &WipePlan) -> Result<()> {
    if !(1..=7).contains(&plan.day) || plan.hour > 23 || plan.minute > 59 {
        return Err("Sıfırlama günü ya da saati geçersiz.".into());
    }
    if plan.blueprints_every == Some(0) {
        return Err("Planların sıfırlanma sıklığı en az 1 olmalı.".into());
    }
    if let WipeSeed::List { seeds } = &plan.seed {
        if seeds.is_empty() || seeds.len() > 100 {
            return Err("Tohum listesinde 1 ile 100 arasında tohum olmalı.".into());
        }
        for seed in seeds {
            facepunch::land(Some(seed.trim()), None)?;
        }
    }
    Ok(())
}

/// Sıradaki planlı sıfırlamanın ne yapacağı.
fn intent(record: &Record, plan: &WipePlan) -> Result<Intent> {
    let count = record.wipes;
    let seed = match &plan.seed {
        WipeSeed::Same => record.seed.as_deref(),
        WipeSeed::Random => None,
        // Liste bitince başa döner.
        WipeSeed::List { seeds } => {
            let turn = count as usize % seeds.len().max(1);
            seeds.get(turn).map(String::as_str)
        }
    }
    .map(|seed| seed.trim());
    let (seed, world_size) = facepunch::land(seed, record.world_size)?;
    Ok(Intent {
        blueprints: (plan.blueprints_every)
            .is_some_and(|every| (count + 1).is_multiple_of(every.max(1))),
        seed: seed.to_string(),
        world_size,
        planned: true,
        // Takvim haritayı değiştirmez; hazır harita kalır.
        map: record.map.clone(),
    })
}

/// "24 saat", "10 dakika"
pub(crate) fn span(left: u64) -> String {
    let minutes = ((left + MINUTE / 2) / MINUTE).max(1);
    if minutes < 59 {
        return format!("{minutes} dakika");
    }
    // Turlar arası gecikme "59 dakika" dedirtmesin.
    let hours = (minutes + 1) / 60;
    match minutes.saturating_sub(hours * 60) {
        rest @ 2.. if hours < 3 => format!("{hours} saat {rest} dakika"),
        _ => format!("{hours} saat"),
    }
}

impl Service {
    pub(crate) async fn plan_wipe(
        &self,
        server: &ServerId,
        plan: Option<WipePlan>,
    ) -> Result<Reply> {
        let instance = self.instance(server)?;
        if instance.game != Game::Rust {
            return Err("Sıfırlama yalnızca Rust sunucularında var.".into());
        }
        if let Some(plan) = &plan {
            check(plan)?;
        }
        let at = {
            let mut data = instance.lock();
            data.record.wipe_at = plan.as_ref().and_then(|plan| next_here(plan, now_ms()));
            if data.record.wipe_plan != plan {
                data.record.wipes = 0;
            }
            data.record.wipe_plan = plan;
            data.told = None;
            instance.save(&data.record)?;
            let state = data.state.clone();
            instance.set(&mut data, state);
            data.record.wipe_at
        };
        self.show_timer(server, at).await;
        Ok(Reply::Done)
    }

    /// Oyunun kendi sayacına söyler; açık değilse açılırken söylenir. 0 kapatır.
    async fn show_timer(&self, server: &ServerId, at: Option<u64>) {
        let command = format!(
            "wipetimer.wipeunixtimestampoverride {}",
            at.unwrap_or_default() / 1000
        );
        let _ = self.ask_rust(server, command).await;
    }

    pub async fn keep_wipes(self) {
        let mut tick = tokio::time::interval(TICK);
        // Bilgisayar uyuyup uyanınca kaçan turlar üst üste binmesin.
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            self.wipe_due(now_ms()).await;
        }
    }

    /// `now`: duvar saati. Zamanı geçmiş sıfırlama ne kadar gecikirse geciksin bir kez yapılır.
    pub async fn wipe_due(&self, now: u64) {
        for instance in self.all() {
            let (at, plan, running) = {
                let mut data = instance.lock();
                let Some(plan) = data.record.wipe_plan.clone() else {
                    continue;
                };
                let known = data.record.wipe_at;
                // Bilgisayarın saat dilimi değişmiş olabilir.
                if known.is_none_or(|at| at > now) {
                    let fresh = next_here(&plan, now);
                    if fresh != known {
                        data.record.wipe_at = fresh;
                        if let Err(e) = instance.save(&data.record) {
                            eprintln!("{e}");
                        }
                        let state = data.state.clone();
                        instance.set(&mut data, state);
                    }
                }
                let Some(at) = data.record.wipe_at else {
                    continue;
                };
                (at, plan, matches!(data.state, State::Running { .. }))
            };
            if at > now {
                if running {
                    self.notice(&instance, at - now).await;
                }
                continue;
            }
            if let Err(e) = self.planned_wipe(&instance, &plan, now - at).await {
                let mut data = instance.lock();
                data.wipe_tried = Some(std::time::Instant::now());
                drop(data);
                let text = format!("Zamanı gelen sıfırlama yapılamadı, yeniden denenecek: {e}");
                instance.say(LineKind::Warn, text);
            }
        }
    }

    /// Yaklaşınca duyurur; her eşik bir kez.
    async fn notice(&self, instance: &Arc<Instance>, left: u64) {
        let Some(step) = NOTICES.into_iter().rev().find(|step| left <= *step) else {
            return;
        };
        if instance.lock().told.replace(step) == Some(step) {
            return;
        }
        let text = format!("Sunucu {} sonra sıfırlanacak: yeni dünya.", span(left));
        self.announce(&instance.id, &text).await;
    }

    /// Zamanı geldi. Beklenecek bir şey varsa hiçbir şey yapmadan döner; sonraki tur yine bakar.
    async fn planned_wipe(
        &self,
        instance: &Arc<Instance>,
        plan: &WipePlan,
        late: u64,
    ) -> Result<()> {
        {
            let data = instance.lock();
            let resting = match data.state {
                State::Running { .. } | State::Stopped | State::Crashed { .. } => {
                    !data.orphan.is_some_and(Running::alive)
                }
                _ => false,
            };
            let tried = data.wipe_tried.is_some_and(|at| at.elapsed() < RETRY);
            if !resting || data.busy.is_some() || tried {
                return Ok(());
            }
        }
        if plan.every == WipeEvery::Forced && !self.forced_update_done(instance, late).await? {
            return Ok(());
        }
        let intent = intent(&instance.lock().record, plan)?;
        // Olmazsa (yedek alınamadı gibi) her turda yeniden başlamasın.
        instance.lock().wipe_tried = Some(std::time::Instant::now());
        self.begin_wipe(instance, intent)
    }

    /// Zorunlu güncelleme kuruldu mu? Çıktıysa kurar; bunun için sunucuyu kapatır.
    async fn forced_update_done(&self, instance: &Arc<Instance>, late: u64) -> Result<bool> {
        let Some(installed) = steam::installed(self.home()) else {
            return Err("Oyun dosyaları eksik.".into());
        };
        let looked = instance.lock().looked;
        if looked.is_some_and(|at| at.elapsed() < LOOK) && late < LATE_UPDATE {
            return Ok(false);
        }
        let latest = {
            let Ok(_one) = self.0.steam.try_lock() else {
                return Ok(false);
            };
            self.ask_steam().await
        };
        let latest = match latest {
            Ok(latest) => latest,
            // Steam'e ulaşılamıyorsa da sonsuza dek beklenmez.
            Err(_) => {
                instance.lock().looked = Some(std::time::Instant::now());
                return Ok(late >= LATE_UPDATE);
            }
        };
        if latest.build <= installed {
            let due = now_ms().saturating_sub(late);
            let out = latest.updated_ms >= due.saturating_sub(EARLY_UPDATE);
            let mut data = instance.lock();
            (data.looked, data.updating) = (Some(std::time::Instant::now()), false);
            return Ok(out || late >= LATE_UPDATE);
        }
        // Güncelleme denendi ama sürüm hâlâ eski: sunucu kapalı kalmasın.
        let failed = std::mem::take(&mut instance.lock().updating);
        if failed {
            if std::mem::take(&mut instance.lock().reopen) {
                let _ = self.start(instance);
            }
            return Err("Rust güncellenemedi.".into());
        }
        // Ötekiler açıksa kullanıcının yerine kapatılmaz.
        if let Err(e) = self.others_closed(&instance.id) {
            let mut data = instance.lock();
            data.looked = Some(std::time::Instant::now());
            // Beş dakikada bir bakılır, bir kez söylenir.
            let first = data.told.replace(0) != Some(0);
            drop(data);
            if first {
                let text = format!("Rust'ın yeni sürümü çıktı, sıfırlamadan önce kurulacak. {e}");
                instance.say(LineKind::Warn, text);
            }
            return Ok(false);
        }
        if matches!(instance.lock().state, State::Running { .. }) {
            self.announce(
                &instance.id,
                "Rust güncellendi. Sunucu güncellenip sıfırlanacak.",
            )
            .await;
            tokio::time::sleep(self.config().wipe_notice).await;
            self.stop(instance, false)?;
            instance.lock().reopen = true;
            return Ok(false);
        }
        self.update_rust(&instance.id, None)?;
        instance.lock().updating = true;
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(every: WipeEvery, day: u8, hour: u8) -> WipePlan {
        WipePlan {
            every,
            day,
            hour,
            minute: 0,
            seed: WipeSeed::Same,
            blueprints_every: None,
        }
    }

    /// Arka arkaya sıfırlamalar, verilen dilimin saatiyle.
    fn series(plan: &WipePlan, from: &str, zone: &str, count: usize) -> Vec<String> {
        let zone = TimeZone::get(zone).unwrap();
        let mut at = from.parse::<Timestamp>().unwrap().as_millisecond() as u64;
        let mut found = Vec::new();
        for _ in 0..count {
            at = next(plan, at, &zone).unwrap();
            let shown = Timestamp::from_millisecond(at as i64).unwrap();
            let shown = shown.to_zoned(zone.clone());
            found.push(shown.strftime("%Y-%m-%d %H:%M %a").to_string());
        }
        found
    }

    #[test]
    fn the_calendar_follows_the_local_clock() {
        // Berlin 28 Mart 2027'de ileri alınır; saat yerinde kalmalı.
        let weekly = plan(WipeEvery::Weekly, 5, 20);
        assert_eq!(
            series(&weekly, "2027-03-20T00:00:00Z", "Europe/Berlin", 3),
            [
                "2027-03-26 20:00 Fri",
                "2027-04-02 20:00 Fri",
                "2027-04-09 20:00 Fri"
            ]
        );
        // Olmayan saat (02.30) kaybolmaz.
        let night = WipePlan {
            minute: 30,
            ..plan(WipeEvery::Weekly, 7, 2)
        };
        assert_eq!(
            series(&night, "2027-03-27T00:00:00Z", "Europe/Berlin", 2),
            ["2027-03-28 03:30 Sun", "2027-04-04 02:30 Sun"]
        );
        // Beş haftalı ay: üç hafta boşluk olmaz.
        let biweekly = plan(WipeEvery::Biweekly, 4, 19);
        assert_eq!(
            series(&biweekly, "2027-04-01T00:00:00Z", "Europe/Istanbul", 5),
            [
                "2027-04-01 19:00 Thu",
                "2027-04-15 19:00 Thu",
                "2027-04-29 19:00 Thu",
                "2027-05-06 19:00 Thu",
                "2027-05-20 19:00 Thu"
            ]
        );
        let monthly = plan(WipeEvery::Monthly, 1, 12);
        assert_eq!(
            series(&monthly, "2027-01-04T12:00:00Z", "UTC", 2),
            ["2027-02-01 12:00 Mon", "2027-03-01 12:00 Mon"],
            "tam o an geçmişse sonraki aya"
        );
    }

    /// 19.00 Londra: Türkiye'de kışın 22.00, yazın 21.00. Verilen gün ve saat sayılmaz.
    #[test]
    fn the_forced_day_is_londons() {
        let forced = plan(WipeEvery::Forced, 1, 3);
        assert_eq!(
            series(&forced, "2026-12-30T10:00:00Z", "Europe/Istanbul", 4),
            [
                "2027-01-07 22:00 Thu",
                "2027-02-04 22:00 Thu",
                "2027-03-04 22:00 Thu",
                "2027-04-01 21:00 Thu"
            ]
        );
    }

    #[test]
    fn seeds_and_blueprints_take_turns() {
        let mut record: Record = serde_json::from_str(
            r#"{"name":"Köy","game":"rust","software":"facepunch","port":28015,"slots":10,
                "memory_mb":1,"seed":"9","world_size":2000}"#,
        )
        .unwrap();
        let plan = WipePlan {
            seed: WipeSeed::List {
                seeds: vec!["1".into(), "2".into()],
            },
            blueprints_every: Some(3),
            ..plan(WipeEvery::Weekly, 4, 19)
        };
        let mut seen = Vec::new();
        for wipes in 0..4 {
            record.wipes = wipes;
            let intent = intent(&record, &plan).unwrap();
            assert_eq!(intent.world_size, 2000);
            seen.push((intent.seed, intent.blueprints));
        }
        let wanted = [("1", false), ("2", false), ("1", true), ("2", false)];
        let wanted = wanted.map(|(seed, blueprints)| (seed.to_owned(), blueprints));
        assert_eq!(seen, wanted);
    }

    #[test]
    fn bad_plans_are_refused() {
        let good = plan(WipeEvery::Weekly, 7, 23);
        assert!(check(&good).is_ok());
        for bad in [
            WipePlan {
                day: 0,
                ..good.clone()
            },
            WipePlan {
                day: 8,
                ..good.clone()
            },
            WipePlan {
                hour: 24,
                ..good.clone()
            },
            WipePlan {
                minute: 60,
                ..good.clone()
            },
            WipePlan {
                blueprints_every: Some(0),
                ..good.clone()
            },
            WipePlan {
                seed: WipeSeed::List { seeds: Vec::new() },
                ..good.clone()
            },
            WipePlan {
                seed: WipeSeed::List {
                    seeds: vec!["köy".into()],
                },
                ..good.clone()
            },
        ] {
            assert!(check(&bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_time_left_reads_naturally() {
        for (left, text) in [
            (24 * HOUR, "24 saat"),
            (24 * HOUR - 9000, "24 saat"),
            (HOUR, "1 saat"),
            (HOUR - 9000, "1 saat"),
            (30 * MINUTE, "30 dakika"),
            (90 * MINUTE, "1 saat 30 dakika"),
            (10 * MINUTE - 9000, "10 dakika"),
            (132 * 1000, "2 dakika"),
            (MINUTE - 5000, "1 dakika"),
        ] {
            assert_eq!(span(left), text, "{left}");
        }
    }
}
