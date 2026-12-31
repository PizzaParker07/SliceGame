//! Rust sunucusunun eklentileri: Carbon'un ve Oxide'ın klasörü, `.cs` dosyaları, ayarları ve
//! konsola yazılan hatalar.
//!
//! İki çatı aynı eklentileri çalıştırır; klasörlerinin adı, açılışı ve komutları ayrıdır. Aynı
//! anda biri kurulu olur. Oxide'ın oyuna yerleşmesi `oxide.rs`'te. Carbon ortak oyun dosyalarına dokunmaz; her şeyi sunucunun `carbon/` klasöründedir ve yalnızca
//! o sunucu açılırken araya girer. Eklentiyi çalışan sunucuda kendisi yükler ve bırakır, yeniden
//! başlatmak gerekmez. Gerekçesi ve denenenler docs/rust.md'de. Buradaki işler beklemelidir.

use std::{
    collections::HashMap,
    ffi::OsString,
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use slice_proto::FrameworkKind;

use crate::{
    Result, files,
    oxide::{self, Oxide},
    steam,
};

const CARBON: FrameworkKind = FrameworkKind::Carbon;
const OXIDE: FrameworkKind = FrameworkKind::Oxide;
const OFF: &str = ".kapali";
/// Bilinen en büyük eklentiler bir megabaytın altındadır.
const MOST: u64 = 2 * 1024 * 1024;
const MOST_SETTINGS: u64 = 4 * 1024 * 1024;

/// Carbon'un kendisi; silinince geriye eklentiler ve ayarlar kalır. Yedeğe girmezler, bkz.
/// `backup::REMADE`.
const PROGRAM: [&str; 5] = ["managed", "native", "libdoorstop.so", "temp", "logs"];
/// Programın içinde: onunla gelir, onunla gider.
const VERSION: &str = "managed/slice-surum.json";
const ENTRY: &str = "managed/Carbon.Preloader.dll";
/// Yalnızca Windows: oyunun yanında, ortak klasörde durmak zorunda.
const HOOK: [&str; 2] = ["winhttp.dll", "doorstop_config.ini"];
/// Kendiliğinden hiçbir sunucuda açılmaz; açan sunucu komut satırında söyler.
const HOOK_SETTINGS: &str = "[General]\r\nenabled = false\r\nignore_disable_switch=false\r\n\
                             target_assembly = yok.dll\r\n";

/// Paketin açılmışı 55 MB dolayındadır.
const MOST_UNPACKED: u64 = 400 * 1024 * 1024;
const MOST_FILES: usize = 5000;

/// Kurulu sürüm ve hangi dosyadan geldiği.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Version {
    pub version: String,
    pub sha256: String,
}

/// Eklentinin kaynağından, çalıştırmadan okunanlar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    /// Sınıfın adı. Dosyanın adı da bu olmalı, yoksa Carbon yüklemez.
    pub class: String,
    pub name: String,
    pub author: String,
    pub version: String,
    pub about: Option<String>,
    /// Carbon'un kendi sınıflarıyla yazılmış; Oxide derleyemez.
    pub only_carbon: bool,
}

/// Kullanıcının bilgisayarındaki, henüz eklenmemiş dosya.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub source: Source,
    /// Gösterilenle eklenenin aynı olduğunu bununla anlarız.
    pub sha256: String,
    text: Vec<u8>,
}

/// Okunan dosyada ya da pakette bulunanlar.
pub struct Found {
    pub new: Candidate,
    /// Paketteki yeri.
    pub inside: Option<String>,
    /// Paketteki sonraki eklentiler.
    pub more: Vec<String>,
    /// Eklenmeyecek öteki dosyalar.
    pub extras: usize,
}

const NO_PLUGIN: &str =
    "Bu dosyada Rust eklentisi bulunamadı: `[Info(\"ad\", \"yazar\", \"sürüm\")]` satırı yok.";

impl Candidate {
    /// `.cs` dosyası ya da içinde `.cs` bulunan paket. `inside`: paketteki hangisi.
    pub fn read(path: &Path, inside: Option<&str>) -> Result<Found> {
        let is = |end: &str| {
            path.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case(end))
        };
        if is("zip") {
            return from_package(path, inside);
        }
        if !is("cs") {
            return Err(
                "Rust eklentisi `.cs` dosyasıdır ya da içinde `.cs` olan bir `.zip`.".into(),
            );
        }
        let new = Self::parse(small_file(path, MOST)?)?;
        Ok(Found {
            new,
            inside: None,
            more: Vec::new(),
            extras: 0,
        })
    }

    fn parse(text: Vec<u8>) -> Result<Self> {
        let words = std::str::from_utf8(&text)
            .map_err(|_| "Dosya okunamadı: UTF-8 metni değil.".to_owned())?;
        let source = Source::parse(words).ok_or(NO_PLUGIN)?;
        let sha256 = files::hex(&Sha256::digest(&text));
        Ok(Self {
            source,
            sha256,
            text,
        })
    }
}

/// Mağazalardan inen paket: bir ya da birkaç eklenti, yanında ayar, resim ve belge. Diske
/// açılmaz, yalnızca istenen eklenti okunur.
fn from_package(path: &Path, inside: Option<&str>) -> Result<Found> {
    let broken = |e: &dyn std::fmt::Display| format!("Paket açılamadı: {e}");
    let file = File::open(path).map_err(|e| broken(&e))?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| broken(&e))?;
    if zip.len() > MOST_FILES {
        return Err("Paketin içinde fazla dosya var.".into());
    }
    let (mut plugins, mut extras) = (Vec::new(), 0);
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| broken(&e))?;
        let name = entry.name().replace('\\', "/");
        let low = name.to_lowercase();
        // Mac'in pakete eklediği gölgeler.
        if !entry.is_file() || low.starts_with("__macosx/") || low.contains("/._") {
            continue;
        }
        if !low.ends_with(".cs") {
            let papers = [".txt", ".md", ".pdf", ".html", ".url", ".ds_store"];
            extras += usize::from(!papers.iter().any(|end| low.ends_with(end)));
            continue;
        }
        let mut text = Vec::new();
        let read = entry.by_ref().take(MOST + 1).read_to_end(&mut text);
        read.map_err(|e| broken(&e))?;
        if text.len() as u64 > MOST {
            return Err(format!("\"{}\" fazla büyük.", clean(&name)));
        }
        // Eklenti olmayan `.cs` (örnek, yardımcı kod) sayılmaz.
        if let Ok(found) = Candidate::parse(text) {
            plugins.push((name, found));
        }
        if plugins.len() > 50 {
            return Err("Paketin içinde fazla eklenti var.".into());
        }
    }
    plugins.sort_by(|a, b| a.0.cmp(&b.0));
    let at = match inside {
        Some(name) => plugins.iter().position(|(n, _)| n == name),
        None => (!plugins.is_empty()).then_some(0),
    };
    let at = at.ok_or("Bu pakette Rust eklentisi (`.cs`) bulunamadı.")?;
    let more = plugins.split_off(at + 1);
    let (name, new) = plugins.pop().ok_or(NO_PLUGIN)?;
    Ok(Found {
        new,
        inside: Some(name),
        more: more.into_iter().map(|(name, _)| name).collect(),
        extras,
    })
}

/// Carbon'la gelen, ekranda gösterdiğimiz modüller.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Module {
    Gather,
    Stack,
}

impl Module {
    pub fn name(self) -> &'static str {
        match self {
            Self::Gather => "GatherManager",
            Self::Stack => "StackManager",
        }
    }
}

/// Düz ve küçük dosya. Bağ, klasör ya da aygıt okunmaz; boy okurken de sınırlıdır.
fn small_file(path: &Path, most: u64) -> Result<Vec<u8>> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let fail = |e: std::io::Error| format!("\"{name}\" okunamadı: {e}");
    let data = fs::symlink_metadata(path).map_err(fail)?;
    if !data.is_file() {
        return Err(format!("\"{name}\" düz bir dosya değil."));
    }
    let mut bytes = Vec::new();
    let file = File::open(path).map_err(fail)?;
    file.take(most + 1).read_to_end(&mut bytes).map_err(fail)?;
    if bytes.len() as u64 > most {
        return Err(format!("\"{name}\" fazla büyük."));
    }
    Ok(bytes)
}

