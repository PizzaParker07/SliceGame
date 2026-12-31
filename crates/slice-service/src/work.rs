//! Yedekleme işleri: yedek al, geri dön, güncellemeden önce yedekle, planı yürüt.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use slice_proto::{Backup, BackupPlan, BackupReason, Event, Game, Reply, ServerId, State, Work};
use tokio::sync::oneshot;

use crate::{
    Result,
    backup::{self, Control, REMADE, Shelf},
    files::{self, now_ms},
    process::{Input, Running},
    service::{Data, Instance, RECORD, Record, Service, check_port, must_be_closed},
    software::{self, Release},
};

/// Geri dönüşte yana açılan ve kenara çekilen klasörler: `servers/.donus-<id>` gibi.
/// Nokta ile başladıkları için sunucu sayılmazlar.
const STAGED: &str = ".donus-";
const REPLACED: &str = ".eski-";

/// Sunucu açıldıktan ne kadar sonra otomatik yedek alınabilir.
const SETTLE_MS: u64 = 10 * 60 * 1000;
/// Başarısız otomatik yedek ne kadar sonra yeniden denenir.
const RETRY: Duration = Duration::from_secs(30 * 60);

/// Sunucuda süren yedekleme işi.
pub struct Busy {
    work: Work,
    cancel: Arc<AtomicBool>,
    kind: Kind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Backup,
    /// Güncellemenin yedeği; `CancelInstall` bunu da bırakır.
    Update,
    /// Sunucunun dosyaları değişiyor: ayarlara da dokunulmasın.
    Restore,
    Plugin,
    /// Rust: yeni dünya.
    Wipe,
    /// Zararı geri alma ya da bunu bozma.
    Harm,
    /// Bir anlık iş, haberi yapılmaz.
    Quiet,
}

fn news(server: &ServerId, kind: Kind, work: Option<Work>, error: Option<String>) -> Option<Event> {
    let server = server.clone();
    match kind {
        Kind::Quiet => None,
        Kind::Harm => Some(Event::HarmWork {
            server,
            work,
            error,
        }),
        Kind::Plugin => Some(Event::PluginWork {
            server,
            work,
            error,
        }),
        Kind::Backup | Kind::Update | Kind::Restore | Kind::Wipe => Some(Event::BackupWork {
            server,
            work,
            error,
        }),
    }
}

/// İşin sahibi. `finish` çağrılmadan düşerse (panik) iş yine de biter.
pub struct Job {
    pub instance: Arc<Instance>,
    cancel: Arc<AtomicBool>,
    shown: Mutex<(String, f32)>,
    /// Alt adımın bütün iş içindeki yeri.
    span: Mutex<(f32, f32)>,
}

impl Job {
    pub fn begin(
        instance: &Arc<Instance>,
        data: &mut Data,
        step: &str,
        kind: Kind,
    ) -> Result<Self> {
        not_busy(data)?;
        let cancel = Arc::new(AtomicBool::new(false));
        let work = Work {
            step: step.into(),
            done: 0.0,
        };
        data.busy = Some(Busy {
            work: work.clone(),
            cancel: cancel.clone(),
            kind,
        });
        instance.tell(news(&instance.id, kind, Some(work), None));
        Ok(Self {
            instance: instance.clone(),
            cancel,
            shown: Mutex::new((step.into(), 0.0)),
            span: Mutex::new((0.0, 1.0)),
        })
    }

    pub fn span(&self, from: f32, to: f32) {
        *self.span.lock().unwrap_or_else(PoisonError::into_inner) = (from, to);
    }

    pub fn report(&self, step: &str, part: f32) {
        let (from, to) = *self.span.lock().unwrap_or_else(PoisonError::into_inner);
        let done = from + (to - from) * part.clamp(0.0, 1.0);
        let mut shown = self.shown.lock().unwrap_or_else(PoisonError::into_inner);
        // Her parçada değil, yüzde değiştikçe haber ver.
        if shown.0 == step && done - shown.1 < 0.01 {
            return;
        }
        *shown = (step.into(), done);
        let work = Work {
            step: step.into(),
            done,
        };
        let mut data = self.instance.lock();
        if let Some(busy) = &mut data.busy {
            busy.work = work.clone();
            self.instance
                .tell(news(&self.instance.id, busy.kind, Some(work), None));
        }
    }

