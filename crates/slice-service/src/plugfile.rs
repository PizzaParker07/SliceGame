//! Bilgisayardaki `.jar` dosyasından eklenti ya da mod eklemek. Modrinth'te olmayanlar, örneğin
//! kullanıcının CurseForge'dan kendi indirdikleri böyle gelir.

use std::{
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
};

use sha2::{Digest, Sha256};
use slice_proto::{BackupReason, Plugin, Reply, ServerId, Software};

use crate::{
    Result, files,
    modrinth::Target,
    plugins::{self, Change, Found, MAX_JAR},
    plugwork::target,
    service::Service,
    work::blocking,
};

/// Tarayıcı aynı adlı ikinci dosyayı "mod (1).jar" diye indirir; eskisinin adı kullanılır.
fn plain_name(path: &Path) -> Result<String> {
    let name = path.file_name().and_then(|n| n.to_str());
    let name = name.ok_or("Dosyanın adı okunamadı.")?;
    let right = name.len() > 4 && name.to_ascii_lowercase().ends_with(".jar");
    if !right {
        return Err("Eklenti `.jar` uzantılı bir dosyadır.".into());
    }
    let stem = &name[..name.len() - 4];
    let copy = stem.strip_suffix(')').and_then(|s| s.rsplit_once(" ("));
    let stem = match copy {
        Some((first, n)) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => first,
        _ => stem,
    };
    let name = format!("{stem}.jar");
    plugins::safe_name(&name)?;
    Ok(name)
}

fn digest(path: &Path) -> Result<String> {
    let lost = |e: io::Error| format!("Dosya okunamadı: {e}");
    let data = fs::symlink_metadata(path).map_err(lost)?;
    if !data.is_file() {
        return Err("Bu bir dosya değil.".into());
    }
    if data.len() > MAX_JAR {
        return Err("Dosya çok büyük, eklenti olamaz.".into());
    }
    let mut file = File::open(path).map_err(lost)?.take(MAX_JAR + 1);
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 1 << 18];
    loop {
        match file.read(&mut buffer).map_err(lost)? {
            0 => return Ok(files::hex(&hash.finalize())),
            read => hash.update(&buffer[..read]),
        }
    }
}

/// Aynı dosya ya da aynı adla kendini tanıtan eskisi.
fn replaced(list: Vec<Found>, new: &Plugin) -> Vec<Found> {
    let same =
        |old: &Plugin| old.file == new.file || old.name.to_lowercase() == new.name.to_lowercase();
    list.into_iter().filter(|f| same(&f.plugin)).collect()
}

fn read(path: &Path, name: &str, target: &Target) -> Result<Plugin> {
    plugins::read_jar(path, name, target.software, &target.minecraft)
}

impl Service {
    /// Dosyayı okur, eklemez.
    pub(crate) async fn read_plugin(&self, server: &ServerId, path: PathBuf) -> Result<Reply> {
        let instance = self.instance(server)?;
        let target = target(&instance.lock())?;
        let read = move || {
            let name = plain_name(&path)?;
            let sha256 = digest(&path)?;
            let plugin = read(&path, &name, &target)?;
            let old = replaced(instance.plugins.list(None), &plugin);
            Ok(Reply::PluginFile {
                replaces: old.into_iter().next().map(|f| f.plugin.version),
                plugin,
                sha256,
                inside: None,
                more: Vec::new(),
                extras: 0,
            })
        };
        let done = tokio::task::spawn_blocking(read).await;
        done.map_err(|_| "Dosya okunamadı.")?
    }

