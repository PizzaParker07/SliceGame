//! Planlı yeniden başlatma: ne zaman, oyunculara nasıl duyurulur, neyi bekler.
//!
//! Kaçan yeniden başlatma sonradan yapılmaz, kapalı sunucu açılmaz.

use std::{sync::Arc, time::Duration};

use jiff::{Timestamp, ToSpan, tz::TimeZone};
use serde::{Deserialize, Serialize};
use slice_proto::{Alarms, Game, LineKind, Reply, RestartPlan, ServerId, State};

use crate::{
    Result,
    files::now_ms,
    oldest,
    process::Input,
    service::{Data, Instance, Service},
    wipeplan::{moment, span},
};

const SECOND: u64 = 1000;
const MINUTE: u64 = 60 * SECOND;
/// Bundan çok gecikilmişse (bilgisayar uyumuştur) o seferki atlanır.
const LATE: u64 = MINUTE;
/// Beklenen iş bitince oyunculara tanınan süre.
const AFTER_WAIT: u64 = MINUTE;
/// Planı olmayan sunucuda elle istenen yeniden başlatmanın duyuru dakikaları.
const WARN: [u32; 3] = [10, 5, 1];
/// Sohbete saniyesiyle yazılanlar.
const LAST: [u64; 5] = [10, 5, 3, 2, 1];
const MESSAGE: &str = "Sunucu {dakika} sonra yeniden başlatılacak.";
const TOKEN: &str = "{dakika}";
const LONGEST: usize = 200;

/// Sunucunun kaydındaki bakım ayarları.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Upkeep {
    pub restarts: Option<RestartPlan>,
    /// Bu ana kadarki planlı yeniden başlatmalar atlanır; kullanıcı vazgeçti.
    pub skipped_ms: u64,
    pub alarms: Alarms,
}

/// Süren sayım. Servisle birlikte ölür: elle istenen de kaçırılmış sayılır.
#[derive(Default)]
pub struct Count {
    planned: Option<u64>,
    /// Elle istenen ya da bir işi bekleyen.
    once: Option<u64>,
    /// Elle istenirken söylenen süre; o da duyurulur.
    asked: Option<u32>,
    /// Son duyurulan adım, saniye.
    told: Option<u64>,
    /// Zamanı geldi ama süren işi bekliyor.
    waits: bool,
    /// Arayüzün bildiği.
    shown: Option<u64>,
}

impl Count {
    pub fn at(&self) -> Option<u64> {
        self.once.into_iter().chain(self.planned).min()
    }

    fn clear(&mut self) {
        *self = Self {
            planned: self.planned,
            shown: self.shown,
            ..Self::default()
        };
    }
}

/// `after`'dan sonraki ilk planlı an.
fn next(plan: &RestartPlan, after: u64, zone: &TimeZone) -> Option<u64> {
    let after = Timestamp::from_millisecond(after as i64).ok()?;
    let mut date = after.to_zoned(zone.clone()).date();
    for _ in 0..=8 {
        let day = date.weekday().to_monday_one_offset() as u8;
        if plan.days.is_empty() || plan.days.contains(&day) {
            let times = plan.times.iter();
            let moments = times.filter_map(|(hour, minute)| moment(date, *hour, *minute, zone));
            // Yaz saati iki saati yer değiştirebilir, sıraya güvenilmez.
            if let Some(at) = moments.filter(|at| *at > after).min() {
                return at.as_millisecond().try_into().ok();
            }
        }
        date = date.checked_add(1.day()).ok()?;
    }
    None
}

fn next_here(upkeep: &Upkeep, now: u64) -> Option<u64> {
    let plan = upkeep.restarts.as_ref()?;
    next(plan, now.max(upkeep.skipped_ms), &TimeZone::system())
}

