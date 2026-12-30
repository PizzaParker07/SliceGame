//! Rust sunucusunda eklenti istekleri: Carbon'u kurma ve kaldırma, bilgisayardaki dosyadan ekleme,
//! ayarlar. Dosya işleri `carbon.rs`'te.
//!
//! uMod'a bağlanılmaz: koşulları 18 yaş istiyor ve taramayı yasaklıyor, bkz. docs/rust.md.

use std::{
    path::Path,
    sync::{Arc, PoisonError},
    time::{Duration, Instant},
};

use serde::Deserialize;
use slice_proto::{
    Ask, BackupReason, Event, Framework, Game, ModuleChange, Modules, Plugin, Reply, ServerId,
};

use crate::{
    Result,
    carbon::{Candidate, Carbon, Installed, Module, Version},
    files,
    install::{Download, Hash, Web},
    plugwork::changeable,
    service::{Instance, Service},
    steam,
    work::{Job, blocking, not_busy, until_cancelled},
};

const NAME: &str = "Carbon";
const PAGE: &str = "https://carbonmod.gg";
/// Kararlı yapının adı. Aynı ad altında yenilenir; bu yüzden özet her seferinde sorulur.
const BUILD: &str = "production_build";
const WINDOWS: &str = "Carbon.Windows.Release.zip";
const LINUX: &str = "Carbon.Linux.Release.tar.gz";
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
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    size: u64,
    /// "sha256:..."
    digest: Option<String>,
    browser_download_url: String,
}

/// `files`: paketin inebileceği tek adres.
fn offer(builds: Vec<Build>, release: Release, files: &str, windows: bool) -> Result<Offer> {
    let version = builds.into_iter().find(|build| build.name == BUILD);
    let version = version
        .ok_or("Carbon'un kararlı sürümü bulunamadı.")?
        .version;
    let asset = release
        .assets
        .into_iter()
        .find(|a| a.name == if windows { WINDOWS } else { LINUX });
    let asset = asset.ok_or("Carbon'un bu bilgisayara uyan paketi bulunamadı.")?;
    let sha256 = asset
        .digest
        .as_deref()
        .and_then(|d| d.strip_prefix("sha256:"));
    let sha256 = sha256.ok_or("Carbon paketinin özeti yayımlanmamış, güvenle kurulamıyor.")?;
    let plain = version.len() < 40 && version.chars().all(|c| c.is_ascii_graphic());
    if !plain || !asset.browser_download_url.starts_with(files) {
        return Err("Carbon'un yayım bilgisi beklenen biçimde değil.".into());
    }
    Ok(Offer {
        version,
        sha256: sha256.to_owned(),
        url: asset.browser_download_url,
        bytes: asset.size,
    })
}

