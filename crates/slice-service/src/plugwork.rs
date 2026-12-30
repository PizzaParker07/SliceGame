//! Eklenti istekleri: listele, ara, kur, aç/kapat, güncelle, sil.

use std::{collections::HashSet, sync::Arc};

use slice_proto::{BackupReason, Event, LineKind, Plugin, Reply, ServerId, Software, State};

use crate::{
    Result,
    harmwork::{RECORDER, prefer_sqlite},
    modrinth::{Pick, Plan, Target},
    plugins::{Change, Found, Loaded, Plugins},
    process::Running,
    service::{Data, Instance, Service},
    software,
    work::{Job, Kind, blocking, end_job, until_cancelled},
};

/// Gösterilmiş ama kurulmamış öneriler bu kadar birikince eskiler atılır.
const OFFERS: usize = 64;

/// Eklenti değiştirilebilecek bir an mı? Sunucu açıksa `true`.
pub(crate) fn changeable(data: &Data) -> Result<bool> {
    match data.state {
        State::Installing { .. } => Err("Kurulum sürüyor. Bitmesini bekleyin.".into()),
        State::Starting { .. } => Err("Sunucu açılıyor. Açılınca yeniden deneyin.".into()),
        State::Stopping => Err("Sunucu kapanıyor. Kapanınca yeniden deneyin.".into()),
        State::Running { .. } => Ok(true),
        _ if data.orphan.is_some_and(Running::alive) => {
            Err("Sunucu arkada denetimsiz açık. Önce yeniden başlatın.".into())
        }
        _ => Ok(false),
    }
}

pub(crate) fn target(data: &Data) -> Result<Target> {
    let software = data.record.software;
    if software == Software::Facepunch {
        return Err("Rust sunucularında eklenti desteği henüz yok.".into());
    }
    if software::addons(software).is_none() {
        return Err(
            "Vanilla sunucu eklenti ya da mod çalıştırmaz. Eklenti için Paper, mod için \
                    Fabric, Forge ya da NeoForge kurun."
                .into(),
        );
    }
    let installed = data.record.installed.as_ref();
    let installed = installed.ok_or("Sunucu henüz kurulu değil.")?;
    Ok(Target {
        software,
        minecraft: installed.version.clone(),
    })
}

impl Service {
    /// Diskteki liste, Modrinth'ten bilinenlerle birlikte. Ağa çıkmaz.
    pub(crate) async fn scan(&self, instance: &Arc<Instance>) -> Result<Vec<Found>> {
        let (service, instance) = (self.clone(), instance.clone());
        let scan = move || {
            let (loaded, target) = {
                let data = instance.lock();
                let open = matches!(
                    data.state,
                    State::Starting { .. } | State::Running { .. } | State::Stopping
                );
                (data.loaded.clone().filter(|_| open), target(&data).ok())
            };
            let mut list = instance.plugins.list(loaded.as_ref());
            for found in &mut list {
                let Some(hash) = &found.sha512 else { continue };
                let modrinth = service.modrinth();
                found.plugin.project = modrinth.known(hash).map(|k| k.project);
                if let (Some(target), false) = (&target, found.queued) {
                    found.plugin.newer = modrinth.newer(hash, target);
                }
            }
            list
        };
        tokio::task::spawn_blocking(scan)
            .await
            .map_err(|_| "Eklentiler okunamadı.".into())
    }

    /// Açık sunucuda çalışan eklentiler listeden farklı mı?
    fn needs_restart(instance: &Instance, plugins: &[Plugin]) -> bool {
        let data = instance.lock();
        let open = matches!(data.state, State::Running { .. });
        let gone = |loaded: &Loaded| {
            let mut files = loaded.keys();
            files.any(|file| !plugins.iter().any(|p| p.file == *file))
        };
        open && (plugins.iter().any(|p| p.waits) || data.loaded.as_ref().is_some_and(gone))
    }

    /// Listeyi hemen verir; Modrinth'ten yeni bir şey öğrenilirse `Event::Plugins` gelir.
    pub(crate) async fn plugins(&self, server: &ServerId) -> Result<Reply> {
        let instance = self.instance(server)?;
        if software::addons(instance.lock().record.software).is_none() {
            target(&instance.lock())?;
        }
        let list = self.scan(&instance).await?;
        let hashes: Vec<String> = list.iter().filter_map(|f| f.sha512.clone()).collect();
        let plugins: Vec<Plugin> = list.into_iter().map(|f| f.plugin).collect();
        let restart = Self::needs_restart(&instance, &plugins);
        instance.show_plugins(&plugins, restart);
        if let Some(busy) = &instance.lock().busy {
            instance.tell(busy.event(server));
        }
        let service = self.clone();
        tokio::spawn(async move {
            let target = target(&instance.lock()).ok();
            let learned = service.modrinth().look_up(&hashes, target.as_ref());
            // Ağ yoksa liste zaten gitti.
            if learned.await == Ok(true) {
                service.publish_plugins(&instance).await;
            }
        });
        Ok(Reply::Plugins { plugins, restart })
    }