/// Geçerliyse düzenlenmişi.
fn checked(mut plan: RestartPlan) -> Result<RestartPlan> {
    if plan.days.iter().any(|day| !(1..=7).contains(day)) {
        return Err("Gün geçersiz.".into());
    }
    if plan.times.is_empty() || plan.times.len() > 24 {
        return Err("1 ile 24 arasında saat seçin.".into());
    }
    if plan.times.iter().any(|(h, m)| *h > 23 || *m > 59) {
        return Err("Saat geçersiz.".into());
    }
    if plan.warn.len() > 10 || plan.warn.iter().any(|n| !(1..=120).contains(n)) {
        return Err("En çok 10 duyuru, 1 ile 120 dakika kala yapılabilir.".into());
    }
    plan.message = plan.message.trim().to_owned();
    if plan.message.chars().count() > LONGEST || plan.message.chars().any(char::is_control) {
        return Err(format!(
            "Duyuru en çok {LONGEST} karakterlik tek satır olabilir."
        ));
    }
    plan.days.sort_unstable();
    plan.days.dedup();
    plan.times.sort_unstable();
    plan.times.dedup();
    plan.warn.sort_unstable_by(|a, b| b.cmp(a));
    plan.warn.dedup();
    Ok(plan)
}

/// `left` saniye kala söylenecek. Kullanıcı "{dakika} dakika" da yazmış olabilir, yalnız
/// "{dakika}" da. `usual`: kendi yazısı yoksa.
pub(crate) fn words(message: &str, usual: &str, left: u64) -> String {
    let time = match left {
        0..55 => format!("{left} saniye"),
        _ => span(left * SECOND),
    };
    let message = if message.is_empty() { usual } else { message };
    message
        .replace(&format!("{TOKEN} dakika"), &time)
        .replace(TOKEN, &time)
}

/// Duyuru adımları, saniye.
fn steps(warn: &[u32], asked: Option<u32>) -> impl Iterator<Item = u64> {
    let minutes = warn.iter().copied().chain(asked);
    minutes.map(|n| u64::from(n) * 60).chain(LAST)
}

/// Minecraft'ta sohbete yazan komut. Metin JSON'dur: içindeki `@a` ya da tırnak işlemez.
fn chat(version: Option<&str>, text: &str) -> String {
    if oldest::no_tellraw(version) {
        return format!("say {text}");
    }
    format!("tellraw @a {}", component(text, "gold"))
}

fn component(text: &str, color: &str) -> String {
    serde_json::json!({ "text": text, "color": color }).to_string()
}

/// Ekranın ortasındaki sayım.
fn titles(version: Option<&str>, left: u64) -> Vec<String> {
    if oldest::no_title(version) {
        return Vec::new();
    }
    vec![
        "title @a times 0 30 10".into(),
        format!(
            "title @a subtitle {}",
            component("Yeniden başlatılıyor", "gray")
        ),
        format!("title @a title {}", component(&left.to_string(), "gold")),
    ]
}

