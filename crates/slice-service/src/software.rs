//! Sunucu türleri: hangi sürümler var, nasıl kurulur, nasıl başlatılır.

use std::{
    cmp::Reverse,
    collections::{BTreeMap, HashMap},
    fs,
    path::Path,
    process::Stdio,
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

use serde::Deserialize;
use slice_proto::{GameVersion, Software};
use tokio::{io::AsyncBufReadExt, process::Command};

use crate::{
    Result,
    files::Temporary,
    install::{Download, Hash, Web},
};

pub const JAR: &str = "server.jar";
const FABRIC: &str = "fabric-server-launch.jar";
/// Installer burada çalışır; bitince dosyalar sunucu klasörüne geçer.
pub const BENCH: &str = "slice-kurulum";
/// Sürüm listeleri bu kadar süre yeniden sorulmaz.
const FRESH: Duration = Duration::from_secs(30 * 60);
/// Installer bu kadar süre hiç yazmazsa takılmıştır.
const SILENCE: Duration = Duration::from_secs(5 * 60);
const LONGEST: Duration = Duration::from_secs(40 * 60);

/// Bu tür bu sürümde kurulup açılabiliyor mu? Kaynağın listelediği ama çalışmayacağı
/// bilinenler gösterilmez.
fn works(software: Software, version: &str) -> bool {
    let Some(version) = numbers(version) else {
        return false;
    };
    let oldest = match software {
        // Mojang'ın sunucu dosyası verdiği ilk sürüm.
        Software::Vanilla => [1, 2, 5],
        Software::Paper => [1, 7, 10],
        Software::Fabric => [1, 14, 0],
        // Kurucu 1.5.2'de başlar, ama onun ilk açılışta indirdiği kütüphaneler artık yok.
        Software::Forge => [1, 6, 1],
        Software::NeoForge => [1, 20, 1],
        // Minecraft değil.
        Software::Facepunch => return false,
    };
    // Forge 1.7.2 hiçbir Java 8'de açılmaz (sıralarken çöker), 1.16.4 ise 8u321 ve sonrasında;
    // ikisinin de düzeltilmiş yapısı yayımlanmadı.
    let broken = software == Software::Forge && [[1, 7, 2], [1, 16, 4]].contains(&version);
    version >= oldest && !broken
}

pub fn label(software: Software) -> &'static str {
    match software {
        Software::Paper => "Paper",
        Software::Vanilla => "Vanilla",
        Software::Fabric => "Fabric",
        Software::Forge => "Forge",
        Software::NeoForge => "NeoForge",
        Software::Facepunch => "Rust",
    }
}

/// Eklentilerin ya da modların klasörü. Vanilla ikisini de çalıştırmaz.
pub fn addons(software: Software) -> Option<&'static str> {
    match software {
        Software::Paper => Some("plugins"),
        Software::Vanilla | Software::Facepunch => None,
        Software::Fabric | Software::Forge | Software::NeoForge => Some("mods"),
    }
}

/// Hata metinleri "eklenti" diye yazılmıştır; modlu sunucuda kullanıcıya "mod" denir.
pub fn wording(software: Software, text: String) -> String {
    const WORDS: [(&str, &str); 8] = [
        ("Eklentinin", "Modun"),
        ("eklentinin", "modun"),
        ("Eklentiyi", "Modu"),
        ("eklentiyi", "modu"),
        ("Eklentiler", "Modlar"),
        ("eklentiler", "modlar"),
        ("Eklenti", "Mod"),
        ("eklenti", "mod"),
    ];
    if addons(software) != Some("mods") {
        return text;
    }
    (WORDS.iter()).fold(text, |text, (old, new)| text.replace(old, new))
}

/// "26.4.1" → [26, 4, 1]; ön sürümler `None`.
pub fn numbers(version: &str) -> Option<[u32; 3]> {
    let mut found = [0; 3];
    let mut parts = version.split('.');
    for place in &mut found {
        match parts.next() {
            Some(part) => *place = part.parse().ok()?,
            None => break,
        }
    }
    (parts.next().is_none() && version.contains('.')).then_some(found)
}

/// Kurulacak tek yapı.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub software: Software,
    /// Minecraft sürümü.
    pub minecraft: String,
    /// Paper'ın yapı numarası, ötekilerde 0.
    pub build: u32,
    /// Fabric yükleyicisinin, Forge ya da NeoForge'un kendi sürümü.
    pub loader: Option<String>,
    pub stable: bool,
    source: Source,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Source {
    Jar(Download),
    Installer(Download),
}

