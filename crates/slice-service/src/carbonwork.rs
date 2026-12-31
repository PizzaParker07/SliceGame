//! Rust sunucusunda eklenti istekleri: Carbon'u ya da Oxide'ı kurma, kaldırma ve aralarında geçiş,
//! bilgisayardaki dosyadan ekleme, ayarlar. Dosya işleri `carbon.rs` ve `oxide.rs`'te.
//!
//! uMod'a ve Codefling'e buradan bağlanılmaz: ikisinin koşulları da izin vermiyor, bkz.
//! docs/rust.md. Uygulama onları kullanıcının tarayıcısında açar.

use std::{
    path::Path,
    sync::{Arc, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use serde::Deserialize;
use slice_proto::{
    Ask, BackupReason, Event, Framework, FrameworkKind, Game, ModuleChange, Modules, Plugin, Reply,
    ServerId,
};

use crate::{
    Result,
    carbon::{Candidate, Installed, Mods, Module, Version, unmarked},
    files,
    install::{Download, Hash, Web},
    oxide,
    plugwork::changeable,
    service::{Instance, Service},
    steam,
    work::{Job, blocking, not_busy, until_cancelled},
};

const CARBON: FrameworkKind = FrameworkKind::Carbon;
const OXIDE: FrameworkKind = FrameworkKind::Oxide;
/// Kararlı yapının adı. Aynı ad altında yenilenir; bu yüzden özet her seferinde sorulur.
const BUILD: &str = "production_build";
const WINDOWS: &str = "Carbon.Windows.Release.zip";
const LINUX: &str = "Carbon.Linux.Release.tar.gz";
const OXIDE_WINDOWS: &str = "Oxide.Rust.zip";
const OXIDE_LINUX: &str = "Oxide.Rust-linux.zip";
/// GitHub anahtarsız saatte 60 soruya izin verir.
const FRESH: Duration = Duration::from_secs(10 * 60);

/// Ekran ağı bundan çok beklemez; ağ yokken kurulu sürüm yine görünsün.
const PATIENCE: Duration = Duration::from_secs(3);

/// Kurulabilecek paket. Kullanıcıya sürümü gösterilir, kurulurken özeti tutmalıdır.
#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    version: String,
    sha256: String,
    url: String,
    bytes: u64,
}

#[derive(Deserialize)]
struct Build {
    name: String,
    version: String,
}

#[derive(Deserialize)]
struct Release {
    #[serde(default)]
    tag_name: String,
    assets: Vec<Asset>,
}

/// Son sorulan paketler. `misfit`: indirilip kurulu oyuna (Steam'in yapı numarası) uymadığı
/// görülen Oxide paketinin özeti.
#[derive(Default)]
pub struct Offers {
    carbon: Option<(Instant, Offer)>,
    oxide: Option<(Instant, Offer)>,
    misfit: Option<(String, Option<u32>)>,
}

impl Offers {
    fn of(&mut self, kind: FrameworkKind) -> &mut Option<(Instant, Offer)> {
        match kind {
            CARBON => &mut self.carbon,
            OXIDE => &mut self.oxide,
        }
    }
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    size: u64,
    /// "sha256:..."
    digest: Option<String>,
    browser_download_url: String,
}

/// Carbon'un sürümü yayımın adında yazmaz, kendi listesinden okunur.
fn build(builds: Vec<Build>) -> Result<String> {
    let version = builds.into_iter().find(|build| build.name == BUILD);
    Ok(version
        .ok_or("Carbon'un kararlı sürümü bulunamadı.")?
        .version)
}

/// `files`: paketin inebileceği tek adres.
fn offer(version: String, release: Release, files: &str, wanted: &str) -> Result<Offer> {
    let asset = release.assets.into_iter().find(|a| a.name == wanted);
    let asset = asset.ok_or("Bu bilgisayara uyan paket bulunamadı.")?;
    let sha256 = asset
        .digest
        .as_deref()
        .and_then(|d| d.strip_prefix("sha256:"));
    let sha256 = sha256.ok_or("Paketin özeti yayımlanmamış, güvenle kurulamıyor.")?;
    let plain = (1..40).contains(&version.len()) && version.chars().all(|c| c.is_ascii_graphic());
    if !plain || !asset.browser_download_url.starts_with(files) {
        return Err("Yayım bilgisi beklenen biçimde değil.".into());
    }
    Ok(Offer {
        version,
        sha256: sha256.to_owned(),
        url: asset.browser_download_url,
        bytes: asset.size,
    })
}

impl Web {
    fn offers(&self) -> MutexGuard<'_, Offers> {
        self.frameworks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// `windows`: oyunun kurulu olduğu sistem; hizmet süresince değişmez.
    async fn framework(&self, kind: FrameworkKind, windows: bool) -> Result<Offer> {
        if let Some((at, offer)) = self.offers().of(kind)
            && at.elapsed() < FRESH
        {
            return Ok(offer.clone());
        }
        let sources = self.sources();
        let offer = match kind {
            CARBON => {
                let (builds, release) = tokio::try_join!(
                    self.json(&sources.carbon_builds),
                    self.json(&sources.carbon_release),
                )?;
                let wanted = if windows { WINDOWS } else { LINUX };
                offer(build(builds)?, release, &sources.carbon_files, wanted)?
            }
            OXIDE => {
                let release: Release = self.json(&sources.oxide_release).await?;
                let wanted = if windows { OXIDE_WINDOWS } else { OXIDE_LINUX };
                let version = release.tag_name.trim_start_matches('v').to_owned();
                offer(version, release, &sources.oxide_files, wanted)?
            }
        };
        *self.offers().of(kind) = Some((Instant::now(), offer.clone()));
        Ok(offer)
    }
}

fn shown(found: Installed, trouble: Option<String>) -> Plugin {
    let stem = found.file.trim_end_matches(".cs").to_owned();
    let source = found.source;
    Plugin {
        file: found.file,
        name: source.as_ref().map_or(stem, |s| s.name.clone()),
        version: source
            .as_ref()
            .map(|s| s.version.clone())
            .unwrap_or_default(),
        about: source.as_ref().and_then(|s| s.about.clone()),
        authors: source.map(|s| s.author).into_iter().collect(),
        on: found.on,
        project: None,
        newer: None,
        waits: false,
        trouble,
        settings: found.settings,
    }
}

impl Instance {
    /// Kurulu çatının klasörü.
    fn mods(&self) -> Mods {
        Mods::of(self.folder())
    }

    /// Diskteki liste ve bilinen son hatalar.
    fn carbon_plugins(&self) -> Vec<Plugin> {
        let list = self.mods().list();
        let troubles = self.troubles.lock().unwrap_or_else(PoisonError::into_inner);
        let mut list: Vec<Plugin> = list
            .into_iter()
            .map(|found| {
                let trouble = troubles.get(&found.file).filter(|_| found.on);
                let trouble = trouble.map(str::to_owned);
                shown(found, trouble)
            })
            .collect();
        list.sort_by_cached_key(|p| (p.name.to_lowercase(), p.file.clone()));
        list
    }

    /// Liste daha önce sorulduysa son hâlini duyurur.
    fn publish_carbon(&self) {
        if self.shown_plugins().is_none() {
            return;
        }
        let plugins = self.carbon_plugins();
        self.show_plugins(&plugins, false);
        self.tell(Some(Event::Plugins {
            server: self.id.clone(),
            plugins,
            restart: false,
        }));
    }

    /// Konsolun her satırı buradan geçer; eklentilerin hataları listede de görünsün.
    pub fn hear_plugins(self: &Arc<Self>, line: &str) {
        let file_of = |name: &str| {
            let list = self.mods().list().into_iter();
            let mut same = list.filter(|p| p.source.as_ref().is_some_and(|s| s.name == name));
            same.next().map(|p| p.file)
        };
        let mut troubles = self.troubles.lock().unwrap_or_else(PoisonError::into_inner);
        let changed = troubles.line(line, file_of);
        drop(troubles);
        // Yeni yüklenen eklentinin ayar dosyası da o anda oluşur.
        if changed || unmarked(line).starts_with("Loaded plugin ") {
            let instance = self.clone();
            tokio::task::spawn_blocking(move || instance.publish_carbon());
        }
    }

    /// Yeni süreç: eski hatalar artık bir şey anlatmaz.
    pub fn forget_troubles(&self) {
        *self.troubles.lock().unwrap_or_else(PoisonError::into_inner) = Default::default();
    }
}

impl Service {
    /// Rust sunucusunun eklenti istekleri. `None`: bu istek burada karşılanmaz.
    pub(crate) async fn carbon_answer(&self, ask: &Ask) -> Option<Result<Reply>> {
        let (server, only_rust) = match ask {
            Ask::Plugins { server }
            | Ask::FindPlugins { server, .. }
            | Ask::PluginOffer { server, .. }
            | Ask::InstallPlugin { server, .. }
            | Ask::UpdatePlugin { server, .. }
            | Ask::SwitchPlugin { server, .. }
            | Ask::ReadPlugin { server, .. }
            | Ask::AddPlugin { server, .. }
            | Ask::DeletePlugin { server, .. } => (server, false),
            Ask::Framework { server }
            | Ask::InstallFramework { server, .. }
            | Ask::RemoveFramework { server }
            | Ask::PluginSettings { server, .. }
            | Ask::SavePluginSettings { server, .. }
            | Ask::Modules { server }
            | Ask::SetModules { server, .. } => (server, true),
            _ => return None,
        };
        let instance = match self.instance(server) {
            Ok(instance) => instance,
            Err(e) => return Some(Err(e)),
        };
        if instance.game != Game::Rust {
            return only_rust.then(|| Err("Bu yalnızca Rust sunucularında var.".into()));
        }
        Some(self.carry_out_carbon(server, instance, ask).await)
    }

    async fn carry_out_carbon(
        &self,
        server: &ServerId,
        instance: Arc<Instance>,
        ask: &Ask,
    ) -> Result<Reply> {
        match ask.clone() {
            Ask::Plugins { .. } => {
                let plugins = off_thread(move || {
                    let plugins = instance.carbon_plugins();
                    instance.show_plugins(&plugins, false);
                    Ok(plugins)
                });
                Ok(Reply::Plugins {
                    plugins: plugins.await?,
                    restart: false,
                })
            }
            Ask::Framework { .. } => {
                let (carbon, oxide) = tokio::join!(
                    self.framework_offer(CARBON),
                    self.framework_offer(OXIDE)
                );
                let misfit = self.web().offers().misfit.clone();
                let home = self.home().to_owned();
                off_thread(move || {
                    let (game, build) = (steam::game_folder(&home), steam::installed(&home));
                    let one = |kind, page: &str, latest: Option<Offer>| {
                        let mods = Mods::new(instance.folder(), kind);
                        Framework {
                            kind,
                            name: mods.name().into(),
                            installed: installed(&mods),
                            waits: mods.waits(&game),
                            misfit: latest.as_ref().is_some_and(|offer| {
                                kind == OXIDE && misfit == Some((offer.sha256.clone(), build))
                            }),
                            bytes: latest.as_ref().map(|offer| offer.bytes),
                            latest: latest.map(|offer| offer.version),
                            page: page.into(),
                        }
                    };
                    let list = instance.mods().list();
                    let bound = list.iter().filter_map(|p| p.source.as_ref());
                    let bound = bound.filter(|source| source.only_carbon);
                    Ok(Reply::Framework {
                        plugins: list.len(),
                        only_carbon: bound.map(|source| source.name.clone()).collect(),
                        frameworks: vec![
                            one(CARBON, "https://carbonmod.gg", carbon),
                            one(OXIDE, "https://oxidemod.com", oxide),
                        ],
                    })
                })
                .await
            }
            Ask::InstallFramework {
                framework, version, ..
            } => {
                must_be_closed(&instance)?;
                self.plugin_job(server, "Hazırlanıyor", move |service, job| async move {
                    service.install_framework(&job, framework, &version).await
                })
            }
            Ask::RemoveFramework { .. } => {
                must_be_closed(&instance)?;
                let mods = instance.mods();
                if installed(&mods).is_none() {
                    return Err("Kurulu bir eklenti çatısı yok.".into());
                }
                self.plugin_job(server, "Hazırlanıyor", move |service, job| async move {
                    job.span(0.0, 0.95);
                    service
                        .make_backup(&job, BackupReason::BeforeUpdate)
                        .await?;
                    job.check()?;
                    blocking(&job, move |_| mods.remove_program()).await
                })
            }
            Ask::ReadPlugin { path, inside, .. } => {
                off_thread(move || {
                    let found = Candidate::read(&path, inside.as_deref())?;
                    let new = found.new;
                    let file = format!("{}.cs", new.source.class);
                    let mods = instance.mods();
                    if new.source.only_carbon && mods.kind == OXIDE {
                        return Err(format!(
                            "\"{}\" yalnız Carbon için yazılmış, Oxide'da çalışmaz.",
                            new.source.name
                        ));
                    }
                    let old = mods.find(&file).ok();
                    let settings = old.as_ref().is_some_and(|old| old.settings);
                    // Okunamayan eskinin de yerine geçilecektir; sürümü boş söylenir.
                    let replaces = old.map(|o| o.source.map(|s| s.version).unwrap_or_default());
                    let plugin = Installed {
                        file,
                        on: true,
                        source: Some(new.source),
                        settings,
                    };
                    Ok(Reply::PluginFile {
                        plugin: shown(plugin, None),
                        replaces,
                        sha256: new.sha256,
                        inside: found.inside,
                        more: found.more,
                        extras: found.extras,
                    })
                })
                .await
            }
            Ask::AddPlugin {
                path,
                inside,
                sha256,
                ..
            } => {
                self.plugin_job(
                    server,
                    "Eklenti ekleniyor",
                    move |service, job| async move {
                        let read = move |_: &Job| Candidate::read(&path, inside.as_deref());
                        let new = blocking(&job, read).await?.new;
                        let file = format!("{}.cs", new.source.class);
                        let mods = job.instance.mods();
                        if mods.find(&file).is_ok() {
                            // Elle düzenlenmiş eskisi geri alınabilsin.
                            job.span(0.0, 0.95);
                            service
                                .make_backup(&job, BackupReason::BeforeUpdate)
                                .await?;
                            job.check()?;
                        }
                        let added = blocking(&job, move |job| {
                            let file = mods.add(&new, &sha256)?;
                            job.instance.forget_trouble(&file);
                            mods.find(&file)
                        });
                        let added = added.await?;
                        if added.on {
                            service.tell_oxide(&job.instance, "reload", &added.file);
                        }
                        Ok(())
                    },
                )
            }
            Ask::SwitchPlugin { file, on, .. } => {
                self.not_closing()?;
                ready_to_change(&instance)?;
                let (own, name) = (instance.clone(), file.clone());
                off_thread(move || {
                    own.mods().switch(&file, on)?;
                    own.forget_trouble(&file);
                    own.publish_carbon();
                    Ok(())
                })
                .await?;
                self.tell_oxide(&instance, if on { "reload" } else { "unload" }, &name);
                Ok(Reply::Done)
            }
            Ask::DeletePlugin { file, .. } => {
                instance.mods().find(&file)?;
                self.plugin_job(server, "Hazırlanıyor", move |service, job| async move {
                    job.span(0.0, 0.95);
                    service
                        .make_backup(&job, BackupReason::BeforeUpdate)
                        .await?;
                    job.check()?;
                    let name = file.clone();
                    blocking(&job, move |job| {
                        job.instance.mods().delete(&file)?;
                        job.instance.forget_trouble(&file);
                        Ok(())
                    })
                    .await?;
                    service.tell_oxide(&job.instance, "unload", &name);
                    Ok(())
                })
            }
            Ask::PluginSettings { file, .. } => {
                let read = off_thread(move || instance.mods().settings(&file));
                let (text, stamp) = read.await?;
                Ok(Reply::PluginSettings { text, stamp })
            }
            Ask::SavePluginSettings {
                file, text, stamp, ..
            } => {
                self.not_closing()?;
                ready_to_change(&instance)?;
                let open = instance.is_open();
                let name = file.trim_end_matches(".cs").to_owned();
                let own = instance.clone();
                off_thread(move || own.mods().save_settings(&file, &text, &stamp)).await?;
                if open {
                    // Ayar dosyası izlenmez; eklenti yeniden yüklenince okur.
                    let word = match instance.mods().kind {
                        CARBON => "c",
                        OXIDE => "oxide",
                    };
                    self.console(server, &format!("{word}.reload {name}"))?;
                }
                Ok(Reply::Done)
            }
            Ask::Modules { .. } => {
                needs_carbon(&instance)?;
                let modules = off_thread(move || modules(&instance.mods())).await?;
                Ok(Reply::Modules { modules })
            }
            Ask::SetModules { change, .. } => self.set_modules(server, instance, change).await,
            _ => Err(
                "Rust mağazaları kendi sitelerinde aranır. İndirdiğiniz `.cs` ya da `.zip` dosyasını \
                      ekleyin."
                    .into(),
            ),
        }
    }

    async fn set_modules(
        &self,
        server: &ServerId,
        instance: Arc<Instance>,
        change: ModuleChange,
    ) -> Result<Reply> {
        self.not_closing()?;
        let _turn = instance.modules.lock().await;
        ready_to_change(&instance)?;
        needs_carbon(&instance)?;
        let carbon = instance.mods();
        // Biri geçersizse hiçbiri değişmesin.
        let mut wanted = Vec::new();
        for (module, value) in [
            (Module::Gather, change.gather),
            (Module::Stack, change.stack),
        ] {
            if let Some(value) = value
                && let Some(json) = carbon.module_with(module, value)?
            {
                wanted.push((module, json));
            }
        }
        for (module, json) in wanted {
            if instance.is_open() {
                self.change_live(server, &carbon, module, &json).await?;
            } else {
                carbon.save_module(module, &json)?;
            }
        }
        let modules = modules(&carbon)?;
        instance.tell(Some(Event::Modules {
            server: server.clone(),
            modules,
        }));
        Ok(Reply::Done)
    }

    /// Carbon her açıp kapatmada bellektekini dosyaya yazar. Bu yüzden önce kapatılır, sonra dosya
    /// değişir ve okutulur, en son açılır.
    async fn change_live(
        &self,
        server: &ServerId,
        carbon: &Mods,
        module: Module,
        json: &serde_json::Value,
    ) -> Result<()> {
        let name = module.name();
        let ask = async |command: String| {
            let answer = self.ask_rust(server, command).await?;
            if answer.starts_with("Couldn't find that module") {
                return Err(format!("Carbon'un bu yapımında {name} modülü yok."));
            }
            // Yanıtın ilk satırı iş bitmeden gelebiliyor, Carbon dosyayı ondan sonra yazıyor.
            // Komutlar sırayla çalışır: sonraki yanıtlandıysa bu bitmiştir.
            self.ask_rust(server, "version".into()).await?;
            Ok(())
        };
        ask(format!("c.setmodule {name} 0")).await?;
        let mut closed = json.clone();
        closed["Enabled"] = false.into();
        let result = async {
            carbon.save_module(module, &closed)?;
            ask(format!("c.loadmodule {name}")).await?;
            if json["Enabled"] == true {
                ask(format!("c.setmodule {name} 1")).await?;
            }
            Ok(())
        };
        let result = result.await;
        if result.is_err() {
            // Yarıda kaldı; istenen hâl sonraki açılışta geçerli olsun.
            carbon.save_module(module, json)?;
        }
        result
    }

    /// Ekranda gösterilecek sürüm. Yanıt gecikirse son bilinen; soru arkada sürer, sonraki
    /// açılışa yetişir. Kurarken yeniden sorulduğu için eski bilgi yanlış paket kurdurmaz.
    async fn framework_offer(&self, kind: FrameworkKind) -> Option<Offer> {
        let service = self.clone();
        let asked = tokio::spawn(async move {
            let windows = service.rust_is_windows();
            service.web().framework(kind, windows).await
        });
        if let Ok(Ok(Ok(offer))) = tokio::time::timeout(PATIENCE, asked).await {
            return Some(offer);
        }
        let mut offers = self.web().offers();
        offers.of(kind).as_ref().map(|(_, offer)| offer.clone())
    }

    async fn install_framework(
        &self,
        job: &Arc<Job>,
        kind: FrameworkKind,
        version: &str,
    ) -> Result<()> {
        let mods = Mods::new(job.instance.folder(), kind);
        let name = mods.name();
        let offer = self
            .web()
            .framework(kind, self.rust_is_windows())
            .await
            .map_err(|e| format!("{name} indirilemedi: {e}"))?;
        if offer.version != version {
            return Err(format!(
                "{name} yeni bir sürüm çıkardı. Ekranı yenileyip yeniden deneyin."
            ));
        }
        // Paket ve açılmışı; Oxide'da oyunun `Managed` klasörü de kopyalanır.
        let free = self.config().free_space;
        let copy = if kind == OXIDE { 100_000_000 } else { 0 };
        let needed = offer.bytes.saturating_mul(5).saturating_add(copy);
        crate::backup::check_space(free(self.home()), needed)?;
        let place = format!("{}-paketi.yeni", name.to_lowercase());
        let archive = files::Temporary(job.instance.folder().join(place));
        job.span(0.0, 0.6);
        let file = Download {
            name: name.into(),
            url: offer.url,
            hash: Hash::Sha256(offer.sha256.clone()),
            size: Some(offer.bytes),
        };
        let step = format!("{name} indiriliyor");
        let show = |part| job.report(&step, part);
        tokio::select! {
            result = self.web().download(&file, &archive.0, show) => result?,
            () = until_cancelled(job) => return job.check(),
        }
        let game = steam::game_folder(self.home());
        if kind == OXIDE {
            // Yedekten ve dosya taşımaktan önce bilinsin.
            let (package, game) = (archive.0.clone(), game.clone());
            let fits = blocking(job, move |_| oxide::Oxide::fits(&package, &game));
            if !fits.await? {
                self.web().offers().misfit = Some((offer.sha256, steam::installed(self.home())));
                return Err(oxide::MISFIT.into());
            }
        }
        if !mods.is_installed() && !job.instance.mods().list().is_empty() {
            job.span(0.6, 0.95);
            self.make_backup(job, BackupReason::BeforeUpdate).await?;
            job.check()?;
        }
        job.span(0.95, 1.0);
        job.report(&format!("{name} kuruluyor"), 0.0);
        let version = Version {
            version: offer.version,
            sha256: offer.sha256,
        };
        blocking(job, move |_| mods.install(&archive.0, &version, &game)).await
    }

    /// Oxide yalnızca yeni ve silinen dosyayı görür; yerine geçeni ve adı değişeni görmez.
    /// Sunucu kapalıysa ya da Carbon'luysa bir şey yapmaz.
    fn tell_oxide(&self, instance: &Instance, word: &str, file: &str) {
        if instance.is_open() && instance.mods().kind == OXIDE {
            let name = file.trim_end_matches(".cs");
            // Kapanmakta olan sunucu dinlemez; dosya yerinde, sonraki açılışta geçerlidir.
            let _ = self.console(&instance.id, &format!("oxide.{word} {name}"));
        }
    }

    pub(crate) async fn publish_carbon(&self, instance: &Arc<Instance>) {
        let instance = instance.clone();
        let _ = tokio::task::spawn_blocking(move || instance.publish_carbon()).await;
    }
}

impl Instance {
    fn forget_trouble(&self, file: &str) {
        let mut troubles = self.troubles.lock().unwrap_or_else(PoisonError::into_inner);
        troubles.forget(file);
    }

    fn is_open(&self) -> bool {
        matches!(self.lock().state, slice_proto::State::Running { .. })
    }
}

fn installed(mods: &Mods) -> Option<String> {
    let version = mods.version().map(|v| v.version);
    // Elle kurulmuş Carbon'un sürümü yazmaz.
    version.or_else(|| mods.is_installed().then(|| "?".into()))
}

fn ready_to_change(instance: &Instance) -> Result<()> {
    let data = instance.lock();
    changeable(&data)?;
    not_busy(&data)
}

fn needs_carbon(instance: &Instance) -> Result<()> {
    let mods = instance.mods();
    if mods.kind != CARBON || !mods.is_installed() {
        return Err("Bu ayar için önce Carbon kurulmalı.".into());
    }
    Ok(())
}

fn modules(carbon: &Mods) -> Result<Modules> {
    Ok(Modules {
        gather: carbon.module(Module::Gather)?,
        stack: carbon.module(Module::Stack)?,
    })
}

fn must_be_closed(instance: &Instance) -> Result<()> {
    if changeable(&instance.lock())? {
        return Err("Eklenti çatısı kurulurken ya da kaldırılırken sunucu kapalı olmalı.".into());
    }
    Ok(())
}

async fn off_thread<T: Send + 'static>(
    act: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    tokio::task::spawn_blocking(act)
        .await
        .map_err(|_| "İş beklenmedik şekilde durdu.")?
}