enum Turn {
    Nothing,
    Say { left: u64, chat: bool },
    Tell(&'static str),
    Restart,
}

/// Bu turda yapılacak. `busy`: yeniden başlatmanın bekleyeceği bir iş var.
fn turn(data: &mut Data, busy: bool, now: u64) -> Turn {
    let running = matches!(data.state, State::Running { .. });
    let upkeep = &mut data.record.upkeep;
    let count = &mut data.count;
    if count.planned.is_none_or(|at| at > now) {
        // Bilgisayarın saat dilimi değişmiş olabilir.
        count.planned = next_here(upkeep, now);
    }
    if !running {
        // Kullanıcı kapattı ya da çöktü: sayım düşer, sunucu açılmaz.
        if count.told.is_some() && count.once.is_none() {
            upkeep.skipped_ms = count.planned.unwrap_or_default();
        }
        count.clear();
        count.planned = next_here(upkeep, now);
        return Turn::Nothing;
    }
    let Some(at) = count.at() else {
        return Turn::Nothing;
    };
    if at > now {
        let left = (at - now).div_ceil(SECOND);
        let warn = match &upkeep.restarts {
            Some(plan) => plan.warn.as_slice(),
            None => &WARN,
        };
        let step = steps(warn, count.asked).filter(|step| left <= *step).min();
        let chat = step.is_some() && count.told != step;
        if chat {
            count.told = step;
        }
        return match chat || left <= LAST[0] {
            true => Turn::Say { left, chat },
            false => Turn::Nothing,
        };
    }
    let waits = count.waits;
    count.clear();
    count.planned = next_here(upkeep, now);
    if busy {
        (count.once, count.waits) = (Some(at), true);
        return match waits {
            true => Turn::Nothing,
            false => Turn::Tell("Yeniden başlatma, süren iş bitince yapılacak."),
        };
    }
    if waits {
        count.once = Some(now + AFTER_WAIT);
        count.asked = Some(1);
        return Turn::Nothing;
    }
    if now - at > LATE {
        return Turn::Nothing;
    }
    Turn::Restart
}

impl Service {
    pub(crate) fn plan_restarts(
        &self,
        server: &ServerId,
        plan: Option<RestartPlan>,
    ) -> Result<Reply> {
        let instance = self.instance(server)?;
        let plan = plan.map(checked).transpose()?;
        let dropped = {
            let mut data = instance.lock();
            let before = data.count.planned;
            data.record.upkeep.restarts = plan;
            data.record.upkeep.skipped_ms = 0;
            instance.save(&data.record)?;
            let planned = next_here(&data.record.upkeep, now_ms());
            data.count.planned = planned;
            // Duyurulmuş yeniden başlatma artık o saatte değil.
            let told = data.count.told.is_some() && data.count.once.is_none();
            let dropped = told && planned != before;
            if dropped {
                data.count.told = None;
            }
            show(&instance, &mut data, true);
            dropped
        };
        if dropped {
            self.tell_dropped(&instance);
        }
        Ok(Reply::Done)
    }

    pub(crate) fn restart_in(&self, server: &ServerId, minutes: u32) -> Result<Reply> {
        if !(1..=120).contains(&minutes) {
            return Err("Süre 1 ile 120 dakika arasında olmalı.".into());
        }
        let instance = self.instance(server)?;
        {
            let mut data = instance.lock();
            if !matches!(data.state, State::Running { .. }) {
                return Err("Sunucu açık değil.".into());
            }
            data.count.clear();
            data.count.once = Some(now_ms() + u64::from(minutes) * MINUTE);
            data.count.asked = Some(minutes);
            show(&instance, &mut data, true);
        }
        Ok(Reply::Done)
    }

    pub(crate) fn cancel_restart(&self, server: &ServerId) -> Result<Reply> {
        let instance = self.instance(server)?;
        let told = {
            let mut data = instance.lock();
            let at = data.count.at();
            let at = at.ok_or("Bekleyen bir yeniden başlatma yok.")?;
            if data.count.planned == Some(at) {
                data.record.upkeep.skipped_ms = at;
                instance.save(&data.record)?;
            }
            let told = data.count.told.is_some() || data.count.waits;
            data.count.clear();
            data.count.planned = next_here(&data.record.upkeep, now_ms());
            show(&instance, &mut data, true);
            told
        };
        if told {
            self.tell_dropped(&instance);
        }
        Ok(Reply::Done)
    }

    fn tell_dropped(&self, instance: &Arc<Instance>) {
        self.tell_all(instance, "Yeniden başlatma iptal edildi.");
        if instance.game == Game::Minecraft && !oldest::no_title(instance.version().as_deref()) {
            self.whisper(instance, vec!["title @a reset".into()]);
        }
    }

    pub async fn keep_restarts(self) {
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            self.restarts_due(now_ms());
        }
    }