#[derive(Debug, PartialEq)]
enum Word<'a> {
    Name(&'a str),
    Text(String),
    Mark(char),
}

/// C#'ın bize yeten kadarı: yorumlar ve metinler ayrılır ki içlerindeki yazılar kod sanılmasın.
fn words(mut rest: &str) -> Vec<Word<'_>> {
    let mut out = Vec::new();
    while let Some(first) = rest.chars().next() {
        if let Some(after) = rest.strip_prefix("//") {
            rest = after.split_once('\n').map_or("", |(_, after)| after);
        } else if let Some(after) = rest.strip_prefix("/*") {
            rest = after.split_once("*/").map_or("", |(_, after)| after);
        } else if let Some(after) = rest.strip_prefix("@\"") {
            let mut text = String::new();
            rest = after;
            loop {
                let Some((part, after)) = rest.split_once('"') else {
                    return out;
                };
                text.push_str(part);
                rest = after;
                // İki tırnak, metnin içindeki tırnaktır.
                let Some(after) = rest.strip_prefix('"') else {
                    break;
                };
                text.push('"');
                rest = after;
            }
            out.push(Word::Text(text));
        } else if first == '"' || first == '\'' {
            let mut text = String::new();
            let mut letters = rest[1..].char_indices();
            let end = loop {
                match letters.next() {
                    Some((_, '\\')) => match letters.next() {
                        Some((_, letter)) => text.push(letter),
                        None => return out,
                    },
                    // Kapanmamış metin satırın sonunda biter.
                    Some((at, letter)) if letter == first || letter == '\n' => {
                        break 1 + at + letter.len_utf8();
                    }
                    Some((_, letter)) => text.push(letter),
                    None => return out,
                }
            };
            rest = &rest[end..];
            if first == '"' {
                out.push(Word::Text(text));
            }
        } else if first.is_alphanumeric() || first == '_' {
            let end = rest.find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.'));
            let (name, after) = rest.split_at(end.unwrap_or(rest.len()));
            out.push(Word::Name(name));
            rest = after;
        } else {
            if !first.is_whitespace() && first != '\u{feff}' {
                out.push(Word::Mark(first));
            }
            rest = &rest[first.len_utf8()..];
        }
    }
    out
}

impl Source {
    pub fn parse(text: &str) -> Option<Self> {
        let words = words(text);
        let is =
            |at: usize, name: &str| matches!(&words.get(at), Some(Word::Name(n)) if *n == name);
        let mark = |at: usize, c| words.get(at) == Some(&Word::Mark(c));
        // `[Info(` ya da `[Başka, Info(`.
        let start = |name: &str| {
            (1..words.len()).find(|at| {
                is(*at, name) && mark(at + 1, '(') && (mark(at - 1, '[') || mark(at - 1, ','))
            })
        };
        let given = |at: usize| -> Vec<String> {
            let inside = words[at + 2..]
                .iter()
                .take_while(|w| **w != Word::Mark(')'));
            let texts = inside.filter_map(|word| match word {
                Word::Text(text) => Some(clean(text)),
                Word::Name(name) if name.starts_with(|c: char| c.is_ascii_digit()) => {
                    Some(clean(name))
                }
                _ => None,
            });
            texts.collect()
        };
        let info = start("Info")?;
        let class_at = (info..words.len()).find(|at| is(*at, "class"))?;
        let Word::Name(class) = words.get(class_at + 1)? else {
            return None;
        };
        // Dosya adı olacak: yalnızca düz harf, rakam ve alt çizgi.
        let plain = |c: char| c.is_ascii_alphanumeric() || c == '_';
        let device = ["con", "prn", "aux", "nul"].contains(&class.to_ascii_lowercase().as_str())
            || class.len() == 4 && {
                let low = class.to_ascii_lowercase();
                (low.starts_with("com") || low.starts_with("lpt"))
                    && low.ends_with(|c: char| c.is_ascii_digit())
            };
        if class.len() > 100 || !class.chars().all(plain) || device {
            return None;
        }
        let [name, author, version] = given(info).try_into().ok()?;
        let only_carbon = words.windows(2).any(|pair| {
            matches!(pair, [Word::Name("namespace"), Word::Name(name)]
                if *name == "Carbon" || name.starts_with("Carbon."))
        }) || (class_at..words.len())
            .take_while(|at| !mark(*at, '{'))
            .any(|at| is(at, "CarbonPlugin"));
        let about = start("Description").and_then(|at| given(at).into_iter().next());
        Some(Self {
            class: (*class).to_owned(),
            name,
            author,
            version,
            about: about.filter(|text| !text.is_empty()),
            only_carbon,
        })
    }
}

/// Ekranda gösterilecek metin: denetim işaretleri çıkar, boyu sınırlanır.
fn clean(text: &str) -> String {
    let shown = text.chars().filter(|c| !c.is_control());
    shown.take(300).collect::<String>().trim().to_owned()
}

/// Klasörde duran eklenti.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed {
    /// Açıkken adı: "Ad.cs".
    pub file: String,
    pub on: bool,
    /// Dosya okunamadıysa ya da içinde eklenti yoksa `None`.
    pub source: Option<Source>,
    pub settings: bool,
}

/// Bir sunucuda bir çatının klasörü.
pub struct Mods {
    pub kind: FrameworkKind,
    server: PathBuf,
    root: PathBuf,
}

/// Bu adla başlayan veriler çatının kendisinindir (izinler, oyuncu adları); ötekine taşınmaz.
const OWN_DATA: [&str; 2] = ["oxide.", "carbon"];

impl Mods {
    pub fn new(server: &Path, kind: FrameworkKind) -> Self {
        Self {
            kind,
            server: server.to_owned(),
            root: server.join(match kind {
                CARBON => "carbon",
                OXIDE => "oxide",
            }),
        }
    }

    /// Kurulu olanınki. Hiçbiri kurulu değilse eklentilerin durduğu; o da yoksa Carbon'unki.
    pub fn of(server: &Path) -> Self {
        let both = [Self::new(server, CARBON), Self::new(server, OXIDE)];
        let [carbon, oxide] = both;
        if oxide.is_installed() && !carbon.is_installed() {
            return oxide;
        }
        if !carbon.is_installed() && carbon.files().is_empty() && !oxide.files().is_empty() {
            return oxide;
        }
        carbon
    }

    pub fn other(&self) -> Self {
        Self::new(
            &self.server,
            match self.kind {
                CARBON => OXIDE,
                OXIDE => CARBON,
            },
        )
    }

