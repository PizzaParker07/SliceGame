//! Modrinth: arama, sürüm seçimi, dosya tanıma, indirme ve simgeler.
//!
//! Giden isteklerde yalnızca arama metni, Minecraft sürümü, proje ve sürüm kimlikleri ve
//! dosya özetleri vardır. Sunucu, oyuncu ya da kullanıcı bilgisi gönderilmez.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant, SystemTime},
};

use reqwest::{RequestBuilder, Response, StatusCode, Url, header};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha512};
use slice_proto::{Channel, FoundPlugin, PluginOffer, Software};
use tokio::{io::AsyncWriteExt, sync::Semaphore};

use crate::{Result, files, install::web_error, plugins::safe_name};

/// Paper'ın yükleyebildiği türler.
const PAPER: &[&str] = &["paper", "spigot", "bukkit"];
pub const PAGE: u32 = 20;

const MAX_REPLY: usize = 16 * 1024 * 1024;
const MAX_ICON: usize = 4 * 1024 * 1024;
const MAX_FILE: u64 = 256 * 1024 * 1024;
/// Zorunlu eklentiler zincirinde en çok bu kadar proje.
const MAX_NEEDS: usize = 25;

const HOUR: Duration = Duration::from_secs(3600);
/// Tanınmayan dosya ve yeni sürüm bilgisi bu kadar süre yeniden sorulmaz.
const RECHECK: Duration = HOUR;
const ICON_AGE: Duration = Duration::from_secs(7 * 24 * 3600);
const ICON: u32 = 128;

/// Aranan eklentinin ya da modun çalışacağı sunucu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub software: Software,
    pub minecraft: String,
}