    /// `now`: duvar saati.
    pub fn restarts_due(&self, now: u64) {
        for instance in self.all() {
            {
                let data = instance.lock();
                if data.record.upkeep.restarts.is_none() && data.count.at().is_none() {
                    continue;
                }
            }
            // Ötekilerin kilidini alır, bununkinden önce sorulur.
            let shared = instance.game == Game::Rust && self.game_files_busy(&instance.id);
            let (turn, message) = {
                let mut data = instance.lock();
                let skipped = data.record.upkeep.skipped_ms;
                let busy = shared || data.busy.is_some();
                let turn = turn(&mut data, busy, now);
                if data.record.upkeep.skipped_ms != skipped
                    && let Err(e) = instance.save(&data.record)
                {
                    eprintln!("{e}");
                }
                show(&instance, &mut data, false);
                let plan = data.record.upkeep.restarts.as_ref();
                (turn, plan.map(|p| p.message.clone()).unwrap_or_default())
            };
            match turn {
                Turn::Nothing => {}
                Turn::Tell(text) => self.tell_all(&instance, text),
                Turn::Say { left, chat } => {
                    if left <= LAST[0] && instance.game == Game::Minecraft {
                        let version = instance.version();
                        self.whisper(&instance, titles(version.as_deref(), left));
                    }
                    if chat {
                        self.tell_all(&instance, &words(&message, MESSAGE, left));
                    }
                }
                Turn::Restart => {
                    if let Err(e) = self.stop(&instance, true) {
                        let text = format!("Zamanı gelen yeniden başlatma yapılamadı: {e}");
                        instance.say(LineKind::Warn, text);
                    }
                }
            }
        }
    }

    /// Oyundaki herkese yazar; konsolda da görünür.
    pub(crate) fn tell_all(&self, instance: &Arc<Instance>, text: &str) {
        match instance.game {
            // Konsolda oyunun kendi satırı çıkar. Oyun tırnağı ve ters bölüyü ayraç sayar.
            Game::Rust => {
                let text = text.replace('"', "'").replace('\\', "/");
                // Takılan sunucunun yanıtı ötekilerin sayımını bekletmesin.
                let (service, server) = (self.clone(), instance.id.clone());
                tokio::spawn(async move { service.announce(&server, &text).await });
            }
            Game::Minecraft => {
                instance.say(LineKind::Info, format!("Duyuru: {text}"));
                let version = instance.version();
                self.whisper(instance, vec![chat(version.as_deref(), text)]);
            }
        }
    }

    /// Minecraft'a konsolda görünmeyen komutlar. Oyuncu yokken `@a` hata yazdırırdı.
    fn whisper(&self, instance: &Instance, commands: Vec<String>) {
        let data = instance.lock();
        if let Some(input) = data.input.as_ref().filter(|_| !data.players.is_empty()) {
            for command in commands {
                let _ = input.try_send(Input::Whisper(command));
            }
        }
    }
}

/// Sıradaki an değiştiyse arayüze söyler.
fn show(instance: &Instance, data: &mut Data, always: bool) {
    let at = data.count.at();
    if always || data.count.shown != at {
        data.count.shown = at;
        let state = data.state.clone();
        instance.set(data, state);
    }
}