impl Release {
    pub fn is(&self, minecraft: &str, build: u32, loader: Option<&str>) -> bool {
        self.minecraft == minecraft && self.build == build && self.loader.as_deref() == loader
    }
}

type Listed = HashMap<Software, (Instant, Vec<GameVersion>)>;

#[derive(Default)]
pub struct Catalog {
    listed: Mutex<Listed>,
}

#[derive(Deserialize)]
struct Loader {
    version: String,
    stable: bool,
}

#[derive(Deserialize)]
struct Promotions {
    promos: BTreeMap<String, String>,
}

/// NeoForge'un ilk yapıları Forge adıyla çıktı: `net.neoforged:forge:1.20.1-47.1.106`.
const FIRST_NEOFORGE: &str = "1.20.1-";

/// NeoForge sürümü Minecraft'ınkini taşır: 21.1.77 → 1.21.1, 21.0.5 → 1.21, 26.3.0.9 → 26.3.
fn neoforge_game(version: &str) -> Option<String> {
    if version.starts_with(FIRST_NEOFORGE) {
        return Some("1.20.1".into());
    }
    let version = version.split('-').next()?;
    let parts: Vec<u32> = version
        .split('.')
        .map(|p| p.parse().ok())
        .collect::<Option<_>>()?;
    match parts.as_slice() {
        [major, minor, _] if (20..26).contains(major) => Some(match minor {
            0 => format!("1.{major}"),
            minor => format!("1.{major}.{minor}"),
        }),
        [major, minor, patch, _] if *major >= 26 => Some(match patch {
            0 => format!("{major}.{minor}"),
            patch => format!("{major}.{minor}.{patch}"),
        }),
        _ => None,
    }
}

/// Sayı sayı karşılaştırılır: 26.3.0.119 > 26.3.0.20.
fn rank(version: &str) -> Vec<u32> {
    let version = version.strip_prefix(FIRST_NEOFORGE).unwrap_or(version);
    let version = version.split(['-', '+']).next().unwrap_or("");
    version.split('.').map(|p| p.parse().unwrap_or(0)).collect()
}

fn finished(version: &str) -> bool {
    let version = version.strip_prefix(FIRST_NEOFORGE).unwrap_or(version);
    !version.contains('-')
}

/// `maven-metadata.xml` içindeki `<version>` değerleri.
fn maven_versions(xml: &str) -> Vec<String> {
    let parts = xml.split("<version>").skip(1);
    let versions = parts.filter_map(|part| part.split_once("</version>"));
    versions
        .map(|(version, _)| version.trim().to_owned())
        .collect()
}

/// Adrese ve yola giren sürüm adı.
fn plain(version: &str) -> Result<&str> {
    let ok = |b: u8| b.is_ascii_alphanumeric() || b".-+_".contains(&b);
    let fine = (1..=64).contains(&version.len())
        && version.bytes().all(ok)
        && !version.contains("..")
        && !version.starts_with(['.', '-']);
    fine.then_some(version)
        .ok_or_else(|| "Sürüm adı geçersiz.".into())
}

impl Web {
    /// Yeniden eskiye, yalnızca yayımlanmış sürümler.
    pub async fn versions(&self, software: Software) -> Result<Vec<GameVersion>> {
        let known = {
            let listed = self
                .catalog
                .listed
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            listed.get(&software).cloned()
        };
        if let Some((at, versions)) = &known
            && at.elapsed() < FRESH
        {
            return Ok(versions.clone());
        }
        let found = match self.fetch_versions(software).await {
            Ok(found) => found,
            // Ağ gitmişse eldeki liste hiç yoktan iyidir.
            Err(e) => return known.map(|(_, versions)| versions).ok_or(e),
        };
        let mut found: Vec<GameVersion> = (found.into_iter())
            .filter(|(id, _)| works(software, id))
            .map(|(id, stable)| GameVersion { id, stable })
            .collect();
        found.sort_by_key(|v| Reverse(numbers(&v.id)));
        found.dedup_by(|a, b| a.id == b.id);
        if found.is_empty() {
            return Err(format!("{} için sürüm bulunamadı.", label(software)));
        }
        let mut listed = self
            .catalog
            .listed
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        listed.insert(software, (Instant::now(), found.clone()));
        Ok(found)
    }

