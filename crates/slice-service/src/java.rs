//! Sunucunun istediği Java'yı bulur ya da Adoptium'dan indirir.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use serde::Deserialize;
use tokio::process::Command;

use crate::{
    Result, files,
    install::{Download, Hash, Web},
};

const EXE: &str = if cfg!(windows) { "java.exe" } else { "java" };
/// macOS paketlerinde Java'nın asıl klasörü.
const MAC_HOME: &str = "Contents/Home";

/// Önce bizim indirdiğimiz, sonra (izin varsa) bilgisayardaki Java. Ana sürüm
/// birebir tutmalı: eski Paper sürümleri yeni Java'da açılmayı reddeder.
pub async fn find(home: &Path, major: u32, system: bool) -> Option<PathBuf> {
    let mut candidates = vec![folder(home, major).join("bin").join(EXE)];
    if system {
        if let Some(dir) = std::env::var_os("JAVA_HOME").filter(|d| !d.is_empty()) {
            candidates.push(Path::new(&dir).join("bin").join(EXE));
        }
        let path = std::env::var_os("PATH").unwrap_or_default();
        candidates.extend(
            std::env::split_paths(&path)
                // macOS'un `/usr/bin/java` dosyası Java değildir: Java kurulu değilse
                // kullanıcının önüne "Java kur" penceresi açar.
                .filter(|dir| !cfg!(target_os = "macos") || dir != Path::new("/usr/bin"))
                .map(|dir| dir.join(EXE)),
        );
        if cfg!(target_os = "macos") {
            // Finder'dan açılan uygulamanın PATH'i kısadır; kurulu Java'lar burada durur.
            let installed = fs::read_dir("/Library/Java/JavaVirtualMachines");
            candidates.extend(
                (installed.into_iter().flatten().flatten())
                    .map(|jdk| jdk.path().join(MAC_HOME).join("bin").join(EXE)),
            );
        }
    }
    for java in candidates {
        if java.is_absolute() && java.is_file() && major_of(&java).await == Some(major) {
            return Some(java);
        }
    }
    None
}

fn folder(home: &Path, major: u32) -> PathBuf {
    home.join("java").join(major.to_string())
}