    fn cancelled(&self) -> Option<String> {
        self.cancel
            .load(Ordering::SeqCst)
            .then(|| "İptal edildi.".into())
    }

    pub fn check(&self) -> Result<()> {
        self.cancelled().map_or(Ok(()), Err)
    }

    fn finish(self, data: &mut Data, error: Option<String>) {
        end(&self.instance, data, error);
    }
}

fn end(instance: &Instance, data: &mut Data, error: Option<String>) {
    if let Some(busy) = data.busy.take() {
        let software = data.record.software;
        let error = match busy.kind {
            Kind::Plugin => error.map(|e| software::wording(software, e)),
            _ => error,
        };
        instance.tell(news(&instance.id, busy.kind, None, error));
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        // `finish` işi bitirdiyse burada yapılacak bir şey yoktur; o sırada kilit
        // tutulduğu için beklemeden denenir.
        if let Ok(mut data) = self.instance.data().try_lock()
            && data
                .busy
                .as_ref()
                .is_some_and(|b| Arc::ptr_eq(&b.cancel, &self.cancel))
        {
            end(&self.instance, &mut data, Some("İş yarıda kaldı.".into()));
        }
    }
}

/// Engelleyen işi ayrı iş parçacığında yapar.
pub async fn blocking<T: Send + 'static>(
    job: &Arc<Job>,
    act: impl FnOnce(&Job) -> Result<T> + Send + 'static,
) -> Result<T> {
    let job = job.clone();
    tokio::task::spawn_blocking(move || act(&job))
        .await
        .map_err(|_| "İş beklenmedik şekilde durdu.")?
}

impl Busy {
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }

    pub fn is_restoring(&self) -> bool {
        self.kind == Kind::Restore
    }

    pub fn cancel_update(&self) -> bool {
        self.cancel_if(&[Kind::Update])
    }

    fn cancel_if(&self, kinds: &[Kind]) -> bool {
        let fits = kinds.contains(&self.kind);
        if fits {
            self.cancel();
        }
        fits
    }

    pub fn event(&self, server: &ServerId) -> Option<Event> {
        news(server, self.kind, Some(self.work.clone()), None)
    }
}

/// Aynı sunucuda aynı anda tek iş.
pub fn not_busy(data: &Data) -> Result<()> {
    match data.busy.as_ref().map(|busy| busy.kind) {
        None => Ok(()),
        Some(Kind::Plugin | Kind::Quiet) => {
            let text = "Eklenti değişikliği sürüyor. Bitmesini bekleyin.";
            Err(software::wording(data.record.software, text.into()))
        }
        Some(Kind::Harm) => Err("Geri alma sürüyor. Bitmesini bekleyin.".into()),
        Some(Kind::Wipe) => Err("Sıfırlama sürüyor. Bitmesini bekleyin.".into()),
        Some(_) => Err("Yedekleme sürüyor. Bitmesini bekleyin.".into()),
    }
}

/// Yedek alınabilecek bir an mı? Açıksa kaydın durdurulması gerekir: `Some(true)`.
fn open_for_backup(data: &Data) -> Result<bool> {
    match data.state {
        State::Running { .. } => Ok(true),
        State::Starting { .. } => Err("Sunucu açılıyor. Açılınca yeniden deneyin.".into()),
        State::Stopping => Err("Sunucu kapanıyor. Kapanınca yeniden deneyin.".into()),
        State::Installing { .. } => Err("Kurulum sürüyor.".into()),
        _ if data.orphan.is_some_and(Running::alive) => {
            Err("Sunucu arkada denetimsiz açık. Önce yeniden başlatın.".into())
        }
        _ => Ok(false),
    }
}

impl Service {
    pub fn shelf(&self, server: &ServerId) -> Shelf {
        Shelf::new(self.home(), server)
    }

    pub fn backups_event(&self, server: &ServerId) -> Event {
        let shelf = self.shelf(server);
        Event::Backups {
            server: server.clone(),
            backups: shelf.list(),
            plan: shelf.plan(),
        }
    }