    async fn fetch_versions(&self, software: Software) -> Result<Vec<(String, bool)>> {
        let sources = self.sources();
        match software {
            Software::Facepunch => Ok(Vec::new()),
            Software::Paper => self.paper_versions(numbers_ok).await,
            Software::Vanilla => {
                let releases = self.game_releases().await?;
                Ok(releases.into_iter().map(|id| (id, true)).collect())
            }
            Software::Fabric => {
                let url = format!("{}/v2/versions/game", sources.fabric);
                let games: Vec<Loader> = self.json(&url).await?;
                let games = games.into_iter().filter(|g| g.stable);
                let stable = self.fabric_loader().await?.1;
                Ok(games.map(|g| (g.version, stable)).collect())
            }
            Software::Forge => {
                let mut found: BTreeMap<String, bool> = BTreeMap::new();
                for key in self.forge_promotions().await?.keys() {
                    if let Some((game, kind)) = key.rsplit_once('-') {
                        *found.entry(game.to_owned()).or_default() |= kind == "recommended";
                    }
                }
                Ok(found.into_iter().collect())
            }
            Software::NeoForge => {
                let mut found: BTreeMap<String, bool> = BTreeMap::new();
                for version in self.neoforge_versions().await? {
                    if let Some(game) = neoforge_game(&version) {
                        *found.entry(game).or_default() |= finished(&version);
                    }
                }
                Ok(found.into_iter().collect())
            }
        }
    }

    /// Yükleyicinin en yeni kararlısı; hiç yoksa en yenisi.
    async fn fabric_loader(&self) -> Result<(String, bool)> {
        let url = format!("{}/v2/versions/loader", self.sources().fabric);
        let loaders: Vec<Loader> = self.json(&url).await?;
        let best = loaders.iter().find(|l| l.stable).or(loaders.first());
        let best = best.ok_or("Fabric yükleyicisi bulunamadı.")?;
        Ok((best.version.clone(), best.stable))
    }

    async fn forge_promotions(&self) -> Result<BTreeMap<String, String>> {
        let found: Promotions = self.json(&self.sources().forge_promotions).await?;
        Ok(found.promos)
    }

    /// 1.7 – 1.10 arası yapıların adının sonunda sürüm bir daha yazar:
    /// `1.7.10-10.13.4.1614-1.7.10`. Promosyon listesi bunu söylemez.
    async fn forge_name(&self, game: &str, build: &str) -> Result<String> {
        let name = format!("{game}-{build}");
        if numbers(game).is_none_or(|n| n >= [1, 13, 0]) {
            return Ok(name);
        }
        let root = &self.sources().forge;
        let url = format!("{root}/net/minecraftforge/forge/maven-metadata.xml");
        let all = maven_versions(&self.text(&url).await?);
        let longer = format!("{name}-");
        (all.into_iter())
            .find(|v| *v == name || v.starts_with(&longer))
            .ok_or_else(|| format!("Forge {game} bulunamadı."))
    }

    async fn neoforge_versions(&self) -> Result<Vec<String>> {
        let list = async |name: &str| {
            let root = &self.sources().neoforge;
            let url = format!("{root}/net/neoforged/{name}/maven-metadata.xml");
            Ok::<_, String>(maven_versions(&self.text(&url).await?))
        };
        let mut all = list("neoforge").await?;
        // Tek eski sürüm için ötekiler de listesiz kalmasın.
        all.extend(list("forge").await.unwrap_or_default());
        // `1.20.1-47.1.7-beta` gibi adlar ilk listede de vardır.
        all.dedup();
        Ok(all)
    }

