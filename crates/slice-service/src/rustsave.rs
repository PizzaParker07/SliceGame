//! Açık Rust sunucusunun tutarlı kopyası ve ortak dosyaların güncellenmesi.
//!
//! Oyunda "kaydı durdur" komutu yoktur. `.sav` yerinde yeniden yazılır, SQLite dosyaları özel
//! kilitlidir ve başkası açamaz. Bu yüzden her dosya kopyalanırken değişip değişmediğine bakılır,
//! değiştiyse yeniden kopyalanır; veritabanı kopyaları ayrıca SQLite'a sınatılır.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, atomic::Ordering},
    time::{Duration, Instant, SystemTime},
};

use slice_proto::{BackupReason, Game, LineKind, Reply, ServerId, State};
use tokio::sync::oneshot;

use crate::{
    Result,
    backup::{self, Entry},
    process::{Input, Running},
    rustmaps::data_folder,
    service::{Data, Instance, Service},
    steam,
    work::{Job, Kind, blocking, end_job, until_cancelled},
};

const SAVE: Duration = Duration::from_secs(5 * 60);
/// Kaydın üst üste gelmesi olağan değildir; bu kadar denemede durulmazsa vazgeçilir.
const TRIES: u32 = 20;
const PAUSE: Duration = Duration::from_millis(250);
/// Yeni sürüm var mı diye bakma aralığı.
const LOOK: Duration = Duration::from_secs(60 * 60);

/// Yarım kopyası işe yaramayanlar; ötekiler (günlük gibi) kopyalanırken büyüyebilir.
const WHOLE: [&str; 5] = [".sav", ".map", ".navmesh", ".dat", ".db"];

fn stamp(path: &Path) -> Option<(u64, SystemTime)> {
    let data = fs::metadata(path).ok()?;
    Some((data.len(), data.modified().ok()?))
}

fn beside(path: &Path, end: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(end);
    name.into()
}

/// Birbirine bağlı dosyaları (veritabanı ve günlüğü) hiçbiri değişmeden kopyalar.
fn together(from: &Path, to: &Path) -> Result<()> {
    let parts = ["", "-wal", "-journal"].map(|end| (beside(from, end), beside(to, end)));
    let stamps = || parts.each_ref().map(|(from, _)| stamp(from));
    let failed = |e: std::io::Error| backup::disk("Yedek için kopyalanamadı", &e);
    for _ in 0..TRIES {
        let before = stamps();
        for ((from, to), there) in parts.iter().zip(&before) {
            let _ = fs::remove_file(to);
            if there.is_some()
                && let Err(e) = fs::copy(from, to)
                // Arada silindiyse aşağıda anlaşılır.
                && e.kind() != std::io::ErrorKind::NotFound
            {
                return Err(failed(e));
            }
        }
        if stamps() == before && (from.extension().is_none_or(|end| end != "db") || sound(to)) {
            return Ok(());
        }
        std::thread::sleep(PAUSE);
    }
    Err(format!(
        "{} sürekli yazılıyor, yedek alınamadı. Biraz sonra yeniden deneyin.",
        from.display()
    ))
}

/// Kopya sağlam bir veritabanı mı? Açmak, günlükteki son yazılanları da içine işler.
fn sound(copy: &Path) -> bool {
    if fs::metadata(copy).is_ok_and(|data| data.len() == 0) {
        return true;
    }
    let check = || -> rusqlite::Result<String> {
        let database = rusqlite::Connection::open(copy)?;
        database.query_row("PRAGMA quick_check", [], |row| row.get(0))
    };
    check().is_ok_and(|answer| answer == "ok")
}

