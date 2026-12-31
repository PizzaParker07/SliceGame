//! Paper'ı bulur, indirir ve özetini doğrular.

use std::{collections::BTreeMap, path::Path, time::Duration};

use serde::{Deserialize, de::DeserializeOwned};
use sha1::Sha1;
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

use crate::{Result, files, software::Catalog};

/// Kaynakların kök adresleri. Testler yerel bir sunucuya yönlendirir.
#[derive(Clone, Debug)]
pub struct Sources {
    pub paper: String,
    pub mojang: String,
    /// Mojang'ın dosya sunucusu.
    pub mojang_files: String,
    /// Oyunun çevirileri ve sesleri; yalnız Türkçe adlar alınır.
    pub mojang_assets: String,
    pub adoptium: String,
    /// Oyuncu adından kimlik.
    pub profiles: String,
    /// Kimlikten görünümün adresi.
    pub sessions: String,
    /// Görünüm dosyaları.
    pub skins: String,
    /// Steam'in profil sayfaları.
    pub steam_site: String,
    pub modrinth: String,
    /// Eklentiler ve simgeler yalnızca buradan iner.
    pub modrinth_files: String,
    pub fabric: String,
    pub fabric_files: String,
    pub forge: String,
    /// Forge'un önerdiği yapılar.
    pub forge_promotions: String,
    pub neoforge: String,
    /// Eşya simgeleri.
    pub items: String,
    /// Rust'ın eşya simgeleri (`rustdatabase` deposunun yayını); oyun bu bilgisayarda kurulu değilse.
    pub rust_items: String,
    /// SteamCMD'nin paketleri.
    pub steam: String,
    /// Mac için Wine.
    pub wine: String,
    /// Carbon'un sürüm listesi.
    pub carbon_builds: String,
    /// Kararlı yapının dosyaları ve özetleri.
    pub carbon_release: String,
    /// Carbon paketi yalnızca buradan iner.
    pub carbon_files: String,
    /// Oxide'ın son yayımı.
    pub oxide_release: String,
    /// Oxide paketi yalnızca buradan iner.
    pub oxide_files: String,
}

impl Default for Sources {
    fn default() -> Self {
        Self {
            paper: "https://fill.papermc.io/v3".into(),
            mojang: "https://piston-meta.mojang.com".into(),
            mojang_files: "https://piston-data.mojang.com".into(),
            mojang_assets: "https://resources.download.minecraft.net".into(),
            adoptium: "https://api.adoptium.net/v3".into(),
            profiles: "https://api.minecraftservices.com".into(),
            sessions: "https://sessionserver.mojang.com".into(),
            skins: "https://textures.minecraft.net".into(),
            steam_site: "https://steamcommunity.com".into(),
            modrinth: "https://api.modrinth.com/v2".into(),
            modrinth_files: "https://cdn.modrinth.com".into(),
            fabric: "https://meta.fabricmc.net".into(),
            fabric_files: "https://maven.fabricmc.net".into(),
            forge: "https://maven.minecraftforge.net".into(),
            forge_promotions:
                "https://files.minecraftforge.net/net/minecraftforge/forge/promotions_slim.json"
                    .into(),
            neoforge: "https://maven.neoforged.net/releases".into(),
            items: "https://mcitemgallery.com".into(),
            rust_items: "https://pizzaparker07.github.io/rustdatabase/v1/icons/thumb".into(),
            steam: "https://steamcdn-a.akamaihd.net/client/installer".into(),
            wine: "https://github.com/Gcenx/macOS_Wine_builds/releases/download".into(),
            carbon_builds: "https://api.carbonmod.gg/releases".into(),
            carbon_release:
                "https://api.github.com/repos/CarbonCommunity/Carbon/releases/tags/production_build"
                    .into(),
            carbon_files: "https://github.com/CarbonCommunity/Carbon/releases/download/".into(),
            oxide_release: "https://api.github.com/repos/OxideMod/Oxide.Rust/releases/latest"
                .into(),
            oxide_files: "https://github.com/OxideMod/Oxide.Rust/releases/download/".into(),
        }
    }
}