    /// `wanted` yoksa bu türün en yeni kararlı sürümü.
    pub async fn release(&self, software: Software, wanted: Option<&str>) -> Result<Release> {
        let name = label(software);
        let versions = self.versions(software).await?;
        let version = match wanted {
            Some(wanted) => (versions.iter().find(|v| v.id == wanted))
                .ok_or_else(|| format!("{name} için Minecraft {wanted} sürümü yok."))?,
            None => (versions.iter().find(|v| v.stable))
                .ok_or_else(|| format!("{name} için kararlı bir sürüm bulunamadı."))?,
        };
        let game = version.id.as_str();
        match software {
            Software::Facepunch => Err("Rust sunucusu Steam'den kurulur.".into()),
            Software::Paper => {
                let paper = self.paper(game).await?;
                Ok(Release {
                    software,
                    minecraft: paper.version,
                    build: paper.build,
                    loader: None,
                    stable: paper.stable,
                    source: Source::Jar(paper.jar),
                })
            }
            Software::Vanilla => self.exact(software, game, 0, None).await,
            Software::Fabric => {
                let (loader, stable) = self.fabric_loader().await?;
                let found = self.exact(software, game, 0, Some(&loader)).await?;
                Ok(Release { stable, ..found })
            }
            Software::Forge => {
                let promos = self.forge_promotions().await?;
                let best = promos.get(&format!("{game}-recommended"));
                let stable = best.is_some();
                let loader = best.or_else(|| promos.get(&format!("{game}-latest")));
                let loader = loader.ok_or_else(|| format!("Forge {game} bulunamadı."))?;
                let loader = self.forge_name(game, loader).await?;
                let found = self.exact(software, game, 0, Some(&loader)).await?;
                Ok(Release { stable, ..found })
            }
            Software::NeoForge => {
                let all = self.neoforge_versions().await?;
                let ours = all
                    .iter()
                    .filter(|v| neoforge_game(v).as_deref() == Some(game));
                let best = ours.max_by_key(|v| (finished(v), rank(v)));
                let loader = best.ok_or_else(|| format!("NeoForge {game} bulunamadı."))?;
                self.exact(software, game, 0, Some(loader)).await
            }
        }
    }

    /// Belirli bir yapı: yedeğe dönerken ya da eksik dosyaları yeniden kurarken.
    pub async fn exact(
        &self,
        software: Software,
        game: &str,
        build: u32,
        loader: Option<&str>,
    ) -> Result<Release> {
        let sources = self.sources();
        let loader = loader.map(plain).transpose()?;
        let needed = || loader.ok_or("Yükleyicinin sürümü bilinmiyor.");
        let source = match software {
            Software::Facepunch => return Err("Rust sunucusu Steam'den kurulur.".into()),
            Software::Paper => Source::Jar(self.paper_build(game, build).await?.jar),
            Software::Vanilla => Source::Jar(self.vanilla(game).await?),
            Software::Fabric => {
                needed()?;
                let url = format!("{}/v2/versions/installer", sources.fabric);
                let installers: Vec<Loader> = self.json(&url).await?;
                let best = installers.iter().find(|i| i.stable).or(installers.first());
                let version = plain(&best.ok_or("Fabric kurucusu bulunamadı.")?.version)?;
                let url = format!(
                    "{}/net/fabricmc/fabric-installer/{version}/fabric-installer-{version}.jar",
                    sources.fabric_files
                );
                Source::Installer(self.maven_file(url).await?)
            }
            Software::Forge | Software::NeoForge => {
                let version = needed()?;
                let (root, group, name) = maven_place(software, version, sources);
                let url = format!("{root}/{group}/{version}/{name}-{version}-installer.jar");
                Source::Installer(self.maven_file(url).await?)
            }
        };
        Ok(Release {
            software,
            minecraft: game.to_owned(),
            build,
            loader: loader.map(str::to_owned),
            stable: loader.is_none_or(|l| !l.contains("beta") && !l.contains("alpha")),
            source,
        })
    }

    /// Maven dosyanın özetini yanında, ayrı bir dosyada verir.
    async fn maven_file(&self, url: String) -> Result<Download> {
        let sum = |text: String| {
            let sum = text
                .split_whitespace()
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            sum.bytes().all(|b| b.is_ascii_hexdigit()).then_some(sum)
        };
        let strong = self.text(&format!("{url}.sha256")).await.ok().and_then(sum);
        let hash = match strong.filter(|s| s.len() == 64) {
            Some(sum) => Hash::Sha256(sum),
            None => {
                let sum = sum(self.text(&format!("{url}.sha1")).await?).filter(|s| s.len() == 40);
                Hash::Sha1(sum.ok_or("Kurucunun özeti okunamadı.")?)
            }
        };
        Ok(Download {
            name: url.rsplit('/').next().unwrap_or("").to_owned(),
            url,
            hash,
            size: None,
        })
    }

