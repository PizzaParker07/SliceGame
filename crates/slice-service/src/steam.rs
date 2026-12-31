//! SteamCMD: Valve'ın adresinden iner, Rust sunucusunu bütün sunucuların paylaştığı tek klasöre
//! kurar. Ne denendiği docs/rust.md'de.
//!
//! `<veri klasörü>/steam/komut`: SteamCMD, `steam/ev`: onun kendi kayıtları, `rust/`: oyun.
//!
//! Windows'taki SteamCMD, kendi yolunda İngilizce olmayan harf görünce açılmıyor; kullanıcı klasörü
//! `Şükrü` olanda bu hep olur. O zaman `%ProgramData%` içine kurulan geçici bir bağdan açılır,
//! dosyalar yerinde kalır (bkz. [`Way`]).

use std::{
    fs,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
use tokio::{io::AsyncBufReadExt, process::Command};

use crate::{
    Result,
    backup::check_space,
    facepunch,
    files::{self, Temporary},
    install::Web,
    process::{Running, hide_window},
};

const APP: &str = "258550";
/// Oyun 5,6 GB; inerken geçici dosyalar da yer tutar.
const NEEDED: u64 = 6_500_000_000;
/// Bağlanırken ya da inerken bu kadar süre ilerlemezse bırakılır. SteamCMD ağ yokken kendiliğinden
/// vazgeçmiyor, sonsuza dek "Retrying..." yazıyor.
const SILENCE: Duration = Duration::from_secs(3 * 60);
const TRIES: u32 = 3;
/// SteamCMD'nin klasörünün adı yüzünden açılmadığı: inen ilk sürüm ve kendini güncellemiş hâli.
const REFUSALS: [&str; 2] = ["non-English characters", "non-ASCII characters"];
const MARKER: &str = "calisan.json";

const COMMAND: &str = if cfg!(windows) {
    "steamcmd.exe"
} else {
    "steamcmd.sh"
};
const WINDOWS_GAME: &str = "RustDedicated.exe";
const LINUX_GAME: &str = "RustDedicated";

/// Kurulu oyun Windows için mi? Wine ile açılan da öyledir. Henüz kurulu değilse bu bilgisayara
/// kurulacak olan.
pub fn is_windows_game(game: &Path) -> bool {
    cfg!(any(windows, target_os = "macos")) || game.join(WINDOWS_GAME).is_file()
}

/// Oyunun programı.
pub fn program(game: &Path) -> PathBuf {
    game.join(if is_windows_game(game) {
        WINDOWS_GAME
    } else {
        LINUX_GAME
    })
}

/// Oyun dosyalarının bozuk olduğu anlaşıldı; sonraki kurulum onarır.
const SPOILED: &str = "slice-onar";

/// Bütün Rust sunucularının paylaştığı oyun klasörü.
pub fn game_folder(home: &Path) -> PathBuf {
    home.join("rust")
}

/// Facepunch sunucuyu yalnız 64 bit x86 Windows ve Linux için yayımlıyor.
pub fn supported(system: &str, processor: &str) -> Result<()> {
    // Windows ve (Rosetta ile) Mac, ARM işlemcide x86 programlarını çalıştırabiliyor. Mac'te
    // Windows sunucusu Wine ile açılır.
    if !matches!(system, "windows" | "macos") && processor != "x86_64" {
        return Err("Rust sunucusu bu işlemcide çalışmıyor, 64 bit Intel ya da AMD ister.".into());
    }
    Ok(())
}

pub fn mark_spoiled(home: &Path) {
    let _ = fs::write(game_folder(home).join(SPOILED), "");
}

/// Kurulum tamamsa Steam'in yapı numarası.
pub fn installed(home: &Path) -> Option<u32> {
    let folder = game_folder(home);
    if folder.join(SPOILED).exists()
        || !program(&folder).is_file()
        || !folder.join("Bundles").is_dir()
    {
        return None;
    }
    let manifest = folder.join(format!("steamapps/appmanifest_{APP}.acf"));
    complete(&fs::read_to_string(manifest).ok()?)
}

/// `StateFlags` 4: eksiksiz. Yarım inen ya da doğrulanamayan kurulumda başka bitler de vardır.
fn complete(manifest: &str) -> Option<u32> {
    let value = |wanted: &str| {
        manifest.lines().find_map(|line| {
            let mut parts = line.split('"').filter(|part| !part.trim().is_empty());
            (parts.next()? == wanted).then(|| parts.next())?
        })
    };
    (value("StateFlags")? == "4").then(|| value("buildid")?.parse().ok())?
}

/// SteamCMD'nin bir satırı.
#[derive(Debug, PartialEq)]
enum Said {
    /// Adım ve o adımın ne kadarının bittiği, 0..=1.
    Step(&'static str, f32),
    Connecting,
    Done,
    /// İşin sonundaki durum, örneğin 0x202.
    State(u32),
    Failed(String),
    /// Yanıt gelmiyor, yeniden deniyor.
    Retrying,
    Other,
}

fn read(line: &str) -> Said {
    let line = line.trim();
    if let Some(rest) = line.strip_prefix("Update state (0x") {
        let Some((state, rest)) = rest.split_once(')') else {
            return Said::Other;
        };
        let part = (rest.split_once("progress: "))
            .and_then(|(_, rest)| rest.split(' ').next()?.parse::<f32>().ok())
            .filter(|part| part.is_finite())
            .map_or(0.0, |part| (part / 100.0).clamp(0.0, 1.0));
        // Adımların adını SteamCMD de yazıyor ama numara değişmiyor.
        return match state {
            "3" | "5" | "11" => Said::Step("Dosyalar denetleniyor", part),
            "61" => Said::Step("Rust sunucusu indiriliyor", part),
            "81" | "101" => Said::Step("İnen dosyalar doğrulanıyor", part),
            _ => Said::Other,
        };
    }
    if line.contains("Success!") && line.contains(APP) {
        return Said::Done;
    }
    if let Some((_, rest)) = line.split_once("state is 0x") {
        let code = rest.split(' ').next().unwrap_or("");
        return u32::from_str_radix(code, 16).map_or(Said::Other, Said::State);
    }
    if line.starts_with("ERROR!") || line.starts_with("Error!") || line.starts_with("FAILED") {
        return Said::Failed(line.into());
    }
    if let Some((_, text)) = line.split_once("Fatal Error: ") {
        return Said::Failed(text.into());
    }
    if line.ends_with("Retrying...") {
        return Said::Retrying;
    }
    if line.starts_with("Connecting anonymously") {
        return Said::Connecting;
    }
    Said::Other
}

/// Renk kodlarını atar; SteamCMD satır başlarına `ESC[0m` koyuyor.
fn plain(raw: &[u8]) -> String {
    let text = String::from_utf8_lossy(raw).replace("\u{1b}[0m", "");
    text.chars()
        .filter(|c| !c.is_control() || *c == '\t')
        .collect()
}

/// Bir denemenin başarısızlığı.
#[derive(Debug, PartialEq)]
struct Trouble {
    text: String,
    /// Yeniden denemek işe yarayabilir.
    again: bool,
}

impl Trouble {
    fn last(text: impl Into<String>) -> Self {
        let (text, again) = (text.into(), false);
        Self { text, again }
    }

    fn passing(text: impl Into<String>) -> Self {
        let (text, again) = (text.into(), true);
        Self { text, again }
    }
}

/// Sonucu anlatır. `state`: SteamCMD'nin verdiği son durum, `line`: son hata satırı.
fn explain(
    state: Option<u32>,
    line: Option<&str>,
    exit: Option<i32>,
    free: Option<u64>,
) -> Trouble {
    const LOW: u64 = 1 << 30;
    if state == Some(0x202) || state.is_some() && free.is_some_and(|free| free < LOW) {
        // Yer varken de 0x202 gelebilir: güncelleme duraklamış demektir.
        return if free.is_none_or(|free| free < NEEDED) {
            Trouble::last(
                "Disk doldu, Rust sunucusu kurulamadı (Steam hatası 0x202). Yer açıp yeniden \
                 deneyin; inen dosyalar durur.",
            )
        } else {
            Trouble::passing("Steam indirmeyi durdurdu (hata 0x202). Biraz sonra yeniden deneyin.")
        };
    }
    match (state, line) {
        (Some(0x602 | 0x606), _) => Trouble::passing(format!(
            "İndirme yarıda kesildi (Steam hatası {:#x}). İnternet bağlantınızı denetleyip yeniden \
             deneyin; inen dosyalar durur.",
            state.unwrap_or_default()
        )),
        (Some(state), _) => Trouble::passing(format!(
            "Steam kurulumu bitiremedi (hata {state:#x}). Yeniden deneyin; inen dosyalar durur."
        )),
        // Dosya var ama açılamıyor: Linux'ta 32 bit yükleyici yok.
        (None, _) if cfg!(target_os = "linux") && matches!(exit, Some(126 | 127)) => Trouble::last(
            "SteamCMD açılamadı: 32 bit sistem kütüphanesi eksik. Terminalde şunu çalıştırıp \
             yeniden deneyin: sudo apt install lib32gcc-s1 (Fedora: glibc.i686 libstdc++.i686).",
        ),
        (None, Some(line)) if REFUSALS.iter().any(|refusal| line.contains(refusal)) => {
            Trouble::last(
                "SteamCMD açılmadı: klasörünün yolunda İngilizce olmayan bir harf var. Veri klasörünü \
             SLICEGAME_HOME değişkeniyle C:\\SliceGame gibi bir yere alıp yeniden deneyin.",
            )
        }
        (None, Some(line)) => Trouble::passing(format!("SteamCMD hata verdi: {line}")),
        (None, None) => Trouble::passing("SteamCMD beklenmedik şekilde kapandı."),
    }
}

/// Yayımlanmış yapı.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Latest {
    pub build: u32,
    /// Yayımlandığı an; bilinmiyorsa 0.
    pub updated_ms: u64,
}

/// Steam'deki yayımlanmış en yeni yapı. Birkaç saniye sürer. Kilidi çağıran tutar.
pub async fn latest(web: &Web, home: &Path) -> Result<Latest> {
    let steam = prepare(home)?;
    fetch(web, &steam, &mut |_, _| {}).await?;
    let way = Way::to(&steam)?;
    let mut command = command(&way.folder);
    command
        .args(["+login", "anonymous", "+app_info_update", "1"])
        .args(["+app_info_print", APP, "+quit"]);
    let mut child = command
        .spawn()
        .map_err(|e| format!("SteamCMD başlatılamadı: {e}"))?;
    let _tree = Tree::watch(&child, &steam);
    let mut text = String::new();
    let out = child.stdout.take().ok_or("Boru yok.")?;
    let mut out = tokio::io::BufReader::new(out);
    let read = tokio::io::AsyncReadExt::read_to_string(&mut out, &mut text);
    let _ = tokio::time::timeout(Duration::from_secs(90), read).await;
    public_build(&text).ok_or_else(|| "Steam'den güncel sürüm öğrenilemedi.".into())
}

/// `"branches"` içindeki `"public"` dalının `"buildid"`'si. Depo bilgisinde de "public" geçer ama
/// orada yapı numarası yoktur.
fn public_build(text: &str) -> Option<Latest> {
    let branches = &text[text.find("\"branches\"")?..];
    let public = &branches[branches.find("\"public\"")?..];
    let public = &public[..public.find('}')?];
    let value = |name: &str| {
        let rest = &public[public.find(&format!("\"{name}\""))? + name.len() + 2..];
        rest.split('"').nth(1)?.parse::<u64>().ok()
    };
    Some(Latest {
        build: value("buildid")?.try_into().ok()?,
        updated_ms: value("timeupdated").unwrap_or_default() * 1000,
    })
}

/// SteamCMD'nin klasörünü hazırlar. Servis çöktüyse eski SteamCMD aynı dosyalara yazıyor
/// olabilir, o kapatılır.
fn prepare(home: &Path) -> Result<PathBuf> {
    let steam = home.join("steam");
    fs::create_dir_all(steam.join("ev")).map_err(|e| format!("SteamCMD klasörü açılamadı: {e}"))?;
    let old = fs::read(steam.join(MARKER)).ok();
    if let Some(old) = old.and_then(|text| serde_json::from_slice::<Running>(&text).ok())
        && old.alive()
    {
        end_tree(old.pid());
    }
    Ok(steam)
}

/// SteamCMD'nin açılacağı yol.
struct Way {
    folder: PathBuf,
    /// Düşünce kaldırılacak bağ.
    bridge: Option<PathBuf>,
}

impl Way {
    fn to(steam: &Path) -> Result<Self> {
        if !cfg!(windows) || steam.to_str().is_some_and(str::is_ascii) {
            let (folder, bridge) = (steam.to_owned(), None);
            return Ok(Self { folder, bridge });
        }
        let place = std::env::var_os("ProgramData").map(PathBuf::from);
        let place = place.filter(|place| place.to_str().is_some_and(str::is_ascii));
        Self::through(steam, &place.unwrap_or_else(|| r"C:\ProgramData".into()))
    }

    /// Ad her seferinde yenidir: `%ProgramData%` ortak klasördür, başkasının önceden koyduğu bir
    /// bağa güvenilmez.
    fn through(steam: &Path, place: &Path) -> Result<Self> {
        const NAME: &str = "SliceGame-steam-";
        let target = fs::canonicalize(steam).map_err(|e| format!("{}: {e}", steam.display()))?;
        let leads = |path: &Path| fs::canonicalize(path).is_ok_and(|now| now == target);
        // Çöken servisten kalan. Kurulum kilitlidir, kullanımda olan başka bağ yoktur.
        for old in fs::read_dir(place).into_iter().flatten().flatten() {
            if old.file_name().to_string_lossy().starts_with(NAME) && leads(&old.path()) {
                unlink(&old.path());
            }
        }
        let name = format!("{NAME}{}", files::random_hex(8)?);
        let bridge = place.join(&name);
        let made = facepunch::connect(place, &name, steam);
        let way = Self {
            folder: bridge.clone(),
            bridge: Some(bridge),
        };
        // `mklink` hatayı yalnızca yazıyla söyleyebilir.
        if made.is_err() || !leads(&way.folder) {
            return Err(format!(
                "Klasör yolunda İngilizce olmayan bir harf var, SteamCMD orada açılmıyor. {} içine \
                 geçici bağ da kurulamadı. Veri klasörünü SLICEGAME_HOME değişkeniyle C:\\SliceGame \
                 gibi bir yere alıp yeniden deneyin.",
                place.display()
            ));
        }
        Ok(way)
    }
}

impl Drop for Way {
    fn drop(&mut self) {
        if let Some(bridge) = &self.bridge {
            unlink(bridge);
        }
    }
}

/// Yalnız bağın kendisini kaldırır; içi dolu gerçek bir klasöre dokunamaz.
fn unlink(bridge: &Path) {
    let _ = if cfg!(windows) {
        fs::remove_dir(bridge)
    } else {
        fs::remove_file(bridge)
    };
}

/// Oyunu kurar ya da eksiğini tamamlar, yapı numarasını verir. Beklenirken düşürülürse SteamCMD
/// kapatılır; inenler durur ve sonraki deneme kaldığı yerden sürer.
///
/// `foreign`: Wine ile açılacak, bu sistemin değil Windows'un dosyaları istenir.
///
/// Aynı anda tek kurulum olmalı; kilidi çağıran tutar.
pub async fn install(
    web: &Web,
    home: &Path,
    free: fn(&Path) -> Option<u64>,
    foreign: bool,
    mut report: impl FnMut(&str, f32),
) -> Result<u32> {
    supported(std::env::consts::OS, std::env::consts::ARCH)?;
    let game = game_folder(home);
    fs::create_dir_all(&game).map_err(|e| format!("{} açılamadı: {e}", game.display()))?;
    let there = game.clone();
    let have = tokio::task::spawn_blocking(move || folder_size(&there));
    let have = have.await.unwrap_or(0);
    check_space(free(home), NEEDED.saturating_sub(have))?;

    let steam = prepare(home)?;
    let way = Way::to(&steam)?;
    let mut trouble = Trouble::last("SteamCMD çalıştırılamadı.");
    for attempt in 1..=TRIES {
        fetch(web, &steam, &mut report).await?;
        match run(&steam, &way, &game, free, foreign, &mut report).await {
            Ok(()) => {
                let _ = fs::remove_file(game.join(SPOILED));
                return installed(home).ok_or_else(|| {
                    "Steam kurulumun bittiğini söyledi ama dosyalar eksik. Yeniden deneyin.".into()
                });
            }
            Err(found) => trouble = found,
        }
        if !trouble.again || attempt == TRIES {
            break;
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    if trouble.again {
        // Kendini güncellerken bozulmuş olabilir; küçüktür, bir dahaki sefere yeniden iner.
        let _ = fs::remove_dir_all(steam.join("komut"));
    }
    Err(trouble.text)
}

/// Valve bu paketler için özet yayımlamıyor: yalnızca HTTPS'e güvenilir. SteamCMD ilk açılışta
/// kendini günceller ve indirdiklerini kendisi doğrular.
async fn fetch(web: &Web, steam: &Path, report: &mut impl FnMut(&str, f32)) -> Result<()> {
    let target = steam.join("komut");
    if target.join(COMMAND).is_file() {
        return Ok(());
    }
    report("SteamCMD indiriliyor", 0.0);
    let name = if cfg!(windows) {
        "steamcmd.zip"
    } else if cfg!(target_os = "macos") {
        "steamcmd_osx.tar.gz"
    } else {
        "steamcmd_linux.tar.gz"
    };
    let bytes = web
        .bytes(&format!("{}/{name}", web.sources().steam))
        .await?;
    let work = Temporary(steam.join("yeni"));
    let open = move || -> std::io::Result<()> {
        if work.0.exists() {
            fs::remove_dir_all(&work.0)?;
        }
        fs::create_dir_all(&work.0)?;
        // İki kütüphane de klasörün dışına çıkan yolları açmaz.
        if cfg!(windows) {
            zip::ZipArchive::new(std::io::Cursor::new(bytes))?.extract(&work.0)?;
        } else {
            tar::Archive::new(flate2::read::GzDecoder::new(bytes.as_slice())).unpack(&work.0)?;
        }
        if !work.0.join(COMMAND).is_file() {
            return Err(std::io::Error::other("pakette SteamCMD yok"));
        }
        if target.exists() {
            fs::remove_dir_all(&target)?;
        }
        fs::rename(&work.0, &target)
    };
    tokio::task::spawn_blocking(open)
        .await
        .map_err(|_| "SteamCMD açılamadı.")?
        .map_err(|e| format!("SteamCMD açılamadı: {e}"))
}

/// Bağların gösterdiği yer sayılmaz.
fn folder_size(folder: &Path) -> u64 {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    let size = |entry: fs::DirEntry| match entry.file_type() {
        Ok(kind) if kind.is_dir() => folder_size(&entry.path()),
        Ok(kind) if kind.is_file() => entry.metadata().map_or(0, |data| data.len()),
        _ => 0,
    };
    entries.map(size).sum()
}

/// Düşünce süreci çocuklarıyla kapatır: `steamcmd.sh` asıl programı ayrı süreçte açıyor.
struct Tree {
    pid: Option<u32>,
    marker: PathBuf,
}

impl Tree {
    fn watch(child: &tokio::process::Child, steam: &Path) -> Self {
        let marker = steam.join(MARKER);
        if let Some(running) = child.id().and_then(Running::of)
            && let Ok(text) = serde_json::to_vec(&running)
        {
            let _ = files::write_atomic(&marker, &text);
        }
        Self {
            pid: child.id(),
            marker,
        }
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        if let Some(pid) = self.pid {
            end_tree(pid);
        }
        let _ = fs::remove_file(&self.marker);
    }
}

fn end_tree(root: u32) {
    let Ok(mut system) = System::new() else {
        return;
    };
    system.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing());
    let mut family = vec![Pid::from_u32(root)];
    let mut at = 0;
    while let Some(parent) = family.get(at).copied() {
        at += 1;
        for (pid, process) in system.processes() {
            if process.parent() == Some(parent) && !family.contains(pid) {
                family.push(*pid);
            }
        }
    }
    for pid in family {
        if let Some(process) = system.process(pid) {
            process.kill();
        }
    }
}

fn command(steam: &Path) -> Command {
    let folder = steam.join("komut");
    let mut command = Command::new(folder.join(COMMAND));
    command
        // Yanlışta soru sormadan çıksın.
        .args(["+@ShutdownOnFailedCommand", "1"])
        .args(["+@NoPromptForPassword", "1"])
        .current_dir(&folder)
        // Kullanıcının kendi Steam'ine karışmasın.
        .env("HOME", steam.join("ev"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    hide_window(&mut command);
    #[cfg(unix)]
    command.process_group(0);
    command
}

async fn run(
    steam: &Path,
    way: &Way,
    game: &Path,
    free: fn(&Path) -> Option<u64>,
    foreign: bool,
    report: &mut impl FnMut(&str, f32),
) -> Result<(), Trouble> {
    let mut command = command(&way.folder);
    if foreign {
        command.args(["+@sSteamCmdForcePlatformType", "windows"]);
    }
    command
        .arg("+force_install_dir")
        .arg(game)
        .args(["+login", "anonymous"])
        // Dal adı verilmezse Steam önceden seçilmiş deneme dalında kalır.
        .args(["+app_update", APP, "-beta", "public", "validate", "+quit"]);
    report("SteamCMD hazırlanıyor", 0.02);
    let mut child = command.spawn().map_err(|e| Trouble {
        // Az önce yazdığımız dosyayı, o anda açılan başka bir süreç kısa süre elinde tutabilir.
        again: e.kind() == std::io::ErrorKind::ExecutableFileBusy,
        text: format!("SteamCMD başlatılamadı: {e}"),
    })?;
    let tree = Tree::watch(&child, steam);
    let out = child.stdout.take();
    let mut out = tokio::io::BufReader::new(out.ok_or_else(|| Trouble::last("Boru yok."))?);
    let (mut state, mut failed, mut done) = (None, None, false);
    let mut patience = tokio::time::Instant::now() + SILENCE;
    let mut buffer = Vec::new();
    loop {
        buffer.clear();
        match tokio::time::timeout_at(patience, out.read_until(b'\n', &mut buffer)).await {
            Err(_) => {
                return Err(Trouble::last(
                    "Steam yanıt vermiyor. İnternet bağlantınızı denetleyip yeniden deneyin; inen \
                     dosyalar durur.",
                ));
            }
            Ok(Ok(1..)) => {}
            Ok(_) => break,
        }
        let said = read(&plain(&buffer));
        if said != Said::Retrying {
            patience = tokio::time::Instant::now() + SILENCE;
        }
        match said {
            Said::Step(step, part) => {
                let (from, to) = match step {
                    "Rust sunucusu indiriliyor" => (0.05, 0.9),
                    "İnen dosyalar doğrulanıyor" => (0.9, 0.98),
                    _ => (0.04, 0.05),
                };
                report(step, from + (to - from) * part);
            }
            Said::Connecting => report("Steam'e bağlanılıyor", 0.04),
            Said::Done => done = true,
            Said::State(code) => state = Some(code),
            Said::Failed(line) => failed = Some(line),
            Said::Retrying | Said::Other => {}
        }
    }
    let status = child.wait().await.ok();
    let exit = status.and_then(|status| status.code());
    drop(tree);
    if done && state.is_none() {
        return Ok(());
    }
    Err(explain(state, failed.as_deref(), exit, free(game)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 30 Aralık 2026'da gerçek SteamCMD'nin yazdığı satırlar.
    #[test]
    fn real_lines_are_understood() {
        let said = |line: &str| read(&plain(line.as_bytes()));
        assert_eq!(
            said(
                "\u{1b}[0m Update state (0x61) downloading, progress: 44.61 (2496009222 / \
                 5595739994)\n"
            ),
            Said::Step("Rust sunucusu indiriliyor", 0.4461)
        );
        assert_eq!(
            said("\u{1b}[0m Update state (0x81) verifying update, progress: 29.26 (1 / 5)"),
            Said::Step("İnen dosyalar doğrulanıyor", 0.2926)
        );
        assert_eq!(
            said("\u{1b}[0m Update state (0x0) unknown, progress: 0.00 (0 / 0)"),
            Said::Other
        );
        assert_eq!(
            said("\u{1b}[0mSuccess! App '258550' fully installed."),
            Said::Done
        );
        assert_eq!(
            said("\u{1b}[0mError! App '258550' state is 0x202 after update job."),
            Said::State(0x202)
        );
        assert_eq!(said("\u{1b}[0mRetrying... "), Said::Retrying);
        assert_eq!(
            said("Connecting anonymously to Steam Public...\u{1b}[0mOK"),
            Said::Connecting
        );
        assert_eq!(
            said("Update state (0x61) downloading, progress: NaN"),
            Said::Step("Rust sunucusu indiriliyor", 0.0)
        );
    }

    #[test]
    fn errors_say_what_to_do() {
        let full = explain(Some(0x202), None, Some(8), Some(300 << 20));
        assert!(full.text.contains("Disk doldu") && !full.again, "{full:?}");
        let paused = explain(Some(0x202), None, Some(8), Some(100 << 30));
        assert!(paused.again && paused.text.contains("0x202"), "{paused:?}");
        let cut = explain(Some(0x602), None, Some(8), Some(100 << 30));
        assert!(cut.again && cut.text.contains("0x602"), "{cut:?}");
        if cfg!(target_os = "linux") {
            let missing = explain(None, None, Some(127), None);
            assert!(missing.text.contains("lib32gcc-s1") && !missing.again);
        }
    }

    /// 31 Aralık 2026'da Windows'un SteamCMD'sinin Wine'da yazdığı satırlar.
    #[test]
    fn a_folder_steam_refuses_is_named() {
        for line in [
            "[  0%] !!! Fatal Error: %appname% cannot run from a folder path that includes \
             non-English characters. Please re-install Steam to the default folder.",
            "[  0%] !!! Fatal Error: Steamcmd cannot run from a folder path with non-ASCII \
             characters on this version of Windows.",
        ] {
            let Said::Failed(line) = read(line) else {
                panic!("{line}");
            };
            let trouble = explain(None, Some(&line), Some(254), None);
            assert!(!trouble.again && trouble.text.contains("İngilizce olmayan"));
        }
    }

    #[test]
    fn a_turkish_folder_is_reached_by_a_plain_way() {
        let root =
            std::env::temp_dir().join(format!("slice-yol-{}", files::random_hex(4).unwrap()));
        let root = Temporary(root);
        let (steam, place) = (root.0.join("Şükrü/steam"), root.0.join("ortak"));
        fs::create_dir_all(&steam).unwrap();
        fs::create_dir_all(place.join("SliceGame-steam-baskasinin")).unwrap();
        fs::write(steam.join("dosya"), "x").unwrap();

        let left = Way::through(&steam, &place).unwrap();
        assert!(left.folder.join("dosya").is_file());
        assert!(
            left.folder
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .is_ascii()
        );
        // Servis çökerse bağ kalır; sonraki kurulum onu kaldırır, yabancı klasöre dokunmaz.
        let old = left.folder.clone();
        std::mem::forget(left);
        let way = Way::through(&steam, &place).unwrap();
        assert!(fs::symlink_metadata(&old).is_err() && way.folder.is_dir());
        drop(way);
        assert_eq!(fs::read_dir(&place).unwrap().count(), 1);
        assert!(steam.join("dosya").is_file());
        assert!(Way::through(&steam, &root.0.join("yok")).is_err());
    }

    #[test]
    fn the_public_build_is_found() {
        let text = "\"depots\" { \"manifests\" { \"public\" { \"gid\" \"1\" } }\n\"branches\"\n{\n\
                    \t\"public\"\n\t{\n\t\t\"buildid\"\t\t\"27502668\"\n\t\t\"timeupdated\"\t\t\"1797599682\"\n\t}\n\t\"last-month\"\n\t{\n\
                    \t\t\"buildid\"\t\t\"26921919\"\n\t}\n}";
        let latest = Latest {
            build: 27_502_668,
            updated_ms: 1_797_599_682_000,
        };
        assert_eq!(public_build(text), Some(latest));
        assert_eq!(public_build("No app info"), None);
    }

    #[test]
    fn only_a_complete_manifest_counts() {
        let text = |flags: u32| {
            format!(
                "\"AppState\"\n{{\n\t\"appid\"\t\t\"258550\"\n\t\"StateFlags\"\t\t\"{flags}\"\n\t\"buildid\"\t\t\"27502668\"\n}}\n"
            )
        };
        assert_eq!(complete(&text(4)), Some(27_502_668));
        assert_eq!(complete(&text(1026)), None);
        assert_eq!(complete(""), None);
    }

    #[test]
    fn odd_processors_are_told_before_anything_is_downloaded() {
        assert!(supported("macos", "aarch64").is_ok());
        assert!(supported("linux", "aarch64").is_err());
        assert!(supported("linux", "x86_64").is_ok());
        assert!(supported("windows", "aarch64").is_ok());
    }
}
