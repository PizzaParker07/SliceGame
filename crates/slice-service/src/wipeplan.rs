//! Sıfırlama planları: ne zaman, neler, hangi haritayla; yaklaşınca sohbete duyuru.
//!
//! Saat bu bilgisayarın saatidir, yaz saati dahil. Tek ayrık durum `Forced`: Facepunch zorunlu
//! güncellemeyi ayın ilk perşembesi 19.00'da, Londra saatiyle çıkarır.
//!
//! Zamanı bilgisayar kapalıyken geçen sıfırlama sonradan yapılmaz: oyuncular o saati bilmez.

use std::{
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use jiff::{
    Timestamp, ToSpan,
    civil::{Date, Weekday},
    tz::TimeZone,
};
use serde::{Deserialize, Serialize};
use slice_proto::{
    Game, LineKind, MapChoice, Reply, ServerId, State, WipeEvery, WipeMaps, WipeOutlook, WipeParts,
    WipePlan, WipePreview, WipeState, WipeWhen,
};

use crate::{
    Result, facepunch,
    files::{now_ms, random_hex},
    process::Running,
    restart::words,
    rustmapsource,
    service::{Instance, Record, Service},
    steam,
    wipe::Intent,
    wipefiles::{self, Goes},
};

const LATER: &str = "Zamanı gelen sıfırlama yapılamadı, yeniden denenecek: ";
const TICK: Duration = Duration::from_secs(10);
const MINUTE: u64 = 60 * 1000;
const HOUR: u64 = 60 * MINUTE;
/// İlk kez bundan geç fark edilen sıfırlama kaçmıştır, atlanır.
const GRACE: u64 = 10 * MINUTE;
/// Yapılamayan (yedek alınamadı, başka iş sürüyor) sıfırlama en çok bu kadar beklenir.
const PATIENCE: u64 = HOUR;
/// İki deneme arası.
const RETRY: Duration = Duration::from_secs(10 * 60);
/// Zorunlu güncelleme bu kadar süre çıkmazsa beklenmez.
const LATE_UPDATE: u64 = 6 * HOUR;
/// Bundan yeni yayımlanan yapı, beklenen zorunlu güncellemedir.
const EARLY_UPDATE: u64 = 24 * HOUR;
/// Beklerken Steam'e bakma aralığı.
const LOOK: Duration = Duration::from_secs(5 * 60);
/// Eski kayıttan gelen planın duyuruları; yeni planda da önerilen.
const WARN: [u32; 4] = [24 * 60, 60, 10, 1];
/// Bir haftadan önce söylemek yanlış anlaşılır.
const EARLIEST: u32 = 7 * 24 * 60;
const PLANS: usize = 20;
const MAPS: usize = 100;
const SHOWN: usize = 3;
const MESSAGE: &str = "Sunucu {dakika} sonra sıfırlanacak: yeni dünya.";
const SMALL: &str = "Sunucu {dakika} sonra temizlik için yeniden başlayacak.";

/// Kayıttaki plan ve nerede kaldığı.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Planned {
    pub plan: WipePlan,
    /// Sıradaki an, ms. Plan kapalıysa ya da bir kerelik plan bittiyse `None`.
    #[serde(default)]
    pub at: Option<u64>,
    #[serde(default)]
    pub skipped: Option<u64>,
    #[serde(default)]
    pub done: u32,
    /// Harita listesinde kaçıncıda; liste değişince baştan başlar.
    #[serde(default)]
    pub turn: u32,
}

/// 0.4 ve öncesinin tek takvimi.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OldPlan {
    every: WipeEvery,
    day: u8,
    hour: u8,
    minute: u8,
    seed: OldSeed,
    blueprints_every: Option<u32>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "seed", rename_all = "snake_case")]
enum OldSeed {
    Same,
    Random,
    List { seeds: Vec<String> },
}

/// Süren sıfırlamanın bellekteki hâli.
#[derive(Default)]
pub struct Wiping {
    /// Son duyurulan: hangi an ve kaç dakika kala.
    told: Option<(u64, u32)>,
    /// Zamanında fark edilen an; servis kapanırsa unutulur ve sıfırlama kaçmış sayılır.
    began: Option<u64>,
    tried: Option<Instant>,
    looked: Option<Instant>,
    /// Öteki sunucuların beklendiği söylendi.
    held: bool,
    updating: bool,
    /// Hazır harita iniyor.
    fetching: bool,
}

impl OldPlan {
    pub fn renewed(self, at: Option<u64>, done: u32, size: Option<u32>) -> Planned {
        let maps = match self.seed {
            OldSeed::Same => WipeMaps::Same,
            OldSeed::Random => WipeMaps::Random { size: None },
            OldSeed::List { seeds } => WipeMaps::List {
                maps: (seeds.iter())
                    .filter_map(|seed| {
                        let (seed, size) = facepunch::land(Some(seed.trim()), size).ok()?;
                        let seed = Some(seed as u32);
                        Some(MapChoice::Made { seed, size })
                    })
                    .collect(),
                shuffle: false,
            },
        };
        let plan = WipePlan {
            id: "eski".into(),
            name: "Wipe takvimi".into(),
            about: String::new(),
            on: true,
            when: WipeWhen {
                every: self.every,
                day: self.day,
                hour: self.hour,
                minute: self.minute,
                date: None,
            },
            parts: WipeParts {
                world: true,
                players: false,
                clans: false,
                blueprints_every: self.blueprints_every,
            },
            maps,
            extra: Vec::new(),
            warn: WARN.to_vec(),
            message: String::new(),
        };
        Planned {
            plan,
            at,
            skipped: None,
            done,
            turn: done,
        }
    }
}

