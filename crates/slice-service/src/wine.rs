//! Mac'te Rust sunucusu: Facepunch Mac için sunucu yayımlamıyor, Windows sunucusu Wine ile açılır.
//! Ne denendiği docs/rust.md'de ("Mac").
//!
//! Wine ayrı bir programdır (LGPL), bizim pakete girmez; yalnızca Mac'te Rust sunucusu kurulurken
//! iner. Her şeyi `<veri klasörü>/wine/` altındadır: kullanıcının kendi Wine'ına ve
//! `/Applications`'a dokunulmaz.

use std::{
    ffi::OsString,
    fs,
    path::{Component, Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use tokio::process::Command;

use crate::{
    Result,
    files::{self, Temporary},
    install::{Download, Hash, Web},
    process::hide_window,
};

/// Denenmemiş bir sürüm kendiliğinden gelmesin diye sabittir. Özet Homebrew'un `wine-stable`
/// tarifindekidir; tutmazsa kurulmaz.
const VERSION: &str = "11.0_1";
const SHA256: &str = "b50dc50ec7f41d58b115a6b685d4d1315ba3c797bd3aa0f49213f2703cb82388";
/// Paketin içindeki programın yeri.
const PROGRAM: &str = "Contents/Resources/wine/bin/wine";
/// Açılmış Wine ve öneki.
pub const NEEDED: u64 = 2_500_000_000;

const ROSETTA: &str = "Rust sunucusu Apple işlemcili Mac'te Rosetta ister. Terminal'de şunu \
                       çalıştırıp yeniden deneyin: softwareupdate --install-rosetta";

/// Wine'a geçen ortam değişkenleri. `TMPDIR` bilerek yok: Wine 9 onunla açılışta çöküyor.
const PASSED: [&str; 9] = [
    "PATH",
    "USER",
    "LOGNAME",
    "http_proxy",
    "https_proxy",
    "no_proxy",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "NO_PROXY",
];

pub struct Wine {
    program: PathBuf,
    /// Başkasının Wine'ı kullanılıyor: indirilmez. Yalnızca denemeler için.
    given: bool,
    folder: PathBuf,
    home: PathBuf,
}

struct Package {
    url: String,
    sha256: String,
}

impl Wine {
    /// Bu bilgisayarda Rust sunucusu Wine ister mi? `given`: Linux'taki denemeler için.
    pub fn of(home: &Path, given: Option<&Path>) -> Option<Self> {
        if given.is_none() && !cfg!(target_os = "macos") {
            return None;
        }
        let folder = home.join("wine");
        Some(Self {
            program: given.map_or_else(|| folder.join("program").join(PROGRAM), Into::into),
            given: given.is_some(),
            folder,
            home: home.to_owned(),
        })
    }

    fn prefix(&self) -> PathBuf {
        self.folder.join("onek")
    }

    /// Yalnızca bizim önekimizde çalışan bir Wine komutu.
    fn run(&self, program: &Path) -> Command {
        let mut command = Command::new(program);
        // Temiz ortam: kullanıcının kendi Wine ayarları karışmasın, servisin bildikleri Windows
        // programına geçmesin.
        command.env_clear();
        for name in PASSED {
            if let Some(value) = std::env::var_os(name) {
                command.env(name, value);
            }
        }
        let language = if cfg!(target_os = "macos") {
            "en_US.UTF-8"
        } else {
            "C.UTF-8"
        };
        command
            .env("WINEPREFIX", self.prefix())
            // Wine, Belgeler gibi klasörleri kullanıcının ev klasörüne bağlıyor; bu boş klasöre bağlasın.
            .env("HOME", self.folder.join("ev"))
            .env("WINEDEBUG", "-all")
            // .NET ve tarayıcı kurmayı sormasın, menüye kısayol koymasın. `winhttp`: Carbon.
            .env(
                "WINEDLLOVERRIDES",
                "mscoree,mshtml=;winemenubuilder.exe=d;winhttp=n,b",
            )
            // Yoldaki Türkçe harfler okunsun.
            .env("LC_ALL", language)
            // macOS 15'ten beri Rosetta AVX'i ancak istenince gösteriyor. Mac'te denenmedi.
            .env("ROSETTA_ADVERTISE_AVX", "1")
            // Oxide'ın eklenti derleyicisi (.NET) bu açıkken Mac'te her seferinde çöküyor.
            .env("DOTNET_EnableWriteXorExecute", "0")
            .stdin(Stdio::null());
        hide_window(&mut command);
        command
    }

    /// Windows programını açacak komut.
    pub fn open(&self, program: &Path) -> Result<Command> {
        let mut command = self.run(&self.program);
        command.arg(self.path(program)?);
        Ok(command)
    }

    /// Veri klasöründeki yolun Wine içindeki hâli. Öteki yerler Wine'a görünmez.
    pub fn path(&self, path: &Path) -> Result<OsString> {
        let inside = path
            .strip_prefix(&self.home)
            .map_err(|_| format!("{} veri klasörünün dışında, Wine göremez.", path.display()))?;
        let mut text = OsString::from("S:");
        for part in inside.components() {
            let Component::Normal(name) = part else {
                return Err(format!("{} geçerli bir yol değil.", path.display()));
            };
            text.push("\\");
            text.push(name);
        }
        Ok(text)
    }

    /// Programı indirir ve önekini hazırlar; ikisi de hazırsa hemen döner.
    pub async fn prepare(
        &self,
        web: &Web,
        report: &mut (dyn FnMut(&str, f32) + Send),
    ) -> Result<()> {
        rosetta().await?;
        if !self.given {
            let package = Package {
                url: format!(
                    "{}/{VERSION}/wine-stable-{VERSION}-macos-x64.tar.xz",
                    web.sources().wine
                ),
                sha256: SHA256.into(),
            };
            self.fetch(web, &package, report).await?;
        }
        report("Wine hazırlanıyor", 0.03);
        self.make_prefix().await
    }

    async fn fetch(
        &self,
        web: &Web,
        package: &Package,
        report: &mut (dyn FnMut(&str, f32) + Send),
    ) -> Result<()> {
        let stamp = self.folder.join("surum");
        let target = self.folder.join("program");
        // Yarıda kesilen kurulumda damga yoktur.
        if fs::read_to_string(&stamp).is_ok_and(|text| text == package.sha256)
            && target.join(PROGRAM).is_file()
        {
            return Ok(());
        }
        fs::create_dir_all(&self.folder).map_err(|e| format!("Wine klasörü açılamadı: {e}"))?;
        report("Wine indiriliyor", 0.0);
        let archive = Temporary(self.folder.join("wine.tar.xz"));
        let file = Download {
            name: "Wine".into(),
            url: package.url.clone(),
            hash: Hash::Sha256(package.sha256.clone()),
            size: None,
        };
        web.download(&file, &archive.0, |part| {
            report("Wine indiriliyor", part * 0.02)
        })
        .await?;
        report("Wine açılıyor", 0.02);
        let staged = Temporary(self.folder.join("yeni"));
        let _ = fs::remove_dir_all(&staged.0);
        fs::create_dir_all(&staged.0).map_err(|e| format!("Wine klasörü açılamadı: {e}"))?;
        // Sistemin kendi programı; klasörün dışına çıkan yolları açmaz.
        let done = Command::new("/usr/bin/tar")
            .arg("-xf")
            .arg(&archive.0)
            .arg("-C")
            .arg(&staged.0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .status()
            .await;
        if !done.is_ok_and(|status| status.success()) {
            return Err(
                "Wine paketi açılamadı. Diskte yer olduğundan emin olup yeniden deneyin.".into(),
            );
        }
        let app = fs::read_dir(&staged.0).into_iter().flatten().flatten();
        let app = app
            .map(|entry| entry.path())
            .find(|path| path.join(PROGRAM).is_file());
        let app = app.ok_or("Wine paketi beklenen biçimde değil, kurulmadı.")?;
        let _ = fs::remove_file(&stamp);
        if target.exists() {
            fs::remove_dir_all(&target).map_err(|e| format!("Eski Wine silinemedi: {e}"))?;
        }
        fs::rename(app, &target).map_err(|e| format!("Wine yerine konamadı: {e}"))?;
        files::write_atomic(&stamp, package.sha256.as_bytes())
    }

    async fn make_prefix(&self) -> Result<()> {
        let ready = self.prefix().join("slice-hazir");
        let wanted = if self.given { "deneme" } else { VERSION };
        if fs::read_to_string(&ready).is_ok_and(|text| text == wanted) {
            return self.narrow();
        }
        fs::create_dir_all(self.folder.join("ev"))
            .map_err(|e| format!("Wine klasörü açılamadı: {e}"))?;
        self.wait_for(&self.program, &["wineboot", "-i"]).await?;
        // Pencere ve ekran gerekmesin: sunucu başka türlü "batch mode window" açamayıp duruyor.
        let screen = r"HKCU\Software\Wine\Drivers";
        let arguments = ["reg", "add", screen, "/v", "Graphics", "/d", "null", "/f"];
        self.wait_for(&self.program, &arguments).await?;
        // Kayıtlar diske bu süreç kapanınca yazılır.
        self.rest().await;
        self.narrow()?;
        files::write_atomic(&ready, wanted.as_bytes())
    }

    /// Wine bütün diski `Z:` diye açar. Yalnızca sistem sürücüsü ve veri klasörü kalsın. Bu bir
    /// güvenlik duvarı değildir, yanlışlıkla erişimi önler.
    fn narrow(&self) -> Result<()> {
        let failed = |e: std::io::Error| format!("Wine sürücüleri ayarlanamadı: {e}");
        let drives = self.prefix().join("dosdevices");
        for entry in fs::read_dir(&drives).map_err(failed)?.flatten() {
            let name = entry.file_name();
            if name != "c:" && name != "s:" {
                fs::remove_file(entry.path()).map_err(failed)?;
            }
        }
        // `dosdevices`'tan veri klasörüne; klasör taşınsa da geçerli kalır.
        let (own, home) = (drives.join("s:"), Path::new("../../.."));
        if fs::read_link(&own).is_ok_and(|to| to == home) {
            return Ok(());
        }
        let _ = fs::remove_file(&own);
        #[cfg(unix)]
        std::os::unix::fs::symlink(home, &own).map_err(failed)?;
        Ok(())
    }

    async fn wait_for(&self, program: &Path, arguments: &[&str]) -> Result<()> {
        let mut command = self.run(program);
        command
            .args(arguments)
            .current_dir(&self.folder)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        let end = tokio::time::timeout(Duration::from_secs(5 * 60), command.status()).await;
        match end {
            Ok(Ok(status)) if status.success() => Ok(()),
            Ok(Ok(status)) => Err(format!("Wine hazırlanamadı ({status}).")),
            Ok(Err(e)) => Err(format!("Wine açılamadı: {e}")),
            Err(_) => Err("Wine hazırlanırken yanıt vermedi.".into()),
        }
    }

    /// Öneğimizde kalan bütün Wine süreçlerini kapatır (hizmetler, çökme bildiricisi). Kullanıcının
    /// kendi Wine'ı başka önektedir, ona dokunmaz.
    pub async fn rest(&self) {
        let server = self.program.with_file_name("wineserver");
        // `-k` hemen döner; `-w` gerçekten bitmesini bekler.
        for argument in ["-k", "-w"] {
            let mut command = self.run(&server);
            command
                .arg(argument)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .kill_on_drop(true);
            let _ = tokio::time::timeout(Duration::from_secs(20), command.status()).await;
        }
    }
}

/// Apple'ın lisansını kullanıcı onaylamalı, bu yüzden biz kurmayız.
async fn rosetta() -> Result<()> {
    if !cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        return Ok(());
    }
    let mut command = Command::new("/usr/bin/arch");
    command
        .args(["-x86_64", "/usr/bin/true"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let there = command.status().await.is_ok_and(|status| status.success());
    there.then_some(()).ok_or_else(|| ROSETTA.into())
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use sha2::{Digest, Sha256};

    use super::*;
    use crate::{files::random_hex, install::Sources};

    fn home() -> Temporary {
        let name = format!("slice wine ğ {}", random_hex(8).unwrap());
        let home = Temporary(std::env::temp_dir().join(name));
        fs::create_dir_all(&home.0).unwrap();
        home
    }

    #[test]
    fn only_the_data_folder_has_a_path() {
        let home = home();
        let wine = Wine::of(&home.0, Some(Path::new("/usr/bin/wine"))).unwrap();
        let path = wine.path(&home.0.join("servers/köy smp/carbon")).unwrap();
        assert_eq!(path, r"S:\servers\köy smp\carbon");
        for outside in ["/etc/passwd", "/"] {
            assert!(wine.path(Path::new(outside)).is_err());
        }
        assert!(wine.path(&home.0.join("../baska")).is_err());
        assert_eq!(Wine::of(&home.0, None).is_some(), cfg!(target_os = "macos"));
    }

    #[test]
    fn the_whole_disk_is_not_a_drive() {
        let home = home();
        let wine = Wine::of(&home.0, Some(Path::new("/usr/bin/wine"))).unwrap();
        let drives = home.0.join("wine/onek/dosdevices");
        fs::create_dir_all(&drives).unwrap();
        for (name, to) in [("c:", "../drive_c"), ("z:", "/"), ("com1", "/dev/ttyS0")] {
            std::os::unix::fs::symlink(to, drives.join(name)).unwrap();
        }
        for _ in 0..2 {
            wine.narrow().unwrap();
        }
        let mut left: Vec<_> = fs::read_dir(&drives)
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        left.sort();
        assert_eq!(left, ["c:", "s:"]);
        let there = fs::canonicalize(drives.join("s:")).unwrap();
        assert_eq!(there, fs::canonicalize(&home.0).unwrap());
    }

    /// Mac paketinin biçiminde uydurma bir arşiv, yerel bir sunucudan.
    #[tokio::test]
    async fn the_package_is_checked_and_put_in_our_own_folder() {
        let home = home();
        let source = home.0.join("kaynak");
        let program = source.join("Wine Stable.app").join(PROGRAM);
        fs::create_dir_all(program.parent().unwrap()).unwrap();
        fs::write(&program, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        let archive = home.0.join("paket");
        let packed = std::process::Command::new("/usr/bin/tar")
            .args(["-czf"])
            .arg(&archive)
            .arg("-C")
            .arg(&source)
            .arg("Wine Stable.app")
            .status();
        assert!(packed.unwrap().success());
        let bytes = fs::read(&archive).unwrap();
        let sha256 = files::hex(&Sha256::digest(&bytes));

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/w", listener.local_addr().unwrap());
        let router = axum::Router::new().fallback(move || std::future::ready(bytes.clone()));
        tokio::spawn(async move { axum::serve(listener, router).await });
        let web = Web::new(Sources {
            steam: "http://127.0.0.1:9".into(),
            ..Sources::default()
        })
        .unwrap();
        let mut wine = Wine::of(&home.0, Some(Path::new("/yok"))).unwrap();
        wine.program = home.0.join("wine/program").join(PROGRAM);

        let wrong = Package {
            url: url.clone(),
            sha256: SHA256.into(),
        };
        assert!(wine.fetch(&web, &wrong, &mut |_, _| {}).await.is_err());
        assert!(!wine.program.exists() && !home.0.join("wine/wine.tar.xz").exists());

        let right = Package { url, sha256 };
        let mut steps = Vec::new();
        let mut report = |step: &str, _: f32| steps.push(step.to_owned());
        wine.fetch(&web, &right, &mut report).await.unwrap();
        assert_eq!(steps.first().map(String::as_str), Some("Wine indiriliyor"));
        assert!(wine.program.is_file());
        // İkinci kez inmez.
        let gone = Package {
            url: "http://127.0.0.1:9/".into(),
            sha256: right.sha256,
        };
        wine.fetch(&web, &gone, &mut |_, _| {}).await.unwrap();
    }
}