impl Web {
    /// `windows`: oyunun kurulu olduğu sistem; hizmet süresince değişmez.
    async fn carbon(&self, windows: bool) -> Result<Offer> {
        let kept = || self.carbon.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((at, offer)) = &*kept()
            && at.elapsed() < FRESH
        {
            return Ok(offer.clone());
        }
        let sources = self.sources();
        let (builds, release) = tokio::try_join!(
            self.json(&sources.carbon_builds),
            self.json(&sources.carbon_release),
        )?;
        let offer = offer(builds, release, &sources.carbon_files, windows)?;
        *kept() = Some((Instant::now(), offer.clone()));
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
    fn carbon(&self) -> Carbon {
        Carbon::new(self.folder())
    }

    /// Diskteki liste ve bilinen son hatalar.
    fn carbon_plugins(&self) -> Vec<Plugin> {
        let list = self.carbon().list();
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
            let list = self.carbon().list().into_iter();
            let mut same = list.filter(|p| p.source.as_ref().is_some_and(|s| s.name == name));
            same.next().map(|p| p.file)
        };
        let mut troubles = self.troubles.lock().unwrap_or_else(PoisonError::into_inner);
        let changed = troubles.line(line, file_of);
        drop(troubles);
        // Yeni yüklenen eklentinin ayar dosyası da o anda oluşur.
        if changed || line.starts_with("Loaded plugin ") {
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
                let latest = self.carbon_offer().await;
                Ok(Reply::Framework {
                    framework: Framework {
                        name: NAME.into(),
                        installed: installed(&instance),
                        bytes: latest.as_ref().map(|offer| offer.bytes),
                        latest: latest.map(|offer| offer.version),
                        page: PAGE.into(),
                    },
                })
            }
            Ask::InstallFramework { version, .. } => {
                must_be_closed(&instance)?;
                self.plugin_job(
                    server,
                    "Carbon hazırlanıyor",
                    move |service, job| async move { service.install_carbon(&job, &version).await },
                )
            }
            Ask::RemoveFramework { .. } => {
                must_be_closed(&instance)?;
                if installed(&instance).is_none() {
                    return Err("Carbon kurulu değil.".into());
                }
                self.plugin_job(server, "Hazırlanıyor", |service, job| async move {
                    job.span(0.0, 0.95);
                    service
                        .make_backup(&job, BackupReason::BeforeUpdate)
                        .await?;
                    job.check()?;
                    blocking(&job, |job| job.instance.carbon().remove_program()).await
                })
            }
            Ask::ReadPlugin { path, .. } => {
                off_thread(move || {
                    let new = Candidate::read(&path)?;
                    let file = format!("{}.cs", new.source.class);
                    let old = instance.carbon().find(&file).ok();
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
                    })
                })
                .await
            }
            Ask::AddPlugin { path, sha256, .. } => {
                self.plugin_job(
                    server,
                    "Eklenti ekleniyor",
                    move |service, job| async move {
                        let new = blocking(&job, move |_| Candidate::read(&path)).await?;
                        let file = format!("{}.cs", new.source.class);
                        let carbon = job.instance.carbon();
                        if carbon.find(&file).is_ok() {
                            // Elle düzenlenmiş eskisi geri alınabilsin.
                            job.span(0.0, 0.95);
                            service
                                .make_backup(&job, BackupReason::BeforeUpdate)
                                .await?;
                            job.check()?;
                        }
                        blocking(&job, move |job| {
                            let file = carbon.add(&new, &sha256)?;
                            job.instance.forget_trouble(&file);
                            Ok(())
                        })
                        .await
                    },
                )
            }
            Ask::SwitchPlugin { file, on, .. } => {
                self.not_closing()?;
                ready_to_change(&instance)?;
                off_thread(move || {
                    instance.carbon().switch(&file, on)?;
                    instance.forget_trouble(&file);
                    instance.publish_carbon();
                    Ok(Reply::Done)
                })
                .await
            }
            Ask::DeletePlugin { file, .. } => {
                instance.carbon().find(&file)?;
                self.plugin_job(server, "Hazırlanıyor", move |service, job| async move {
                    job.span(0.0, 0.95);
                    service
                        .make_backup(&job, BackupReason::BeforeUpdate)
                        .await?;
                    job.check()?;
                    blocking(&job, move |job| {
                        job.instance.carbon().delete(&file)?;
                        job.instance.forget_trouble(&file);
                        Ok(())
                    })
                    .await
                })
            }
            Ask::PluginSettings { file, .. } => {
                let read = off_thread(move || instance.carbon().settings(&file));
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
                off_thread(move || own.carbon().save_settings(&file, &text, &stamp)).await?;
                if open {
                    // Carbon ayar dosyasını izlemez; eklenti yeniden yüklenince okur.
                    self.console(server, &format!("c.reload {name}"))?;
                }
                Ok(Reply::Done)
            }
            Ask::Modules { .. } => {
                needs_carbon(&instance)?;
                let modules = off_thread(move || modules(&instance.carbon())).await?;
                Ok(Reply::Modules { modules })
            }
            Ask::SetModules { change, .. } => self.set_modules(server, instance, change).await,
            _ => Err(
                "Rust eklentileri henüz bir mağazadan aranamıyor. Eklentiyi bilgisayarınızdaki \
                      `.cs` dosyasından ekleyin."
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
        let carbon = instance.carbon();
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
        carbon: &Carbon,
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
    async fn carbon_offer(&self) -> Option<Offer> {
        let service = self.clone();
        let asked =
            tokio::spawn(async move { service.web().carbon(service.rust_is_windows()).await });
        if let Ok(Ok(Ok(offer))) = tokio::time::timeout(PATIENCE, asked).await {
            return Some(offer);
        }
        let kept = self.web().carbon.lock();
        let kept = kept.unwrap_or_else(PoisonError::into_inner);
        kept.as_ref().map(|(_, offer)| offer.clone())
    }

    async fn install_carbon(&self, job: &Arc<Job>, version: &str) -> Result<()> {
        let offer = self.web().carbon(self.rust_is_windows()).await?;
        if offer.version != version {
            return Err("Carbon'un yeni sürümü çıktı. Ekranı yenileyip yeniden deneyin.".into());
        }
        // Paket ve açılmışı.
        let free = self.config().free_space;
        crate::backup::check_space(free(self.home()), offer.bytes.saturating_mul(5))?;
        job.span(0.0, 0.9);
        let archive = files::Temporary(job.instance.folder().join("carbon-paketi.yeni"));
        let file = Download {
            name: NAME.into(),
            url: offer.url,
            hash: Hash::Sha256(offer.sha256.clone()),
            size: Some(offer.bytes),
        };
        let show = |part| job.report("Carbon indiriliyor", part);
        tokio::select! {
            result = self.web().download(&file, &archive.0, show) => result?,
            () = until_cancelled(job) => return job.check(),
        }
        job.report("Carbon kuruluyor", 1.0);
        let game = steam::game_folder(self.home());
        let version = Version {
            version: offer.version,
            sha256: offer.sha256,
        };
        blocking(job, move |job| {
            job.instance.carbon().install(&archive.0, &version, &game)
        })
        .await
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

fn installed(instance: &Instance) -> Option<String> {
    let carbon = instance.carbon();
    let version = carbon.version().map(|v| v.version);
    // Elle kurulmuş Carbon'un sürümü yazmaz.
    version.or_else(|| carbon.is_installed().then(|| "?".into()))
}

fn ready_to_change(instance: &Instance) -> Result<()> {
    let data = instance.lock();
    changeable(&data)?;
    not_busy(&data)
}

fn needs_carbon(instance: &Instance) -> Result<()> {
    if installed(instance).is_none() {
        return Err("Bu ayar için önce Carbon kurulmalı.".into());
    }
    Ok(())
}

fn modules(carbon: &Carbon) -> Result<Modules> {
    Ok(Modules {
        gather: carbon.module(Module::Gather)?,
        stack: carbon.module(Module::Stack)?,
    })
}

fn must_be_closed(instance: &Instance) -> Result<()> {
    if changeable(&instance.lock())? {
        return Err("Carbon kurulurken ya da kaldırılırken sunucu kapalı olmalı.".into());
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

/// Oyunun açılışına eklenecekler. Carbon'un ayarı kullanıcı ya da eklenti eliyle değiştiyse kendini
/// güncelleme ve istatistik yine kapatılır.
pub fn prepare(folder: &Path, game: &Path) -> Result<crate::carbon::Launch> {
    let carbon = Carbon::new(folder);
    if carbon.is_installed() {
        carbon.quiet(false)?;
    }
    Ok(carbon.launch(game))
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
        let found = offer(builds(), release(Some("sha256:ab"), good), from, false).unwrap();
        assert_eq!(
            (found.version.as_str(), found.sha256.as_str()),
            ("2.0.274", "ab")
        );
        assert!(offer(builds(), release(None, good), from, false).is_err());
        assert!(offer(builds(), release(Some("md5:ab"), good), from, false).is_err());
        assert!(
            offer(
                builds(),
                release(Some("sha256:ab"), "https://baska.net/x"),
                from,
                false
            )
            .is_err()
        );
        assert!(offer(Vec::new(), release(Some("sha256:ab"), good), from, false).is_err());
    }
}