/// Oyunun açılışına eklenecekler. Çatının ayarı kullanıcı ya da eklenti eliyle değiştiyse kendini
/// güncelleme ve istatistik yine kapatılır.
pub fn prepare(folder: &Path, game: &Path) -> Result<crate::carbon::Launch> {
    let mods = Mods::of(folder);
    if mods.is_installed() {
        mods.gather()?;
        mods.quiet(false)?;
    }
    mods.launch(game)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(digest: Option<&str>, url: &str) -> Release {
        serde_json::from_value(serde_json::json!({"assets": [
            {"name": "Carbon.Linux.Debug.tar.gz", "size": 1, "digest": "sha256:yanlis",
             "browser_download_url": url},
            {"name": LINUX, "size": 7, "digest": digest, "browser_download_url": url},
        ]}))
        .unwrap()
    }

    #[test]
    fn only_a_verifiable_package_is_offered() {
        // api.carbonmod.gg'nin 30 Aralık 2026'daki yanıtından.
        let builds = || -> Vec<Build> {
            serde_json::from_str(
                r#"[{"name":"edge_build","version":"3.1.1393","prerelease":true},
                    {"name":"production_build","version":"2.0.274","date":1798121551}]"#,
            )
            .unwrap()
        };
        let good = "https://github.com/CarbonCommunity/Carbon/releases/download/x";
        let from = "https://github.com/CarbonCommunity/Carbon/releases/download/";
        let offer = |builds, release| offer(build(builds)?, release, from, LINUX);
        let found = offer(builds(), release(Some("sha256:ab"), good)).unwrap();
        assert_eq!(
            (found.version.as_str(), found.sha256.as_str()),
            ("2.0.274", "ab")
        );
        assert!(offer(builds(), release(None, good)).is_err());
        assert!(offer(builds(), release(Some("md5:ab"), good)).is_err());
        assert!(offer(builds(), release(Some("sha256:ab"), "https://baska.net/x")).is_err());
        assert!(offer(Vec::new(), release(Some("sha256:ab"), good)).is_err());
    }
}