/// Bizim `title` komutlarımızın yanıtı mı? Metinler oyunun `en_us` dosyasındakiler; sonuncusu
/// 1.12 ve öncesinin.
pub fn is_title_reply(text: &str) -> bool {
    [
        "Showing new title for ",
        "Showing new subtitle for ",
        "Changed title display times for ",
        "Reset title options for ",
        "Title command successfully executed",
    ]
    .iter()
    .any(|start| text.starts_with(start))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(days: &[u8], times: &[(u8, u8)]) -> RestartPlan {
        RestartPlan {
            days: days.into(),
            times: times.into(),
            warn: vec![10, 5, 1],
            message: String::new(),
        }
    }

    fn series(plan: &RestartPlan, from: &str, zone: &str, count: usize) -> Vec<String> {
        let zone = TimeZone::get(zone).unwrap();
        let mut at = from.parse::<Timestamp>().unwrap().as_millisecond() as u64;
        let mut found = Vec::new();
        for _ in 0..count {
            at = next(plan, at, &zone).unwrap();
            let shown = Timestamp::from_millisecond(at as i64).unwrap();
            let shown = shown.to_zoned(zone.clone());
            found.push(shown.strftime("%m-%d %H:%M %a").to_string());
        }
        found
    }

    #[test]
    fn the_plan_follows_the_local_clock() {
        // Berlin 28 Mart 2027'de ileri alınır: 02.30 yoktur, 03.30 olur ve 03.00'ten sonradır.
        let daily = plan(&[], &[(2, 30), (3, 0)]);
        assert_eq!(
            series(&daily, "2027-03-27T00:00:00Z", "Europe/Berlin", 5),
            [
                "03-27 02:30 Sat",
                "03-27 03:00 Sat",
                "03-28 03:00 Sun",
                "03-28 03:30 Sun",
                "03-29 02:30 Mon"
            ]
        );
        // Ekimde 02.30 iki kez yaşanır, bir kez yapılır.
        let night = plan(&[], &[(2, 30)]);
        assert_eq!(
            series(&night, "2027-10-30T12:00:00Z", "Europe/Berlin", 2),
            ["10-31 02:30 Sun", "11-01 02:30 Mon"]
        );
        let weekly = plan(&[1, 5], &[(18, 0)]);
        assert_eq!(
            series(&weekly, "2027-01-04T15:00:00Z", "Europe/Istanbul", 3),
            ["01-08 18:00 Fri", "01-11 18:00 Mon", "01-15 18:00 Fri"],
            "tam o an geçmişse sonrakine"
        );
    }

    #[test]
    fn plans_are_checked_and_tidied() {
        let messy = RestartPlan {
            warn: vec![1, 10, 1],
            message: "  Yeniden: {dakika} ".into(),
            ..plan(&[5, 1, 5], &[(18, 0), (6, 0), (18, 0)])
        };
        let tidy = checked(messy).unwrap();
        assert_eq!((tidy.days, tidy.times), (vec![1, 5], vec![(6, 0), (18, 0)]));
        assert_eq!(
            (tidy.warn, tidy.message.as_str()),
            (vec![10, 1], "Yeniden: {dakika}")
        );
        let bad = [
            plan(&[8], &[(1, 0)]),
            plan(&[], &[]),
            plan(&[], &[(24, 0)]),
            RestartPlan {
                warn: vec![0],
                ..plan(&[], &[(1, 0)])
            },
            RestartPlan {
                message: "bir\nstop".into(),
                ..plan(&[], &[(1, 0)])
            },
        ];
        for bad in bad {
            assert!(checked(bad.clone()).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_message_reads_well_and_cannot_run_commands() {
        assert_eq!(
            words("", MESSAGE, 600),
            "Sunucu 10 dakika sonra yeniden başlatılacak."
        );
        assert_eq!(
            words("", MESSAGE, 5),
            "Sunucu 5 saniye sonra yeniden başlatılacak."
        );
        assert_eq!(
            words("{dakika} dakika kaldı", MESSAGE, 300),
            "5 dakika kaldı"
        );
        assert_eq!(
            words("{dakika} dakika kaldı", MESSAGE, 10),
            "10 saniye kaldı"
        );
        let odd = "\"}, @a \\ son";
        let command = chat(Some("26.3"), odd);
        let json = command.strip_prefix("tellraw @a ").unwrap();
        let read: serde_json::Value = serde_json::from_str(json).unwrap();
        assert_eq!(read["text"], odd);
        assert_eq!(chat(Some("1.6.4"), "x"), "say x");
        assert!(titles(Some("1.7.10"), 5).is_empty() && titles(None, 5).len() == 3);
    }
}