/// Çalışan sunucunun klasörünü `to` altına kopyalar.
pub fn snapshot(
    entries: Vec<Entry>,
    to: &Path,
    stop: &dyn Fn() -> Option<String>,
    progress: &dyn Fn(f32),
) -> Result<()> {
    let total = entries.iter().map(|entry| entry.bytes).sum::<u64>().max(1);
    let mut done = 0;
    for entry in entries {
        if let Some(why) = stop() {
            return Err(why);
        }
        let target = to.join(&entry.name);
        let ends = |end: &str| entry.name.ends_with(end);
        let failed = |e: std::io::Error| backup::disk("Yedek için kopyalanamadı", &e);
        if entry.folder {
            fs::create_dir_all(&target).map_err(failed)?;
        } else if ends(".new") || ends("-wal") || ends("-shm") || ends("-journal") {
            // Oyunun geçici dosyaları; veritabanınınkiler kendisiyle birlikte kopyalanır.
        } else if WHOLE.iter().any(|end| ends(end)) || entry.name.contains(".sav.") {
            together(&entry.path, &target)?;
        } else if let Err(e) = fs::copy(&entry.path, &target)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            return Err(failed(e));
        }
        done += entry.bytes;
        progress(done as f32 / total as f32);
    }
    Ok(())
}

impl Service {
    /// Dünyayı diske yazdırıp klasörün kopyasını `to` altına alır.
    pub(crate) async fn copy_open_rust(&self, job: &Arc<Job>, to: PathBuf) -> Result<()> {
        let instance = &job.instance;
        let (reply, saved) = oneshot::channel();
        let input = instance.lock().input.clone();
        input
            .ok_or("Sunucu kapandığı için yedek alınamadı.")?
            .try_send(Input::Save { reply, fresh: true })
            .map_err(|_| "Sunucu komutları okumuyor.")?;
        tokio::select! {
            saved = tokio::time::timeout(SAVE, saved) => {
                saved
                    .map_err(|_| "Sunucu dünyayı kaydetmeyi bitirmedi, yedek alınmadı.")?
                    .map_err(|_| "Sunucuya ulaşılamadı, yedek alınmadı.")?;
            }
            () = until_cancelled(job) => return job.check(),
        }
        let folder = instance.folder().to_owned();
        blocking(job, move |job| {
            fs::create_dir_all(&to).map_err(|e| backup::disk("Yedek için yer açılamadı", &e))?;
            let progress = |part: f32| job.report("Kopyalanıyor", 0.05 + part * 0.25);
            snapshot(
                backup::entries(&folder)?,
                &to,
                &|| job.check().err(),
                &progress,
            )
        })
        .await
    }

    fn rust_servers(&self) -> Vec<Arc<Instance>> {
        let mut all = self.all();
        all.retain(|instance| instance.game == Game::Rust);
        all
    }

    /// `own` dışındaki Rust sunucuları kapalı mı?
    pub(crate) fn others_closed(&self, own: &ServerId) -> Result<()> {
        let mut others = self.rust_servers();
        others.retain(|other| other.id != *own);
        others.iter().try_for_each(|other| idle(&other.lock()))
    }

    /// Ortak dosyaları yeniler. Dosyalar bütün Rust sunucularının olduğu için hepsi kapalı olmalı;
    /// önce her birinin yedeği alınır, biri bile alınamazsa güncellenmez.
    pub(crate) fn update_rust(&self, server: &ServerId, version: Option<&str>) -> Result<Reply> {
        self.not_closing()?;
        let instance = self.instance(server)?;
        if version.is_some_and(|version| !version.trim().is_empty()) {
            return Err("Rust sunucusunda sürüm seçilemez, hep en yenisi kurulur.".into());
        }
        if steam::installed(self.home()).is_none() {
            let mut data = instance.lock();
            idle(&data)?;
            self.begin_install(&instance, &mut data, None);
            return Ok(Reply::Done);
        }
        // Yarıda hata olursa alınan işler düşer ve sunucular serbest kalır.
        let mut jobs = Vec::new();
        for one in self.rust_servers() {
            let mut data = one.lock();
            idle(&data)?;
            let job = Job::begin(&one, &mut data, "Yeni sürüm aranıyor", Kind::Update)?;
            drop(data);
            jobs.push(Arc::new(job));
        }
        // İlerlemesi ve iptali izlenen, istenen sunucununkidir.
        jobs.sort_by_key(|job| job.instance.id != *server);
        let service = self.clone();
        tokio::spawn(async move { service.back_up_and_update_rust(instance, jobs).await });
        Ok(Reply::Done)
    }