    /// Yapıyı `folder`'a kurar. Önce kenarda hazırlanır; hata olursa eldeki dosyalar durur.
    pub async fn install(
        &self,
        release: &Release,
        folder: &Path,
        java: &Path,
        mut report: impl FnMut(&str, f32),
    ) -> Result<()> {
        let name = label(release.software);
        let bench = folder.join(BENCH);
        if bench.exists() {
            fs::remove_dir_all(&bench).map_err(|e| format!("Eski artık silinemedi: {e}"))?;
        }
        fs::create_dir(&bench).map_err(|e| format!("Kurulum klasörü açılamadı: {e}"))?;
        let bench = Temporary(bench);
        let step = format!("{name} indiriliyor");
        match &release.source {
            Source::Jar(jar) => {
                self.download(jar, &bench.0.join(JAR), |part| report(&step, part))
                    .await?;
            }
            Source::Installer(file) => {
                let installer = bench.0.join("kurucu.jar");
                self.download(file, &installer, |part| report(&step, part * 0.2))
                    .await?;
                let mut args = vec!["-jar".to_owned(), "kurucu.jar".into()];
                if release.software == Software::Fabric {
                    let loader = release.loader.clone().unwrap_or_default();
                    args.extend(["server", "-mcversion"].map(str::to_owned));
                    args.extend([release.minecraft.clone(), "-loader".into(), loader]);
                    args.push("-downloadMinecraft".into());
                } else {
                    args.push("--installServer".into());
                }
                let mut show = |line: &str, part: f32| report(line, 0.2 + part * 0.8);
                // Forge'un dosya sunucusu az istenen kütüphaneyi 10-20 sn geç verir, eski kurucu ise
                // 5 sn bekler. İnenler durur, yeniden deneyince kaldığı yerden sürer.
                let old = numbers(&release.minecraft).is_some_and(|n| n < [1, 17, 0]);
                let patient = release.software == Software::Forge && old;
                let (mut had, mut stuck) = (0, 0);
                loop {
                    let ran = run_installer(java, &args, &bench.0, name, &mut show).await;
                    let Err(e) = ran.and_then(|()| libraries(&bench.0, release)) else {
                        break;
                    };
                    let have = files_in(&bench.0.join("libraries"));
                    stuck = if have > had { 0 } else { stuck + 1 };
                    had = have;
                    if !patient || stuck == 4 {
                        return Err(e);
                    }
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }
                // 1.11 ve 1.12 kurucusunun boş mod listesi; kullanıcınınkinin yerine geçmesin.
                let _ = fs::remove_dir_all(bench.0.join("mods"));
                let _ = fs::remove_file(&installer);
                let _ = fs::remove_file(bench.0.join("kurucu.jar.log"));
                let _ = fs::remove_file(bench.0.join("installer.log"));
            }
        }
        let ready = launch(&bench.0, release.software, release.loader.as_deref());
        ready.map_err(|_| format!("{name} kurucusu bitti ama sunucu dosyaları eksik."))?;
        let (from, to) = (bench.0.clone(), folder.to_owned());
        let modded = release.software != Software::Paper && release.software != Software::Vanilla;
        tokio::task::spawn_blocking(move || move_in(&from, &to, modded))
            .await
            .map_err(|_| "Sunucu dosyaları taşınamadı.")?
    }
}

fn files_in(folder: &Path) -> usize {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    let count = |e: fs::DirEntry| match e.file_type() {
        Ok(kind) if kind.is_dir() => files_in(&e.path()),
        _ => 1,
    };
    entries.map(count).sum()
}

/// Eski Forge kurucusu bir kütüphaneyi indiremese de bazen "tamam" der. Jar'ın istedikleri
/// gerçekten yerinde mi?
fn libraries(folder: &Path, release: &Release) -> Result<()> {
    let start = launch(folder, release.software, release.loader.as_deref())
        .map_err(|_| "Forge kurucusu bitti ama sunucu dosyaları eksik.")?;
    let [flag, jar] = start.as_slice() else {
        return Ok(());
    };
    if release.software != Software::Forge || flag != "-jar" {
        return Ok(());
    }
    let missing = class_path(&folder.join(jar))
        .into_iter()
        .find(|path| path.starts_with("libraries/") && !folder.join(path).is_file());
    match missing {
        Some(path) => Err(format!("Forge kütüphanesi indirilemedi: {path}")),
        None => Ok(()),
    }
}