/// Bir dosyanın adresi ve kaynağın verdiği özeti.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Download {
    pub name: String,
    pub url: String,
    pub hash: Hash,
    /// Bilinmiyorsa indirme yine de sınırlıdır.
    pub size: Option<u64>,
}

impl Download {
    /// Dosya zaten yerinde ve sağlam mı? Yalnızca küçük dosyalar için.
    pub fn is_at(&self, path: &Path) -> bool {
        let Ok(bytes) = std::fs::read(path) else {
            return false;
        };
        let (found, wanted) = match &self.hash {
            Hash::Sha256(wanted) => (files::hex(&Sha256::digest(&bytes)), wanted),
            Hash::Sha1(wanted) => (files::hex(&Sha1::digest(&bytes)), wanted),
        };
        found.eq_ignore_ascii_case(wanted)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Hash {
    Sha256(String),
    Sha1(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaperBuild {
    pub version: String,
    pub build: u32,
    pub stable: bool,
    pub jar: Download,
}

pub struct Web {
    client: reqwest::Client,
    sources: Sources,
    pub catalog: Catalog,
    pub(crate) frameworks: std::sync::Mutex<crate::carbonwork::Offers>,
}

impl Web {
    pub fn new(sources: Sources) -> Result<Self> {
        let https_only = [
            &sources.paper,
            &sources.mojang,
            &sources.adoptium,
            &sources.steam,
            &sources.carbon_builds,
            &sources.carbon_release,
            &sources.carbon_files,
            &sources.oxide_release,
            &sources.oxide_files,
        ]
        .iter()
        .all(|url| url.starts_with("https://"));
        let client = reqwest::Client::builder()
            .user_agent(concat!("slice-service/", env!("CARGO_PKG_VERSION")))
            .https_only(https_only)
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(30))
            .build()
            .map_err(|e| format!("Ağ istemcisi kurulamadı: {e}"))?;
        Ok(Self {
            client,
            sources,
            catalog: Catalog::default(),
            frameworks: std::sync::Mutex::default(),
        })
    }

    pub fn sources(&self) -> &Sources {
        &self.sources
    }

    pub async fn json<T: DeserializeOwned>(&self, url: &str) -> Result<T> {
        let get = async {
            let reply = self.client.get(url).send().await?;
            reply.error_for_status()?.json().await
        };
        get.await.map_err(|e| web_error(&e))
    }

    /// Küçük metin dosyası.
    pub async fn text(&self, url: &str) -> Result<String> {
        const MOST: usize = 8 * 1024 * 1024;
        let reply = (self.client.get(url).send().await)
            .and_then(reqwest::Response::error_for_status)
            .map_err(|e| web_error(&e))?;
        let bytes = crate::modrinth::body(reply, MOST).await?;
        String::from_utf8(bytes).map_err(|_| "İndirme sunucusunun yanıtı anlaşılamadı.".into())
    }

    /// Kullanıcının verdiği adres; gövdesini çağıran okur.
    pub async fn open(&self, url: &str) -> Result<reqwest::Response> {
        (self.client.get(url).send().await)
            .and_then(reqwest::Response::error_for_status)
            .map_err(|e| web_error(&e))
    }

    /// Özeti yayımlanmayan küçük paket.
    pub async fn bytes(&self, url: &str) -> Result<Vec<u8>> {
        const MOST: usize = 64 * 1024 * 1024;
        let reply = (self.client.get(url).send().await)
            .and_then(reqwest::Response::error_for_status)
            .map_err(|e| web_error(&e))?;
        crate::modrinth::body(reply, MOST).await
    }

    /// Paper sürümleri ve kararlı yapıları olup olmadığı.
    pub async fn paper_versions(&self, wanted: fn(&str) -> bool) -> Result<Vec<(String, bool)>> {
        let root = format!("{}/projects/paper", self.sources.paper);
        let project: Project = self.json(&root).await?;
        let versions = project
            .versions
            .into_values()
            .flatten()
            .filter(|v| wanted(v));
        // Kararlılık yalnızca yapılarda yazar; sürümler birlikte sorulur.
        let turns = tokio::sync::Semaphore::new(8);
        let asked: Vec<_> = versions
            .map(|version| {
                let (root, turns) = (&root, &turns);
                async move {
                    let _turn = turns.acquire().await;
                    let url = format!("{root}/versions/{version}/builds?channel=STABLE");
                    let builds: Vec<serde::de::IgnoredAny> = self.json(&url).await?;
                    Ok::<_, String>((version, !builds.is_empty()))
                }
            })
            .collect();
        futures_util::future::try_join_all(asked).await
    }

    async fn details(&self, version: &str) -> Result<VersionDetails> {
        let entry = (self.manifest().await?.versions.into_iter())
            .find(|v| v.id == version)
            .ok_or_else(|| format!("Mojang'ın listesinde Minecraft {version} yok."))?;
        self.json(&entry.url).await
    }

    async fn manifest(&self) -> Result<Manifest> {
        let root = &self.sources.mojang;
        self.json(&format!("{root}/mc/game/version_manifest_v2.json"))
            .await
    }

    /// Yayımlanmış Minecraft sürümleri.
    pub async fn game_releases(&self) -> Result<Vec<String>> {
        let versions = self.manifest().await?.versions.into_iter();
        Ok(versions
            .filter(|v| v.kind == "release")
            .map(|v| v.id)
            .collect())
    }

    /// Mojang'ın kendi sunucusu.
    pub async fn vanilla(&self, version: &str) -> Result<Download> {
        let server = self
            .details(version)
            .await?
            .downloads
            .and_then(|d| d.server);
        let server = server.ok_or_else(|| format!("Minecraft {version} için sunucu yok."))?;
        Ok(Download {
            name: format!("Minecraft {version}"),
            url: server.url,
            hash: Hash::Sha1(server.sha1),
            size: Some(server.size),
        })
    }

    /// Oyunun kendisi; yalnızca blok dokuları için.
    pub async fn client_jar(&self, version: &str) -> Result<Download> {
        let downloads = self.details(version).await?.downloads;
        let client = downloads.and_then(|d| d.client);
        let client = client.ok_or_else(|| format!("Minecraft {version} için oyun dosyası yok."))?;
        Ok(Download {
            name: format!("Minecraft {version} oyun dosyası"),
            url: client.url,
            hash: Hash::Sha1(client.sha1),
            size: Some(client.size),
        })
    }

    /// Oyunun Türkçe metinleri. `None`: bu sürümün Türkçesi yok.
    pub async fn turkish(&self, version: &str) -> Result<Option<Vec<u8>>> {
        #[derive(Deserialize)]
        struct Index {
            objects: BTreeMap<String, Object>,
        }
        #[derive(Deserialize)]
        struct Object {
            hash: String,
        }
        let Some(assets) = self.details(version).await?.assets else {
            return Ok(None);
        };
        let index: Index = self.json(&assets.url).await?;
        let Some(object) = index.objects.get("minecraft/lang/tr_tr.json") else {
            return Ok(None);
        };
        let hash = &object.hash;
        if hash.len() != 40 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("Oyunun çeviri dizini anlaşılamadı.".into());
        }
        let root = &self.sources.mojang_assets;
        let text = self.bytes(&format!("{root}/{}/{hash}", &hash[..2])).await?;
        if !files::hex(&Sha1::digest(&text)).eq_ignore_ascii_case(hash) {
            return Err("Oyunun Türkçe adları bozuk indi. Yeniden deneyin.".into());
        }
        Ok(Some(text))
    }

    /// Mojang'daki (kimlik, doğru yazılmış ad). Yalnızca ad gönderilir.
    pub async fn profile(&self, name: &str) -> Result<Option<(String, String)>> {
        #[derive(Deserialize)]
        struct Profile {
            id: String,
            name: String,
        }
        let url = format!(
            "{}/minecraft/profile/lookup/name/{name}",
            self.sources.profiles
        );
        let get = async {
            let reply = self.client.get(url).send().await?;
            if reply.status() == reqwest::StatusCode::NOT_FOUND {
                return Ok(None);
            }
            let profile: Profile = reply.error_for_status()?.json().await?;
            Ok(Some((profile.id, profile.name)))
        };
        get.await.map_err(|e| web_error(&e))
    }

    /// İndirirken özetini çıkarır. Boyut ya da özet tutmazsa dosya silinir.
    /// Hedefin yerine yalnızca doğrulanmış dosya geçer.
    pub async fn download(
        &self,
        file: &Download,
        to: &Path,
        mut progress: impl FnMut(f32),
    ) -> Result<()> {
        let partial = files::Temporary(to.with_extension("indiriliyor"));
        self.fetch(file, &partial.0, &mut progress).await?;
        tokio::fs::rename(&partial.0, to)
            .await
            .map_err(|e| disk_error(&e))
    }

    async fn fetch(
        &self,
        file: &Download,
        partial: &Path,
        progress: &mut impl FnMut(f32),
    ) -> Result<()> {
        let mut reply = (self.client.get(&file.url).send().await)
            .and_then(reqwest::Response::error_for_status)
            .map_err(|e| web_error(&e))?;
        let mut out = tokio::fs::File::create(partial)
            .await
            .map_err(|e| disk_error(&e))?;
        const LARGEST: u64 = 1 << 30;
        let (mut sha256, mut sha1) = (Sha256::new(), Sha1::new());
        // Boyutu kaynak vermediyse yanıtın söylediği yalnızca ilerleme içindir.
        let hint = file
            .size
            .or(reply.content_length())
            .unwrap_or(LARGEST)
            .max(1);
        let most = file.size.unwrap_or(LARGEST);
        let mut done = 0u64;
        while let Some(chunk) = reply.chunk().await.map_err(|e| web_error(&e))? {
            done += chunk.len() as u64;
            if done > most {
                break;
            }
            match file.hash {
                Hash::Sha256(_) => sha256.update(&chunk),
                Hash::Sha1(_) => sha1.update(&chunk),
            }
            out.write_all(&chunk).await.map_err(|e| disk_error(&e))?;
            progress((done as f32 / hint as f32).min(1.0));
        }
        out.sync_all().await.map_err(|e| disk_error(&e))?;
        let (found, wanted) = match &file.hash {
            Hash::Sha256(wanted) => (files::hex(&sha256.finalize()), wanted),
            Hash::Sha1(wanted) => (files::hex(&sha1.finalize()), wanted),
        };
        if file.size.is_some_and(|size| size != done) || !found.eq_ignore_ascii_case(wanted) {
            return Err(format!(
                "{} bozuk indi, dosya silindi. Yeniden deneyin.",
                file.name
            ));
        }
        Ok(())
    }

    /// Sürümün en yeni kararlı yapısı; kararlısı yoksa en yenisi.
    pub async fn paper(&self, version: &str) -> Result<PaperBuild> {
        let root = format!("{}/projects/paper", self.sources.paper);
        let builds: Vec<Build> = self
            .json(&format!("{root}/versions/{version}/builds"))
            .await?;
        newest(version.into(), builds)
            .ok_or_else(|| format!("Paper {version} için indirilebilir yapı yok."))
    }

    /// Belirli bir yapı; yedeğe dönerken.
    pub async fn paper_build(&self, version: &str, build: u32) -> Result<PaperBuild> {
        // Sürüm yedek dosyasından gelir, adrese süzülmeden girmez.
        let plain = |b: u8| b.is_ascii_alphanumeric() || b == b'.' || b == b'-';
        if version.is_empty() || version.contains("..") || !version.bytes().all(plain) {
            return Err("Sürüm adı geçersiz.".into());
        }
        let root = format!("{}/projects/paper", self.sources.paper);
        let found: Build = self
            .json(&format!("{root}/versions/{version}/builds/{build}"))
            .await?;
        newest(version.into(), vec![found])
            .filter(|found| found.build == build)
            .ok_or_else(|| format!("Paper {version} yapı {build} indirilemiyor."))
    }

    /// Mojang'ın bu sürüm için bildirdiği Java ana sürümü.
    pub async fn java_for(&self, version: &str) -> Result<u32> {
        let details = self.details(version).await?;
        details
            .java
            .map(|java| java.major)
            .or_else(|| crate::oldest::java(version))
            .ok_or_else(|| format!("Mojang, Minecraft {version} için Java sürümü bildirmiyor."))
    }
}

/// En yeni kararlı yapı; hiç yoksa en yeni yapı.
fn newest(version: String, builds: Vec<Build>) -> Option<PaperBuild> {
    let (build, jar) = builds
        .into_iter()
        .filter_map(|mut b| b.downloads.remove("server:default").map(|jar| (b, jar)))
        .max_by_key(|(b, _)| (b.channel == "STABLE", b.id))?;
    Some(PaperBuild {
        version,
        build: build.id,
        stable: build.channel == "STABLE",
        jar: Download {
            name: jar.name,
            url: jar.url,
            hash: Hash::Sha256(jar.checksums.sha256),
            size: Some(jar.size),
        },
    })
}

pub fn web_error(error: &reqwest::Error) -> String {
    if let Some(status) = error.status() {
        return format!("İndirme sunucusu {} yanıtı verdi.", status.as_u16());
    }
    if error.is_decode() {
        return "İndirme sunucusunun yanıtı anlaşılamadı.".into();
    }
    if error.is_timeout() {
        return "İndirme sunucusu yanıt vermedi.".into();
    }
    "İndirme sunucusuna bağlanılamadı. İnternet bağlantınızı denetleyin.".into()
}

fn disk_error(error: &std::io::Error) -> String {
    format!("Dosya yazılamadı: {error}")
}

#[derive(Deserialize)]
struct Project {
    versions: BTreeMap<String, Vec<String>>,
}

#[derive(Deserialize)]
struct Build {
    id: u32,
    channel: String,
    downloads: BTreeMap<String, Jar>,
}

#[derive(Deserialize)]
struct Jar {
    name: String,
    url: String,
    size: u64,
    checksums: Checksums,
}

#[derive(Deserialize)]
struct Checksums {
    sha256: String,
}

#[derive(Deserialize)]
struct Manifest {
    versions: Vec<ManifestVersion>,
}

#[derive(Deserialize)]
struct ManifestVersion {
    id: String,
    #[serde(rename = "type", default)]
    kind: String,
    url: String,
}

#[derive(Deserialize)]
struct VersionDetails {
    #[serde(rename = "javaVersion")]
    java: Option<JavaVersion>,
    downloads: Option<GameDownloads>,
    #[serde(rename = "assetIndex")]
    assets: Option<AssetIndex>,
}

#[derive(Deserialize)]
struct AssetIndex {
    url: String,
}

#[derive(Deserialize)]
struct GameDownloads {
    server: Option<GameJar>,
    client: Option<GameJar>,
}

#[derive(Deserialize)]
struct GameJar {
    sha1: String,
    size: u64,
    url: String,
}

#[derive(Deserialize)]
struct JavaVersion {
    #[serde(rename = "majorVersion")]
    major: u32,
}