    pub(crate) fn backups(&self, server: &ServerId) -> Result<Reply> {
        let instance = self.instance(server)?;
        let shelf = self.shelf(server);
        let reply = Reply::Backups {
            backups: shelf.list(),
            plan: shelf.plan(),
        };
        // Yanıtta süren iş yok; yeni bağlanan arayüz onu buradan öğrenir.
        if let Some(busy) = &instance.lock().busy {
            instance.tell(busy.event(server));
        }
        Ok(reply)
    }

    pub(crate) fn cancel_backup(&self, server: &ServerId) -> Result<Reply> {
        let instance = self.instance(server)?;
        let data = instance.lock();
        let kinds = [Kind::Backup, Kind::Update, Kind::Restore, Kind::Wipe];
        let busy = data.busy.as_ref();
        if busy.is_some_and(|busy| busy.cancel_if(&kinds)) {
            Ok(Reply::Done)
        } else {
            Err("Süren bir yedekleme yok.".into())
        }
    }

    pub(crate) fn plan_backups(&self, server: &ServerId, plan: &BackupPlan) -> Result<Reply> {
        let instance = self.instance(server)?;
        let _data = instance.lock();
        self.shelf(server).set_plan(plan)?;
        self.publish(self.backups_event(server));
        Ok(Reply::Done)
    }

    pub(crate) fn delete_backup(&self, server: &ServerId, backup: &str) -> Result<Reply> {
        let instance = self.instance(server)?;
        let data = instance.lock();
        not_busy(&data)?;
        self.shelf(server).remove(backup)?;
        self.publish(self.backups_event(server));
        Ok(Reply::Done)
    }

    pub(crate) fn back_up(&self, server: &ServerId, reason: BackupReason) -> Result<Reply> {
        let job = self.begin_backup(server)?;
        let service = self.clone();
        tokio::spawn(async move { service.finish_backup(job, reason).await });
        Ok(Reply::Done)
    }

    fn begin_backup(&self, server: &ServerId) -> Result<Arc<Job>> {
        self.not_closing()?;
        let instance = self.instance(server)?;
        let mut data = instance.lock();
        open_for_backup(&data)?;
        let job = Job::begin(&instance, &mut data, "Hazırlanıyor", Kind::Backup)?;
        Ok(Arc::new(job))
    }

    async fn finish_backup(&self, job: Arc<Job>, reason: BackupReason) -> bool {
        let result = self.make_backup(&job, reason).await;
        let ok = result.is_ok();
        let instance = job.instance.clone();
        end_job(job, &mut instance.lock(), result.err());
        ok
    }

