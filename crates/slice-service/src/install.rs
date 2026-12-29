//! Paper'ı bulur, indirir ve özetini doğrular.

use std::{collections::BTreeMap, path::Path, time::Duration};

use serde::{Deserialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

use crate::{Result, files};

/// Kaynakların kök adresleri. Testler yerel bir sunucuya yönlendirir.
#[derive(Clone, Debug)]
pub struct Sources {
    pub paper: String,
    pub mojang: String,
    pub adoptium: String,
    /// Oyuncu adından kimlik.
    pub profiles: String,
    pub modrinth: String,
    /// Eklentiler ve simgeler yalnızca buradan iner.
    pub modrinth_files: String,
    /// Eşya simgeleri.
    pub items: String,
}

impl Default for Sources {
    fn default() -> Self {
        Self {
            paper: "https://fill.papermc.io/v3".into(),
            mojang: "https://piston-meta.mojang.com".into(),
            adoptium: "https://api.adoptium.net/v3".into(),
            profiles: "https://api.minecraftservices.com".into(),
            modrinth: "https://api.modrinth.com/v2".into(),
            modrinth_files: "https://cdn.modrinth.com".into(),
            items: "https://mcitemgallery.com".into(),
        }
    }
}

/// Bir dosyanın adresi ve kaynağın verdiği özeti.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Download {
    pub name: String,
    pub url: String,
    pub sha256: String,
    pub size: u64,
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
}

impl Web {
    pub fn new(sources: Sources) -> Result<Self> {
        let https_only = [&sources.paper, &sources.mojang, &sources.adoptium]
            .iter()
            .all(|url| url.starts_with("https://"));
        let client = reqwest::Client::builder()
            .user_agent(concat!("slice-service/", env!("CARGO_PKG_VERSION")))
            .https_only(https_only)
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(30))
            .build()
            .map_err(|e| format!("Ağ istemcisi kurulamadı: {e}"))?;
        Ok(Self { client, sources })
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
        let mut hash = Sha256::new();
        let mut done = 0u64;
        while let Some(chunk) = reply.chunk().await.map_err(|e| web_error(&e))? {
            done += chunk.len() as u64;
            if done > file.size {
                break;
            }
            hash.update(&chunk);
            out.write_all(&chunk).await.map_err(|e| disk_error(&e))?;
            progress(done as f32 / file.size as f32);
        }
        out.sync_all().await.map_err(|e| disk_error(&e))?;
        let found = files::hex(&hash.finalize());
        if done != file.size || !found.eq_ignore_ascii_case(&file.sha256) {
            return Err(format!(
                "{} bozuk indi, dosya silindi. Yeniden deneyin.",
                file.name
            ));
        }
        Ok(())
    }

    /// `wanted` yoksa kararlı yapısı olan en yeni sürüm. Sürüm açıkça istendiyse
    /// kararlı yapısı olmasa da en yeni yapısı verilir.
    pub async fn paper(&self, wanted: Option<&str>) -> Result<PaperBuild> {
        let root = format!("{}/projects/paper", self.sources.paper);
        let project: Project = self.json(&root).await?;
        let versions = project.versions.into_values().flatten();
        if let Some(wanted) = wanted {
            // Adrese yalnızca kaynağın bildirdiği sürüm girer.
            let version = versions
                .into_iter()
                .find(|v| v == wanted)
                .ok_or_else(|| format!("Paper'ın {wanted} sürümü yok."))?;
            let builds: Vec<Build> = self
                .json(&format!("{root}/versions/{version}/builds"))
                .await?;
            return newest(version, builds)
                .ok_or_else(|| format!("Paper {wanted} için indirilebilir yapı yok."));
        }
        for version in releases(versions) {
            let builds: Vec<Build> = self
                .json(&format!("{root}/versions/{version}/builds"))
                .await?;
            if let Some(build) = newest(version, builds).filter(|b| b.stable) {
                return Ok(build);
            }
        }
        Err("Paper'ın kararlı bir sürümü bulunamadı.".into())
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
        let manifest: Manifest = self
            .json(&format!(
                "{}/mc/game/version_manifest_v2.json",
                self.sources.mojang
            ))
            .await?;
        let entry = (manifest.versions.into_iter())
            .find(|v| v.id == version)
            .ok_or_else(|| format!("Mojang'ın listesinde Minecraft {version} yok."))?;
        let details: VersionDetails = self.json(&entry.url).await?;
        details
            .java
            .map(|java| java.major)
            .ok_or_else(|| format!("Mojang, Minecraft {version} için Java sürümü bildirmiyor."))
    }
}

/// Ön sürümleri atar, yeniden eskiye sıralar.
fn releases(versions: impl Iterator<Item = String>) -> Vec<String> {
    let mut found: Vec<(Vec<u32>, String)> = versions
        .filter_map(|v| {
            let parts = v
                .split('.')
                .map(|p| p.parse().ok())
                .collect::<Option<_>>()?;
            Some((parts, v))
        })
        .collect();
    found.sort_by(|a, b| b.cmp(a));
    found.into_iter().map(|(_, v)| v).collect()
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
            sha256: jar.checksums.sha256,
            size: jar.size,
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
    url: String,
}

#[derive(Deserialize)]
struct VersionDetails {
    #[serde(rename = "javaVersion")]
    java: Option<JavaVersion>,
}

#[derive(Deserialize)]
struct JavaVersion {
    #[serde(rename = "majorVersion")]
    major: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_sort_by_number_not_text() {
        let list = ["1.9.4", "26.4-rc-1", "1.21", "26.3", "1.21.11", "26.4"];
        assert_eq!(
            releases(list.iter().map(|v| v.to_string())),
            ["26.4", "26.3", "1.21.11", "1.21", "1.9.4"]
        );
    }
}