    pub fn name(&self) -> &'static str {
        match self.kind {
            CARBON => "Carbon",
            OXIDE => "Oxide",
        }
    }

    pub fn is_installed(&self) -> bool {
        match self.kind {
            CARBON => self.root.join(ENTRY).is_file(),
            OXIDE => Oxide::new(&self.server).is_installed(),
        }
    }

    pub fn version(&self) -> Option<Version> {
        if !self.is_installed() {
            return None;
        }
        if self.kind == OXIDE {
            return Oxide::new(&self.server).version();
        }
        let text = fs::read(self.root.join(VERSION)).ok()?;
        serde_json::from_slice(&text).ok()
    }

    /// Kurulu sürüm güncellenen oyuna uymuyor.
    pub fn waits(&self, game: &Path) -> bool {
        self.kind == OXIDE && Oxide::new(&self.server).waits(game)
    }

    fn folder(&self, what: &str) -> PathBuf {
        self.root.join(match (what, self.kind) {
            ("ayar", CARBON) => "configs",
            ("ayar", OXIDE) => "config",
            _ => what,
        })
    }

    /// Doğrulanmış paketi kurar. Öteki çatı kuruluysa ya da eklentiler onda kaldıysa yerine geçer:
    /// önce dosyalar kopyalanır, sonra bu kurulur, en son ötekinin programı ve eklentileri gider.
    /// Sunucu kapalıyken çağrılır; yedeği çağıran alır.
    pub fn install(&self, package: &Path, version: &Version, game: &Path) -> Result<()> {
        if fs::symlink_metadata(&self.root).is_ok_and(|data| !data.is_dir()) {
            return Err(format!(
                "Sunucunun `{}` klasörü bir bağ, dokunulmadı.",
                self.root.file_name().unwrap_or_default().to_string_lossy()
            ));
        }
        if self.kind == OXIDE && !Oxide::fits(package, game)? {
            return Err(oxide::MISFIT.into());
        }
        let other = self.other();
        // Kendisi kuruluysa ötekinde kalan eskidir.
        let carried = match self.is_installed() && !self.files().is_empty() {
            true => Vec::new(),
            false => self.carry()?,
        };
        match self.kind {
            CARBON => self.install_carbon(package, version, game)?,
            OXIDE => {
                fs::create_dir_all(&self.root).map_err(|e| format!("Klasör açılamadı: {e}"))?;
                Oxide::new(&self.server).install(package, version, game)?;
            }
        }
        other.remove_program()?;
        other.let_go(&carried)
    }

    /// Eklentileri, ayarlarını, verilerini ve dillerini öteki çatıdan kopyalar. Oradaki yenidir:
    /// eklentiler hep kullanılan çatının klasöründe durur. Kopyalanan eklenti dosyaları döner.
    fn carry(&self) -> Result<Vec<String>> {
        let other = self.other();
        let theirs = other.files();
        if theirs.is_empty() {
            return Ok(theirs);
        }
        let fail = |e: std::io::Error| format!("Eklentiler taşınamadı: {e}");
        for old in self.files() {
            fs::remove_file(self.plugins().join(old)).map_err(fail)?;
        }
        fs::create_dir_all(self.plugins()).map_err(fail)?;
        for name in &theirs {
            fs::copy(other.plugins().join(name), self.plugins().join(name)).map_err(fail)?;
        }
        for what in ["ayar", "data", "lang"] {
            copy_plain(&other.folder(what), &self.folder(what), 0).map_err(fail)?;
        }
        Ok(theirs)
    }

    fn let_go(&self, files: &[String]) -> Result<()> {
        for name in files {
            fs::remove_file(self.plugins().join(name))
                .map_err(|e| format!("Eski \"{name}\" silinemedi: {e}"))?;
        }
        Ok(())
    }

    /// Yedekten dönen eklentiler, o yedeğin alındığı çatının klasöründedir; kurulu olan başkaysa
    /// onunkine geçer.
    pub fn gather(&self) -> Result<()> {
        if self.is_installed() && self.files().is_empty() {
            let carried = self.carry()?;
            self.other().let_go(&carried)?;
        }
        Ok(())
    }

    /// Paketi açar ve programı yerine koyar; eklentilere ve ayarlara dokunmaz. `game`: ortak oyun
    /// klasörü.
    fn install_carbon(&self, archive: &Path, version: &Version, game: &Path) -> Result<()> {
        let fail = |e: std::io::Error| format!("Carbon kurulamadı: {e}");
        fs::create_dir_all(&self.root).map_err(fail)?;
        let staged = files::Temporary(self.root.join("kurulum.yeni"));
        let _ = fs::remove_dir_all(&staged.0);
        fs::create_dir(&staged.0).map_err(fail)?;
        unpack(archive, &staged.0)?;
        let windows = steam::is_windows_game(game);
        let hook = if windows { HOOK[0] } else { "libdoorstop.so" };
        for needed in [ENTRY, hook] {
            if !staged.0.join(needed).is_file() {
                return Err("Carbon paketi beklenen biçimde değil, kurulmadı.".into());
            }
        }
        let text = serde_json::to_vec_pretty(version).map_err(|e| e.to_string())?;
        files::write_atomic(&staged.0.join(VERSION), &text)?;
        if windows {
            place_hook(&staged.0.join(HOOK[0]), game)?;
        }
        self.quiet(true)?;
        // Yarıda kesilirse giriş dosyası yoktur: sunucu sade açılır, kurulum yinelenir.
        self.remove_program()?;
        for part in ["native", "libdoorstop.so", "managed"] {
            let from = staged.0.join(part);
            if from.exists() {
                fs::rename(from, self.root.join(part)).map_err(fail)?;
            }
        }
        Ok(())
    }

    /// Eklentiler, ayarları ve verileri durur. Windows'taki ortak dosya da durur: kapalıdır, başka
    /// sunucu kullanıyor olabilir.
    pub fn remove_program(&self) -> Result<()> {
        if self.kind == OXIDE {
            Oxide::new(&self.server).remove()?;
            for part in oxide::COMPILER {
                let _ = fs::remove_file(self.server.join(part));
            }
            return Ok(());
        }
        // Önce giriş dosyası: yarıda kesilirse sunucu sade açılır.
        for part in [ENTRY].iter().chain(&PROGRAM) {
            let path = self.root.join(part);
            let removed = match fs::symlink_metadata(&path) {
                Ok(data) if data.is_dir() => fs::remove_dir_all(&path),
                Ok(_) => fs::remove_file(&path),
                Err(_) => continue,
            };
            removed.map_err(|e| format!("Carbon kaldırılamadı: {}: {e}", path.display()))?;
        }
        Ok(())
    }

    /// Carbon'un ayarları: kendini güncellemez (inen dosyanın özetini biz doğrularız), istatistik
    /// göndermez. İlk kurulumda (`fresh`) dışarıdan resim çeken yönetici paneli de kapatılır; onu
    /// kullanıcı açabilir. Her açılıştan önce de çağrılır.
    pub fn quiet(&self, fresh: bool) -> Result<()> {
        if self.kind == OXIDE {
            // Satırlara renk kodu karıştırır, Windows'ta da pencere açabilir.
            return self.set(
                "oxide.config.json",
                &[(&["OxideConsole", "Enabled"], false)],
            );
        }
        self.set(
            "config.json",
            &[
                (&["SelfUpdating", "Enabled"], false),
                (&["SelfUpdating", "HookUpdates"], false),
                (&["Analytics", "Enabled"], false),
            ],
        )?;
        if fresh && !self.root.join("modules").exists() {
            // `Config` hiç yoksa panel açılışta hata veriyor; değer Carbon'un kendi varsayılanı.
            self.set(
                "modules/Admin/config.json",
                &[(&["Enabled"], false), (&["Config", "HideConsole"], false)],
            )?;
            self.set(
                "modules/ImageDatabase/config.json",
                &[
                    (&["Enabled"], true),
                    (&["Config", "LoadDefaultImagesOnStartup"], false),
                ],
            )?;
        }
        Ok(())
    }

    /// JSON dosyasındaki anahtarları değiştirir, gerisini bırakır. Okunamayan dosya yenilenir.
    fn set(&self, file: &str, values: &[(&[&str], bool)]) -> Result<()> {
        let path = self.root.join(file);
        let old = small_file(&path, MOST_SETTINGS).ok();
        let old = old.and_then(|bytes| {
            let text = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
            serde_json::from_slice::<serde_json::Value>(text).ok()
        });
        let mut json = old.clone().filter(|v| v.is_object());
        let json = json.get_or_insert_with(|| serde_json::json!({}));
        for (keys, value) in values {
            let mut at = &mut *json;
            for key in *keys {
                if !at.is_object() {
                    *at = serde_json::json!({});
                }
                at = &mut at[*key];
            }
            *at = (*value).into();
        }
        if old.as_ref() == Some(&*json) {
            return Ok(());
        }
        let folder = path.parent().unwrap_or(&self.root);
        fs::create_dir_all(folder).map_err(|e| format!("Klasör açılamadı: {e}"))?;
        let text = serde_json::to_vec_pretty(json).map_err(|e| e.to_string())?;
        files::write_atomic(&path, &text)
    }

    /// Dosyadaki çarpan. Modül kapalıysa 1'dir.
    pub fn module(&self, module: Module) -> Result<f32> {
        let json = self.module_file(module)?;
        let value = match module {
            Module::Gather => &json["Config"]["Gather"]["*"],
            Module::Stack => &json["Config"]["GlobalMultiplier"],
        };
        let on = json["Enabled"] == true;
        Ok(value.as_f64().filter(|_| on).unwrap_or(1.0) as f32)
    }

    /// Çarpan değişince dosyanın alacağı hâl. `None`: zaten öyle.
    pub fn module_with(&self, module: Module, value: f32) -> Result<Option<Value>> {
        if !(1.0..=100.0).contains(&value) {
            return Err("Çarpan 1 ile 100 arasında olmalı.".into());
        }
        let old = self.module_file(module)?;
        let mut new = old.clone();
        // Dosyada 1.1 yazsın, 1.10000002384 değil.
        let number: f64 = value.to_string().parse().map_err(|_| "Çarpan okunamadı.")?;
        let config = object(&mut object(&mut new)["Config"]);
        let own = match module {
            Module::Gather => {
                let mut own = false;
                for kind in ["Gather", "Pickup", "Quarry", "Excavator"] {
                    let kind = object(&mut config[kind]);
                    own |= kind.as_object().is_some_and(|items| {
                        items.iter().any(|(name, v)| name != "*" && !is_one(v))
                    });
                    kind["*"] = number.into();
                }
                own
            }
            Module::Stack => {
                config["GlobalMultiplier"] = number.into();
                // Carbon bunları yalnızca dosyayı kendisi kurarken yazar.
                if !config["Blacklist"].is_array() {
                    config["Blacklist"] =
                        serde_json::json!(["water", "water.salt", "water.radioactive"]);
                }
                let filled = |v: &Value| v.as_object().is_some_and(|items| !items.is_empty());
                let categories = config["Categories"].as_object();
                filled(&config["Items"]) || categories.is_some_and(|c| !c.values().all(is_one))
            }
        };
        // Kullanıcının eşya başına yazdıkları varsa modül 1'de de çalışmayı sürdürür.
        new["Enabled"] = (value != 1.0 || (own && old["Enabled"] == true)).into();
        Ok((new != old).then_some(new))
    }

    fn module_path(&self, module: Module) -> PathBuf {
        self.root
            .join("modules")
            .join(module.name())
            .join("config.json")
    }

    /// Dosya yoksa boş nesne: Carbon eksikleri kendi varsayılanıyla doldurur.
    fn module_file(&self, module: Module) -> Result<Value> {
        let path = self.module_path(module);
        if !path.exists() {
            return Ok(serde_json::json!({}));
        }
        let bytes = small_file(&path, MOST_SETTINGS)?;
        let text = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
        let json = serde_json::from_slice(text).ok().filter(Value::is_object);
        json.ok_or_else(|| {
            format!(
                "carbon/modules/{}/config.json bozuk, değiştirilmedi.",
                module.name()
            )
        })
    }

    pub fn save_module(&self, module: Module, json: &Value) -> Result<()> {
        let path = self.module_path(module);
        let folder = path.parent().unwrap_or(&self.root);
        fs::create_dir_all(folder).map_err(|e| format!("Klasör açılamadı: {e}"))?;
        let text = serde_json::to_vec_pretty(json).map_err(|e| e.to_string())?;
        files::write_atomic(&path, &text)
    }

    /// Oyunun açılışına eklenecekler. Çatı kurulu değilse boştur, oyun sade açılır.
    pub fn launch(&self, game: &Path) -> Result<Launch> {
        let mut launch = Launch::default();
        if !self.is_installed() {
            return Ok(launch);
        }
        if self.kind == OXIDE {
            launch.game = Some(Oxide::new(&self.server).ready(game)?);
            return Ok(launch);
        }
        let entry = self.root.join(ENTRY);
        launch.args = [
            "-carbon.rootdir".into(),
            self.root.clone().into(),
            "-carbon.rustrootdir".into(),
            game.into(),
        ]
        .into();
        if steam::is_windows_game(game) {
            // Araya giren DLL ortak klasördedir ve orada kapalıdır; yalnızca bu sunucu açar.
            launch.args.extend([
                "--doorstop-enabled".into(),
                "true".into(),
                "--doorstop-target-assembly".into(),
                entry.into(),
            ]);
        } else {
            launch.env = vec![
                ("DOORSTOP_ENABLED", "1".into()),
                ("DOORSTOP_TARGET_ASSEMBLY", entry.into()),
                ("LD_PRELOAD", self.root.join("libdoorstop.so").into()),
            ];
        }
        Ok(launch)
    }

    fn plugins(&self) -> PathBuf {
        self.root.join("plugins")
    }

    fn path(&self, file: &str, on: bool) -> PathBuf {
        self.plugins().join(if on {
            file.to_owned()
        } else {
            format!("{file}{OFF}")
        })
    }

    fn settings_path(&self, file: &str) -> PathBuf {
        let stem = file.strip_suffix(".cs").unwrap_or(file);
        self.folder("ayar").join(format!("{stem}.json"))
    }

    /// Klasördeki eklenti dosyaları, kapalı olanlar da. Bağlar ve alt klasörler sayılmaz.
    fn files(&self) -> Vec<String> {
        let folder = self.plugins();
        if !fs::symlink_metadata(&folder).is_ok_and(|data| data.is_dir()) {
            return Vec::new();
        }
        let entries = fs::read_dir(folder).into_iter().flatten().flatten();
        let plain = entries.filter(|e| e.file_type().is_ok_and(|kind| kind.is_file()));
        let names = plain.filter_map(|e| e.file_name().into_string().ok());
        let right = |name: &String| {
            let file = name.strip_suffix(OFF).unwrap_or(name);
            file.len() > 3 && file.ends_with(".cs")
        };
        names.filter(right).collect()
    }

    /// Ada göre sıralı.
    pub fn list(&self) -> Vec<Installed> {
        let split = |name: String| match name.strip_suffix(OFF) {
            Some(file) => (file.to_owned(), false),
            None => (name, true),
        };
        let mut found: Vec<_> = self.files().into_iter().map(split).collect();
        // Aynı adın hem açığı hem kapalısı varsa Carbon'un gördüğü açık olandır.
        found.sort_by(|a, b| (&a.0, !a.1).cmp(&(&b.0, !b.1)));
        found.dedup_by(|later, first| later.0 == first.0);
        let read = |(file, on): (String, bool)| {
            let text = small_file(&self.path(&file, on), MOST).ok();
            let text = text.and_then(|bytes| String::from_utf8(bytes).ok());
            Installed {
                source: text.and_then(|text| Source::parse(&text)),
                settings: self.settings_path(&file).is_file(),
                file,
                on,
            }
        };
        found.into_iter().map(read).collect()
    }

    /// Dosya adı dışarıdan gelir: yalnızca listedeki kabul edilir.
    pub fn find(&self, file: &str) -> Result<Installed> {
        let mut list = self.list().into_iter();
        list.find(|plugin| plugin.file == file)
            .ok_or_else(|| "Böyle bir eklenti yok.".into())
    }

    /// Aynı adlı eklentinin yerine geçer; açık ya da kapalı kalması eskisi gibidir. Eklenen dosyanın
    /// adını döndürür. `sha256`: kullanıcıya gösterilen dosyanınki.
    pub fn add(&self, candidate: &Candidate, sha256: &str) -> Result<String> {
        if candidate.sha256 != sha256 {
            return Err("Dosya, size gösterildikten sonra değişmiş. Yeniden seçin.".into());
        }
        if !self.is_installed() {
            return Err("Önce Carbon ya da Oxide kurulmalı.".into());
        }
        let file = format!("{}.cs", candidate.source.class);
        // Windows ve Mac'te "a.cs" ile "A.cs" aynı dosyadır.
        let list = self.list();
        let old = list.iter().find(|p| p.file.eq_ignore_ascii_case(&file));
        if let Some(old) = old.filter(|old| old.file != file) {
            return Err(format!(
                "\"{}\" adlı bir eklenti zaten var; önce onu silin.",
                old.file
            ));
        }
        let on = old.is_none_or(|old| old.on);
        fs::create_dir_all(self.plugins()).map_err(|e| format!("Klasör açılamadı: {e}"))?;
        files::write_atomic(&self.path(&file, on), &candidate.text)?;
        Ok(file)
    }

    /// Carbon dosyanın gelişini ve gidişini kendisi görür; Oxide ad değişikliğini görmez, konsoldan
    /// söylenir.
    pub fn switch(&self, file: &str, on: bool) -> Result<()> {
        let plugin = self.find(file)?;
        if plugin.on == on {
            return Ok(());
        }
        let to = self.path(file, on);
        fs::rename(self.path(file, plugin.on), to)
            .map_err(|e| format!("\"{file}\" değiştirilemedi: {e}"))
    }

    /// Ayarı ve verisi durur.
    pub fn delete(&self, file: &str) -> Result<()> {
        self.find(file)?;
        for on in [true, false] {
            match fs::remove_file(self.path(file, on)) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    return Err(format!("\"{file}\" silinemedi: {e}"));
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Ayarın metni ve kimliği.
    pub fn settings(&self, file: &str) -> Result<(String, String)> {
        self.find(file)?;
        let path = self.settings_path(file);
        if !path.exists() {
            return Err("Bu eklentinin ayar dosyası yok. Eklenti ilk çalıştığında oluşur.".into());
        }
        let bytes = small_file(&path, MOST_SETTINGS)?;
        let stamp = files::hex(&Sha256::digest(&bytes));
        let text = String::from_utf8(bytes).map_err(|_| "Ayar dosyası metin değil.".to_owned())?;
        Ok((text, stamp))
    }

    /// `stamp`: düzenlenen metnin kimliği. Eklenti o arada kendisi yazdıysa üstüne yazılmaz.
    pub fn save_settings(&self, file: &str, text: &str, stamp: &str) -> Result<()> {
        if text.len() as u64 > MOST_SETTINGS {
            return Err("Ayar dosyası fazla büyük.".into());
        }
        let (_, now) = self.settings(file)?;
        if now != stamp {
            return Err("Ayar dosyası bu arada değişti. Yeniden açıp düzenleyin.".into());
        }
        // Bozuk ayarla eklenti yüklenir ama çalışmaz.
        if let Err(e) =
            serde_json::from_str::<serde_json::Value>(text.trim_start_matches('\u{feff}'))
        {
            return Err(format!(
                "Ayar kaydedilmedi: {}. satır, {}. karakterde yazım hatası var.",
                e.line(),
                e.column()
            ));
        }
        files::write_atomic(&self.settings_path(file), text.as_bytes())
    }
}

#[derive(Debug, Default, PartialEq)]
pub struct Launch {
    pub args: Vec<OsString>,
    pub env: Vec<(&'static str, OsString)>,
    /// Ortak klasördeki yerine açılacak oyun.
    pub game: Option<PathBuf>,
}

/// Düz dosyaları alt klasörleriyle kopyalar; aynı adlının yerine geçer. Çatının kendi verileri
/// ve bağlar alınmaz.
fn copy_plain(from: &Path, to: &Path, depth: u32) -> std::io::Result<()> {
    if depth > 12 || !fs::symlink_metadata(from).is_ok_and(|data| data.is_dir()) {
        return Ok(());
    }
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let (name, kind) = (entry.file_name(), entry.file_type()?);
        let low = name.to_string_lossy().to_lowercase();
        if OWN_DATA.iter().any(|own| low.starts_with(own)) {
            continue;
        }
        if kind.is_dir() {
            copy_plain(&entry.path(), &to.join(name), depth + 1)?;
        } else if kind.is_file() {
            fs::create_dir_all(to)?;
            fs::copy(entry.path(), to.join(name))?;
        }
    }
    Ok(())
}

/// Kurulacak dosyaların hedefi. Paketteki öteki her şey (başlatma betiği, boş klasörler) alınmaz.
fn wanted(name: &str) -> Option<PathBuf> {
    let name = name.trim_start_matches("./");
    let kept = name
        .strip_prefix("carbon/")
        .filter(|rest| rest.starts_with("managed/") || rest.starts_with("native/"));
    let hook = ["libdoorstop.so", HOOK[0]].contains(&name).then_some(name);
    let path = kept.or(hook)?;
    // Klasörün dışına çıkan, sürücü ya da akış belirten yol yok.
    let plain = |part: &str| {
        !part.is_empty() && part != "." && part != ".." && !part.contains(['\\', ':', '\0'])
    };
    path.split('/').all(plain).then(|| path.into())
}

/// `.zip` ya da `.tar.gz`; içeriğinden anlaşılır.
fn unpack(archive: &Path, to: &Path) -> Result<()> {
    let broken = |e: &dyn std::fmt::Display| format!("Carbon paketi açılamadı: {e}");
    let mut left = MOST_UNPACKED;
    let mut count = 0;
    let mut put = |name: &str, from: &mut dyn Read| -> Result<()> {
        let Some(path) = wanted(name) else {
            return Ok(());
        };
        count += 1;
        let path = to.join(path);
        let folder = path.parent().unwrap_or(to);
        fs::create_dir_all(folder).map_err(|e| broken(&e))?;
        let mut file = File::create_new(&path).map_err(|e| broken(&e))?;
        let size = std::io::copy(&mut from.take(left + 1), &mut file).map_err(|e| broken(&e))?;
        if size > left || count > MOST_FILES {
            return Err("Carbon paketi beklenenden büyük, kurulmadı.".into());
        }
        left -= size;
        Ok(())
    };
    let open = || File::open(archive).map_err(|e| broken(&e));
    let mut magic = [0; 2];
    open()?.read_exact(&mut magic).map_err(|e| broken(&e))?;
    if magic == *b"PK" {
        let mut zip = zip::ZipArchive::new(open()?).map_err(|e| broken(&e))?;
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i).map_err(|e| broken(&e))?;
            if entry.is_file() {
                let name = entry.name().replace('\\', "/");
                put(&name, &mut entry)?;
            }
        }
        return Ok(());
    }
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(open()?));
    for entry in tar.entries().map_err(|e| broken(&e))? {
        let mut entry = entry.map_err(|e| broken(&e))?;
        // Bağlar ve aygıtlar alınmaz.
        if entry.header().entry_type().is_file() {
            let name = String::from_utf8_lossy(&entry.path_bytes()).into_owned();
            put(&name, &mut entry)?;
        }
    }
    Ok(())
}

