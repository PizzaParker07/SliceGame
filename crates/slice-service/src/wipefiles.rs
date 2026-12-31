//! Sıfırlamada hangi dosyalar silinir: oyunun kendi dosyaları ve kullanıcının eklediği desenler.
//! Önce sayılır, sonra aynı kuralla silinir.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use slice_proto::{WipeGroup, WipeKind};

use crate::{Result, backup, rustmaps::data_folder, rustmapsource};

/// Haritayla birlikte anlamını yitirenler. Günlük dosyaları (`-wal`) da bu adlarla başlar.
const WORLD: [&str; 4] = [
    "proceduralmap.",
    "player.deaths.",
    "sv.files.",
    "relationship.",
];
const PLAYERS: &str = "player.states.";
const BLUEPRINTS: &str = "player.blueprints.";
const CLANS: &str = "clans.";
const PATTERNS: usize = 20;
const LONGEST: usize = 200;
/// Bir seferde silinecek en çok ek dosya: yanlış yazılmış desen her şeyi götürmesin.
const MOST: usize = 5000;
/// Desen ararken bakılan en çok klasör girdisi.
const LOOKED: usize = 200_000;
const SHOWN: usize = 50;

/// Bir sıfırlamada gidenler.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Goes {
    /// 0.4'ün yarıda kalmış kaydında yazmaz; o hep dünyayı silerdi.
    #[serde(default = "yes")]
    pub world: bool,
    pub players: bool,
    pub clans: bool,
    pub blueprints: bool,
    pub extra: Vec<String>,
}

fn yes() -> bool {
    true
}

impl Goes {
    pub fn nothing(&self) -> bool {
        *self == Self::default()
    }

    /// İki planın birleşimi.
    pub fn join(&mut self, other: Self) {
        self.world |= other.world;
        self.players |= other.players;
        self.clans |= other.clans;
        self.blueprints |= other.blueprints;
        for pattern in other.extra {
            if !self.extra.contains(&pattern) {
                self.extra.push(pattern);
            }
        }
    }

    fn kind(&self, name: &str) -> Option<WipeKind> {
        let world = WORLD.iter().any(|start| name.starts_with(start))
            // Hazır haritanınkiler `proceduralmap` ile başlamaz.
            || [".sav", ".map", ".navmesh"].iter().any(|end| name.ends_with(end))
            || [".sav.", "_occlusion_", "_oceanpatrol_"].iter().any(|part| name.contains(part));
        if world {
            return self.world.then_some(WipeKind::World);
        }
        if name.starts_with(PLAYERS) {
            // Eski haritadaki yerlerle dolu durumlar yeni haritada kalmaz.
            return (self.world || self.players).then_some(WipeKind::Players);
        }
        if name.starts_with(BLUEPRINTS) {
            return self.blueprints.then_some(WipeKind::Blueprints);
        }
        (name.starts_with(CLANS) && self.clans).then_some(WipeKind::Clans)
    }
}

pub struct Doomed {
    pub kind: WipeKind,
    pub path: PathBuf,
    pub bytes: u64,
}

/// Silinecekler; hiçbir şeye dokunmaz. `folder`: sunucunun klasörü.
pub fn find(folder: &Path, goes: &Goes) -> Result<Vec<Doomed>> {
    let mut found = Vec::new();
    let data = data_folder(folder);
    for entry in entries(&data)? {
        let name = entry.file_name();
        let kind = goes.kind(&name.to_string_lossy());
        if let Some(kind) = kind
            && entry.file_type().is_ok_and(|kind| kind.is_file())
        {
            found.push(Doomed {
                kind,
                path: entry.path(),
                bytes: entry.metadata().map_or(0, |data| data.len()),
            });
        }
    }
    let mut extra = Vec::new();
    let mut looked = 0;
    for pattern in &goes.extra {
        search(folder, pattern, &mut extra, &mut looked)?;
    }
    let taken: Vec<PathBuf> = found.iter().map(|one: &Doomed| one.path.clone()).collect();
    extra.retain(|one| !taken.contains(&one.path));
    found.extend(extra);
    Ok(found)
}