    /// `sha256`: kullanıcıya gösterilen dosyanınki.
    pub(crate) fn add_plugin(
        &self,
        server: &ServerId,
        path: PathBuf,
        sha256: String,
    ) -> Result<Reply> {
        let target = target(&self.instance(server)?.lock())?;
        let name = plain_name(&path)?;
        self.plugin_job(
            server,
            "Eklenti ekleniyor",
            move |service, job| async move {
                let draft = job.instance.plugins.draft()?;
                let to = draft.0.clone();
                let (plugin, old) = blocking(&job, move |job| {
                    let copy = || {
                        let from = File::open(&path)?;
                        io::copy(&mut from.take(MAX_JAR + 1), &mut File::create(&to)?)
                    };
                    copy().map_err(|e| format!("Dosya kopyalanamadı: {e}"))?;
                    // Aslına değil kopyasına bakılır; arada değişemesin.
                    if digest(&to)? != sha256 {
                        return Err("Dosya bu arada değişti. Yeniden seçin.".into());
                    }
                    let plugin = read(&to, &name, &target)?;
                    let old = replaced(job.instance.plugins.list(None), &plugin);
                    Ok((plugin, old))
                })
                .await?;
                if !old.is_empty() {
                    job.span(0.0, 0.95);
                    service
                        .make_backup(&job, BackupReason::BeforeUpdate)
                        .await?;
                }
                job.check()?;
                let staged = draft.0.file_name().unwrap_or_default().to_string_lossy();
                let change = Change::Place {
                    old: old.into_iter().map(|f| f.plugin.file).collect(),
                    staged: staged.into_owned(),
                    name: plugin.file,
                    on: true,
                    version: plugin.version,
                };
                service.apply(&job, vec![change]).await?;
                // Taslak yerine geçti ya da sırada bekliyor; silinmesin.
                std::mem::forget(draft);
                Ok(())
            },
        )
    }
}

/// Dosyanın içindeki tanıtımlara göre sunucuya uymuyorsa neden uymadığı.
pub(crate) fn misfit(has: &dyn Fn(&str) -> bool, software: Software, old: bool) -> Option<String> {
    let plugin = has("plugin.yml") || has("paper-plugin.yml");
    let fabric = has("fabric.mod.json");
    let neo = has("META-INF/neoforge.mods.toml");
    let forge = has("META-INF/mods.toml");
    let fits = match software {
        Software::Paper => plugin,
        Software::Fabric => fabric,
        Software::Forge => forge,
        // 1.20.5'ten önce NeoForge da Forge'un dosyasını okurdu.
        Software::NeoForge => neo || (forge && old),
        Software::Vanilla | Software::Facepunch => false,
    };
    let kinds = [
        (plugin, "Paper"),
        (fabric, "Fabric"),
        (neo, "NeoForge"),
        (forge, "Forge"),
    ];
    let found: Vec<_> = kinds.iter().filter(|k| k.0).map(|k| k.1).collect();
    if fits || found.is_empty() {
        return None;
    }
    let label = crate::software::label(software);
    Some(format!(
        "Bu dosya {} için yapılmış. Bu sunucu {label}, onu çalıştıramaz.",
        found.join(" ve ")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_download_keeps_the_first_name() {
        let name = |text: &str| plain_name(Path::new(text));
        assert_eq!(
            name("/x/Benim Mod-1.2 (1).jar").unwrap(),
            "Benim Mod-1.2.jar"
        );
        assert_eq!(name("Mod (Fabric).JAR").unwrap(), "Mod (Fabric).jar");
        for bad in ["mod.zip", ".jar", "/x/..jar", "con.jar"] {
            assert!(name(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_wrong_loader_is_named() {
        let told = |files: &[&str], software, old| misfit(&|f| files.contains(&f), software, old);
        let forge = ["META-INF/mods.toml"];
        let text = told(&forge, Software::Fabric, false).unwrap();
        assert!(
            text.contains("Forge için") && text.contains("Fabric"),
            "{text}"
        );
        assert_eq!(told(&forge, Software::Forge, false), None);
        assert_eq!(told(&forge, Software::NeoForge, true), None);
        assert!(told(&forge, Software::NeoForge, false).is_some());
        // Birkaç yükleyiciye birden uyan dosya.
        let both = ["plugin.yml", "fabric.mod.json"];
        assert_eq!(told(&both, Software::Fabric, false), None);
        assert_eq!(told(&both, Software::Paper, false), None);
    }
}