/// Ortak klasöre araya giren DLL'i kapalı ayarla koyar. Aynısı duruyorsa dokunmaz: açık bir sunucu
/// tutuyor olabilir.
fn place_hook(from: &Path, game: &Path) -> Result<()> {
    let settings = game.join(HOOK[1]);
    // Önce ayar: DLL ayarsız kalırsa kendi varsayılanı açıktır.
    if fs::read(&settings).ok().as_deref() != Some(HOOK_SETTINGS.as_bytes()) {
        files::write_atomic(&settings, HOOK_SETTINGS.as_bytes())?;
    }
    let to = game.join(HOOK[0]);
    let new = fs::read(from).map_err(|e| format!("Carbon kurulamadı: {e}"))?;
    if fs::read(&to).is_ok_and(|old| old == new) {
        return Ok(());
    }
    files::write_atomic(&to, &new).map_err(|e| {
        format!("Oyun klasöründeki dosya değiştirilemedi. Bütün Rust sunucularını kapatıp yeniden deneyin. {e}")
    })
}

/// Konsol satırlarından eklentilerin son hatası. Yalnızca iki çatının yazdığı biçimler tanınır.
#[derive(Default)]
pub struct Troubles {
    /// Dosya adının uzantısız hâlinden hataya.
    found: HashMap<String, String>,
    /// Hata listesi süren dosya ve sıradaki hatanın metni.
    open: Option<(String, Option<String>)>,
}