    /// Liste daha önce sorulduysa son hâlini duyurur.
    pub(crate) async fn publish_plugins(&self, instance: &Arc<Instance>) {
        if instance.shown_plugins().is_none() {
            return;
        }
        if instance.game == slice_proto::Game::Rust {
            return self.publish_carbon(instance).await;
        }
        if let Ok(list) = self.scan(instance).await {
            let plugins: Vec<Plugin> = list.into_iter().map(|f| f.plugin).collect();
            let restart = Self::needs_restart(instance, &plugins);
            instance.show_plugins(&plugins, restart);
            self.publish(Event::Plugins {
                server: instance.id.clone(),
                plugins,
                restart,
            });
        }
    }

    /// Sürüm değişince: uymayan modlar silinmez, konsolda adlarıyla söylenir.
    pub(crate) async fn report_misfits(&self, instance: &Arc<Instance>) {
        let Ok(target) = target(&instance.lock()) else {
            return;
        };
        let Ok(list) = self.scan(instance).await else {
            return;
        };
        let on: Vec<&Found> = list.iter().filter(|f| f.plugin.on).collect();
        let hashes: Vec<String> = on.iter().filter_map(|f| f.sha512.clone()).collect();
        if hashes.is_empty() {
            return;
        }
        let _ = self.modrinth().look_up(&hashes, None).await;
        let what = if target.software == Software::Paper {
            "eklenti"
        } else {
            "mod"
        };
        let (lost, old) = match self.modrinth().misfits(&hashes, &target).await {
            Ok(found) => found,
            Err(e) => {
                let text = format!("Kurulu {what} dosyalarının yeni sürüme uyumu sorulamadı: {e}");
                return instance.say(LineKind::Warn, text);
            }
        };
        let names = |of: &HashSet<String>| {
            let ours = on
                .iter()
                .filter(|f| f.sha512.as_ref().is_some_and(|h| of.contains(h)));
            ours.map(|f| f.plugin.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        };
        let minecraft = &target.minecraft;
        if !lost.is_empty() {
            let text = format!(
                "Minecraft {minecraft} için sürümü bulunamayan {what}: {}. Sunucu açılmazsa bunları kapatın.",
                names(&lost)
            );
            instance.say(LineKind::Warn, text);
        }
        if !old.is_empty() {
            let text = format!(
                "Minecraft {minecraft} için güncellenmesi gereken {what}: {}.",
                names(&old)
            );
            instance.say(LineKind::Warn, text);
        }
    }

    async fn installed(
        &self,
        instance: &Arc<Instance>,
    ) -> Result<(HashSet<String>, HashSet<String>)> {
        let list = self.scan(instance).await?;
        // Ağ yoksa tanınmayanlar kurulu sayılmaz; aynı adlı dosya yine ezilmez.
        let hashes: Vec<String> = list.iter().filter_map(|f| f.sha512.clone()).collect();
        let _ = self.modrinth().look_up(&hashes, None).await;
        let projects = hashes
            .iter()
            .filter_map(|h| Some(self.modrinth().known(h)?.project));
        let files = list.iter().map(|f| f.plugin.file.clone());
        Ok((projects.collect(), files.collect()))
    }

    pub(crate) async fn find_plugins(
        &self,
        server: &ServerId,
        text: &str,
        skip: u32,
    ) -> Result<Reply> {
        let instance = self.instance(server)?;
        let target = target(&instance.lock())?;
        let (mut found, total) = self.modrinth().search(&target, text, skip).await?;
        let (projects, _) = self.installed(&instance).await?;
        for plugin in &mut found {
            plugin.installed = projects.contains(&plugin.project);
        }
        Ok(Reply::FoundPlugins { found, total })
    }

    pub(crate) async fn plugin_offer(&self, server: &ServerId, project: &str) -> Result<Reply> {
        let instance = self.instance(server)?;
        let target = target(&instance.lock())?;
        let (projects, files) = self.installed(&instance).await?;
        let offer = self.modrinth().offer(project, &target, &projects, &files);
        let (mut offer, plan) = offer.await?;
        let list = self.scan(&instance).await?;
        let off = list
            .into_iter()
            .map(|f| f.plugin)
            .filter(|p| !p.on && p.project.as_ref().is_some_and(|id| plan.have.contains(id)));
        offer.off = off.map(|p| p.name).collect();
        let mut offers = instance.offers();
        offers.retain(|p| p.picks[0].project != offer.project);
        if offers.len() >= OFFERS {
            offers.remove(0);
        }
        offers.push(plan);
        Ok(Reply::PluginOffer { offer })
    }

    /// Yalnızca kullanıcıya gösterilmiş öneri kurulur: adı söylenmeyen bir şey inmez.
    pub(crate) fn install_plugin(
        &self,
        server: &ServerId,
        project: &str,
        release: &str,
    ) -> Result<Reply> {
        self.not_closing()?;
        let instance = self.instance(server)?;
        let mut data = instance.lock();
        changeable(&data)?;
        let target = target(&data)?;
        let plan = instance
            .offers()
            .iter()
            .find(|plan| {
                let root = &plan.picks[0];
                root.project == project && root.release == release && plan.target == target
            })
            .cloned();
        let plan =
            plan.ok_or("Bu öneri artık geçerli değil. Eklentinin sayfasını yeniden açın.")?;
        let job = Job::begin(&instance, &mut data, "Hazırlanıyor", Kind::Plugin)?;
        let (service, job) = (self.clone(), Arc::new(job));
        tokio::spawn(async move {
            let result = service.try_install_plugin(&job, plan).await;
            service.finish_plugin_job(job, result).await;
        });
        Ok(Reply::Done)
    }

    async fn try_install_plugin(&self, job: &Arc<Job>, plan: Plan) -> Result<()> {
        let list = self.scan(&job.instance).await?;
        let owner = |project: &str| -> Vec<String> {
            let same = list
                .iter()
                .filter(|f| f.plugin.project.as_deref() == Some(project));
            same.map(|f| f.plugin.file.clone()).collect()
        };
        let mut wanted = Vec::new();
        for (i, pick) in plan.picks.into_iter().enumerate() {
            let old = owner(&pick.project);
            // Öneriden sonra kurulmuş gereklilik yeniden kurulmaz.
            if i == 0 || old.is_empty() {
                wanted.push((pick, old, true));
            }
        }
        // Kurulu eklentinin üstüne kurmak güncellemedir; onun kuralına uyar.
        let replaces = !wanted[0].1.is_empty();
        self.fetch_and_place(job, wanted, replaces).await
    }

    pub(crate) fn update_plugin(&self, server: &ServerId, file: String) -> Result<Reply> {
        self.plugin_job(server, "Yeni sürüm aranıyor", |service, job| async move {
            let found = service.listed(&job, &file).await?;
            if found.queued {
                return Err("Bu eklentinin değişikliği zaten yeniden başlatmayı bekliyor.".into());
            }
            let modrinth = service.modrinth();
            let hash = found.sha512.ok_or("Eklenti dosyası okunamadı.")?;
            if modrinth.known(&hash).is_none() {
                modrinth.look_up(std::slice::from_ref(&hash), None).await?;
            }
            let mine = modrinth
                .known(&hash)
                .ok_or("Bu dosya Modrinth'te tanınmıyor, elle güncellenmeli.")?;
            let target = target(&job.instance.lock())?;
            let latest = modrinth.latest(&mine.project, &target).await?;
            let (projects, files) = service.installed(&job.instance).await?;
            let name = &found.plugin.name;
            let plan = modrinth
                .plan(name, &latest, &target, &projects, &files)
                .await?;
            // Aynı projenin elle konmuş ikinci jar'ı da gider.
            let list = service.scan(&job.instance).await?;
            let same = list
                .iter()
                .filter(|f| f.plugin.project.as_ref() == Some(&mine.project));
            let old = same.map(|f| f.plugin.file.clone()).collect();
            if let [_, needs @ ..] = plan.picks.as_slice()
                && !needs.is_empty()
            {
                let needs: Vec<_> = needs.iter().map(|p| p.title.as_str()).collect();
                return Err(format!(
                    "Yeni sürüm şunları da istiyor: {}. Eklentiyi arayıp yeniden kurun.",
                    needs.join(", ")
                ));
            }
            let pick = plan.picks.into_iter().next().ok_or("Sürüm bulunamadı.")?;
            if pick.release == mine.release || pick.date <= mine.date {
                return Err("Eklenti zaten güncel.".into());
            }
            let wanted = vec![(pick, old, found.plugin.on)];
            service.fetch_and_place(&job, wanted, true).await
        })
    }

    pub(crate) fn delete_plugin(&self, server: &ServerId, file: String) -> Result<Reply> {
        self.plugin_job(server, "Hazırlanıyor", |service, job| async move {
            service.listed(&job, &file).await?;
            job.span(0.0, 0.95);
            service
                .make_backup(&job, BackupReason::BeforeUpdate)
                .await?;
            job.check()?;
            service.apply(&job, vec![Change::Delete { file }]).await
        })
    }

    pub(crate) async fn switch_plugin(
        &self,
        server: &ServerId,
        file: String,
        on: bool,
    ) -> Result<Reply> {
        self.not_closing()?;
        let instance = self.instance(server)?;
        let job = {
            let mut data = instance.lock();
            changeable(&data)?;
            Arc::new(Job::begin(&instance, &mut data, "", Kind::Quiet)?)
        };
        let result = match self.listed(&job, &file).await {
            Ok(_) => self.apply(&job, vec![Change::Switch { file, on }]).await,
            Err(e) => Err(e),
        };
        end_job(job, &mut instance.lock(), None);
        self.publish_plugins(&instance).await;
        result.map(|()| Reply::Done)
    }

    pub(crate) fn plugin_job<F>(
        &self,
        server: &ServerId,
        step: &str,
        act: impl FnOnce(Service, Arc<Job>) -> F,
    ) -> Result<Reply>
    where
        F: Future<Output = Result<()>> + Send + 'static,
    {
        self.not_closing()?;
        let instance = self.instance(server)?;
        let mut data = instance.lock();
        changeable(&data)?;
        let job = Arc::new(Job::begin(&instance, &mut data, step, Kind::Plugin)?);
        let work = act(self.clone(), job.clone());
        let service = self.clone();
        tokio::spawn(async move {
            let result = work.await;
            service.finish_plugin_job(job, result).await;
        });
        Ok(Reply::Done)
    }

    /// Liste "bitti" haberinden önce gider.
    async fn finish_plugin_job(&self, job: Arc<Job>, result: Result<()>) {
        let instance = job.instance.clone();
        self.publish_plugins(&instance).await;
        end_job(job, &mut instance.lock(), result.err());
    }

    async fn listed(&self, job: &Arc<Job>, file: &str) -> Result<Found> {
        let file = file.to_owned();
        blocking(job, move |job| job.instance.plugins.find(&file)).await
    }

    pub(crate) async fn apply(&self, job: &Arc<Job>, changes: Vec<Change>) -> Result<()> {
        blocking(job, move |job| {
            // Kilitli dosya yalnızca süreç dururken bekletilir.
            let open = job.instance.lock().loaded.is_some();
            job.instance.plugins.change(changes, open)
        })
        .await
    }

    /// Hepsini indirip doğrular, gerekiyorsa yedek alır, sonra birlikte yerine koyar.
    /// `(dosya, yerine geçtikleri, açık mı)`
    async fn fetch_and_place(
        &self,
        job: &Arc<Job>,
        wanted: Vec<(Pick, Vec<String>, bool)>,
        back_up: bool,
    ) -> Result<()> {
        let total: u64 = wanted.iter().map(|(pick, ..)| pick.bytes).sum();
        let free = self.config().free_space;
        crate::backup::check_space(free(self.home()), total)?;
        job.span(0.0, if back_up { 0.3 } else { 0.95 });
        let mut done = 0;
        let mut drafts = Vec::new();
        let mut changes = Vec::new();
        for (pick, old, on) in &wanted {
            let draft = job.instance.plugins.draft()?;
            let step = format!("{} indiriliyor", pick.title);
            let show = |part: f32| {
                let bytes = done as f32 + part * pick.bytes as f32;
                job.report(&step, bytes / total as f32);
            };
            tokio::select! {
                result = self.modrinth().download(pick, &draft.0, show) => result?,
                () = until_cancelled(job) => return job.check(),
            }
            done += pick.bytes;
            let path = draft.0.clone();
            let software = job.instance.lock().record.software;
            blocking(job, move |_| Plugins::check(&path, software)).await?;
            let staged = draft.0.file_name().unwrap_or_default().to_string_lossy();
            changes.push(Change::Place {
                old: old.clone(),
                staged: staged.into_owned(),
                name: pick.name.clone(),
                on: *on,
                version: pick.version.clone(),
            });
            drafts.push(draft);
        }
        if back_up {
            job.span(0.3, 0.95);
            self.make_backup(job, BackupReason::BeforeUpdate).await?;
        }
        job.check()?;
        for (pick, ..) in &wanted {
            self.modrinth().remember(pick);
        }
        if wanted.iter().any(|(pick, ..)| pick.project == RECORDER) {
            // Eklentiden önce: ilk açılışta hazır olsun.
            prefer_sqlite(job.instance.folder())?;
        }
        let result = self.apply(job, changes).await;
        if result.is_ok() {
            // Taslaklar yerine geçti ya da sırada bekliyor; silinmesinler.
            drafts.into_iter().for_each(std::mem::forget);
        }
        result
    }
}