    async fn back_up_and_update_rust(&self, instance: Arc<Instance>, jobs: Vec<Arc<Job>>) {
        let result = self.prepare_rust_update(&jobs).await;
        let mut jobs = jobs.into_iter();
        let first = jobs.next();
        for job in jobs {
            let other = job.instance.clone();
            end_job(job, &mut other.lock(), None);
        }
        let mut data = instance.lock();
        let error = result.as_ref().err();
        let error = error.map(|e| format!("Güncellenmedi: {e}"));
        if let Some(job) = first {
            end_job(job, &mut data, error);
        }
        match result {
            Ok(true) => {
                data.refresh = true;
                self.begin_install(&instance, &mut data, None);
            }
            Ok(false) => {
                drop(data);
                instance.say(LineKind::Info, "Rust sunucusu zaten güncel.".into());
            }
            Err(_) => {}
        }
    }

    /// `false`: zaten güncel.
    async fn prepare_rust_update(&self, jobs: &[Arc<Job>]) -> Result<bool> {
        let Some(first) = jobs.first() else {
            return Ok(false);
        };
        let latest = {
            let _one = self.0.steam.lock().await;
            tokio::select! {
                latest = self.ask_steam() => latest?,
                () = until_cancelled(first) => return first.check().map(|()| false),
            }
        };
        if steam::installed(self.home()).is_some_and(|now| now >= latest.build) {
            return Ok(false);
        }
        for job in jobs {
            first.check()?;
            if data_folder(job.instance.folder()).is_dir() {
                let made = self.make_backup(job, BackupReason::BeforeUpdate).await;
                made.map_err(|e| {
                    let name = &job.instance.lock().record.name;
                    format!("\"{name}\" yedeklenemedi. {e}")
                })?;
            }
        }
        first.check().map(|()| true)
    }

    /// Steam'deki en yeni yapı; rozetleri de tazeler. Kilidi çağıran tutar.
    pub(crate) async fn ask_steam(&self) -> Result<steam::Latest> {
        let latest = steam::latest(self.web(), self.home()).await?;
        self.0.rust_latest.store(latest.build, Ordering::Relaxed);
        self.mark_outdated();
        Ok(latest)
    }

    /// `Server.outdated`'ı kurulu ve son görülen yapıya göre yeniler.
    pub(crate) fn mark_outdated(&self) {
        let latest = self.0.rust_latest.load(Ordering::Relaxed);
        let installed = steam::installed(self.home()).filter(|_| latest > 0);
        let outdated = installed.map(|installed| latest > installed);
        for server in self.rust_servers() {
            let mut data = server.lock();
            if data.outdated != outdated {
                data.outdated = outdated;
                let state = data.state.clone();
                server.set(&mut data, state);
            }
        }
    }

    /// Ara sıra yeni sürüm var mı diye bakar ve konsola yazar: oyuncuların oyunu güncellenince eski
    /// sunucuya giremezler. Kendiliğinden güncellemez.
    pub async fn watch_rust(self) {
        let mut told = None;
        loop {
            tokio::time::sleep(Duration::from_secs(15)).await;
            let asked = Instant::now();
            if self.look_for_update(&mut told).await {
                tokio::time::sleep(LOOK.saturating_sub(asked.elapsed())).await;
            }
        }
    }