    /// Yedeği alır, denetler, listeye koyar. İşi bitirmek çağırana düşer.
    pub(crate) async fn make_backup(&self, job: &Arc<Job>, reason: BackupReason) -> Result<Backup> {
        let instance = &job.instance;
        let shelf = self.shelf(&instance.id);
        let folder = instance.folder().to_owned();
        let free = self.config().free_space;

        // Sunucuya dokunmadan önce: yer var mı, bağ var mı?
        job.report("Hazırlanıyor", 0.0);
        let (root, dir) = (folder.clone(), self.home().to_owned());
        let rust = instance.game == Game::Rust;
        blocking(job, move |_| {
            // Rust'ta önce yana kopyalanır.
            let copies = if rust { 2 } else { 1 };
            backup::check_space(free(&dir), backup::size(&root)? * copies)
        })
        .await?;

        let (input, version, players) = {
            let data = instance.lock();
            let open = open_for_backup(&data)?;
            let input = data.input.clone().filter(|_| open);
            (input, instance.view(&data).version, data.players.clone())
        };
        let mut aside = None;
        let held = match input {
            Some(_) if rust => {
                job.report("Dünya kaydediliyor", 0.02);
                let copy = shelf.draft()?;
                self.copy_open_rust(job, copy.0.clone()).await?;
                aside = Some(copy);
                None
            }
            Some(input) => {
                job.report("Dünya kaydediliyor", 0.02);
                let (ask, answer) = oneshot::channel();
                (input.try_send(Input::Hold(ask))).map_err(|_| "Sunucu komutları okumuyor.")?;
                // İptalde yanıt beklenmez; `Held` sahipsiz gelince düşer ve kayıt açılır.
                let held = tokio::select! {
                    held = answer => held.map_err(|_| "Sunucu kapandığı için yedek alınamadı.")??,
                    () = until_cancelled(job) => {
                        job.check()?;
                        return Err("İptal edildi.".into());
                    }
                };
                Some(held)
            }
            None => None,
        };
        let made_ms = now_ms();

        let broken = held.as_ref().map(|h| h.broken());
        let shelf_copy = shelf.clone();
        let quiet = held.is_some().then(|| {
            // 1.12 ve öncesinde kayıt "bitti" denince bitmemiş olabilir.
            let old = crate::oldest::is_old(instance.version().as_deref());
            Duration::from_millis(if old { 3000 } else { 500 })
        });
        let packed = blocking(job, move |job| {
            let draft = shelf_copy.draft()?;
            let stop = || {
                job.cancelled().or_else(|| {
                    let spoiled = broken.as_ref().is_some_and(|b| b.load(Ordering::SeqCst));
                    spoiled.then(|| {
                        "Kopyalanırken dünya değişti ya da sunucu kapandı, yedek alınamadı.".into()
                    })
                })
            };
            let progress = |part: f32| job.report("Kopyalanıyor", 0.05 + part * 0.65);
            let control = Control {
                stop: &stop,
                progress: &progress,
            };
            if let Some(quiet) = quiet {
                crate::settle::wait(&folder, quiet, &stop)?;
            }
            let source = aside.as_ref().map_or(&folder, |copy| &copy.0);
            backup::pack(source, &draft.0, &control)?;
            // Son dosyadan sonra bozulmuş olabilir.
            stop().map_or(Ok(draft), Err)
        })
        .await;
        // Oyun bir an önce yeniden kaydetsin; denetleme ve resim onu bekletmez.
        if let Some(held) = held {
            held.release().await;
        }
        let draft = packed?;

        let draft = blocking(job, move |job| {
            let progress = |part: f32| job.report("Denetleniyor", 0.7 + part * 0.25);
            let control = Control {
                stop: &|| job.cancelled(),
                progress: &progress,
            };
            backup::verify(&draft.0, &control)?;
            Ok(draft)
        })
        .await?;

        job.report("Resim çiziliyor", 0.96);
        let (maps, server) = (self.maps(), instance.id.clone());
        let (root, spot) = (instance.folder().to_owned(), {
            let mut places = players.iter().filter_map(|p| p.position);
            let first = places.clone().next();
            // Ana dünyadaki oyuncu, Nether'dakinden daha tanıdık bir resim verir.
            places
                .find(|p| p.world == slice_proto::World::Overworld)
                .or(first)
        });
        let picture = blocking(job, move |_| Ok(maps.picture(&server, &root, spot)));
        // Resim yoksa yedek yine geçerlidir.
        let picture = picture.await.ok().flatten();

        let mut backup = Backup {
            id: format!("{made_ms}-{}", files::random_hex(3)?),
            made_ms,
            reason,
            bytes: 0,
            version,
            players: players.len() as u32,
        };
        job.check()?;
        shelf.publish(&draft, &mut backup, picture.as_deref())?;
        if reason == BackupReason::Scheduled {
            let keep = shelf.plan().keep as usize;
            let mut old = shelf.list();
            old.retain(|b| b.reason == BackupReason::Scheduled);
            for backup in old.iter().rev().skip(keep) {
                if let Err(e) = shelf.remove(&backup.id) {
                    eprintln!("{}: {e}", instance.id.0);
                }
            }
        }
        // Oyundakiler yedekten sonra da oynuyor; servis çökse de sonraki yedek alınsın.
        instance.note_players_after_backup(made_ms);
        self.publish(self.backups_event(&instance.id));
        Ok(backup)
    }

    // ---- Güncelleme ----