pub fn erase(folder: &Path, goes: &Goes) -> Result<()> {
    for one in find(folder, goes)? {
        match fs::remove_file(&one.path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => {
                return Err(format!("{} silinemedi: {e}", one.path.display()));
            }
            _ => {}
        }
    }
    Ok(())
}

/// Arayüzde gösterilecek özet.
pub fn groups(folder: &Path, found: &[Doomed]) -> Vec<WipeGroup> {
    let kinds = [
        WipeKind::World,
        WipeKind::Players,
        WipeKind::Clans,
        WipeKind::Blueprints,
        WipeKind::Extra,
    ];
    let group = |kind| {
        let own = || found.iter().filter(move |one| one.kind == kind);
        let name = |one: &Doomed| {
            let path = one.path.strip_prefix(folder).unwrap_or(&one.path);
            path.to_string_lossy().replace('\\', "/")
        };
        let mut files: Vec<String> = own().map(name).collect();
        files.sort_unstable();
        files.truncate(SHOWN);
        (!files.is_empty()).then(|| WipeGroup {
            kind,
            count: own().count() as u32,
            bytes: own().map(|one| one.bytes).sum(),
            files,
        })
    };
    kinds.into_iter().filter_map(group).collect()
}

fn entries(dir: &Path) -> Result<Vec<fs::DirEntry>> {
    match fs::read_dir(dir) {
        Ok(entries) => Ok(entries.flatten().collect()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(format!("{} okunamadı: {e}", dir.display())),
    }
}

/// Geçerliyse düzenlenmişi: boş satırlar ve yinelenenler gider, `\` yerine `/`.
pub fn checked(patterns: &[String]) -> Result<Vec<String>> {
    let mut good: Vec<String> = Vec::new();
    for pattern in patterns {
        let pattern = pattern.trim().replace('\\', "/");
        if pattern.is_empty() || good.contains(&pattern) {
            continue;
        }
        parts(&pattern)?;
        good.push(pattern);
    }
    if good.len() > PATTERNS {
        return Err(format!("En çok {PATTERNS} ek dosya yazılabilir."));
    }
    Ok(good)
}

/// Desenin klasör klasör parçaları; sunucunun klasöründen çıkamayan.
fn parts(pattern: &str) -> Result<Vec<&str>> {
    let bad = |why: &str| Err(format!("\"{pattern}\" kullanılamaz: {why}"));
    if pattern.chars().count() > LONGEST || pattern.chars().any(char::is_control) {
        return bad("çok uzun ya da görünmeyen karakter var.");
    }
    if pattern.starts_with('/') || pattern.contains(':') {
        return bad("sunucunun klasörüne göre yazılmalı, örneğin oxide/data/Kits.json.");
    }
    let parts: Vec<&str> = pattern.split('/').collect();
    // Windows sondaki nokta ve boşluğu yok sayar: ".. " de üst klasördür.
    let odd = |part: &&str| part.trim_end_matches([' ', '.']).is_empty();
    if parts.iter().any(odd) {
        return bad("klasörün dışına çıkamaz, sonu da bir dosya adı olmalı.");
    }
    let wild = |c: char| matches!(c, '*' | '?');
    if pattern.chars().filter(|c| wild(*c)).count() > 4 || pattern.contains("**") {
        return bad("en çok dört * ya da ? olabilir, ** olamaz.");
    }
    let plain = |part: &str| part.chars().filter(|c| !wild(*c) && *c != '.').count();
    let first = parts[0];
    if parts.len() > 1 && first.contains(wild) || parts.len() == 1 && plain(first) < 3 {
        return bad("çok geniş. Klasörün adını açıkça yaz.");
    }
    Ok(parts)
}

/// Yedeğe girmeyen ya da sunucunun kendi kaydı olan dosya silinmez.
fn protected(parts: &[&str]) -> bool {
    let own = parts[0].to_lowercase().starts_with("slice");
    // Hazır haritanın kopyası `harita/` içinde durur.
    own || parts[0].eq_ignore_ascii_case(rustmapsource::FOLDER)
        || backup::skipped(parts)
        || matches!(parts, ["server", _, "cfg", ..])
}

fn search(folder: &Path, pattern: &str, found: &mut Vec<Doomed>, looked: &mut usize) -> Result<()> {
    let parts = parts(pattern)?;
    let mut open = vec![(folder.to_owned(), Vec::<String>::new())];
    for (depth, part) in parts.iter().enumerate() {
        let last = depth + 1 == parts.len();
        let mut next = Vec::new();
        for (dir, names) in open {
            for entry in entries(&dir)? {
                *looked += 1;
                if *looked > LOOKED {
                    return Err(format!("\"{pattern}\" çok fazla dosyaya bakıyor."));
                }
                let name = entry.file_name();
                let Some(name) = name.to_str().filter(|name| matches(part, name)) else {
                    continue;
                };
                // Bağ (Windows'ta kavşak da) ne dosya ne klasör sayılır, izlenmez.
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                let mut names = names.clone();
                names.push(name.to_owned());
                if !last && kind.is_dir() {
                    next.push((entry.path(), names));
                    continue;
                }
                let shown: Vec<&str> = names.iter().map(String::as_str).collect();
                if !last || !kind.is_file() || protected(&shown) {
                    continue;
                }
                if found.iter().any(|one| one.path == entry.path()) {
                    continue;
                }
                if found.len() == MOST {
                    return Err(format!(
                        "Ek dosyalar {MOST} taneden çok. Deseni daralt: \"{pattern}\""
                    ));
                }
                found.push(Doomed {
                    kind: WipeKind::Extra,
                    path: entry.path(),
                    bytes: entry.metadata().map_or(0, |data| data.len()),
                });
            }
        }
        open = next;
    }
    Ok(())
}

/// `*` sıfır ya da daha çok, `?` tek karakter.
fn matches(pattern: &str, name: &str) -> bool {
    let (pattern, name): (Vec<char>, Vec<char>) =
        (pattern.chars().collect(), name.chars().collect());
    let (mut p, mut n) = (0, 0);
    let mut star = None;
    while n < name.len() {
        match pattern.get(p) {
            Some('*') => {
                star = Some((p, n));
                p += 1;
            }
            Some(c) if *c == '?' || *c == name[n] => {
                p += 1;
                n += 1;
            }
            _ => match star {
                Some((at, from)) => {
                    star = Some((at, from + 1));
                    (p, n) = (at + 1, from + 1);
                }
                None => return false,
            },
        }
    }
    pattern[p..].iter().all(|c| *c == '*')
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::{Temporary, random_hex};

    /// 2638 sürümünün gerçek veri klasörü.
    #[test]
    fn only_what_was_chosen_goes() {
        let world = Goes {
            world: true,
            ..Goes::default()
        };
        for name in [
            "player.deaths.20.db",
            "player.deaths.20.db-wal",
            "proceduralmap.1000.12345.291.map",
            "proceduralmap.1000.12345.291.navmesh",
            "proceduralmap.1000.12345.291.sav",
            "proceduralmap.1000.12345.291.sav.1",
            "proceduralmap.1000.12345.291_occlusion_3.dat",
            "relationship.291.db",
            "sv.files.291.db",
            "ozel-harita.291.sav",
        ] {
            assert_eq!(world.kind(name), Some(WipeKind::World), "{name}");
            assert_eq!(Goes::default().kind(name), None, "{name}");
        }
        let all = Goes {
            players: true,
            clans: true,
            blueprints: true,
            ..Goes::default()
        };
        let own = |name| (world.kind(name), all.kind(name));
        let states = Some(WipeKind::Players);
        assert_eq!(own("player.states.291.db"), (states, states));
        for (name, kind) in [
            ("clans.291.db", WipeKind::Clans),
            ("player.blueprints.20.db-wal", WipeKind::Blueprints),
        ] {
            assert_eq!(own(name), (None, Some(kind)), "{name}");
        }
        for name in [
            "player.identities.20.db",
            "player.tokens.db",
            "sv.ugc_moderation.291.db",
            "Log.EAC.txt",
        ] {
            assert_eq!(own(name), (None, None), "{name}");
        }
    }

    #[test]
    fn patterns_cannot_leave_the_folder() {
        for bad in [
            "../gizli.txt",
            "oxide/../../gizli.txt",
            "oxide/.. /gizli.txt",
            "/etc/passwd",
            "C:/Windows/x",
            "C:gizli",
            "..\\gizli.txt",
            "\\\\sunucu\\pay",
            "oxide//x",
            "oxide/data/",
            "./x",
            "*",
            "*.*",
            "a*",
            "*/data/x",
            "oxide/**/x",
            "o/*/*/*/*/x*",
            "satır\nsonu",
        ] {
            assert!(checked(&[bad.into()]).is_err(), "{bad:?}");
        }
        let good = [
            "oxide\\data\\Kits*.json",
            " ",
            "oxide/data/Kits*.json",
            "notlar.txt",
        ];
        assert_eq!(
            checked(&good.map(String::from)).unwrap(),
            ["oxide/data/Kits*.json", "notlar.txt"]
        );
        let many: Vec<String> = (0..21).map(|i| format!("dosya{i}")).collect();
        assert!(checked(&many).is_err());
    }

    #[test]
    fn stars_stay_inside_a_name() {
        for (pattern, name, fits) in [
            ("Kits*.json", "Kits_Data.json", true),
            ("Kits*.json", "Kits.json", true),
            ("Kits*.json", "Kits.json.bak", false),
            ("a?c", "abc", true),
            ("a?c", "ac", false),
            ("*a*b", "xaybzb", true),
            ("ğ?ş*", "ğış", true),
            ("abc", "ABC", false),
        ] {
            assert_eq!(matches(pattern, name), fits, "{pattern} {name}");
        }
    }

    #[test]
    fn extra_files_are_counted_first_and_only_they_go() {
        let name = format!("slice-sil-{}", random_hex(8).unwrap());
        let home = Temporary(std::env::temp_dir().join(name));
        let folder = home.0.join("sunucu");
        let put = |path: &str| {
            let path = home.0.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "1234").unwrap();
        };
        for path in [
            "disarida/gizli.json",
            "sunucu/slice.json",
            "sunucu/carbon/data/Kits.json",
            "sunucu/carbon/data/Kits_Data.json",
            "sunucu/carbon/data/Economics.json",
            "sunucu/carbon/data/alt/Kits.json",
            "sunucu/carbon/managed/Kits.json",
            "sunucu/server/dunya/cfg/bans.cfg",
            "sunucu/server/dunya/proceduralmap.1.sav",
        ] {
            put(path);
        }
        #[cfg(unix)]
        for name in ["bag", "carbon/data/bag"] {
            std::os::unix::fs::symlink(home.0.join("disarida"), folder.join(name)).unwrap();
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(
            home.0.join("disarida/gizli.json"),
            folder.join("carbon/data/Kits_bag.json"),
        )
        .unwrap();
        let goes = |extra: &[&str]| Goes {
            extra: extra.iter().map(|p| (*p).to_owned()).collect(),
            ..Goes::default()
        };
        let names = |goes: &Goes| {
            let found = find(&folder, goes).unwrap();
            let groups = groups(&folder, &found);
            groups.into_iter().flat_map(|g| g.files).collect::<Vec<_>>()
        };
        let kits = goes(&["carbon/data/Kits*.json", "carbon/data/Kits.json"]);
        let wanted = ["carbon/data/Kits.json", "carbon/data/Kits_Data.json"];
        assert_eq!(names(&kits), wanted);
        assert_eq!(
            names(&goes(&["carbon/*/Kits.json"])),
            [wanted[0]],
            "yedeğe girmeyen durur"
        );
        for none in [
            "slice.json",
            "SLICE.json",
            "bag/gizli.json",
            "carbon/data/bag/gizli.json",
            "server/dunya/cfg/bans.cfg",
            "carbon/data",
            "yok/yok.txt",
        ] {
            assert!(names(&goes(&[none])).is_empty(), "{none}");
        }
        // Kötü desen kayıtlı planda kalmış olsa da silerken durdurur.
        assert!(erase(&folder, &goes(&["../disarida/gizli.json"])).is_err());

        erase(&folder, &kits).unwrap();
        let left = |path: &str| home.0.join(path).exists();
        assert!(
            !left("sunucu/carbon/data/Kits.json") && !left("sunucu/carbon/data/Kits_Data.json")
        );
        assert!(left("sunucu/carbon/data/Economics.json") && left("disarida/gizli.json"));
        assert!(left("sunucu/server/dunya/proceduralmap.1.sav") && left("sunucu/slice.json"));
    }
}