    /// `false`: bakılamadı, yakında yeniden denenmeli.
    async fn look_for_update(&self, told: &mut Option<u32>) -> bool {
        let servers = self.rust_servers();
        let Some(now) = steam::installed(self.home()).filter(|_| !servers.is_empty()) else {
            return false;
        };
        let latest = {
            let Ok(_one) = self.0.steam.try_lock() else {
                return false;
            };
            self.ask_steam().await
        };
        // Ağ yoksa bir saat sonra yine bakılır.
        if let Ok(latest) = latest
            && latest.build > now
            && *told != Some(latest.build)
        {
            *told = Some(latest.build);
            for server in servers {
                server.say(
                    LineKind::Warn,
                    "Rust'ın yeni sürümü çıktı. Oyunu güncellenen oyuncular bu sunucuya giremez; \
                     Rust sunucularını durdurup güncelleyin."
                        .into(),
                );
            }
        }
        true
    }
}

/// Güncelleme başlayabilir mi? Hata, engelleyen sunucunun adını söyler.
fn idle(data: &Data) -> Result<()> {
    let name = &data.record.name;
    let open = matches!(
        data.state,
        State::Starting { .. } | State::Running { .. } | State::Stopping
    ) || data.orphan.is_some_and(Running::alive);
    if open {
        return Err(format!(
            "Oyun dosyaları bütün Rust sunucularında ortak: önce \"{name}\" sunucusunu durdurun."
        ));
    }
    if data.busy.is_some() || matches!(data.state, State::Installing { .. }) {
        return Err(format!(
            "\"{name}\" sunucusunda süren bir iş var. Bitmesini bekleyin."
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::{Temporary, random_hex};

    /// Başka süreç gibi: veritabanı özel kilitli, son yazılanlar yalnızca günlükte.
    #[test]
    fn a_locked_database_is_copied_with_its_last_writes() {
        let name = format!("slice-rustsave-{}", random_hex(8).unwrap());
        let root = Temporary(std::env::temp_dir().join(name));
        let (from, to) = (root.0.join("acik"), root.0.join("kopya"));
        fs::create_dir_all(from.join("server/dunya")).unwrap();
        fs::create_dir_all(&to).unwrap();
        let path = from.join("server/dunya/player.db");
        let game = rusqlite::Connection::open(&path).unwrap();
        game.pragma_update(None, "locking_mode", "EXCLUSIVE")
            .unwrap();
        game.pragma_update(None, "journal_mode", "WAL").unwrap();
        game.pragma_update(None, "wal_autocheckpoint", 0).unwrap();
        game.execute_batch("CREATE TABLE a (b); INSERT INTO a VALUES (7);")
            .unwrap();
        assert!(!from.join("server/dunya/player.db-shm").exists());
        fs::write(from.join("server/dunya/x.sav.new"), "yarım").unwrap();
        fs::write(from.join("server/dunya/x.sav"), "dünya").unwrap();

        let entries = backup::entries(&from).unwrap();
        snapshot(entries, &to, &|| None, &|_| {}).unwrap();
        let copy = rusqlite::Connection::open(to.join("server/dunya/player.db")).unwrap();
        let value: i64 = copy
            .query_row("SELECT b FROM a", [], |row| row.get(0))
            .unwrap();
        assert_eq!(value, 7);
        assert!(to.join("server/dunya/x.sav").is_file());
        assert!(!to.join("server/dunya/x.sav.new").exists());
        drop(game);
    }

    #[test]
    fn a_file_that_never_rests_is_an_error() {
        let name = format!("slice-rustsave-{}", random_hex(8).unwrap());
        let root = Temporary(std::env::temp_dir().join(name));
        fs::create_dir_all(&root.0).unwrap();
        // Bozuk veritabanı hiç sağlam çıkmaz.
        let path = root.0.join("x.db");
        fs::write(
            &path,
            "bu bir veritabanı değil, yeterince uzun bir yazı".repeat(40),
        )
        .unwrap();
        assert!(together(&path, &root.0.join("y.db")).is_err());
    }
}
