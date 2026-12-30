//! Rust sunucusunun eklentileri: Carbon'un klasörü, `.cs` dosyaları, ayarları ve konsola yazdığı
//! hatalar.
//!
//! Carbon ortak oyun dosyalarına dokunmaz; her şeyi sunucunun `carbon/` klasöründedir ve yalnızca
//! o sunucu açılırken araya girer. Eklentiyi çalışan sunucuda kendisi yükler ve bırakır, yeniden
//! başlatmak gerekmez. Gerekçesi ve denenenler docs/rust.md'de. Buradaki işler beklemelidir.

use std::{
    collections::HashMap,
    ffi::OsString,
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
};

use sha2::{Digest, Sha256};

use crate::{Result, files};

pub const FOLDER: &str = "carbon";
const OFF: &str = ".kapali";
/// Bilinen en büyük eklentiler bir megabaytın altındadır.
const MOST: u64 = 2 * 1024 * 1024;
const MOST_SETTINGS: u64 = 4 * 1024 * 1024;

/// Kurulumda yazılan ayar: kendini güncellemez, istatistik göndermez.
pub const SETTINGS: &str = r#"{
  "SelfUpdating": { "Enabled": false, "HookUpdates": false },
  "Analytics": { "Enabled": false }
}
"#;

/// Eklentinin kaynağından, çalıştırmadan okunanlar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    /// Sınıfın adı. Dosyanın adı da bu olmalı, yoksa Carbon yüklemez.
    pub class: String,
    pub name: String,
    pub author: String,
    pub version: String,
    pub about: Option<String>,
}

/// Kullanıcının bilgisayarındaki, henüz eklenmemiş dosya.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub source: Source,
    /// Gösterilenle eklenenin aynı olduğunu bununla anlarız.
    pub sha256: String,
    text: Vec<u8>,
}

impl Candidate {
    pub fn read(path: &Path) -> Result<Self> {
        let right = path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("cs"));
        if !right {
            return Err("Rust eklentisi `.cs` uzantılı tek bir dosyadır.".into());
        }
        let text = small_file(path, MOST)?;
        let words = std::str::from_utf8(&text)
            .map_err(|_| "Dosya okunamadı: UTF-8 metni değil.".to_owned())?;
        let source = Source::parse(words).ok_or(
            "Bu dosyada Rust eklentisi bulunamadı: `[Info(\"ad\", \"yazar\", \"sürüm\")]` satırı yok.",
        )?;
        let sha256 = files::hex(&Sha256::digest(&text));
        Ok(Self {
            source,
            sha256,
            text,
        })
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
        let class = (info..words.len()).find(|at| is(*at, "class"))?;
        let Word::Name(class) = words.get(class + 1)? else {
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
        let about = start("Description").and_then(|at| given(at).into_iter().next());
        Some(Self {
            class: (*class).to_owned(),
            name,
            author,
            version,
            about: about.filter(|text| !text.is_empty()),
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

/// Bir sunucunun `carbon/` klasörü.
pub struct Carbon {
    root: PathBuf,
}

impl Carbon {
    pub fn new(server: &Path) -> Self {
        Self {
            root: server.join(FOLDER),
        }
    }

    pub fn is_installed(&self) -> bool {
        self.root.join("managed/Carbon.Preloader.dll").is_file()
    }

    /// Oyunun açılışına eklenecekler. Carbon kurulu değilse boştur, oyun sade açılır.
    pub fn launch(&self, game: &Path) -> Launch {
        let mut launch = Launch::default();
        if !self.is_installed() {
            return launch;
        }
        let entry = self.root.join("managed/Carbon.Preloader.dll");
        launch.args = [
            "-carbon.rootdir".into(),
            self.root.clone().into(),
            "-carbon.rustrootdir".into(),
            game.into(),
        ]
        .into();
        if cfg!(windows) {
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
        launch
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
        self.root.join("configs").join(format!("{stem}.json"))
    }

    /// Ada göre sıralı. Bağlar ve alt klasörler sayılmaz.
    pub fn list(&self) -> Vec<Installed> {
        let folder = self.plugins();
        if !fs::symlink_metadata(&folder).is_ok_and(|data| data.is_dir()) {
            return Vec::new();
        }
        let mut found = Vec::new();
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let (file, on) = match name.strip_suffix(OFF) {
                Some(file) => (file, false),
                None => (name, true),
            };
            let plain = entry.file_type().is_ok_and(|kind| kind.is_file());
            if plain && file.len() > 3 && file.ends_with(".cs") {
                found.push((file.to_owned(), on));
            }
        }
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
            return Err("Önce Carbon kurulmalı.".into());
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

    /// Carbon dosyanın gelişini ve gidişini kendisi görür.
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
}

/// Konsol satırlarından eklentilerin son hatası. Yalnızca Carbon'un yazdığı biçimler tanınır.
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
        let text = line.trim();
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
        let (file, said) = if let Some(file) = opening(text, "Invalid plugin format in '", ".cs'") {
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
            let why = text.split_once("] (").map_or(text, |(_, why)| why);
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
        let carbon = Carbon::new(&place.0);
        // İndirilen dosyanın adı ne olursa olsun sınıfın adını alır.
        let one = Candidate::read(&place.outside("ev (1).cs", GOOD)).unwrap();
        assert!(carbon.add(&one, "başka").is_err());
        assert_eq!(carbon.add(&one, &one.sha256).unwrap(), "GuzelEv.cs");
        let listed = carbon.find("GuzelEv.cs").unwrap();
        assert!(listed.on && !listed.settings);
        assert_eq!(listed.source.as_ref(), Some(&one.source));
        carbon.switch("GuzelEv.cs", false).unwrap();
        assert!(place.0.join("carbon/plugins/GuzelEv.cs.kapali").is_file());
        // Yenisi eklenince kapalı olan kapalı kalır.
        let two = GOOD.replace("1.2.3", "1.3.0");
        let two = Candidate::read(&place.outside("yeni.cs", two)).unwrap();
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
        assert!(Candidate::read(&place.outside("a.dll", GOOD)).is_err());
        assert!(Candidate::read(&place.outside("ikili.cs", [0xff, 0xfe, 0])).is_err());
        let huge = vec![b' '; MOST as usize + 1];
        assert!(Candidate::read(&place.outside("koca.cs", huge)).is_err());
        assert!(Candidate::read(&place.0.join("yok.cs")).is_err());
        #[cfg(unix)]
        {
            let link = place.0.join("bag.cs");
            std::os::unix::fs::symlink(place.outside("asil.cs", GOOD), &link).unwrap();
            assert!(Candidate::read(&link).is_err());
        }
    }

    #[test]
    fn settings_are_not_spoiled() {
        let place = Place::new();
        let carbon = Carbon::new(&place.0);
        let one = Candidate::read(&place.outside("ev.cs", GOOD)).unwrap();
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
        let carbon = Carbon::new(&place.0);
        assert!(
            carbon
                .launch(Path::new("/oyun"))
                .args
                .contains(&"-carbon.rootdir".into())
        );
        fs::remove_file(place.0.join("carbon/managed/Carbon.Preloader.dll")).unwrap();
        assert_eq!(carbon.launch(Path::new("/oyun")), Launch::default());
        serde_json::from_str::<serde_json::Value>(SETTINGS).unwrap();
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
}