fn class_path(jar: &Path) -> Vec<String> {
    let read = || {
        let mut zip = zip::ZipArchive::new(fs::File::open(jar).ok()?).ok()?;
        let entry = zip.by_name("META-INF/MANIFEST.MF").ok()?;
        let mut text = String::new();
        std::io::Read::read_to_string(&mut std::io::Read::take(entry, 1 << 20), &mut text).ok()?;
        // 72. sütunda bölünen satır bir boşlukla sürer.
        let text = text.replace("\r\n", "\n").replace("\n ", "");
        let line = text.lines().find_map(|l| l.strip_prefix("Class-Path: "))?;
        Some(line.split(' ').map(str::to_owned).collect())
    };
    read().unwrap_or_default()
}

fn numbers_ok(version: &str) -> bool {
    works(Software::Paper, version)
}

fn group(software: Software, version: &str) -> &'static str {
    match software {
        Software::Forge => "net/minecraftforge/forge",
        _ if version.starts_with(FIRST_NEOFORGE) => "net/neoforged/forge",
        _ => "net/neoforged/neoforge",
    }
}

fn maven_place<'a>(
    software: Software,
    version: &str,
    sources: &'a crate::install::Sources,
) -> (&'a str, &'static str, &'static str) {
    let (root, group) = (
        if software == Software::Forge {
            &sources.forge
        } else {
            &sources.neoforge
        },
        group(software, version),
    );
    (root, group, group.rsplit('/').next().unwrap_or(group))
}

/// Sunucu klasörünün kökünde, türün kendisine ait ve yeniden kurulabilen dosya mı?
pub fn is_runtime(name: &str) -> bool {
    let forge = ["forge-", "neoforge-", "minecraftforge-universal-"];
    let forge = forge.iter().any(|start| name.starts_with(start));
    matches!(name, JAR | FABRIC | "run.sh" | "run.bat" | BENCH)
        || forge && name.ends_with(".jar")
        || name.starts_with("minecraft_server.") && name.ends_with(".jar")
}

/// Hazırlanan dosyaları yerine koyar. Eski sürümün kütüphaneleri yenisiyle karışmasın.
fn move_in(from: &Path, to: &Path, modded: bool) -> Result<()> {
    let failed = |e: std::io::Error| format!("Sunucu dosyaları taşınamadı: {e}");
    for entry in fs::read_dir(to).map_err(failed)?.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if modded && name == "libraries" {
            fs::remove_dir_all(entry.path()).map_err(failed)?;
        } else if is_runtime(&name) && name != BENCH && name != JAR {
            fs::remove_file(entry.path()).map_err(failed)?;
        }
    }
    for entry in fs::read_dir(from).map_err(failed)? {
        let entry = entry.map_err(failed)?;
        let place = to.join(entry.file_name());
        // Kullanıcının Java ayarları gibi, elle değiştirilen dosya korunur.
        if entry.file_name() == "user_jvm_args.txt" && place.exists() {
            continue;
        }
        fs::rename(entry.path(), place).map_err(failed)?;
    }
    Ok(())
}

/// Java'ya verilecek, sunucuyu açan argümanlar. Dosyalar eksikse hata.
pub fn launch(folder: &Path, software: Software, loader: Option<&str>) -> Result<Vec<String>> {
    let jar = |name: &str| {
        let there = folder.join(name).is_file();
        there.then(|| vec!["-jar".to_owned(), name.to_owned()])
    };
    let args = match software {
        Software::Facepunch => return Err("Rust sunucusu Java ile açılmaz.".into()),
        Software::Paper | Software::Vanilla => jar(JAR),
        Software::Fabric => jar(FABRIC).filter(|_| folder.join(JAR).is_file()),
        Software::Forge | Software::NeoForge => {
            let version = plain(loader.unwrap_or(""))?;
            let group = group(software, version);
            let os = if cfg!(windows) {
                "win_args.txt"
            } else {
                "unix_args.txt"
            };
            // Java, argüman dosyasında Windows'ta da düz eğik çizgiyi anlar.
            let file = format!("libraries/{group}/{version}/{os}");
            if folder.join(&file).is_file() {
                let mut args = Vec::new();
                if folder.join("user_jvm_args.txt").is_file() {
                    args.push("@user_jvm_args.txt".to_owned());
                }
                args.push(format!("@{file}"));
                Some(args)
            } else {
                // 1.16.5 ve öncesi düz jar ile açılır.
                // 1.12.1 ve öncesinde adında `universal` geçer, 1.6'da sırası da başkadır.
                jar(&format!("forge-{version}.jar"))
                    .or_else(|| jar(&format!("forge-{version}-universal.jar")))
                    .or_else(|| jar(&format!("minecraftforge-universal-{version}.jar")))
            }
        }
    };
    args.ok_or_else(|| "Sunucu dosyaları eksik.".into())
}