async fn major_of(java: &Path) -> Option<u32> {
    let mut tries = 0;
    let output = loop {
        let mut command = Command::new(java);
        command
            .args(["-XshowSettings:properties", "-version"])
            .stdin(Stdio::null())
            .kill_on_drop(true);
        crate::process::hide_window(&mut command);
        let ran = tokio::time::timeout(Duration::from_secs(20), command.output());
        match ran.await.ok()? {
            Ok(output) => break output,
            // Linux: dosya az önce yazıldı ve o sırada başlatılan başka bir süreç yazma
            // tanıtıcısını bir an için miras aldı. Kendiliğinden geçer.
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy && tries < 40 => {
                tries += 1;
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            Err(_) => return None,
        }
    };
    let text = String::from_utf8_lossy(&output.stderr).into_owned()
        + &String::from_utf8_lossy(&output.stdout);
    parse_major(&text)
}

fn parse_major(text: &str) -> Option<u32> {
    let version = text.lines().find_map(|line| {
        line.trim()
            .strip_prefix("java.specification.version")?
            .trim_start()
            .strip_prefix('=')
    })?;
    // Java 8 kendini "1.8" diye tanıtır.
    let version = version.trim();
    version.strip_prefix("1.").unwrap_or(version).parse().ok()
}

/// İndirir, doğrular, açar. Yarım kalan kurulum hiçbir zaman yerine geçmez.
pub async fn install(
    web: &Web,
    home: &Path,
    major: u32,
    mut progress: impl FnMut(f32),
) -> Result<()> {
    let file = asset(web, major).await?;
    let work = (home.join("java")).join(format!("gecici-{}", files::random_hex(6)?));
    let folder = folder(home, major);
    fs::create_dir_all(&work).map_err(|e| format!("Java klasörü açılamadı: {e}"))?;
    let work = files::Temporary(work);
    let archive = work.0.join("arsiv");
    web.download(&file, &archive, &mut progress).await?;
    let zipped = file.name.ends_with(".zip");
    // Kurulum iptal edilirse açma işi sürer; klasörü bitince kendisi siler.
    tokio::task::spawn_blocking(move || unpack(&archive, zipped, &work.0, &folder))
        .await
        .map_err(|e| format!("Java açılamadı: {e}"))?
}

async fn asset(web: &Web, major: u32) -> Result<Download> {
    let os = if cfg!(windows) {
        "windows"
    } else if cfg!(target_env = "musl") {
        "alpine-linux"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else if cfg!(target_os = "macos") {
        "mac"
    } else {
        return Err(format!(
            "Bu işletim sistemi için Java indirilemiyor. Java {major} kurun."
        ));
    };
    let own = match std::env::consts::ARCH {
        "x86_64" => "x64",
        other => other,
    };
    // Bazı eski sürümlerin yalnız JDK paketi vardır. Java 8 ve 16'nın Apple Silicon paketi
    // yoktur; Intel paketi Rosetta ile çalışır.
    let rosetta = cfg!(all(target_os = "macos", target_arch = "aarch64")).then_some("x64");
    let kinds = [own].into_iter().chain(rosetta);
    for (arch, kind) in kinds.flat_map(|arch| [(arch, "jre"), (arch, "jdk")]) {
        let url = format!(
            "{}/assets/latest/{major}/hotspot?architecture={arch}&image_type={kind}&os={os}&vendor=eclipse",
            web.sources().adoptium
        );
        let assets: Vec<Asset> = web.json(&url).await?;
        if let Some(asset) = assets.into_iter().next() {
            let package = asset.binary.package;
            return Ok(Download {
                name: package.name,
                url: package.link,
                hash: Hash::Sha256(package.checksum),
                size: Some(package.size),
            });
        }
    }
    Err(format!(
        "Bu bilgisayar için Java {major} paketi bulunamadı."
    ))
}

fn unpack(archive: &Path, zipped: bool, work: &Path, target: &Path) -> Result<()> {
    let open = || -> std::io::Result<()> {
        let out = work.join("icerik");
        fs::create_dir(&out)?;
        let file = fs::File::open(archive)?;
        // İki kütüphane de klasörün dışına çıkan yolları açmaz.
        if zipped {
            zip::ZipArchive::new(file)?.extract(&out)?;
        } else {
            tar::Archive::new(flate2::read::GzDecoder::new(file)).unpack(&out)?;
        }
        let root = fs::read_dir(&out)?
            .filter_map(|entry| Some(entry.ok()?.path()))
            .flat_map(|dir| [dir.join(MAC_HOME), dir])
            .find(|dir| dir.join("bin").join(EXE).is_file())
            .ok_or_else(|| std::io::Error::other("pakette java yok"))?;
        if target.exists() {
            fs::remove_dir_all(target)?;
        }
        fs::rename(root, target)
    };
    open().map_err(|e| format!("Java açılamadı: {e}"))
}

#[derive(Deserialize)]
struct Asset {
    binary: Binary,
}

#[derive(Deserialize)]
struct Binary {
    package: Package,
}

#[derive(Deserialize)]
struct Package {
    name: String,
    link: String,
    checksum: String,
    size: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_major_version() {
        let text = "Property settings:\n    java.specification.version = 25\n";
        assert_eq!(parse_major(text), Some(25));
        assert_eq!(parse_major("  java.specification.version = 1.8"), Some(8));
        assert_eq!(parse_major("openjdk 25"), None);
    }

    /// Bu bilgisayar için gerçek paketi indirir ve çalıştırır. Oyun indirmez.
    /// `cargo test -p slice-service real_java -- --ignored`
    #[tokio::test]
    #[ignore = "Adoptium'dan Java indirir"]
    async fn real_java_runs() {
        let home = std::env::temp_dir().join(format!("slice-java-{}", std::process::id()));
        let home = files::Temporary(home);
        let web = Web::new(Default::default()).unwrap();
        for major in [25, 8] {
            install(&web, &home.0, major, |_| ()).await.unwrap();
            let java = find(&home.0, major, false).await;
            assert!(java.is_some(), "Java {major} çalışmıyor");
        }
    }
}