    pub(crate) fn update(&self, server: &ServerId, version: Option<String>) -> Result<Reply> {
        self.not_closing()?;
        let instance = self.instance(server)?;
        let mut data = instance.lock();
        if instance.game == Game::Rust {
            drop(data);
            return self.update_rust(server, version.as_deref());
        }
        must_be_closed(&data, "Güncellemek")?;
        let Some(installed) = &data.record.installed else {
            // Henüz dünyası yok.
            if version.is_some() {
                data.record.wanted = version;
                instance.save(&data.record)?;
            }
            self.begin_install(&instance, &mut data, None);
            return Ok(Reply::Done);
        };
        if let Some(wanted) = &version {
            let new = software::numbers(wanted).ok_or("Minecraft sürümü geçersiz.")?;
            if Some(new) < software::numbers(&installed.version) {
                return Err(format!(
                    "Minecraft {wanted}, şimdiki {} sürümünden eski. Eski sürüm bu dünyayı \
                     açamaz; dönmek için bir yedeğe dönün.",
                    installed.version
                ));
            }
        }
        let job = Job::begin(&instance, &mut data, "Yeni sürüm aranıyor", Kind::Update)?;
        let (service, job) = (self.clone(), Arc::new(job));
        tokio::spawn(async move { service.back_up_and_update(job, version).await });
        Ok(Reply::Done)
    }

    /// Geçilecek yapı. En yeni kararlı sürüm şimdikinden eskiyse (deneme sürümü kurulmuşsa)
    /// aynı Minecraft sürümünün en yeni yapısı.
    async fn next_release(&self, record: &Record, version: Option<&str>) -> Result<Release> {
        let release = self.web().release(record.software, version).await?;
        let installed = record.installed.as_ref();
        let current = installed.map(|i| i.version.as_str()).unwrap_or_default();
        if software::numbers(&release.minecraft) < software::numbers(current) {
            return self.web().release(record.software, Some(current)).await;
        }
        Ok(release)
    }

    async fn back_up_and_update(&self, job: Arc<Job>, version: Option<String>) {
        let instance = job.instance.clone();
        let record = instance.lock().record.clone();
        let release = match self.next_release(&record, version.as_deref()).await {
            Ok(release) => release,
            Err(reason) => {
                let mut data = instance.lock();
                end_job(job, &mut data, None);
                instance.set(&mut data, State::Failed { reason });
                return;
            }
        };
        // Zaten güncelse koca bir yedek boşuna yer tutmasın.
        let current = (record.installed.as_ref())
            .is_some_and(|i| release.is(&i.version, i.build, i.loader.as_deref()));
        let result = if current {
            Ok(())
        } else {
            let made = self.make_backup(&job, BackupReason::BeforeUpdate).await;
            made.and_then(|_| job.check())
        };
        let mut data = instance.lock();
        match result {
            Ok(()) => {
                end_job(job, &mut data, None);
                self.begin_install(&instance, &mut data, Some(release));
            }
            Err(e) => end_job(job, &mut data, Some(format!("Güncellenmedi: {e}"))),
        }
    }

    // ---- Geri dönüş ----

    pub(crate) fn restore(&self, server: &ServerId, backup: &str) -> Result<Reply> {
        self.not_closing()?;
        let instance = self.instance(server)?;
        let mut data = instance.lock();
        must_be_closed(&data, "Geri dönmek")?;
        let backup = self.shelf(server).find(backup)?;
        let job = Job::begin(&instance, &mut data, "Yedek açılıyor", Kind::Restore)?;
        let (service, job) = (self.clone(), Arc::new(job));
        tokio::spawn(async move {
            let result = service.try_restore(&job, &backup).await;
            let instance = job.instance.clone();
            let mut data = instance.lock();
            // Yeni ad ve sürüm "bitti" haberinden önce gitsin.
            let state = data.state.clone();
            instance.set(&mut data, state);
            end_job(job, &mut data, result.err());
        });
        Ok(Reply::Done)
    }