async fn run_installer(
    java: &Path,
    args: &[String],
    folder: &Path,
    name: &str,
    report: &mut impl FnMut(&str, f32),
) -> Result<()> {
    let mut command = Command::new(java);
    command
        .args(args)
        .current_dir(folder)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // Kurulum iptal edilirse kurucu da ölür.
        .kill_on_drop(true);
    crate::process::hide_window(&mut command);
    let mut child = command
        .spawn()
        .map_err(|e| format!("{name} kurucusu başlatılamadı: {e}"))?;
    let (send, mut lines) = tokio::sync::mpsc::channel::<String>(256);
    if let Some(out) = child.stdout.take() {
        tokio::spawn(forward(out, send.clone()));
    }
    if let Some(err) = child.stderr.take() {
        tokio::spawn(forward(err, send.clone()));
    }
    drop(send);
    let start = Instant::now();
    let mut shown = start.checked_sub(Duration::from_secs(1)).unwrap_or(start);
    let mut count = 0u32;
    let mut last = String::new();
    loop {
        let line = match tokio::time::timeout(SILENCE, lines.recv()).await {
            Ok(Some(line)) => line,
            Ok(None) => break,
            Err(_) => return Err(format!("{name} kurucusu yanıt vermiyor, durduruldu.")),
        };
        if start.elapsed() > LONGEST {
            return Err(format!("{name} kurucusu çok uzun sürdü, durduruldu."));
        }
        let line: String = line
            .trim()
            .chars()
            .filter(|c| !c.is_control())
            .take(200)
            .collect();
        if line.is_empty() || line.starts_with("Picked up ") {
            continue;
        }
        count += 1;
        // Kaç satır yazacağı bilinmez: ilerleme yavaşlayarak sona yaklaşır.
        if shown.elapsed() > Duration::from_millis(300) {
            shown = Instant::now();
            let short: String = line.chars().take(60).collect();
            let part = 1.0 - (-(count as f32) / 250.0).exp();
            report(&format!("{name} kuruluyor: {short}"), part * 0.98);
        }
        if !line.starts_with("at ") {
            last = line;
        }
    }
    let status = tokio::time::timeout(SILENCE, child.wait()).await;
    match status {
        Ok(Ok(status)) if status.success() => Ok(()),
        Ok(Ok(_)) => Err(format!("{name} kurucusu hata verdi: {last}")),
        _ => Err(format!("{name} kurucusu kapanmadı, durduruldu.")),
    }
}

async fn forward(pipe: impl tokio::io::AsyncRead + Unpin, send: tokio::sync::mpsc::Sender<String>) {
    let mut pipe = tokio::io::BufReader::new(pipe);
    let mut buffer = Vec::new();
    while let Ok(1..) = pipe.read_until(b'\n', &mut buffer).await {
        let line = String::from_utf8_lossy(&buffer).into_owned();
        buffer.clear();
        if send.send(line).await.is_err() {
            break;
        }
    }
}