/// `text` içinde `before` ile `after` arasında kalan.
fn between<'a>(text: &'a str, before: &str, after: &str) -> Option<&'a str> {
    text.split_once(before)?.1.split_once(after).map(|p| p.0)
}

/// Satır `before` ile başlıyorsa `after`'a kadar olanı. Baştan bakılır: aynı sözü sohbete yazan
/// oyuncunun satırı `[CHAT]` ile başlar.
fn opening<'a>(text: &'a str, before: &str, after: &str) -> Option<&'a str> {
    text.strip_prefix(before)?.split_once(after).map(|p| p.0)
}

/// "[Oxide] 11:51 [Error] söz": baştaki işaret ve saat atılır.
pub fn unmarked(line: &str) -> &str {
    let said = |rest: &'_ str| {
        let (time, rest) = rest.split_once(" [")?;
        let (level, _) = rest.split_once("] ")?;
        let clock = time.chars().all(|c| c.is_ascii_digit() || c == ':');
        (clock && level.chars().all(char::is_alphabetic)).then_some(level.len() + time.len() + 4)
    };
    let text = line.trim();
    let rest = text.strip_prefix("[Oxide] ");
    let found = rest.and_then(|rest| rest.get(said(rest)?..));
    found.unwrap_or(text)
}

impl Troubles {
    pub fn get(&self, file: &str) -> Option<&str> {
        let stem = file.strip_suffix(".cs").unwrap_or(file);
        self.found.get(stem).map(String::as_str)
    }

    /// Silinen ya da kapatılan eklentinin hatası da gider.
    pub fn forget(&mut self, file: &str) {
        self.found.remove(file.strip_suffix(".cs").unwrap_or(file));
    }