impl Target {
    fn loaders(&self) -> &'static [&'static str] {
        match self.software {
            Software::Paper => PAPER,
            Software::Vanilla | Software::Facepunch => &[],
            Software::Fabric => &["fabric"],
            Software::Forge => &["forge"],
            Software::NeoForge => &["neoforge"],
        }
    }

    fn modded(&self) -> bool {
        self.software != Software::Paper
    }

    /// Aynı dosyanın yeni sürümü hem oyuna hem yükleyiciye bağlıdır.
    fn key(&self) -> String {
        format!(
            "{}/{}",
            self.loaders().first().unwrap_or(&""),
            self.minecraft
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Version {
    pub id: String,
    pub project_id: String,
    pub version_number: String,
    version_type: String,
    date_published: String,
    #[serde(default)]
    loaders: Vec<String>,
    #[serde(default)]
    game_versions: Vec<String>,
    files: Vec<RemoteFile>,
    #[serde(default)]
    dependencies: Vec<Dependency>,
    /// Bu sürümün nerede kurulu olması gerektiği.
    #[serde(default)]
    environment: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
struct RemoteFile {
    url: String,
    filename: String,
    #[serde(default)]
    primary: bool,
    size: u64,
    hashes: Hashes,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
struct Hashes {
    sha512: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
struct Dependency {
    project_id: Option<String>,
    version_id: Option<String>,
    file_name: Option<String>,
    dependency_type: String,
}

impl Version {
    fn channel(&self) -> Channel {
        match self.version_type.as_str() {
            "release" => Channel::Release,
            "beta" => Channel::Beta,
            _ => Channel::Alpha,
        }
    }

    fn fits(&self, target: &Target) -> bool {
        let loaders = target.loaders();
        self.game_versions.contains(&target.minecraft)
            && self.loaders.iter().any(|l| loaders.contains(&l.as_str()))
    }

    fn file(&self) -> Option<&RemoteFile> {
        let primary = self.files.iter().find(|f| f.primary);
        primary.or_else(|| self.files.first())
    }

    fn required(&self) -> impl Iterator<Item = &Dependency> {
        self.dependencies
            .iter()
            .filter(|d| d.dependency_type == "required")
    }
}

/// Oyuncunun bilgisayarında da kurulu olmak zorunda mı? Projenin eski `client_side` alanı
/// kabadır; `environment` varsa o da sayılır.
fn on_players_too(client_side: &str, environment: Option<&[String]>) -> bool {
    client_side == "required"
        || environment
            .unwrap_or_default()
            .iter()
            .any(|e| e == "client_and_server")
}

/// Önce kararlı, yoksa beta, yoksa alpha; her birinin en yenisi.
fn best(versions: Vec<Version>, target: &Target) -> Option<Version> {
    let rank = |v: &Version| match v.channel() {
        Channel::Release => 2,
        Channel::Beta => 1,
        Channel::Alpha => 0,
    };
    versions
        .into_iter()
        .filter(|v| v.fits(target))
        .max_by(|a, b| (rank(a), &a.date_published).cmp(&(rank(b), &b.date_published)))
}

/// Kurulacak tek dosya; adı ve adresi denetlenmiştir.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pick {
    pub project: String,
    pub title: String,
    pub release: String,
    pub version: String,
    pub date: String,
    pub name: String,
    pub sha512: String,
    pub bytes: u64,
    url: Url,
}

/// Kullanıcıya gösterilen önerinin tam karşılığı. İlki istenen, gerisi gerektirdikleri.
#[derive(Clone, Debug)]
pub struct Plan {
    pub target: Target,
    pub picks: Vec<Pick>,
    /// Oyuncuların bilgisayarında da kurulu olması gerekenlerin adları.
    pub players_too: Vec<String>,
    /// Zorunlu olup zaten kurulu projeler.
    pub have: HashSet<String>,
}

/// Özetinden tanınan dosya.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Known {
    pub project: String,
    pub release: String,
    pub date: String,
}

#[derive(Default)]
struct Store {
    /// SHA-512 → proje. Değişmez, diskte de tutulur.
    known: BTreeMap<String, Known>,
    unknown: HashMap<String, Instant>,
    /// (SHA-512, Minecraft sürümü) → daha yeni sürüm.
    newer: HashMap<(String, String), (Instant, Option<String>)>,
    /// Proje → simge adresi. `None`: simgesi yok.
    icons: HashMap<String, Option<String>>,
}

pub struct Modrinth {
    client: reqwest::Client,
    api: Url,
    cdn: Url,
    folder: PathBuf,
    store: Mutex<Store>,
    blocked: Mutex<Option<Instant>>,
    drawing: Semaphore,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Proje ve sürüm kimlikleri dışarıdan gelir ve adrese girer.
fn plain_id(id: &str) -> Result<&str> {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
    let ok = (1..=64).contains(&id.len()) && id.bytes().all(plain);
    ok.then_some(id)
        .ok_or_else(|| "Eklenti kimliği geçersiz.".into())
}

impl Modrinth {
    pub fn new(api: &str, cdn: &str, home: &Path) -> Result<Self> {
        let url = |text: &str| Url::parse(text).map_err(|e| format!("{text} adresi bozuk: {e}"));
        let (api, cdn) = (url(api)?, url(cdn)?);
        let client = reqwest::Client::builder()
            .user_agent(concat!("SliceGame/", env!("CARGO_PKG_VERSION")))
            .https_only(api.scheme() == "https")
            // Yönlendirme, dosyayı başka bir yerden indirtebilirdi.
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(30))
            .build()
            .map_err(|e| format!("Ağ istemcisi kurulamadı: {e}"))?;
        let folder = home.join("modrinth");
        let known = fs::read(folder.join("dosyalar.json")).ok();
        let known = known.and_then(|text| serde_json::from_slice(&text).ok());
        Ok(Self {
            client,
            api,
            cdn,
            folder,
            store: Mutex::new(Store {
                known: known.unwrap_or_default(),
                ..Store::default()
            }),
            blocked: Mutex::default(),
            drawing: Semaphore::new(4),
        })
    }

    // ---- İstek ----

    fn url(&self, parts: &[&str], query: &[(&str, &str)]) -> Url {
        let mut url = self.api.clone();
        if let Ok(mut path) = url.path_segments_mut() {
            path.pop_if_empty().extend(parts);
        }
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        url
    }

    async fn send(&self, request: RequestBuilder) -> Result<Response> {
        let wait = lock(&self.blocked).map(|until| until.saturating_duration_since(Instant::now()));
        if let Some(wait) = wait.filter(|w| !w.is_zero()) {
            return Err(busy(wait));
        }
        let reply = request.send().await.map_err(|e| web_error(&e))?;
        let number =
            |name: &str| -> Option<u64> { reply.headers().get(name)?.to_str().ok()?.parse().ok() };
        let limited = reply.status() == StatusCode::TOO_MANY_REQUESTS;
        if limited || number("x-ratelimit-remaining") == Some(0) {
            let reset = number("retry-after").or(number("x-ratelimit-reset"));
            let wait = Duration::from_secs(reset.unwrap_or(60).clamp(1, 600));
            *lock(&self.blocked) = Some(Instant::now() + wait);
            if limited {
                return Err(busy(wait));
            }
        }
        reply.error_for_status().map_err(|e| web_error(&e))
    }

    async fn json<T: DeserializeOwned>(&self, request: RequestBuilder) -> Result<T> {
        let bytes = body(self.send(request).await?, MAX_REPLY).await?;
        serde_json::from_slice(&bytes).map_err(|_| "Modrinth'in yanıtı anlaşılamadı.".into())
    }

    async fn get<T: DeserializeOwned>(&self, parts: &[&str], query: &[(&str, &str)]) -> Result<T> {
        self.json(self.client.get(self.url(parts, query))).await
    }

    // ---- Arama ve öneri ----

    pub async fn search(
        &self,
        target: &Target,
        text: &str,
        skip: u32,
    ) -> Result<(Vec<FoundPlugin>, u32)> {
        let text: String = text.trim().chars().take(100).collect();
        let loaders = target.loaders().iter();
        let loaders: Vec<_> = loaders.map(|l| format!("categories:{l}")).collect();
        let minecraft = &target.minecraft;
        let kind = if target.modded() { "mod" } else { "plugin" };
        let mut facets = serde_json::json!([
            [format!("project_type:{kind}")],
            loaders,
            [format!("versions:{minecraft}")]
        ]);
        if let (true, Some(facets)) = (target.modded(), facets.as_array_mut()) {
            // Yalnız oyuncunun bilgisayarında çalışan modlar gelmesin.
            facets.push(serde_json::json!([
                "server_side:required",
                "server_side:optional"
            ]));
        }
        let order = if text.is_empty() {
            "downloads"
        } else {
            "relevance"
        };
        let query = [
            ("query", text.as_str()),
            ("facets", &facets.to_string()),
            ("index", order),
            ("offset", &skip.to_string()),
            ("limit", &PAGE.to_string()),
        ];
        let page: Page = self.get(&["search"], &query).await?;
        let mut store = lock(&self.store);
        let found = page.hits.into_iter().map(|hit| {
            store.icons.insert(hit.project_id.clone(), hit.icon());
            FoundPlugin {
                project: hit.project_id,
                name: hit.title,
                about: hit.description,
                author: hit.author,
                downloads: hit.downloads,
                installed: false,
                players_too: target.modded()
                    && on_players_too(&hit.client_side, hit.environment.as_deref()),
            }
        });
        Ok((found.collect(), page.total_hits))
    }

    async fn versions(&self, project: &str, target: &Target) -> Result<Vec<Version>> {
        let query = [
            ("loaders", serde_json::json!(target.loaders()).to_string()),
            (
                "game_versions",
                serde_json::json!([target.minecraft]).to_string(),
            ),
            ("include_changelog", "false".into()),
        ];
        let query = query.each_ref().map(|(k, v)| (*k, v.as_str()));
        self.get(&["project", plain_id(project)?, "version"], &query)
            .await
    }

    async fn projects(&self, ids: &[String]) -> Result<Vec<Project>> {
        let ids = serde_json::json!(ids).to_string();
        self.get(&["projects"], &[("ids", ids.as_str())]).await
    }

    /// Modrinth'in aramada gösterdiği geliştirici; bulunamazsa boş.
    async fn author(&self, project: &str) -> String {
        let facets = serde_json::json!([[format!("project_id:{project}")]]).to_string();
        let page: Result<Page> = self.get(&["search"], &[("facets", facets.as_str())]).await;
        let hit = page.ok().and_then(|page| page.hits.into_iter().next());
        hit.map(|hit| hit.author).unwrap_or_default()
    }

    /// `installed`: kurulu projeler, `files`: kurulu dosya adları.
    pub async fn offer(
        &self,
        project: &str,
        target: &Target,
        installed: &HashSet<String>,
        files: &HashSet<String>,
    ) -> Result<(PluginOffer, Plan)> {
        let about: Project = self.get(&["project", plain_id(project)?], &[]).await?;
        let versions = self.versions(&about.id, target).await?;
        if target.modded() && about.server_side == "unsupported" {
            return Err(format!(
                "{} sunucuda çalışmaz, yalnızca oyuncular kurar.",
                about.title
            ));
        }
        let version = best(versions, target).ok_or_else(|| {
            format!(
                "{} için Minecraft {} sürümü yok.",
                about.title, target.minecraft
            )
        })?;
        let plan = self
            .plan(&about.title, &version, target, installed, files)
            .await?;
        let author = self.author(&about.id).await;
        lock(&self.store)
            .icons
            .insert(about.id.clone(), about.icon_url);
        let root = &plan.picks[0];
        let offer = PluginOffer {
            players_too: plan.players_too.clone(),
            project: about.id,
            name: about.title,
            author,
            downloads: about.downloads,
            release: version.id.clone(),
            version: version.version_number.clone(),
            channel: version.channel(),
            bytes: root.bytes,
            page: format!("https://modrinth.com/plugin/{}", about.slug),
            needs: plan.picks[1..].iter().map(|p| p.title.clone()).collect(),
            off: Vec::new(),
        };
        Ok((offer, plan))
    }

    /// İstenen sürüm ve kurulu olmayan zorunlu eklentileri. Döngüde her proje bir kez alınır.
    pub async fn plan(
        &self,
        title: &str,
        root: &Version,
        target: &Target,
        installed: &HashSet<String>,
        files: &HashSet<String>,
    ) -> Result<Plan> {
        let mut seen = HashSet::from([root.project_id.clone()]);
        let mut have = HashSet::new();
        let mut chosen = vec![root.clone()];
        let mut at = 0;
        while at < chosen.len() {
            let needs: Vec<Dependency> = chosen[at].required().cloned().collect();
            at += 1;
            for need in needs {
                // Sürüm belirtilmişse yalnızca o verilebilir; projesi ondan öğrenilir.
                let pinned: Option<Version> = match &need.version_id {
                    Some(id) => Some(self.get(&["version", plain_id(id)?], &[]).await?),
                    None => None,
                };
                let project = need
                    .project_id
                    .or(pinned.as_ref().map(|v| v.project_id.clone()));
                let Some(project) = project else {
                    let name = need
                        .file_name
                        .unwrap_or_else(|| "adı bilinmeyen bir eklenti".into());
                    if files.contains(&name) {
                        continue;
                    }
                    return Err(format!(
                        "{title}, Modrinth'te olmayan \"{name}\" dosyasını da istiyor. Önce onu elle kurun."
                    ));
                };
                if installed.contains(&project) {
                    have.insert(project);
                    continue;
                }
                if !seen.insert(project.clone()) {
                    continue;
                }
                if seen.len() > MAX_NEEDS {
                    return Err(format!(
                        "{title} çok fazla başka eklenti istiyor, kurulmadı."
                    ));
                }
                let version = match pinned.filter(|v| v.project_id == project && v.fits(target)) {
                    Some(version) => version,
                    None => {
                        let versions = self.versions(&project, target).await?;
                        best(versions, target).ok_or_else(|| {
                            let minecraft = &target.minecraft;
                            format!(
                                "{title} için gereken bir eklentinin Minecraft {minecraft} sürümü yok."
                            )
                        })?
                    }
                };
                chosen.push(version);
            }
        }
        let others: Vec<String> = chosen[1..].iter().map(|v| v.project_id.clone()).collect();
        let mut titles = HashMap::from([(root.project_id.clone(), title.to_owned())]);
        let mut players_too = Vec::new();
        // Paper eklentileri yalnızca sunucuda durur; modlarda kökün kendisi de sorulur.
        let ask: Vec<String> = if target.modded() {
            chosen.iter().map(|v| v.project_id.clone()).collect()
        } else {
            others
        };
        if !ask.is_empty() {
            let about = self.projects(&ask).await?;
            let both = about.iter().filter(|p| {
                let version = chosen.iter().find(|v| v.project_id == p.id);
                // En doğrusu kurulacak sürümün kendi bilgisidir.
                let own = version.and_then(|v| v.environment.as_deref());
                target.modded()
                    && match own.filter(|e| *e != "unknown") {
                        Some(own) => own == "client_and_server" || own.starts_with("client_only"),
                        None => on_players_too(&p.client_side, p.environment.as_deref()),
                    }
            });
            players_too = both.map(|p| p.title.clone()).collect();
            for project in about {
                titles.entry(project.id).or_insert(project.title);
            }
        }
        let picks = chosen.iter().map(|v| {
            let title = titles.get(&v.project_id).unwrap_or(&v.project_id);
            self.pick(v, title)
        });
        Ok(Plan {
            target: target.clone(),
            players_too,
            picks: picks.collect::<Result<_>>()?,
            have,
        })
    }

    /// Bu dosyaların, verilen sunucuya uyan sürümü olmayanları ve değişmesi gerekenleri.
    /// Tanınmayan dosyalar ilkine girer.
    pub async fn misfits(
        &self,
        hashes: &[String],
        target: &Target,
    ) -> Result<(HashSet<String>, HashSet<String>)> {
        let request = serde_json::json!({
            "hashes": hashes,
            "algorithm": "sha512",
            "loaders": target.loaders(),
            "game_versions": [target.minecraft],
        });
        let url = self.url(&["version_files", "update"], &[]);
        let found: HashMap<String, Version> =
            self.json(self.client.post(url).json(&request)).await?;
        let (mut lost, mut old) = (HashSet::new(), HashSet::new());
        for hash in hashes {
            match (found.get(hash), self.known(hash)) {
                (None, _) => drop(lost.insert(hash.clone())),
                (Some(version), Some(mine)) if version.id == mine.release => {}
                (Some(_), _) => drop(old.insert(hash.clone())),
            }
        }
        Ok((lost, old))
    }

    /// Kurulu eklentinin güncellemesi.
    pub async fn latest(&self, project: &str, target: &Target) -> Result<Version> {
        let versions = self.versions(project, target).await?;
        best(versions, target).ok_or_else(|| "Bu sunucuya uyan sürüm yok.".into())
    }

    fn pick(&self, version: &Version, title: &str) -> Result<Pick> {
        let file = version.file().ok_or("Sürümün dosyası yok.")?;
        let url = Url::parse(&file.url).ok().filter(|url| self.on_cdn(url));
        let hash = file.hashes.sha512.to_ascii_lowercase();
        if hash.len() != 128 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(format!("{title} için dosya özeti yok, kurulmadı."));
        }
        if file.size == 0 || file.size > MAX_FILE {
            return Err(format!("{title} dosyasının boyutu beklenmedik, kurulmadı."));
        }
        Ok(Pick {
            project: version.project_id.clone(),
            title: title.into(),
            release: version.id.clone(),
            version: version.version_number.clone(),
            date: version.date_published.clone(),
            name: safe_name(&file.filename)?.into(),
            sha512: hash,
            bytes: file.size,
            url: url.ok_or_else(|| format!("{title} Modrinth dışından iniyor, kurulmadı."))?,
        })
    }

    fn on_cdn(&self, url: &Url) -> bool {
        url.origin() == self.cdn.origin() && url.username().is_empty() && url.password().is_none()
    }

    /// Boyut ya da özet tutmazsa hata verir; dosyayı silmek çağıranın `Temporary`'sine düşer.
    pub async fn download(
        &self,
        pick: &Pick,
        to: &Path,
        mut progress: impl FnMut(f32),
    ) -> Result<()> {
        let failed = |e: std::io::Error| format!("Dosya yazılamadı: {e}");
        let mut reply = self.send(self.client.get(pick.url.clone())).await?;
        let mut out = tokio::fs::File::create(to).await.map_err(failed)?;
        let mut hash = Sha512::new();
        let mut done = 0u64;
        while let Some(chunk) = reply.chunk().await.map_err(|e| web_error(&e))? {
            done += chunk.len() as u64;
            if done > pick.bytes {
                break;
            }
            hash.update(&chunk);
            out.write_all(&chunk).await.map_err(failed)?;
            progress(done as f32 / pick.bytes as f32);
        }
        out.sync_all().await.map_err(failed)?;
        if done != pick.bytes || files::hex(&hash.finalize()) != pick.sha512 {
            return Err(format!(
                "{} bozuk indi, dosya silindi. Yeniden deneyin.",
                pick.title
            ));
        }
        Ok(())
    }

    // ---- Kurulu dosyalar ----

    pub fn known(&self, sha512: &str) -> Option<Known> {
        lock(&self.store).known.get(sha512).cloned()
    }

    pub fn newer(&self, sha512: &str, target: &Target) -> Option<String> {
        let key = (sha512.to_owned(), target.key());
        lock(&self.store).newer.get(&key)?.1.clone()
    }

    pub fn remember(&self, pick: &Pick) {
        let known = Known {
            project: pick.project.clone(),
            release: pick.release.clone(),
            date: pick.date.clone(),
        };
        self.learn([(pick.sha512.clone(), known)]);
    }

    fn learn(&self, found: impl IntoIterator<Item = (String, Known)>) {
        let text = {
            let mut store = lock(&self.store);
            store.known.extend(found);
            serde_json::to_vec(&store.known)
        };
        // Yazılamazsa bir sonraki açılışta yeniden sorulur.
        let _ = fs::create_dir_all(&self.folder);
        if let Ok(text) = text {
            let _ = files::write_atomic(&self.folder.join("dosyalar.json"), &text);
        }
    }

    /// Tanınmayan dosyaları ve yeni sürümleri toplu sorar. Öğrenilen bir şey varsa `true`.
    pub async fn look_up(&self, hashes: &[String], target: Option<&Target>) -> Result<bool> {
        let fresh = |at: &Instant| at.elapsed() < RECHECK;
        let ask: Vec<&String> = {
            let store = lock(&self.store);
            let asked = |h: &&String| {
                !store.known.contains_key(*h) && !store.unknown.get(*h).is_some_and(fresh)
            };
            hashes.iter().filter(asked).collect()
        };
        let mut learned = false;
        if !ask.is_empty() {
            let request = serde_json::json!({"hashes": ask, "algorithm": "sha512"});
            let request = self
                .client
                .post(self.url(&["version_files"], &[]))
                .json(&request);
            let found: HashMap<String, Version> = self.json(request).await?;
            let now = Instant::now();
            let missing = ask.iter().filter(|h| !found.contains_key(**h));
            let missing = missing.map(|h| ((*h).clone(), now));
            lock(&self.store).unknown.extend(missing);
            if !found.is_empty() {
                learned = true;
                self.learn(found.into_iter().map(|(hash, version)| {
                    let known = Known {
                        project: version.project_id,
                        release: version.id,
                        date: version.date_published,
                    };
                    (hash, known)
                }));
            }
        }
        let Some(target) = target else {
            return Ok(learned);
        };
        let mut ask: Vec<(String, Known)> = {
            let store = lock(&self.store);
            let due = |h: &&String| {
                let key = ((*h).clone(), target.key());
                !store.newer.get(&key).is_some_and(|(at, _)| fresh(at))
            };
            let due = hashes.iter().filter(due);
            due.filter_map(|h| Some((h.clone(), store.known.get(h)?.clone())))
                .collect()
        };
        // `best` ile aynı sıra: kararlısı olan projede beta'ya bakılmaz.
        for kind in ["release", "beta", "alpha"] {
            if ask.is_empty() {
                break;
            }
            let request = serde_json::json!({
                "hashes": ask.iter().map(|(h, _)| h).collect::<Vec<_>>(),
                "algorithm": "sha512",
                "loaders": target.loaders(),
                "game_versions": [target.minecraft],
                "version_types": [kind],
            });
            let url = self.url(&["version_files", "update"], &[]);
            let found: HashMap<String, Version> =
                self.json(self.client.post(url).json(&request)).await?;
            let last = kind == "alpha";
            let mut store = lock(&self.store);
            ask.retain(|(hash, mine)| {
                let latest = found.get(hash);
                if latest.is_none() && !last {
                    return true;
                }
                let newer = latest
                    .filter(|v| v.id != mine.release && v.date_published > mine.date)
                    .map(|v| v.version_number.clone());
                let key = (hash.clone(), target.key());
                let old = store.newer.insert(key, (Instant::now(), newer.clone()));
                learned |= old.and_then(|(_, v)| v) != newer;
                false
            });
        }
        Ok(learned)
    }

    // ---- Simge ----

    /// 128×128 PNG. Simgesi olmayan ya da çözülemeyen `None`.
    pub async fn icon(&self, project: &str) -> Option<Vec<u8>> {
        let project = plain_id(project).ok()?;
        let path = self.folder.join("simge").join(format!("{project}.png"));
        let age = fs::metadata(&path)
            .and_then(|data| data.modified())
            .ok()
            .map(|at| SystemTime::now().duration_since(at).unwrap_or_default());
        if age.is_some_and(|age| age < ICON_AGE) {
            return tokio::fs::read(&path).await.ok();
        }
        let _turn = self.drawing.acquire().await.ok()?;
        match self.fetch_icon(project).await {
            Ok(Some(png)) => {
                let _ = fs::create_dir_all(self.folder.join("simge"));
                let _ = files::write_atomic(&path, &png);
                Some(png)
            }
            Ok(None) => None,
            // Ağ yok: eskisi hiç yoktan iyidir.
            Err(_) => tokio::fs::read(&path).await.ok(),
        }
    }

    async fn fetch_icon(&self, project: &str) -> Result<Option<Vec<u8>>> {
        let known = lock(&self.store).icons.get(project).cloned();
        let address = match known {
            Some(address) => address,
            None => {
                let about: Project = self.get(&["project", project], &[]).await?;
                lock(&self.store)
                    .icons
                    .insert(project.into(), about.icon_url.clone());
                about.icon_url
            }
        };
        let url = address.and_then(|text| Url::parse(&text).ok());
        let Some(url) = url.filter(|url| self.on_cdn(url)) else {
            return Ok(None);
        };
        let bytes = body(self.send(self.client.get(url)).await?, MAX_ICON).await?;
        let drawn = tokio::task::spawn_blocking(move || shrink(&bytes)).await;
        let drawn = drawn.ok().flatten();
        if drawn.is_none() {
            // Çözülemeyen simgeyi her seferinde yeniden indirme.
            lock(&self.store).icons.insert(project.into(), None);
        }
        Ok(drawn)
    }
}

fn busy(wait: Duration) -> String {
    format!(
        "Modrinth kısa sürede çok istek aldı. {} saniye sonra yeniden deneyin.",
        wait.as_secs().max(1)
    )
}

/// Yanıtın gövdesi; bildirilen boyuta güvenmeden sınırlanır.
pub async fn body(reply: Response, most: usize) -> Result<Vec<u8>> {
    take(reply, most, "Modrinth'in yanıtı beklenmedik kadar büyük.").await
}

/// `big`: `most`'tan büyükse söylenecek.
pub async fn take(mut reply: Response, most: usize, big: &str) -> Result<Vec<u8>> {
    let size = reply.headers().get(header::CONTENT_LENGTH);
    let size = size.and_then(|v| v.to_str().ok()?.parse::<usize>().ok());
    let too_big = || big.to_owned();
    if size.is_some_and(|size| size > most) {
        return Err(too_big());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = reply.chunk().await.map_err(|e| web_error(&e))? {
        if bytes.len() + chunk.len() > most {
            return Err(too_big());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

/// Tam bu boya getirir; taşan kenarlar kırpılır.
pub fn small_png(bytes: &[u8], width: u32, height: u32) -> Option<Vec<u8>> {
    let kind = image::imageops::FilterType::Triangle;
    png(read(bytes)?
        .resize_to_fill(width, height, kind)
        .into_rgba8())
}

/// Oranını koruyarak 128×128'in ortasına sığdırır.
fn shrink(bytes: &[u8]) -> Option<Vec<u8>> {
    let small = read(bytes)?.thumbnail(ICON, ICON).into_rgba8();
    let mut out = image::RgbaImage::new(ICON, ICON);
    let (x, y) = ((ICON - small.width()) / 2, (ICON - small.height()) / 2);
    image::imageops::replace(&mut out, &small, x.into(), y.into());
    png(out)
}

/// Yabancı resim; boyu sınırlıdır.
fn read(bytes: &[u8]) -> Option<image::DynamicImage> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(96 * 1024 * 1024);
    reader.limits(limits);
    reader.decode().ok()
}

fn png(image: image::RgbaImage) -> Option<Vec<u8>> {
    let mut png = std::io::Cursor::new(Vec::new());
    image.write_to(&mut png, image::ImageFormat::Png).ok()?;
    Some(png.into_inner())
}

#[derive(Deserialize)]
struct Page {
    hits: Vec<Hit>,
    total_hits: u32,
}

#[derive(Deserialize)]
struct Hit {
    project_id: String,
    title: String,
    description: String,
    author: String,
    downloads: u64,
    icon_url: Option<String>,
    #[serde(default)]
    client_side: String,
    #[serde(default)]
    environment: Option<Vec<String>>,
}

impl Hit {
    fn icon(&self) -> Option<String> {
        self.icon_url.clone().filter(|url| !url.is_empty())
    }
}

#[derive(Deserialize)]
struct Project {
    id: String,
    slug: String,
    title: String,
    downloads: u64,
    icon_url: Option<String>,
    #[serde(default)]
    client_side: String,
    #[serde(default)]
    environment: Option<Vec<String>>,
    #[serde(default)]
    server_side: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_become_small_squares() {
        let wide = image::RgbImage::from_pixel(400, 200, image::Rgb([255, 0, 0]));
        for format in [
            image::ImageFormat::Png,
            image::ImageFormat::Jpeg,
            image::ImageFormat::Gif,
            image::ImageFormat::WebP,
        ] {
            let mut bytes = std::io::Cursor::new(Vec::new());
            wide.write_to(&mut bytes, format).unwrap();
            let png = shrink(&bytes.into_inner()).unwrap_or_else(|| panic!("{format:?}"));
            let icon = image::load_from_memory(&png).unwrap().into_rgba8();
            assert_eq!(icon.dimensions(), (128, 128));
            assert_eq!(icon.get_pixel(64, 5)[3], 0);
            assert!(icon.get_pixel(64, 64)[0] > 240);
        }
        assert_eq!(shrink(b"resim degil"), None);
        let mut huge = std::io::Cursor::new(Vec::new());
        let long = image::GrayImage::new(5000, 1);
        long.write_to(&mut huge, image::ImageFormat::Png).unwrap();
        assert_eq!(shrink(&huge.into_inner()), None);
    }

    #[test]
    fn ids_cannot_change_the_address() {
        for bad in ["", "../x", "a/b", "a?b", "a b", &"a".repeat(65)] {
            assert!(plain_id(bad).is_err(), "{bad}");
        }
    }
}