/// Aynı yapıya dönerken kütüphaneler sonradan taşınır, kökteki dosyalar kopyalanır.
pub fn copy_runtime(from: &Path, to: &Path) -> Result<()> {
    let failed = |e: std::io::Error| format!("Sunucu dosyaları kopyalanamadı: {e}");
    for entry in fs::read_dir(from).map_err(failed)? {
        let entry = entry.map_err(failed)?;
        let name = entry.file_name();
        let kind = entry.file_type().map_err(failed)?;
        if kind.is_file() && is_runtime(&name.to_string_lossy()) {
            fs::copy(entry.path(), to.join(&name)).map_err(failed)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files;

    #[test]
    fn versions_are_read_from_each_source() {
        for (version, game) in [
            ("20.2.93", Some("1.20.2")),
            ("21.0.167", Some("1.21")),
            ("21.1.269", Some("1.21.1")),
            ("26.3.0.119", Some("26.3")),
            ("26.4.1.7-beta", Some("26.4.1")),
            ("0.25w14craftmine.3-beta", None),
        ] {
            assert_eq!(neoforge_game(version).as_deref(), game, "{version}");
        }
        assert!(rank("26.3.0.119") > rank("26.3.0.20-beta"));
        assert_eq!(neoforge_game("1.20.1-47.1.106").as_deref(), Some("1.20.1"));
        assert!(rank("1.20.1-47.1.106") > rank("1.20.1-47.1.79"));
        assert!(finished("1.20.1-47.1.106") && !finished("26.4.1.7-beta"));
        for (software, version, can) in [
            (Software::Vanilla, "1.2.5", true),
            (Software::Vanilla, "1.2.4", false),
            (Software::Paper, "1.7.10", true),
            (Software::Paper, "26.4-rc-1", false),
            (Software::Forge, "1.5.2", false),
            (Software::Forge, "1.6.4", true),
            (Software::Forge, "1.7.2", false),
            (Software::Forge, "1.16.4", false),
            (Software::NeoForge, "1.20.1", true),
        ] {
            assert_eq!(works(software, version), can, "{software:?} {version}");
        }
        let xml = "<latest>9</latest><versions><version>1.2</version>\n<version> 1.10 </version></versions>";
        assert_eq!(maven_versions(xml), ["1.2", "1.10"]);
        assert_eq!(numbers("1.21"), Some([1, 21, 0]));
        assert!(numbers("26.4-rc-1").is_none() && numbers("26").is_none());
        assert!(numbers("26.3") > numbers("1.21.11"));
        for bad in ["", "../x", "a/b", ".x", "a..b"] {
            assert!(plain(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn modded_servers_say_mod() {
        let text = "Eklentinin dosya adı bozuk. Eklentiyi arayın, eklenti zaten güncel.";
        let modded = wording(Software::Fabric, text.into());
        assert_eq!(
            modded,
            "Modun dosya adı bozuk. Modu arayın, mod zaten güncel."
        );
        assert_eq!(wording(Software::Paper, text.into()), text);
    }

    #[test]
    fn each_kind_starts_its_own_way() {
        let name = format!("slice-tur-{}", files::random_hex(8).unwrap());
        let dir = Temporary(std::env::temp_dir().join(name));
        fs::create_dir(&dir.0).unwrap();
        let put = |path: &str| {
            let path = dir.0.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "x").unwrap();
        };
        assert!(launch(&dir.0, Software::Paper, None).is_err());
        put(FABRIC);
        assert!(
            launch(&dir.0, Software::Fabric, None).is_err(),
            "oyunun jar'ı eksik"
        );
        put(JAR);
        assert_eq!(
            launch(&dir.0, Software::Vanilla, None).unwrap(),
            ["-jar", JAR]
        );
        assert_eq!(
            launch(&dir.0, Software::Fabric, None).unwrap(),
            ["-jar", FABRIC]
        );
        put("forge-1.16.5-36.2.34.jar");
        let old = launch(&dir.0, Software::Forge, Some("1.16.5-36.2.34")).unwrap();
        assert_eq!(old, ["-jar", "forge-1.16.5-36.2.34.jar"]);
        for (loader, jar) in [
            (
                "1.7.10-10.13.4.1614-1.7.10",
                "forge-1.7.10-10.13.4.1614-1.7.10-universal.jar",
            ),
            (
                "1.6.4-9.11.1.1345",
                "minecraftforge-universal-1.6.4-9.11.1.1345.jar",
            ),
        ] {
            put(jar);
            let start = launch(&dir.0, Software::Forge, Some(loader)).unwrap();
            assert_eq!(start, ["-jar", jar]);
            assert!(is_runtime(jar));
        }
        let os = if cfg!(windows) { "win" } else { "unix" };
        put(&format!(
            "libraries/net/neoforged/neoforge/26.3.0.119/{os}_args.txt"
        ));
        put("user_jvm_args.txt");
        let new = launch(&dir.0, Software::NeoForge, Some("26.3.0.119")).unwrap();
        let file = format!("@libraries/net/neoforged/neoforge/26.3.0.119/{os}_args.txt");
        assert_eq!(new, ["@user_jvm_args.txt".to_owned(), file]);
        assert!(launch(&dir.0, Software::NeoForge, Some("../x")).is_err());
        assert!(launch(&dir.0, Software::NeoForge, Some("26.3.0.120")).is_err());
        assert!(is_runtime("forge-26.3-66.1.13-shim.jar") && !is_runtime("forge-config.toml"));
    }
}