    /// Bir şey değiştiyse `true`. `names`: eklentinin görünen adından dosyasına.
    pub fn line(&mut self, line: &str, names: impl Fn(&str) -> Option<String>) -> bool {
        let text = unmarked(line);
        if let Some((file, waiting)) = &mut self.open {
            // "  1. metin [CS0029]", ardından "     (Dosya 121 line 1)". İlk hata yeter.
            let number = text
                .split_once(". ")
                .filter(|(n, _)| n.parse::<u16>().is_ok());
            if let Some((_, message)) = number {
                if waiting.is_none() && !self.found.contains_key(file) {
                    *waiting = Some(clean(message));
                }
                return false;
            }
            if text.starts_with('(') {
                let Some(message) = waiting.take() else {
                    return false;
                };
                let place = text.trim_matches(['(', ')']);
                let said = match place.rsplit_once(" line ") {
                    Some((_, row)) => format!("Derlenemedi, {}. satır: {message}", clean(row)),
                    None => format!("Derlenemedi: {message}"),
                };
                self.found.insert(file.clone(), said);
                return true;
            }
            self.open = None;
        }
        if let Some(file) = opening(text, "Failed compiling '", ".cs'") {
            self.found.remove(file);
            self.open = Some((file.to_owned(), None));
            return true;
        }
        if text.starts_with("Loaded plugin ") {
            let name = opening(text, "Loaded plugin ", " v").and_then(names);
            // Yüklendikten sonra gelen hata daha yenidir ve durur.
            return name.is_some_and(|file| self.found.remove(stem(&file)).is_some());
        }
        let (file, said) = if let Some((file, why)) = oxide_trouble(text) {
            (file.to_owned(), why)
        } else if let Some(file) = opening(text, "Invalid plugin format in '", ".cs'") {
            let said =
                "Yüklenemedi: dosyanın adı ile içindeki eklentinin adı farklı ya da biçimi bozuk.";
            (file.to_owned(), said.to_owned())
        } else if let Some(need) = opening(text, "Couldn't find required plugin '", "'") {
            let Some(file) = between(text, "' for '", "'") else {
                return false;
            };
            (
                file.to_owned(),
                format!("Çalışması için gereken eklenti yok: {}", clean(need)),
            )
        } else if text.starts_with("Failed to call ") {
            let Some(name) = between(text, " on plugin '", "'") else {
                return false;
            };
            let name = name.rsplit_once(" v").map_or(name, |(name, _)| name);
            let end = text.split_once("] (").or_else(|| text.split_once("' ("));
            let why = end.map_or(text, |(_, why)| why);
            let file = names(name).map_or_else(|| name.to_owned(), |file| stem(&file).to_owned());
            (
                file,
                format!(
                    "Çalışırken hata verdi: {}",
                    clean(why.trim_end_matches(')'))
                ),
            )
        } else {
            return false;
        };
        let new = self.found.get(&file) != Some(&said);
        self.found.insert(file, said);
        new
    }
}

/// Oxide'ın derleme ve açılış hataları. Biçimler gerçek sunucudan.
fn oxide_trouble(text: &str) -> Option<(&str, String)> {
    if let Some(rest) = text.strip_prefix("Error while compiling ") {
        let (file, why) = rest.split_once(": ")?;
        let said = if let Some(need) = why.strip_prefix("Missing dependency: ") {
            format!("Çalışması için gereken eklenti yok: {}", clean(need))
        } else if why.starts_with("Plugin filename ") {
            "Yüklenemedi: dosyanın adı ile içindeki eklentinin adı farklı.".to_owned()
        } else {
            match why.rsplit_once(" | Line: ") {
                Some((why, at)) => {
                    let row = at.split(',').next().unwrap_or(at);
                    format!("Derlenemedi, {}. satır: {}", clean(row), clean(why))
                }
                None => format!("Derlenemedi: {}", clean(why)),
            }
        };
        return Some((file, said));
    }
    let rest = text.strip_prefix("Failed to initialize plugin '")?;
    let (name, why) = rest.split_once("' (")?;
    let file = name.rsplit_once(" v").map_or(name, |(name, _)| name);
    let why = clean(why.trim_end_matches(')'));
    Some((file, format!("Açılırken hata verdi: {why}")))
}

/// Nesne değilse boş nesneyle değiştirir.
fn object(value: &mut Value) -> &mut Value {
    if !value.is_object() {
        *value = serde_json::json!({});
    }
    value
}

fn is_one(value: &Value) -> bool {
    value.as_f64() == Some(1.0)
}