impl Planned {
    /// Yapıldı: sıradaki tarihe geçer.
    pub fn carried_out(&mut self, now: u64, due: Option<u64>) {
        self.done += 1;
        self.turn = self.turn.wrapping_add(1);
        // Saat geri alınırsa aynı tarihe ikinci kez kurulmasın.
        // Elle, saatine az kala yapılan da o seferkinin yerine geçer.
        let due = due.or(self.at.filter(|at| *at <= now + GRACE));
        self.advance(now.max(due.unwrap_or_default()));
    }

    fn advance(&mut self, after: u64) {
        if self.plan.when.every == WipeEvery::Once {
            self.plan.on = false;
        }
        self.at = self.next(after);
    }

    /// `after`'dan sonraki; atlanacak olan sayılmaz.
    fn next(&self, after: u64) -> Option<u64> {
        let after = after.max(self.skipped.unwrap_or_default());
        self.plan.on.then(|| next_here(&self.plan.when, after))?
    }

    fn blueprints(&self) -> bool {
        let every = self.plan.parts.blueprints_every;
        every.is_some_and(|every| (self.done + 1).is_multiple_of(every.max(1)))
    }

    fn goes(&self) -> Goes {
        let parts = self.plan.parts;
        Goes {
            world: parts.world,
            players: parts.players,
            clans: parts.clans,
            blueprints: self.blueprints(),
            extra: self.plan.extra.clone(),
        }
    }

    /// Sıradaki harita. Rastgelede tohum boştur. `None`: aynı kalır.
    fn map(&self) -> Option<MapChoice> {
        match &self.plan.maps {
            WipeMaps::Same => None,
            WipeMaps::Random { size } => Some(MapChoice::Made {
                seed: None,
                size: size.unwrap_or_default(),
            }),
            WipeMaps::List { maps, shuffle } => {
                let at = pick(
                    self.turn as usize,
                    maps.len(),
                    shuffle.then_some(&*self.plan.id),
                );
                maps.get(at).cloned()
            }
        }
    }

    fn outlook(&self, record: &Record) -> WipeOutlook {
        let mut next_ms: Vec<u64> = self.at.into_iter().collect();
        while let Some(at) = next_ms.last().and_then(|last| self.next(*last))
            && next_ms.len() < SHOWN
        {
            next_ms.push(at);
        }
        let map = self.plan.parts.world.then(|| {
            let size = made_size(record);
            match self.map() {
                Some(MapChoice::Made { seed, size: 0 }) => MapChoice::Made { seed, size },
                Some(map) => map,
                None => rustmapsource::shown(record),
            }
        });
        WipeOutlook {
            next_ms,
            map,
            blueprints: self.blueprints(),
        }
    }

    pub fn view(&self, record: &Record) -> WipeState {
        WipeState {
            plan: self.plan.clone(),
            outlook: self.outlook(record),
            skipped_ms: self.skipped.filter(|at| *at > now_ms()),
            done: self.done,
        }
    }
}