    async fn try_restore(&self, job: &Arc<Job>, backup: &Backup) -> Result<()> {
        let instance = &job.instance;
        let root = self.home().join("servers");
        let folder = instance.folder().to_owned();
        refuse_link(&folder)?;
        let zip = self
            .shelf(&instance.id)
            .file(&backup.id, "zip")
            .ok_or("Yedek kimliği geçersiz.")?;

        // 1. Yana aç ve doğrula.
        job.span(0.0, 0.4);
        let staged = files::Temporary(root.join(format!("{STAGED}{}", instance.id.0)));
        let (free, home) = (self.config().free_space, self.home().to_owned());
        let current = folder.clone();
        let (staged, mut record) = blocking(job, move |job| {
            let needed = backup::unpacked_size(&zip)?.saturating_add(backup::size(&current)?);
            backup::check_space(free(&home), needed)?;
            if staged.0.exists() {
                fs::remove_dir_all(&staged.0).map_err(|e| format!("Eski artık silinemedi: {e}"))?;
            }
            fs::create_dir(&staged.0).map_err(|e| format!("Klasör açılamadı: {e}"))?;
            let control = Control {
                stop: &|| job.cancelled(),
                progress: &|part| job.report("Yedek açılıyor", part),
            };
            backup::unpack(&zip, &staged.0, &control)?;
            let record = fs::read(staged.0.join(RECORD)).ok();
            let record: Option<Record> = record.and_then(|t| serde_json::from_slice(&t).ok());
            Ok((staged, record.ok_or("Yedekte sunucu bilgisi yok.")?))
        })
        .await?;

        // 2. Yedeğin sürümü: aynıysa eldeki jar, değilse o yapı indirilir.
        job.span(0.4, 0.55);
        let mine = instance.lock().record.clone();
        if instance.game == Game::Rust {
            // Oyun dosyaları ortaktır, yedekle birlikte eskiye dönmez.
            let build = |record: &Record| record.installed.as_ref().map(|i| i.build);
            if build(&record) != build(&mine) {
                instance.say(
                    slice_proto::LineKind::Warn,
                    "Bu yedek oyunun başka bir sürümünden. Aradaki güncelleme dünyayı sıfırladıysa \
                     sunucu yedekteki dünyayı açmaz, yenisini kurar."
                        .into(),
                );
            }
            record.installed.clone_from(&mine.installed);
            // Yedekteki eski tarih, dönülen dünyayı hemen sıfırlatırdı.
            record.wipe_plan.clone_from(&mine.wipe_plan);
            record.upkeep.clone_from(&mine.upkeep);
            (record.wipe_at, record.wipes) = (mine.wipe_at, mine.wipes);
        }
        let installed = record
            .installed
            .clone()
            .ok_or("Yedekte sürüm bilgisi yok.")?;
        let loader = installed.loader.as_deref();
        let same = (mine.installed.as_ref()).is_some_and(|i| {
            i.version == installed.version
                && i.build == installed.build
                && i.loader == installed.loader
        });
        if instance.game == Game::Rust {
            // Kurulacak bir şey yok; bağ yer değiştirirken taşınır.
        } else if same && software::launch(&folder, record.software, loader).is_ok() {
            // Kütüphaneler yer değiştirirken kendiliğinden taşınır.
            let (from, to) = (folder.clone(), staged.0.clone());
            blocking(job, move |_| software::copy_runtime(&from, &to)).await?;
        } else {
            let web = self.web();
            let release = web
                .exact(record.software, &installed.version, installed.build, loader)
                .await
                .map_err(|e| format!("Yedeğin sürümü indirilemedi: {e}"))?;
            let show = |_: &str, part| job.report("Yedeğin sürümü kuruluyor", part);
            let prepare = async {
                let java = self.ensure_java(installed.java, |_| {}).await?;
                web.install(&release, &staged.0, &java, show).await
            };
            tokio::select! {
                result = prepare => result?,
                () = until_cancelled(job) => return job.check(),
            }
        }
        // EULA onayı yedekten değil, şimdiki sunucudan gelir.
        if folder.join("eula.txt").is_file() {
            copy(&folder.join("eula.txt"), &staged.0.join("eula.txt")).await?;
        }
        if record.port != mine.port && !self.port_free(&instance.id, record.port) {
            instance.say(
                slice_proto::LineKind::Warn,
                format!(
                    "Yedekteki {} portu başka sunucuda, {} kaldı.",
                    record.port, mine.port
                ),
            );
            record.port = mine.port;
        }
        record.played_ms = None;
        let text = serde_json::to_vec_pretty(&record).map_err(|e| e.to_string())?;
        files::write_atomic(&staged.0.join(RECORD), &text)?;

        // 3. Şimdiki hâli yedekle.
        job.span(0.55, 0.97);
        self.make_backup(job, BackupReason::BeforeRestore).await?;
        job.check()?;

        // 4. Yer değiştir. Bundan sonra iptal yok.
        job.span(0.97, 1.0);
        job.report("Yer değiştiriliyor", 0.0);
        self.maps().close(&instance.id).await?;
        let (id, server) = (instance.id.clone(), instance.clone());
        let swapped = blocking(job, move |_| {
            swap(&root, &id)?;
            // Klasör değişti; bellekteki kayıt da aynı anda değişsin.
            let mut data = server.lock();
            data.record = record;
            data.state = server.resting();
            server.read_invite_only(&mut data);
            server.read_seed(&mut data);
            server.rules.forget();
            drop(data);
            settle(&root, &id);
            Ok(())
        })
        .await;
        self.publish_plugins(instance).await;
        self.dress(instance);
        self.maps().reopen(&instance.id);
        let (maps, id) = (self.maps(), instance.id.clone());
        let rust = instance.game == Game::Rust;
        let look = move || match rust {
            true => maps.refresh_island(&id, &folder, true),
            false => {
                maps.refresh(&id, &folder);
            }
        };
        let _ = tokio::task::spawn_blocking(look).await;
        // Yer değiştirdiyse adı artık yoktur; değiştirmediyse düşünce silinir.
        drop(staged);
        swapped
    }