fn stem(file: &str) -> &str {
    file.strip_suffix(".cs").unwrap_or(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = r#"
// [Info("Sahte", "Yorum", "9.9.9")]
/* class Sahte { } */
using System;
namespace Oxide.Plugins
{
    [Info("Güzel \"Ev\"", "Ayşe", "1.2.3")]
    [Description(@"C:\ev ""tırnak""")]
    public class GuzelEv : RustPlugin { string s = "class Baska"; char c = '"'; }
}"#;

    fn read(path: &Path) -> Result<Candidate> {
        Candidate::read(path, None).map(|found| found.new)
    }

    struct Place(PathBuf);

    impl Place {
        fn new() -> Self {
            let name = format!("slice-carbon-{}", files::random_hex(8).unwrap());
            let root = std::env::temp_dir().join(name);
            fs::create_dir_all(root.join("carbon/managed")).unwrap();
            fs::create_dir_all(root.join("carbon/configs")).unwrap();
            fs::write(root.join("carbon/managed/Carbon.Preloader.dll"), "").unwrap();
            Self(root)
        }

        fn outside(&self, name: &str, text: impl AsRef<[u8]>) -> PathBuf {
            let path = self.0.join(name);
            fs::write(&path, text).unwrap();
            path
        }
    }

    impl Drop for Place {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_source_says_who_wrote_it() {
        let source = Source::parse(GOOD).unwrap();
        assert_eq!(source.class, "GuzelEv");
        assert_eq!(source.name, "Güzel \"Ev\"");
        assert_eq!(
            (source.author.as_str(), source.version.as_str()),
            ("Ayşe", "1.2.3")
        );
        assert_eq!(source.about.as_deref(), Some("C:\\ev \"tırnak\""));
        // Nitelikler tek köşeli ayraçta da olabilir.
        let joined = r#"[Obsolete, Info("A", "B", "1")] class A : RustPlugin {}"#;
        assert_eq!(Source::parse(joined).unwrap().version, "1");
    }

    #[test]
    fn files_that_are_not_plugins_are_refused() {
        for text in [
            "",
            "class A {}",
            r#"[Info("A", "B")] class A {}"#,
            r#"// [Info("A", "B", "1")]"#,
            r#"[Info("A", "B", "1")] class ../../A {}"#,
            r#"[Info("A", "B", "1")] class Nul {}"#,
            r#"[Info("A", "B", "1")] class COM1 {}"#,
            r#"[Info("A", "B", "1""#,
            "\"\\",
            "@\"",
        ] {
            assert_eq!(Source::parse(text), None, "{text}");
        }
    }

    #[test]
    fn a_plugin_is_added_switched_and_deleted() {
        let place = Place::new();
        let carbon = Mods::new(&place.0, CARBON);
        // İndirilen dosyanın adı ne olursa olsun sınıfın adını alır.
        let one = read(&place.outside("ev (1).cs", GOOD)).unwrap();
        assert!(carbon.add(&one, "başka").is_err());
        assert_eq!(carbon.add(&one, &one.sha256).unwrap(), "GuzelEv.cs");
        let listed = carbon.find("GuzelEv.cs").unwrap();
        assert!(listed.on && !listed.settings);
        assert_eq!(listed.source.as_ref(), Some(&one.source));
        carbon.switch("GuzelEv.cs", false).unwrap();
        assert!(place.0.join("carbon/plugins/GuzelEv.cs.kapali").is_file());
        // Yenisi eklenince kapalı olan kapalı kalır.
        let two = GOOD.replace("1.2.3", "1.3.0");
        let two = read(&place.outside("yeni.cs", two)).unwrap();
        carbon.add(&two, &two.sha256).unwrap();
        let listed = carbon.list();
        assert_eq!((listed.len(), listed[0].on), (1, false));
        assert_eq!(listed[0].source.as_ref().unwrap().version, "1.3.0");
        assert!(
            carbon
                .switch("../managed/Carbon.Preloader.dll", false)
                .is_err()
        );
        carbon.delete("GuzelEv.cs").unwrap();
        assert!(carbon.list().is_empty() && carbon.delete("GuzelEv.cs").is_err());
    }

    #[test]
    fn odd_files_are_not_read() {
        let place = Place::new();
        assert!(read(&place.outside("a.dll", GOOD)).is_err());
        assert!(read(&place.outside("ikili.cs", [0xff, 0xfe, 0])).is_err());
        let huge = vec![b' '; MOST as usize + 1];
        assert!(read(&place.outside("koca.cs", huge)).is_err());
        assert!(read(&place.0.join("yok.cs")).is_err());
        #[cfg(unix)]
        {
            let link = place.0.join("bag.cs");
            std::os::unix::fs::symlink(place.outside("asil.cs", GOOD), &link).unwrap();
            assert!(read(&link).is_err());
        }
    }

    #[test]
    fn settings_are_not_spoiled() {
        let place = Place::new();
        let carbon = Mods::new(&place.0, CARBON);
        let one = read(&place.outside("ev.cs", GOOD)).unwrap();
        carbon.add(&one, &one.sha256).unwrap();
        assert!(carbon.settings("GuzelEv.cs").is_err());
        let path = place.outside("carbon/configs/GuzelEv.json", "{\"a\": 1}");
        let (text, stamp) = carbon.settings("GuzelEv.cs").unwrap();
        assert_eq!(text, "{\"a\": 1}");
        let error = carbon
            .save_settings("GuzelEv.cs", "{\n\"a\" 2}", &stamp)
            .unwrap_err();
        assert!(error.contains("2. satır"), "{error}");
        carbon
            .save_settings("GuzelEv.cs", "{\"a\": 2}", &stamp)
            .unwrap();
        assert_eq!(fs::read_to_string(path).unwrap(), "{\"a\": 2}");
        // İkinci pencere eski metni kaydedemez.
        assert!(
            carbon
                .save_settings("GuzelEv.cs", "{\"a\": 3}", &stamp)
                .is_err()
        );
    }

    #[test]
    fn a_plain_server_starts_plain() {
        let place = Place::new();
        let carbon = Mods::new(&place.0, CARBON);
        assert!(
            carbon
                .launch(Path::new("/oyun"))
                .unwrap()
                .args
                .contains(&"-carbon.rootdir".into())
        );
        fs::remove_file(place.0.join("carbon/managed/Carbon.Preloader.dll")).unwrap();
        assert_eq!(
            carbon.launch(Path::new("/oyun")).unwrap(),
            Launch::default()
        );
    }

    #[test]
    fn multipliers_leave_the_users_own_numbers() {
        let place = Place::new();
        let carbon = Mods::new(&place.0, CARBON);
        let set = |module, value| {
            let json = carbon.module_with(module, value).unwrap();
            json.inspect(|json| carbon.save_module(module, json).unwrap())
        };
        assert_eq!(carbon.module(Module::Stack), Ok(1.0));
        assert!(carbon.module_with(Module::Stack, 0.5).is_err());
        assert!(carbon.module_with(Module::Stack, f32::NAN).is_err());

        let stack = set(Module::Stack, 1.1).unwrap();
        assert_eq!(stack["Config"]["GlobalMultiplier"].to_string(), "1.1");
        assert_eq!(stack["Config"]["Blacklist"][0], "water");
        assert_eq!(carbon.module(Module::Stack), Ok(1.1));
        assert_eq!(set(Module::Stack, 1.1), None);
        assert_eq!(set(Module::Stack, 1.0).unwrap()["Enabled"], false);

        let own = r#"{"Enabled": true, "Config": {"Gather": {"*": 2, "wood": 5}}, "Version": "7"}"#;
        fs::create_dir_all(place.0.join("carbon/modules/GatherManager")).unwrap();
        let file = place.0.join("carbon/modules/GatherManager/config.json");
        fs::write(&file, own).unwrap();
        let gather = set(Module::Gather, 1.0).unwrap();
        assert_eq!(gather["Config"]["Gather"]["wood"], 5);
        assert_eq!(gather["Config"]["Quarry"]["*"], 1.0);
        assert_eq!(
            (&gather["Enabled"], &gather["Version"]),
            (&true.into(), &"7".into())
        );

        fs::write(&file, "{ bozuk").unwrap();
        assert!(carbon.module_with(Module::Gather, 2.0).is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), "{ bozuk");
    }

    fn package(entries: &[(&str, &str)]) -> Vec<u8> {
        let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(
            Vec::new(),
            flate2::Compression::fast(),
        ));
        for (name, text) in entries {
            let mut header = tar::Header::new_old();
            // Kötü adları kütüphane kendisi reddeder; başlığa elle yazılır.
            header.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
            header.set_size(text.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            tar.append(&header, text.as_bytes()).unwrap();
        }
        tar.into_inner().unwrap().finish().unwrap()
    }

    #[test]
    fn carbon_comes_and_goes_without_touching_plugins() {
        let place = Place::new();
        let game = place.0.join("oyun");
        fs::create_dir(&game).unwrap();
        let carbon = Mods::new(&place.0, CARBON);
        let one = read(&place.outside("ev.cs", GOOD)).unwrap();
        carbon.add(&one, &one.sha256).unwrap();
        place.outside(
            "carbon/config.json",
            "{\"Rcon\": true, \"SelfUpdating\": {\"Enabled\": true}}",
        );
        let package = package(&[
            ("carbon.sh", "betik"),
            ("libdoorstop.so", "kanca"),
            ("winhttp.dll", "kanca"),
            ("carbon/managed/Carbon.Preloader.dll", "giriş"),
            ("carbon/managed/lib/a.dll", "a"),
            ("carbon/managed/../../../kacak", "x"),
            ("carbon/plugins/Gizli.cs", GOOD),
        ]);
        let archive = place.outside("paket.tar.gz", package);
        let version = Version {
            version: "2.0.274".into(),
            sha256: "ab".into(),
        };
        carbon.install(&archive, &version, &game).unwrap();
        assert_eq!(carbon.version(), Some(version));
        assert!(place.0.join("carbon/managed/lib/a.dll").is_file());
        assert!(!place.0.join("kacak").exists() && !place.0.join("carbon/carbon.sh").exists());
        // Paketle gelen eklenti kurulmaz, kullanıcınınki durur.
        assert_eq!(carbon.list().len(), 1);
        let text = fs::read(place.0.join("carbon/config.json")).unwrap();
        let settings: serde_json::Value = serde_json::from_slice(&text).unwrap();
        assert_eq!(settings["SelfUpdating"]["Enabled"], false);
        assert_eq!(
            (&settings["Analytics"]["Enabled"], &settings["Rcon"]),
            (&false.into(), &true.into())
        );
        // Sade sunucular ortak oyun klasöründe yalnızca Windows sunucusunda (Mac'te de o çalışır)
        // dosya görür, o da kapalıdır.
        let windows = cfg!(any(windows, target_os = "macos"));
        assert_eq!(game.join(HOOK[0]).exists(), windows);
        carbon.remove_program().unwrap();
        assert!(!carbon.is_installed() && carbon.version().is_none());
        assert_eq!(carbon.list().len(), 1);
        assert!(place.0.join("carbon/config.json").is_file());
    }

    #[test]
    fn a_strange_package_changes_nothing() {
        let place = Place::new();
        let carbon = Mods::new(&place.0, CARBON);
        let version = Version {
            version: "1".into(),
            sha256: "1".into(),
        };
        for package in [
            package(&[("libdoorstop.so", "kanca"), ("winhttp.dll", "kanca")]),
            b"PKbozuk".to_vec(),
            b"x".to_vec(),
        ] {
            let archive = place.outside("paket", package);
            assert!(carbon.install(&archive, &version, &place.0).is_err());
            assert!(carbon.is_installed());
        }
    }

    #[test]
    fn the_shared_hook_is_off_by_default() {
        let place = Place::new();
        let dll = place.outside("yeni.dll", "kanca");
        place_hook(&dll, &place.0).unwrap();
        place_hook(&dll, &place.0).unwrap();
        let settings = fs::read_to_string(place.0.join(HOOK[1])).unwrap();
        assert!(settings.contains("enabled = false"));
        assert!(place.0.join(HOOK[0]).is_file());
    }

    /// Satırlar gerçek Carbon 2.0.274'ün yazdıklarıdır.
    #[test]
    fn carbons_complaints_are_understood() {
        let names = |name: &str| (name == "Slice Deneme").then(|| "SliceDeneme.cs".to_owned());
        let mut troubles = Troubles::default();
        let mut say = |text: &str| -> bool {
            let changed: Vec<bool> = text.lines().map(|l| troubles.line(l, names)).collect();
            changed.contains(&true)
        };
        assert!(say(
            "Failed compiling 'Bozuk.cs':\n  1. Cannot implicitly convert type 'string' to \
                     'int' [CS0029]\n     (Bozuk 121 line 1)\n  2. The name 'Yok' does not exist in \
                     the current context [CS0103]\n     (Bozuk 126 line 1)"
        ));
        assert!(say(
            " Couldn't find required plugin 'YokBoyle' for 'Bagli', retrying.."
        ));
        assert!(!say(
            " Couldn't find required plugin 'YokBoyle' for 'Bagli', retrying.."
        ));
        assert!(say(
            "Invalid plugin format in 'Farkli.cs'. Namespace must be Carbon|Oxide.Plugins"
        ));
        assert!(say(
            "Failed to call internal hook 'Init' on plugin 'Slice Deneme v1.0.0' [2006954389] \
                     (Object reference not set to an instance of an object)"
        ));
        assert!(!say(
            "Loaded plugin Coken v0.1.0 by Ben [66ms]\n[CHAT] oyuncu[7656] : Failed compiling 'Sahte.cs':"
        ));
        assert_eq!(
            troubles.get("Bozuk.cs"),
            Some(
                "Derlenemedi, 1. satır: Cannot implicitly convert type 'string' to 'int' [CS0029]"
            )
        );
        assert!(troubles.get("Bagli.cs").unwrap().ends_with("YokBoyle"));
        assert!(troubles.get("Farkli.cs").is_some());
        assert!(
            troubles
                .get("SliceDeneme.cs")
                .unwrap()
                .contains("Object reference")
        );
        assert!(troubles.line(
            "Loaded plugin Slice Deneme v1.0.0 by SliceGame [1122ms]",
            names
        ));
        assert_eq!(troubles.get("SliceDeneme.cs"), None);
        assert_eq!(troubles.get("Sahte.cs"), None);
        troubles.forget("Bozuk.cs");
        assert_eq!(troubles.get("Bozuk.cs"), None);
    }

    #[test]
    fn plugins_move_between_the_two_but_permissions_do_not() {
        let place = Place::new();
        let (carbon, oxide) = (Mods::new(&place.0, CARBON), Mods::new(&place.0, OXIDE));
        let put = |path: &str, text: &str| {
            let path = place.0.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        put("carbon/plugins/GuzelEv.cs", GOOD);
        put("carbon/plugins/Kapali.cs.kapali", GOOD);
        put("carbon/plugins/devs/Taslak.cs", GOOD);
        put("carbon/configs/GuzelEv.json", "yeni ayar");
        put("carbon/data/GuzelEv/evler.json", "veri");
        put("carbon/data/oxide.users.data", "izin");
        put("carbon/lang/tr/GuzelEv.json", "dil");
        put("oxide/plugins/Eski.cs", GOOD);
        put("oxide/config/GuzelEv.json", "eski ayar");
        assert_eq!(Mods::of(&place.0).kind, CARBON);

        let carried = oxide.carry().unwrap();
        carbon.let_go(&carried).unwrap();
        let read = |path: &str| fs::read_to_string(place.0.join(path)).unwrap_or_default();
        let mut files = oxide.files();
        files.sort();
        assert_eq!(files, ["GuzelEv.cs", "Kapali.cs.kapali"]);
        assert_eq!(read("oxide/config/GuzelEv.json"), "yeni ayar");
        assert_eq!(read("oxide/data/GuzelEv/evler.json"), "veri");
        assert_eq!(read("oxide/lang/tr/GuzelEv.json"), "dil");
        assert_eq!(read("oxide/data/oxide.users.data"), "");
        assert!(
            carbon.files().is_empty() && place.0.join("carbon/plugins/devs/Taslak.cs").is_file()
        );
        // Carbon kurulu ama eklentiler ötekinde (yedekten döndü): açılışta toplanır.
        carbon.gather().unwrap();
        assert_eq!((carbon.files().len(), oxide.files().len()), (2, 0));
    }

    #[test]
    fn a_package_is_read_without_unpacking() {
        let place = Place::new();
        let path = place.0.join("paket.zip");
        let two = GOOD
            .replace("GuzelEv", "Ikinci")
            .replace("RustPlugin", "CarbonPlugin");
        let mut zip = zip::ZipWriter::new(File::create(&path).unwrap());
        for (name, text) in [
            ("Paket/b/Ikinci.cs", two.as_str()),
            ("Paket/a/GuzelEv.cs", GOOD),
            ("Paket/yardimci.cs", "class Baska {}"),
            ("Paket/OKU.txt", "oku"),
            ("Paket/config/GuzelEv.json", "{}"),
            ("__MACOSX/Paket/._GuzelEv.cs", GOOD),
        ] {
            let plain = zip::write::SimpleFileOptions::default();
            zip.start_file(name, plain).unwrap();
            std::io::Write::write_all(&mut zip, text.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
        let first = Candidate::read(&path, None).unwrap();
        assert_eq!(first.new.source.class, "GuzelEv");
        assert!(!first.new.source.only_carbon);
        assert_eq!(
            (first.more.as_slice(), first.extras),
            (&["Paket/b/Ikinci.cs".to_owned()][..], 1)
        );
        let next = Candidate::read(&path, Some("Paket/b/Ikinci.cs")).unwrap();
        assert!(next.new.source.only_carbon && next.more.is_empty());
        assert!(Candidate::read(&path, Some("../baska.cs")).is_err());
        let single = read(&place.outside("ev.cs", GOOD)).unwrap();
        assert_eq!(single.sha256, first.new.sha256);
    }

    /// Satırlar gerçek Oxide 2.0.8158'den.
    #[test]
    fn oxide_errors_are_understood() {
        let mut troubles = Troubles::default();
        let names = |name: &str| (name == "Slice Deneme").then(|| "SliceDeneme.cs".to_owned());
        for (line, file, said) in [
            (
                "Error while compiling SliceBozuk: Cannot implicitly convert type 'string' to 'int' | Line: 10, Pos: 24",
                "SliceBozuk.cs",
                "Derlenemedi, 10. satır: Cannot implicitly convert type 'string' to 'int'",
            ),
            (
                "Error while compiling SliceMuhtac: Missing dependency: OlmayanEklenti",
                "SliceMuhtac.cs",
                "Çalışması için gereken eklenti yok: OlmayanEklenti",
            ),
            (
                "Error while compiling SliceAd: Plugin filename SliceAd.cs must match the main class BaskaAd (should be BaskaAd.cs)",
                "SliceAd.cs",
                "Yüklenemedi: dosyanın adı ile içindeki eklentinin adı farklı.",
            ),
            (
                "Failed to initialize plugin 'SliceInit v1.0.0' (NullReferenceException: Object reference not set to an instance of an object)",
                "SliceInit.cs",
                "Açılırken hata verdi: NullReferenceException: Object reference not set to an instance of an object",
            ),
            (
                "Failed to call hook 'Patla' on plugin 'SlicePatlak v1.0.0' (NullReferenceException: Object reference not set to an instance of an object)",
                "SlicePatlak.cs",
                "Çalışırken hata verdi: NullReferenceException: Object reference not set to an instance of an object",
            ),
        ] {
            assert!(troubles.line(line, names), "{line}");
            assert_eq!(troubles.get(file), Some(said));
        }
        troubles.line(
            "[Oxide] 11:51 [Error] Error while compiling SliceDeneme: x | Line: 1, Pos: 1",
            names,
        );
        assert!(troubles.line(
            "[Oxide] 11:51 [Info] Loaded plugin Slice Deneme v1.0.0 by SliceGame",
            names
        ));
        assert_eq!(troubles.get("SliceDeneme.cs"), None);
        assert_eq!(unmarked("[Oxide] Ali: [Error] x"), "[Oxide] Ali: [Error] x");
        assert!(!troubles.line("[CHAT] Ali: Error while compiling SliceDeneme: x", names));
    }
}