/// `turn`'üncü sıfırlamanın `count` haritadan hangisini alacağı. `mix` verilirse her turda başka
/// sıra: hepsi bir kez gelir, tur değişirken aynı harita üst üste gelmez.
fn pick(turn: usize, count: usize, mix: Option<&str>) -> usize {
    if count == 0 {
        return 0;
    }
    let Some(mix) = mix.filter(|_| count > 1) else {
        return turn % count;
    };
    let order = |round: usize| {
        let mut state = mix
            .bytes()
            .fold(round as u64 ^ 0x9e37_79b9_7f4a_7c15, |h, b| {
                (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
            });
        let mut order: Vec<usize> = (0..count).collect();
        for i in (1..count).rev() {
            state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut n = state;
            n = (n ^ n >> 30).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            n = (n ^ n >> 27).wrapping_mul(0x94d0_49bb_1331_11eb);
            order.swap(i, ((n ^ n >> 31) % (i as u64 + 1)) as usize);
        }
        order
    };
    // Önceki turun sonu bu turun başıysa baştaki iki harita yer değiştirir; ikiden çokta sonuncusu
    // etkilenmediği için önceki turun sonu yine kendi sırasından okunabilir.
    let mut now = order(turn / count);
    if count == 2 {
        now = order(0);
    } else if turn >= count && order(turn / count - 1)[count - 1] == now[0] {
        now.swap(0, 1);
    }
    now[turn % count]
}

/// O günün o saati. Yaz saatine geçerken olmayan saat bir saat ileri kayar.
pub(crate) fn moment(date: Date, hour: u8, minute: u8, zone: &TimeZone) -> Option<Timestamp> {
    let at = date.at(hour as i8, minute as i8, 0, 0);
    Some(at.to_zoned(zone.clone()).ok()?.timestamp())
}

/// `after`'dan sonraki ilk an, ms. `zone`: bu bilgisayarın saat dilimi.
fn next(when: &WipeWhen, after: u64, zone: &TimeZone) -> Option<u64> {
    if when.every == WipeEvery::Once {
        let (year, month, day) = when.date?;
        let date = Date::new(year, month as i8, day as i8).ok()?;
        let at = moment(date, when.hour, when.minute, zone)?;
        let at: u64 = at.as_millisecond().try_into().ok()?;
        return (at > after).then_some(at);
    }
    let forced = when.every == WipeEvery::Forced;
    let london = || TimeZone::get("Europe/London").ok();
    let (zone, weekday, hour, minute) = if forced {
        (london()?, Weekday::Thursday, 19, 0)
    } else {
        let day = Weekday::from_monday_one_offset(when.day as i8).ok()?;
        (zone.clone(), day, when.hour, when.minute)
    };
    let after = Timestamp::from_millisecond(after as i64).ok()?;
    let mut date = after.to_zoned(zone.clone()).date();
    // En uzun ara: ayın ilk gününden sonraki ayınkine, beş hafta.
    for _ in 0..45 {
        let fits = match when.every {
            WipeEvery::Weekly => true,
            // Oyunun kendi sayacındaki gibi: ayın birinci, üçüncü ve varsa beşinci haftası.
            WipeEvery::Biweekly => matches!(date.day(), 1..=7 | 15..=21 | 29..),
            WipeEvery::Monthly | WipeEvery::Forced => date.day() <= 7,
            WipeEvery::Once => false,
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

fn next_here(when: &WipeWhen, after: u64) -> Option<u64> {
    next(when, after, &TimeZone::system())
}

/// Dünyayı silen sıradaki plan: oyunun sayacında ve sunucu listesinde görünür.
pub fn next_world(record: &Record) -> Option<(u64, WipeEvery)> {
    let world = record.wipe_plans.iter().filter(|p| p.plan.parts.world);
    let times = world.filter_map(|p| Some((p.at?, p.plan.when.every)));
    times.min_by_key(|(at, _)| *at)
}

/// Oyunun sunucu listesindeki etiketi.
pub fn tag(every: WipeEvery) -> Option<&'static str> {
    match every {
        WipeEvery::Weekly => Some("weekly"),
        WipeEvery::Biweekly => Some("biweekly"),
        WipeEvery::Monthly | WipeEvery::Forced => Some("monthly"),
        WipeEvery::Once => None,
    }
}

fn line(text: &str, most: usize, what: &str) -> Result<String> {
    let text = text.trim();
    if text.chars().count() > most || text.chars().any(char::is_control) {
        return Err(format!(
            "{what} en çok {most} karakterlik tek satır olabilir."
        ));
    }
    Ok(text.to_owned())
}

/// Geçerliyse düzenlenmişi.
fn checked(mut plan: WipePlan) -> Result<WipePlan> {
    plan.name = line(&plan.name, 40, "Planın adı")?;
    if plan.name.is_empty() {
        return Err("Plana bir ad ver.".into());
    }
    plan.about = line(&plan.about, 200, "Açıklama")?;
    plan.message = line(&plan.message, 200, "Duyuru")?;
    let when = &plan.when;
    if !(1..=7).contains(&when.day) || when.hour > 23 || when.minute > 59 {
        return Err("Sıfırlama günü ya da saati geçersiz.".into());
    }
    if when.every == WipeEvery::Once {
        let date = when.date.ok_or("Bir tarih seç.")?;
        Date::new(date.0, date.1 as i8, date.2 as i8).map_err(|_| "Tarih geçersiz.")?;
    }
    if plan.parts.blueprints_every == Some(0) {
        return Err("Planların silinme sıklığı en az 1 olmalı.".into());
    }
    plan.extra = wipefiles::checked(&plan.extra)?;
    let parts = plan.parts;
    let any = parts.world || parts.players || parts.clans || parts.blueprints_every.is_some();
    if !any && plan.extra.is_empty() {
        return Err("Silinecek en az bir şey seç.".into());
    }
    match &plan.maps {
        WipeMaps::Same => {}
        WipeMaps::Random { size } => drop(facepunch::land(None, *size)?),
        WipeMaps::List { maps, .. } => {
            if parts.world && maps.is_empty() || maps.len() > MAPS {
                return Err(format!("Listede 1 ile {MAPS} arasında harita olmalı."));
            }
            maps.iter().try_for_each(check_choice)?;
        }
    }
    if plan.warn.len() > 10 || plan.warn.iter().any(|n| !(1..=EARLIEST).contains(n)) {
        return Err("En çok 10 duyuru, 1 dakika ile 7 gün kala yapılabilir.".into());
    }
    plan.warn.sort_unstable_by(|a, b| b.cmp(a));
    plan.warn.dedup();
    Ok(plan)
}

/// Yazılışına bakar; hazır haritanın içi sıfırlamadan hemen önce denetlenir.
fn check_choice(map: &MapChoice) -> Result<()> {
    match map {
        MapChoice::Made { seed, size } => {
            let seed = seed.map(|seed| seed.to_string());
            facepunch::land(seed.as_deref(), Some(*size)).map(drop)
        }
        MapChoice::Url { url } => rustmapsource::check_address(url),
        MapChoice::File { path } => {
            let path = Path::new(path);
            let map = (path.extension()).is_some_and(|end| end.eq_ignore_ascii_case("map"));
            if !path.is_absolute() || !map {
                return Err("Harita, bu bilgisayardaki bir .map dosyası olmalı.".into());
            }
            Ok(())
        }
    }
}

/// Aynı anda yapılacak planların toplam işi ve gelecek harita; `None`: harita kalır. Harita,
/// dünyayı silen ilk planındır.
fn intent(record: &Record, group: &[&Planned]) -> (Intent, Option<MapChoice>) {
    let mut goes = Goes::default();
    for planned in group {
        goes.join(planned.goes());
    }
    let world = group.iter().find(|p| p.plan.parts.world);
    let map = world.and_then(|p| p.map()).map(|map| match map {
        MapChoice::Made { seed, size: 0 } => MapChoice::Made {
            seed,
            size: made_size(record),
        },
        map => map,
    });
    let intent = Intent {
        goes,
        seed: record.seed.clone().unwrap_or_default(),
        world_size: record.world_size.unwrap_or(facepunch::USUAL_SIZE),
        map: record.map.clone(),
        plans: group.iter().map(|p| p.plan.id.clone()).collect(),
        due: None,
    };
    (intent, map)
}

/// Şimdiki boy; hazır haritanınki üretilemeyecek kadar küçük ya da büyükse sınıra çekilir.
fn made_size(record: &Record) -> u32 {
    let size = record.world_size.unwrap_or(facepunch::USUAL_SIZE);
    size.clamp(*facepunch::SIZES.start(), *facepunch::SIZES.end())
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

/// Tarihleri tazeler. Sıradaki an ve sunucu açık mı; açık plan yoksa `None`.
fn soonest(instance: &Arc<Instance>, now: u64) -> Option<(u64, bool)> {
    let mut data = instance.lock();
    let mut changed = false;
    for planned in &mut data.record.wipe_plans {
        // Bilgisayarın saat dilimi değişmiş olabilir. Zamanı gelmiş olan yerinde kalır.
        if planned.at.is_none_or(|at| at > now) {
            let fresh = planned.next(now);
            changed |= fresh != planned.at;
            planned.at = fresh;
        }
    }
    if changed && let Err(e) = keep(instance, &mut data) {
        eprintln!("{e}");
    }
    let at = data.record.wipe_plans.iter().filter_map(|p| p.at).min()?;
    Some((at, matches!(data.state, State::Running { .. })))
}

fn keep(instance: &Instance, data: &mut crate::service::Data) -> Result<()> {
    instance.save(&data.record)?;
    let state = data.state.clone();
    instance.set(data, state);
    Ok(())
}

/// Zamanı gelenler, önce gelen önde: sunucu ikinci kez kapanmasın diye birlikte yapılır.
fn due_plans(record: &Record, now: u64) -> Vec<Planned> {
    let due = record.wipe_plans.iter();
    let mut due: Vec<Planned> = due
        .filter(|p| p.at.is_some_and(|at| at <= now))
        .cloned()
        .collect();
    due.sort_by_key(|p| p.at);
    due
}

/// Zamanı kaçanları sıradaki tarihe geçirir.
fn miss(instance: &Instance, now: u64, tried: bool) -> Result<()> {
    let names = {
        let mut data = instance.lock();
        let mut names = Vec::new();
        for planned in &mut data.record.wipe_plans {
            if planned.at.is_some_and(|at| at <= now) {
                names.push(planned.plan.name.clone());
                planned.advance(now);
            }
        }
        data.wiping = Wiping::default();
        keep(instance, &mut data)?;
        names.join(", ")
    };
    let why = if tried {
        "bir saat içinde yapılamadı"
    } else {
        "bilgisayar ya da SliceGame kapalıyken geçti"
    };
    let text = format!("Sıfırlama atlandı ({names}): zamanı {why}. Dünyaya dokunulmadı.");
    instance.say(LineKind::Warn, text);
    Ok(())
}

impl Service {
    fn wipe_home(&self, server: &ServerId) -> Result<Arc<Instance>> {
        let instance = self.instance(server)?;
        if instance.game != Game::Rust {
            return Err("Sıfırlama yalnızca Rust sunucularında var.".into());
        }
        Ok(instance)
    }

    /// Planları değiştirir, kaydeder ve duyurur.
    async fn change_wipes(
        &self,
        instance: &Arc<Instance>,
        change: impl FnOnce(&mut Vec<Planned>) -> Result<()>,
    ) -> Result<Reply> {
        let (before, after) = {
            let mut data = instance.lock();
            let before = next_world(&data.record);
            let mut record = data.record.clone();
            change(&mut record.wipe_plans)?;
            instance.save(&record)?;
            data.record = record;
            let state = data.state.clone();
            instance.set(&mut data, state);
            (before, next_world(&data.record))
        };
        if before != after {
            self.show_timer(&instance.id, after.map(|(at, _)| at)).await;
        }
        Ok(Reply::Done)
    }

    pub(crate) async fn save_wipe(&self, server: &ServerId, plan: WipePlan) -> Result<Reply> {
        let instance = self.wipe_home(server)?;
        let mut plan = checked(plan)?;
        self.change_wipes(&instance, |all| {
            let old = all.iter().position(|p| p.plan.id == plan.id);
            let mut planned = match old {
                _ if plan.id.is_empty() => {
                    if all.len() >= PLANS {
                        return Err(format!("En çok {PLANS} plan olabilir."));
                    }
                    plan.id = random_hex(4)?;
                    all.push(Planned {
                        plan: plan.clone(),
                        at: None,
                        skipped: None,
                        done: 0,
                        turn: 0,
                    });
                    all[all.len() - 1].clone()
                }
                Some(at) => all[at].clone(),
                None => return Err("Bu plan silinmiş.".into()),
            };
            if planned.plan.maps != plan.maps {
                planned.turn = 0;
            }
            if planned.plan.when != plan.when {
                planned.skipped = None;
            }
            planned.plan = plan;
            planned.at = planned.next(now_ms());
            if planned.plan.on && planned.at.is_none() {
                return Err("Seçtiğin tarih geçmiş.".into());
            }
            let at = old.unwrap_or(all.len() - 1);
            all[at] = planned;
            Ok(())
        })
        .await
    }

    pub(crate) async fn delete_wipe(&self, server: &ServerId, id: &str) -> Result<Reply> {
        let instance = self.wipe_home(server)?;
        self.change_wipes(&instance, |all| {
            all.retain(|p| p.plan.id != id);
            Ok(())
        })
        .await
    }

    pub(crate) async fn skip_wipe(&self, server: &ServerId, id: &str, skip: bool) -> Result<Reply> {
        let instance = self.wipe_home(server)?;
        self.change_wipes(&instance, |all| {
            let planned = all.iter_mut().find(|p| p.plan.id == id);
            let planned = planned.ok_or("Bu plan silinmiş.")?;
            if skip {
                planned.skipped = Some(planned.at.ok_or("Bu planın sıradaki tarihi yok.")?);
            } else {
                planned.skipped = None;
            }
            planned.at = planned.next(now_ms());
            Ok(())
        })
        .await
    }

    /// Planı şimdi yapar.
    pub(crate) async fn run_wipe(&self, server: &ServerId, id: &str) -> Result<Reply> {
        self.not_closing()?;
        let instance = self.wipe_home(server)?;
        let (intent, map) = {
            let data = instance.lock();
            let planned = data.record.wipe_plans.iter().find(|p| p.plan.id == id);
            intent(&data.record, &[planned.ok_or("Bu plan silinmiş.")?])
        };
        if intent.goes.nothing() {
            return Err(
                "Bu plan bu sefer bir şey silmiyor: öğrenilen planların sırası gelmedi.".into(),
            );
        }
        let intent = self.with_map(&instance, intent, map).await?;
        self.begin_wipe(&instance, intent)?;
        Ok(Reply::Done)
    }

    /// Yeni haritayı hazırlar; hazır harita indirilip denetlenir. Olmazsa sıfırlama da olmaz.
    async fn with_map(
        &self,
        instance: &Instance,
        intent: Intent,
        map: Option<MapChoice>,
    ) -> Result<Intent> {
        let Some(map) = map else { return Ok(intent) };
        let new = self.map_intent(instance, map, false).await?;
        Ok(Intent {
            seed: new.seed,
            world_size: new.world_size,
            map: new.map,
            ..intent
        })
    }

    /// Yalnızca bakar ve sayar.
    pub(crate) async fn preview_wipe(&self, server: &ServerId, plan: WipePlan) -> Result<Reply> {
        let instance = self.wipe_home(server)?;
        let plan = checked(plan)?;
        let (planned, outlook) = {
            let data = instance.lock();
            let old = data.record.wipe_plans.iter().find(|p| p.plan.id == plan.id);
            let mut planned = Planned {
                turn: old
                    .filter(|p| p.plan.maps == plan.maps)
                    .map_or(0, |p| p.turn),
                skipped: old
                    .filter(|p| p.plan.when == plan.when)
                    .and_then(|p| p.skipped),
                done: old.map_or(0, |p| p.done),
                at: None,
                plan,
            };
            planned.plan.on = true;
            planned.at = planned.next(now_ms());
            let outlook = planned.outlook(&data.record);
            (planned, outlook)
        };
        let look = move || {
            let found = wipefiles::find(instance.folder(), &planned.goes())?;
            Ok::<_, String>(wipefiles::groups(instance.folder(), &found))
        };
        let groups = tokio::task::spawn_blocking(look).await;
        let groups = groups.map_err(|_| "Dosyalar sayılamadı.")??;
        let preview = WipePreview { groups, outlook };
        Ok(Reply::WipePreview { preview })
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

    /// `now`: duvar saati.
    pub async fn wipe_due(&self, now: u64) {
        for instance in self.all() {
            let Some((at, running)) = soonest(&instance, now) else {
                continue;
            };
            if at > now {
                if running {
                    self.notice(&instance, at, now).await;
                }
                continue;
            }
            if let Err(e) = self.planned_wipe(&instance, at, now).await {
                instance.lock().wiping.tried = Some(Instant::now());
                instance.say(LineKind::Warn, format!("{LATER}{e}"));
            }
        }
    }

    /// Yaklaşınca duyurur; her eşik bir kez.
    async fn notice(&self, instance: &Arc<Instance>, at: u64, now: u64) {
        let text = {
            let mut data = instance.lock();
            let due = data.record.wipe_plans.iter().filter(|p| p.at == Some(at));
            // Aynı ana düşenlerde dünyayı silenin sözü geçer.
            let Some(first) = due.max_by_key(|p| p.plan.parts.world) else {
                return;
            };
            let left = at - now;
            let warn = first.plan.warn.iter().copied();
            let Some(step) = warn.filter(|n| left <= u64::from(*n) * MINUTE).min() else {
                return;
            };
            let usual = if first.plan.parts.world {
                MESSAGE
            } else {
                SMALL
            };
            let text = words(&first.plan.message, usual, left.div_ceil(1000));
            if data.wiping.told.replace((at, step)) == Some((at, step)) {
                return;
            }
            text
        };
        self.announce(&instance.id, &text).await;
    }

    /// Zamanı geldi. Beklenecek bir şey varsa hiçbir şey yapmadan döner; sonraki tur yine bakar.
    async fn planned_wipe(&self, instance: &Arc<Instance>, at: u64, now: u64) -> Result<()> {
        let late = now - at;
        let forced = {
            let mut data = instance.lock();
            let due = data.record.wipe_plans.iter().filter(|p| p.at == Some(at));
            let forced = due.clone().any(|p| p.plan.when.every == WipeEvery::Forced);
            let resting = match data.state {
                State::Running { .. } | State::Stopped | State::Crashed { .. } => {
                    !data.orphan.is_some_and(Running::alive)
                }
                _ => false,
            };
            let working = data.busy.is_some() || data.wiping.updating || data.wiping.fetching;
            let seen = data.wiping.began == Some(at);
            let most = PATIENCE + if forced { LATE_UPDATE } else { 0 };
            if !seen && late > GRACE || seen && late > most && !working {
                drop(data);
                return miss(instance, now, seen);
            }
            data.wiping.began = Some(at);
            let tried = data.wiping.tried.is_some_and(|at| at.elapsed() < RETRY);
            if !resting || data.busy.is_some() || data.wiping.fetching || tried {
                return Ok(());
            }
            forced
        };
        if forced && !self.forced_update_done(instance, late).await? {
            return Ok(());
        }
        let (group, intent, map) = {
            let data = instance.lock();
            let group = due_plans(&data.record, now);
            let (intent, map) = intent(&data.record, &group.iter().collect::<Vec<_>>());
            let due = Some(at);
            (group, Intent { due, ..intent }, map)
        };
        if intent.goes.nothing() {
            // Yalnız öğrenilen planları silen planın sırası gelmedi: sayılır, sunucuya dokunulmaz.
            let mut data = instance.lock();
            for planned in &mut data.record.wipe_plans {
                if intent.plans.contains(&planned.plan.id) {
                    planned.carried_out(now, intent.due);
                }
            }
            return keep(instance, &mut data);
        }
        // Olmazsa (yedek alınamadı gibi) her turda yeniden başlamasın.
        instance.lock().wiping.tried = Some(Instant::now());
        if map
            .as_ref()
            .is_none_or(|map| matches!(map, MapChoice::Made { .. }))
        {
            let intent = self.with_map(instance, intent, map).await?;
            return self.begin_wipe(instance, intent);
        }
        // İnme uzun sürebilir; öteki sunucuların saati beklemesin.
        instance.lock().wiping.fetching = true;
        let (service, instance) = (self.clone(), instance.clone());
        tokio::spawn(async move {
            let ready = service.with_map(&instance, intent, map).await;
            let result = {
                let mut data = instance.lock();
                data.wiping.fetching = false;
                data.wiping.tried = Some(Instant::now());
                // Bu arada plan değişti, silindi ya da atlandıysa eskisi yapılmaz.
                if due_plans(&data.record, now) != group {
                    data.wiping.tried = None;
                    return;
                }
                ready
            };
            if let Err(e) = result.and_then(|intent| service.begin_wipe(&instance, intent)) {
                instance.say(LineKind::Warn, format!("{LATER}{e}"));
            }
        });
        Ok(())
    }

    /// Zorunlu güncelleme kuruldu mu? Çıktıysa kurar; bunun için sunucuyu kapatır.
    async fn forced_update_done(&self, instance: &Arc<Instance>, late: u64) -> Result<bool> {
        let Some(installed) = steam::installed(self.home()) else {
            return Err("Oyun dosyaları eksik.".into());
        };
        let looked = instance.lock().wiping.looked;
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
                instance.lock().wiping.looked = Some(Instant::now());
                return Ok(late >= LATE_UPDATE);
            }
        };
        if latest.build <= installed {
            let due = now_ms().saturating_sub(late);
            let out = latest.updated_ms >= due.saturating_sub(EARLY_UPDATE);
            let mut data = instance.lock();
            (data.wiping.looked, data.wiping.updating) = (Some(Instant::now()), false);
            return Ok(out || late >= LATE_UPDATE);
        }
        // Güncelleme denendi ama sürüm hâlâ eski: sunucu kapalı kalmasın.
        let failed = std::mem::take(&mut instance.lock().wiping.updating);
        if failed {
            if std::mem::take(&mut instance.lock().reopen) {
                let _ = self.start(instance);
            }
            return Err("Rust güncellenemedi.".into());
        }
        // Ötekiler açıksa kullanıcının yerine kapatılmaz.
        if let Err(e) = self.others_closed(&instance.id) {
            let mut data = instance.lock();
            data.wiping.looked = Some(Instant::now());
            // Beş dakikada bir bakılır, bir kez söylenir.
            let first = !std::mem::replace(&mut data.wiping.held, true);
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
        instance.lock().wiping.updating = true;
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn when(every: WipeEvery, day: u8, hour: u8) -> WipeWhen {
        WipeWhen {
            every,
            day,
            hour,
            minute: 0,
            date: None,
        }
    }

    fn plan(every: WipeEvery) -> WipePlan {
        WipePlan {
            id: "a".into(),
            name: "Haftalık".into(),
            about: String::new(),
            on: true,
            when: when(every, 4, 19),
            parts: WipeParts {
                world: true,
                ..WipeParts::default()
            },
            maps: WipeMaps::Same,
            extra: Vec::new(),
            warn: vec![60, 10],
            message: String::new(),
        }
    }

    fn planned(plan: WipePlan) -> Planned {
        Planned {
            plan,
            at: None,
            skipped: None,
            done: 0,
            turn: 0,
        }
    }

    fn record(extra: &str) -> Record {
        let text = format!(
            r#"{{"name":"Köy","game":"rust","software":"facepunch","port":28015,"slots":10,
                "memory_mb":1,"seed":"9","world_size":2000{extra}}}"#
        );
        serde_json::from_str(&text).unwrap()
    }

    fn made(seed: u32, size: u32) -> MapChoice {
        MapChoice::Made {
            seed: Some(seed),
            size,
        }
    }

    /// Arka arkaya sıfırlamalar, verilen dilimin saatiyle.
    fn series(when: &WipeWhen, from: &str, zone: &str, count: usize) -> Vec<String> {
        let zone = TimeZone::get(zone).unwrap();
        let mut at = from.parse::<Timestamp>().unwrap().as_millisecond() as u64;
        let mut found = Vec::new();
        for _ in 0..count {
            let Some(next) = next(when, at, &zone) else {
                break;
            };
            at = next;
            let shown = Timestamp::from_millisecond(at as i64).unwrap();
            let shown = shown.to_zoned(zone.clone());
            found.push(shown.strftime("%Y-%m-%d %H:%M %a").to_string());
        }
        found
    }

    #[test]
    fn the_calendar_follows_the_local_clock() {
        // Berlin 28 Mart 2027'de ileri alınır; saat yerinde kalmalı.
        let weekly = when(WipeEvery::Weekly, 5, 20);
        assert_eq!(
            series(&weekly, "2027-03-20T00:00:00Z", "Europe/Berlin", 3),
            [
                "2027-03-26 20:00 Fri",
                "2027-04-02 20:00 Fri",
                "2027-04-09 20:00 Fri"
            ]
        );
        // Olmayan saat (02.30) kaybolmaz.
        let night = WipeWhen {
            minute: 30,
            ..when(WipeEvery::Weekly, 7, 2)
        };
        assert_eq!(
            series(&night, "2027-03-27T00:00:00Z", "Europe/Berlin", 2),
            ["2027-03-28 03:30 Sun", "2027-04-04 02:30 Sun"]
        );
        // Beş haftalı ay: üç hafta boşluk olmaz.
        let biweekly = when(WipeEvery::Biweekly, 4, 19);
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
        let monthly = when(WipeEvery::Monthly, 1, 12);
        assert_eq!(
            series(&monthly, "2027-01-04T12:00:00Z", "UTC", 2),
            ["2027-02-01 12:00 Mon", "2027-03-01 12:00 Mon"],
            "tam o an geçmişse sonraki aya"
        );
        // Bir kez; saat dilimine göre, geri alınan saatte ilk 02.30.
        let once = WipeWhen {
            minute: 30,
            date: Some((2027, 10, 31)),
            ..when(WipeEvery::Once, 1, 2)
        };
        let start = "2027-10-01T00:00:00Z";
        let wanted = ["2027-10-31 02:30 Sun"];
        assert_eq!(series(&once, start, "Europe/Berlin", 3), wanted);
        let zone = TimeZone::get("Europe/Berlin").unwrap();
        let at = next(&once, 0, &zone).unwrap() as i64;
        let at = Timestamp::from_millisecond(at).unwrap();
        assert_eq!(at.to_string(), "2027-10-31T00:30:00Z");
    }

    /// 19.00 Londra: Türkiye'de kışın 22.00, yazın 21.00. Verilen gün ve saat sayılmaz.
    #[test]
    fn the_forced_day_is_londons() {
        let forced = when(WipeEvery::Forced, 1, 3);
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
    fn maps_and_blueprints_take_turns() {
        let record = record("");
        let mut one = planned(WipePlan {
            maps: WipeMaps::List {
                maps: vec![
                    made(1, 3000),
                    made(2, 4000),
                    MapChoice::Url {
                        url: "https://a.b/ada.map".into(),
                    },
                ],
                shuffle: false,
            },
            parts: WipeParts {
                world: true,
                blueprints_every: Some(3),
                ..WipeParts::default()
            },
            ..plan(WipeEvery::Weekly)
        });
        let mut seen = Vec::new();
        for _ in 0..4 {
            let (intent, map) = intent(&record, &[&one]);
            let outlook = one.outlook(&record);
            assert_eq!(
                outlook.blueprints, intent.goes.blueprints,
                "söylenen yapılır"
            );
            assert_eq!(outlook.map, map);
            seen.push((map.unwrap(), intent.goes.blueprints));
            one.carried_out(0, None);
        }
        let url = "https://a.b/ada.map".into();
        let wanted = [
            (made(1, 3000), false),
            (made(2, 4000), false),
            (MapChoice::Url { url }, true),
            (made(1, 3000), false),
        ];
        assert_eq!(seen, wanted);

        // Boy verilmemişse aynı kalır, tohum o an seçilir.
        one.plan.maps = WipeMaps::Random { size: None };
        let mut record = record;
        for (now, size) in [(2000, 2000), (8000, 6000)] {
            record.world_size = Some(now);
            let random = Some(MapChoice::Made { seed: None, size });
            assert_eq!(one.outlook(&record).map, random);
            assert_eq!(intent(&record, &[&one]).1, random);
        }
        // Aynı kalan hazır harita üretilene dönmez.
        record.map = Some(rustmapsource::Source::Url("https://a.b/ada.map".into()));
        one.plan.maps = WipeMaps::Same;
        let (same, map) = intent(&record, &[&one]);
        assert_eq!((map, same.map), (None, record.map.clone()));
        assert!(matches!(
            one.outlook(&record).map,
            Some(MapChoice::Url { .. })
        ));
    }

    #[test]
    fn a_shuffled_list_shows_every_map_once_a_round() {
        for count in 1..8 {
            let turns: Vec<_> = (0..count * 20)
                .map(|t| pick(t, count, Some("köy")))
                .collect();
            for round in turns.chunks(count) {
                let mut round = round.to_vec();
                round.sort_unstable();
                assert_eq!(round, (0..count).collect::<Vec<_>>());
            }
            assert!(
                count == 1 || turns.windows(2).all(|two| two[0] != two[1]),
                "{count}"
            );
        }
        let order = |id| (0..30).map(|t| pick(t, 5, Some(id))).collect::<Vec<_>>();
        assert_eq!(order("a"), order("a"));
        assert_ne!(order("a"), order("b"));
        assert_ne!(order("a")[..5], order("a")[5..10]);
        assert_eq!(pick(3, 0, None), 0);
    }

    #[test]
    fn plans_at_the_same_time_are_done_together() {
        let record = record("");
        let world = planned(WipePlan {
            maps: WipeMaps::List {
                maps: vec![made(5, 1000)],
                shuffle: false,
            },
            ..plan(WipeEvery::Weekly)
        });
        let small = planned(WipePlan {
            id: "b".into(),
            parts: WipeParts {
                blueprints_every: Some(1),
                ..WipeParts::default()
            },
            extra: vec!["oxide/data/Kits.json".into()],
            maps: WipeMaps::Random { size: Some(6000) },
            ..plan(WipeEvery::Monthly)
        });
        let (both, map) = intent(&record, &[&small, &world]);
        assert!(both.goes.world && both.goes.blueprints && both.goes.extra.len() == 1);
        assert_eq!(map, Some(made(5, 1000)));
        assert_eq!(both.plans, ["b", "a"]);
        assert_eq!(small.outlook(&record).map, None);
        // Dünyayı silmeyen plan haritayı değiştirmez.
        assert_eq!(intent(&record, &[&small]).1, None);
    }

    #[test]
    fn the_old_calendar_becomes_a_plan() {
        let old = r#","wipe_plan":{"every":"biweekly","day":5,"hour":20,"minute":30,
            "seed":{"seed":"list","seeds":["11"," 22"]},"blueprints_every":4},
            "wipe_at":1893456000000,"wipes":3"#;
        let mut record = record(old);
        record.renew_old_plan();
        let [one] = &record.wipe_plans[..] else {
            panic!("{:?}", record.wipe_plans)
        };
        assert_eq!((one.at, one.done), (Some(1_893_456_000_000), 3));
        assert!(one.plan.on && one.plan.parts.world);
        assert_eq!(one.plan.when.minute, 30);
        assert_eq!(one.plan.when.every, WipeEvery::Biweekly);
        // Sıradaki tohum ve silme sırası eskisiyle aynı: dördüncüde planlar da.
        let (next, map) = intent(&record, &[one]);
        assert_eq!(map, Some(made(22, 2000)));
        assert!(next.goes.blueprints);
        assert_eq!(checked(one.plan.clone()).unwrap(), one.plan);
        // Yazılıp yeniden okununca ikiye katlanmaz.
        let text = serde_json::to_string(&record).unwrap();
        assert!(!text.contains("\"wipe_plan\"") && !text.contains("\"wipe_at\""));
        let mut again: Record = serde_json::from_str(&text).unwrap();
        again.renew_old_plan();
        assert_eq!(again.wipe_plans, record.wipe_plans);
        for seed in ["same", "random"] {
            let text = format!(
                r#","wipe_plan":{{"every":"forced","day":1,"hour":0,"minute":0,
                    "seed":{{"seed":"{seed}"}},"blueprints_every":null}}"#
            );
            let mut record = super::tests::record(&text);
            record.renew_old_plan();
            assert_eq!(record.wipe_plans.len(), 1, "{seed}");
        }
    }

    #[test]
    fn one_date_can_be_skipped() {
        let mut one = planned(plan(WipeEvery::Weekly));
        one.at = one.next(now_ms());
        let dates = one.outlook(&record("")).next_ms;
        assert_eq!(dates.len(), 3);
        one.skipped = one.at;
        one.at = one.next(now_ms());
        assert_eq!(one.outlook(&record("")).next_ms[..2], dates[1..]);
        one.plan.on = false;
        assert_eq!(one.next(now_ms()), None);
        // Bir kerelik plan yapılınca kapanır.
        let mut once = planned(WipePlan {
            when: WipeWhen {
                date: Some((2999, 1, 1)),
                ..when(WipeEvery::Once, 1, 0)
            },
            ..plan(WipeEvery::Once)
        });
        once.at = once.next(now_ms());
        assert_eq!(once.outlook(&record("")).next_ms.len(), 1);
        once.carried_out(now_ms(), once.at);
        assert_eq!((once.plan.on, once.at, once.done), (false, None, 1));
    }

    #[test]
    fn bad_plans_are_refused() {
        let good = plan(WipeEvery::Weekly);
        assert!(checked(good.clone()).is_ok());
        let bad: [fn(&mut WipePlan); 16] = [
            |p| p.name = "  ".into(),
            |p| p.name = "a".repeat(41),
            |p| p.about = "iki\nsatır".into(),
            |p| p.when.day = 0,
            |p| p.when.day = 8,
            |p| p.when.hour = 24,
            |p| p.when.minute = 60,
            |p| p.when.every = WipeEvery::Once,
            |p| (p.when.every, p.when.date) = (WipeEvery::Once, Some((2027, 2, 30))),
            |p| p.parts.blueprints_every = Some(0),
            |p| p.parts.world = false,
            |p| p.extra = vec!["../x".into()],
            |p| p.warn = vec![0],
            |p| p.warn = vec![7 * 24 * 60 + 1],
            |p| p.maps = WipeMaps::Random { size: Some(500) },
            |p| {
                p.maps = WipeMaps::List {
                    maps: Vec::new(),
                    shuffle: true,
                }
            },
        ];
        for (i, spoil) in bad.iter().enumerate() {
            let mut plan = good.clone();
            spoil(&mut plan);
            assert!(checked(plan).is_err(), "{i}");
        }
        for url in [
            "ftp://a/b.map",
            "http://192.168.1.4/b.map",
            "https://a.b/b c.map",
            "https://a.b/b.map\"",
        ] {
            assert!(
                check_choice(&MapChoice::Url { url: url.into() }).is_err(),
                "{url}"
            );
        }
        let url = "https://a.b/b.map?dl=1".into();
        assert!(check_choice(&MapChoice::Url { url }).is_ok());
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