    fn port_free(&self, own: &ServerId, port: u16) -> bool {
        check_port(&self.read_servers(), own, port).is_ok()
    }

    // ---- Plan ----

    /// Zamanı gelen otomatik yedekleri sırayla alır.
    pub async fn keep_backups(self) {
        let mut tick = tokio::time::interval(Duration::from_secs(30));
        // Bilgisayar uyuyup uyanınca kaçan turlar üst üste binmesin.
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            self.back_up_due(now_ms()).await;
        }
    }

    /// `now`: duvar saati. Kaçırılan süre ne kadar uzun olursa olsun tek yedek alınır.
    pub async fn back_up_due(&self, now: u64) {
        for instance in self.all() {
            let shelf = self.shelf(&instance.id);
            let Some(hours) = shelf.plan().every_hours else {
                continue;
            };
            // Saat geri alındıysa gelecekte görünen yedek planı durdurmasın.
            let last = shelf
                .list()
                .iter()
                .map(|b| b.made_ms)
                .filter(|at| *at <= now)
                .max();
            {
                let mut data = instance.lock();
                let settled = matches!(data.state, State::Running { since_ms }
                    if now.saturating_sub(since_ms) >= SETTLE_MS);
                let played = if data.players.is_empty() {
                    data.record.played_ms
                } else {
                    Some(now)
                };
                let fresh = played.is_some_and(|played| last.is_none_or(|last| played > last));
                let due = last.is_none_or(|last| now - last >= u64::from(hours) * 3_600_000);
                let tried = data.backup_tried.is_some_and(|t| t.elapsed() < RETRY);
                if !settled || !fresh || !due || tried || data.busy.is_some() {
                    continue;
                }
                data.backup_tried = Some(Instant::now());
            }
            if let Ok(job) = self.begin_backup(&instance.id)
                && self.finish_backup(job, BackupReason::Scheduled).await
            {
                instance.lock().backup_tried = None;
            }
        }
    }
}

/// İşin son sahibi bırakır; engelleyen görev hâlâ elinde tutuyorsa da iş biter.
pub fn end_job(job: Arc<Job>, data: &mut Data, error: Option<String>) {
    match Arc::try_unwrap(job) {
        Ok(job) => job.finish(data, error),
        Err(job) => end(&job.instance, data, error),
    }
}

pub async fn until_cancelled(job: &Job) {
    while job.cancelled().is_none() {
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

async fn copy(from: &Path, to: &Path) -> Result<()> {
    let copied = tokio::fs::copy(from, to).await;
    copied
        .map(|_| ())
        .map_err(|e| format!("{} kopyalanamadı: {e}", from.display()))
}

pub fn refuse_link(folder: &Path) -> Result<()> {
    let kind = fs::symlink_metadata(folder)
        .map_err(|e| format!("Sunucu klasörü okunamadı: {e}"))?
        .file_type();
    if kind.is_dir() {
        Ok(())
    } else {
        Err("Sunucu klasörü başka bir yere bağlı, dokunulmadı.".into())
    }
}

fn places(root: &Path, id: &ServerId) -> (PathBuf, PathBuf, PathBuf) {
    let at = |start: &str| root.join(format!("{start}{}", id.0));
    (at(""), at(STAGED), at(REPLACED))
}

/// İki yeniden adlandırma. Aradaki kesinti [`recover`] ile eski hâle döner.
fn swap(root: &Path, id: &ServerId) -> Result<()> {
    let (folder, staged, old) = places(root, id);
    fs::rename(&folder, &old).map_err(|e| format!("Sunucu klasörü taşınamadı: {e}"))?;
    if let Err(e) = fs::rename(&staged, &folder) {
        let back = fs::rename(&old, &folder);
        let more = back.map_or_else(
            |e| format!(" Eski hâli {}: {e}", old.display()),
            |()| "".into(),
        );
        return Err(format!("Yedek yerine konamadı: {e}.{more}"));
    }
    Ok(())
}

/// Yer değiştirme tamam: yedekte olmayanları (günlük, kütüphane) taşı, eskiyi sil.
fn settle(root: &Path, id: &ServerId) {
    let (folder, _, old) = places(root, id);
    for name in REMADE {
        let (from, to) = (old.join(name), folder.join(name));
        if fs::symlink_metadata(&from).is_ok() && !to.exists() {
            let _ = fs::rename(from, to);
        }
    }
    if let Err(e) = fs::remove_dir_all(&old) {
        eprintln!("{} silinemedi, açılışta denenecek: {e}", old.display());
    }
}

/// Servis açılırken: yarıda kesilmiş geri dönüşü tamamlar ya da geri alır.
pub fn recover(root: &Path) {
    let names = |start: &str| -> Vec<ServerId> {
        let entries = fs::read_dir(root).into_iter().flatten().flatten();
        entries
            .filter(|e| e.file_type().is_ok_and(|kind| kind.is_dir()))
            .filter_map(|e| ServerId::parse(e.file_name().to_str()?.strip_prefix(start)?))
            .collect()
    };
    for id in names(REPLACED) {
        let (folder, _, old) = places(root, &id);
        if folder.exists() {
            settle(root, &id);
        } else if let Err(e) = fs::rename(&old, &folder) {
            eprintln!("{} geri alınamadı: {e}", old.display());
        }
    }
    for id in names(STAGED) {
        let _ = fs::remove_dir_all(places(root, &id).1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Yer değiştirmenin her adımında kesilse de açılışta tek ve bütün bir sunucu kalır.
    #[test]
    fn an_interrupted_restore_recovers() {
        let id = ServerId("koy".into());
        // Kaç yeniden adlandırma yapılabildi → açılışta hangi dünya kalmalı.
        for (steps, world) in [(0, "eski"), (1, "eski"), (2, "yeni")] {
            let name = format!("slice-donus-test-{}", files::random_hex(8).unwrap());
            let root = files::Temporary(std::env::temp_dir().join(name));
            let (folder, staged, old) = places(&root.0, &id);
            for (dir, text) in [(&folder, "eski"), (&staged, "yeni")] {
                fs::create_dir_all(dir).unwrap();
                fs::write(dir.join("dunya"), text).unwrap();
            }
            fs::create_dir(folder.join("logs")).unwrap();
            if steps > 0 {
                fs::rename(&folder, &old).unwrap();
            }
            if steps > 1 {
                fs::rename(&staged, &folder).unwrap();
            }
            recover(&root.0);
            assert_eq!(
                fs::read_to_string(folder.join("dunya")).unwrap(),
                world,
                "{steps}"
            );
            assert!(folder.join("logs").is_dir(), "{steps}");
            assert_eq!(fs::read_dir(&root.0).unwrap().count(), 1, "{steps}");
        }
    }

    #[test]
    fn a_failed_swap_puts_the_old_world_back() {
        let name = format!("slice-donus-test-{}", files::random_hex(8).unwrap());
        let root = files::Temporary(std::env::temp_dir().join(name));
        let id = ServerId("koy".into());
        let folder = places(&root.0, &id).0;
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("dunya"), "eski").unwrap();
        // Yana açılmış klasör yok: ikinci adım başarısız olur.
        assert!(swap(&root.0, &id).is_err());
        assert_eq!(fs::read_to_string(folder.join("dunya")).unwrap(), "eski");
    }
}
