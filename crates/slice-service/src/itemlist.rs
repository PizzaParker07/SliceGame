//! Sunucuda verilebilecek eşyalar: oyunun ve modların kendi dosyalarından.
//!
//! Vanilla: sürümün `client.jar`'ı Mojang'dan bir kez iner, yalnızca model, doku ve adlar
//! saklanır, gerisi silinir. 1.21.4'ten beri `items/*.json` oyunun eşya kaydıyla birebir aynıdır;
//! öncesinde modeli **ve** adı olan sayılır (bkz. docs/esyalar.md). Türkçe adlar varlık
//! dizinindendir. Modlar: `mods/` içindeki jar'lar aynı kuralla okunur, hiçbir şey inmez.

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    fs,
    io::{BufReader, Cursor, Read, Seek, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use slice_proto::{Game, ItemKind, Reply, ServerId, Software};

use crate::{
    Result, backup, files, level, map,
    modtex::{self, Jar},
    plugins,
    service::{Instance, Service},
    software::numbers,
    steam,
};

/// Okuma kuralı değişince artar; saklanan listeler yenilenir.
const FORMAT: u32 = 1;
/// 1.13'ten önce kimlik yerine sayı ve veri değeri vardı. Adlar düzenin değiştiği ilk sürümden.
const FIRST_NAMED: &str = "1.13.2";
/// Bugünkü kimlik, sayı, eski ad, veri, ilk sürüm ve (kalktıysa) son sürüm.
const OLD: &str = include_str!("olditems.txt");

const LARGEST: u64 = 8 << 20;
const NESTED: u64 = 64 << 20;
const MOST_NAMES: usize = 300_000;
/// Mod jar'ının içindeki jar'ın içindeki.
const DEEPEST: usize = 3;

pub trait Source: Read + Seek + Send {}
impl<T: Read + Seek + Send> Source for T {}
pub type Zip = zip::ZipArchive<Box<dyn Source>>;

pub fn open(path: &Path) -> Result<Zip> {
    let file = fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let source: Box<dyn Source> = Box::new(BufReader::new(file));
    zip::ZipArchive::new(source).map_err(|_| format!("{}: jar bozuk", path.display()))
}

/// Başlıktaki boyuta güvenilmez, okurken sayılır.
pub fn bytes(zip: &mut Zip, name: &str, most: u64) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let entry = zip.by_name(name).ok()?;
    entry.take(most + 1).read_to_end(&mut out).ok()?;
    (out.len() as u64 <= most).then_some(out)
}

/// Jar'ın taşıdığı öteki jar.
pub fn inner(zip: &mut Zip, name: &str) -> Option<Zip> {
    let source: Box<dyn Source> = Box::new(Cursor::new(bytes(zip, name, NESTED)?));
    zip::ZipArchive::new(source).ok()
}

pub fn inner_names(zip: &Zip) -> Vec<String> {
    let nested = |name: &&str| {
        name.ends_with(".jar")
            && (name.starts_with("META-INF/jarjar/") || name.starts_with("META-INF/jars/"))
    };
    zip.file_names().filter(nested).map(Into::into).collect()
}

/// Komuta yazılacak kimlik: `ad_alanı:yol`.
pub fn valid_id(id: &str) -> bool {
    let plain = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_-.".contains(&b);
    id.split_once(':').is_some_and(|(space, path)| {
        let space_ok = !space.is_empty() && space.bytes().all(plain);
        space_ok && !path.is_empty() && path.bytes().all(|b| plain(b) || b == b'/')
    }) && id.len() <= 200
}

type Words = HashMap<String, String>;

/// Okunan bütün jar'ların toplamı.
#[derive(Default)]
struct Shelf {
    /// `items/*.json`
    defined: BTreeSet<String>,
    /// `models/item/*.json`
    modeled: BTreeSet<String>,
    english: Words,
    turkish: Words,
    /// Yüklü modların kendi kimlikleri.
    mods: HashSet<String>,
    /// Dosyası olan ad alanları.
    spaces: HashSet<String>,
}

/// Yalnızca eşya adları; oyunun bütün metinleri tutulmaz.
fn is_name(key: &str) -> bool {
    let starts = [
        "item.",
        "block.",
        "tile.",
        "jukebox_song.",
        "trim_pattern.",
        "upgrade.",
    ];
    starts.iter().any(|start| key.starts_with(start))
}

/// `§` renk kodları ve satır sonları olmadan.
fn clean(text: &str) -> String {
    let mut out = String::new();
    let mut letters = text.chars();
    while let Some(c) = letters.next() {
        if c == '§' {
            letters.next();
        } else if !c.is_control() {
            out.push(c);
        }
    }
    out.trim().chars().take(100).collect()
}

fn add_words(words: &mut Words, text: &[u8], json: bool) {
    let text = text.strip_prefix(b"\xef\xbb\xbf").unwrap_or(text);
    if json {
        let all: HashMap<String, serde_json::Value> =
            serde_json::from_slice(text).unwrap_or_default();
        for (key, value) in all {
            if is_name(&key)
                && let Some(value) = value.as_str()
            {
                words.insert(key, clean(value));
            }
        }
        return;
    }
    for line in String::from_utf8_lossy(text).lines() {
        if let Some((key, value)) = line.split_once('=')
            && is_name(key)
        {
            words.insert(key.into(), clean(value));
        }
    }
}

impl Shelf {
    /// `vanilla`: Mojang'ın kendi dosyası. Modun `minecraft` klasörü yeni eşya getirmez.
    fn add(&mut self, zip: &mut Zip, vanilla: bool, deep: usize) {
        if zip.len() > MOST_NAMES {
            return;
        }
        let mut words = Vec::new();
        for name in zip.file_names() {
            let Some((space, rest)) =
                (name.strip_prefix("assets/")).and_then(|t| t.split_once('/'))
            else {
                continue;
            };
            if !self.spaces.contains(space) {
                self.spaces.insert(space.into());
            }
            if let Some(file) = rest.strip_prefix("lang/") {
                let lower = file.to_ascii_lowercase();
                if ["en_us.json", "en_us.lang", "tr_tr.json", "tr_tr.lang"]
                    .contains(&lower.as_str())
                {
                    words.push((name.to_owned(), lower));
                }
                continue;
            }
            if !vanilla && space == "minecraft" {
                continue;
            }
            for (folder, to) in [
                ("items/", &mut self.defined),
                ("models/item/", &mut self.modeled),
            ] {
                let path = rest
                    .strip_prefix(folder)
                    .and_then(|p| p.strip_suffix(".json"));
                let id = path.map(|path| format!("{space}:{path}"));
                to.extend(id.filter(|id| valid_id(id)));
            }
        }
        for (name, file) in words {
            if let Some(text) = bytes(zip, &name, LARGEST) {
                let turkish = file.starts_with("tr_");
                let to = if turkish {
                    &mut self.turkish
                } else {
                    &mut self.english
                };
                add_words(to, &text, file.ends_with(".json"));
            }
        }
        if vanilla {
            self.mods.insert("minecraft".into());
            return;
        }
        self.mods.extend(plugins::mod_ids(zip));
        if deep < DEEPEST {
            for name in inner_names(zip) {
                if let Some(mut jar) = inner(zip, &name) {
                    self.add(&mut jar, false, deep + 1);
                }
            }
        }
    }

    /// Bu ad alanında gerçekten var olanlar.
    fn ids(&self, space: &str) -> Vec<String> {
        let start = format!("{space}:");
        let within = |all: &BTreeSet<String>| -> Vec<String> {
            (all.range(start.clone()..))
                .take_while(|id| id.starts_with(&start))
                .cloned()
                .collect()
        };
        let defined = within(&self.defined);
        if !defined.is_empty() {
            return defined;
        }
        // Yay gerilirken, saat dönerken kullanılan modellerin adı yoktur.
        let mut found = within(&self.modeled);
        found.retain(|id| {
            let template = space == "minecraft" && id.ends_with("_smithing_template");
            // Yalnız bloğu olan duvar mercanlarının modeli de adı da vardır.
            let wall = space == "minecraft" && id.ends_with("_wall_fan");
            template || (!wall && named(&self.english, id).is_some())
        });
        found
    }

    fn kinds(&self, ids: Vec<String>) -> Vec<ItemKind> {
        let turkish = names(&self.turkish, &ids);
        let english = names(&self.english, &ids);
        let both = turkish.into_iter().zip(english);
        (ids.into_iter().zip(both))
            .map(|(id, (turkish, english))| {
                let english = english.unwrap_or_else(|| readable(&id));
                let name = turkish.unwrap_or_else(|| english.clone());
                ItemKind {
                    stack: stack(&id),
                    alias: (english != name).then_some(english),
                    name,
                    id,
                }
            })
            .collect()
    }
}

/// `mod:koyu_tahta` → `item.mod.koyu_tahta` ya da `block.mod.koyu_tahta`.
fn named<'a>(words: &'a Words, id: &str) -> Option<&'a String> {
    let (space, path) = id.split_once(':')?;
    let path = path.replace('/', ".");
    let found = ["item", "block"].iter().find_map(|kind| {
        let key = format!("{kind}.{space}.{path}");
        words.get(&key).filter(|name| !name.is_empty())
    });
    // 1.12 ve öncesinin modları adı istedikleri gibi kurar; en yaygın üç biçim.
    found.or_else(|| {
        ["item", "tile"].iter().find_map(|kind| {
            let keys = [
                format!("{kind}.{space}.{path}.name"),
                format!("{kind}.{space}:{path}.name"),
                format!("{kind}.{path}.name"),
            ];
            let found = keys.iter().find_map(|key| words.get(key));
            found.filter(|name| !name.is_empty())
        })
    })
}

/// Oyunun hepsine aynı adı verdiği plak ve şablonlar ayrıntısıyla ayrılır.
fn names(words: &Words, ids: &[String]) -> Vec<Option<String>> {
    let template = words.get("item.minecraft.smithing_template");
    let plain: Vec<Option<&String>> = (ids.iter())
        .map(|id| {
            let found = named(words, id);
            found.or_else(|| template.filter(|_| id.ends_with("_smithing_template")))
        })
        .collect();
    let mut times: HashMap<&String, u32> = HashMap::new();
    for name in plain.iter().flatten() {
        *times.entry(name).or_default() += 1;
    }
    let more = |id: &str| {
        let (space, path) = id.split_once(':')?;
        let short = |end: &str| path.strip_suffix(end).unwrap_or(path);
        let keys = [
            format!("item.{space}.{path}.new"),
            format!("item.{space}.{path}.desc"),
            format!(
                "jukebox_song.{space}.{}",
                path.strip_prefix("music_disc_").unwrap_or(path)
            ),
            format!(
                "trim_pattern.{space}.{}",
                short("_armor_trim_smithing_template")
            ),
            format!("upgrade.{space}.{}", short("_smithing_template")),
        ];
        keys.iter().find_map(|key| words.get(key))
    };
    (ids.iter().zip(&plain))
        .map(|(id, name)| {
            let name = (*name)?;
            let more = more(id).filter(|_| times[name] > 1);
            Some(more.map_or_else(|| name.clone(), |more| format!("{name} ({more})")))
        })
        .collect()
}

/// Adı hiçbir dilde yazmayan mod eşyası: "mod:iron_gear" → "Iron gear".
fn readable(id: &str) -> String {
    let path = id.split_once(':').map_or(id, |(_, path)| path);
    let text = path.replace(['_', '/', '.', '-'], " ");
    let mut letters = text.chars();
    let first = letters.next().map(|c| c.to_ascii_uppercase());
    first.into_iter().chain(letters).collect()
}

/// Bir yığına sığan. Oyun istemci dosyalarında yazmaz; kural 26.3'ün kendi raporuyla birebir
/// tutuyor. Modlarınki bilinmez.
pub fn stack(id: &str) -> u32 {
    let Some(name) = id.strip_prefix("minecraft:") else {
        return 64;
    };
    const ONE: [&str; 23] = [
        "beetroot_soup",
        "bow",
        "brush",
        "bundle",
        "cake",
        "carrot_on_a_stick",
        "crossbow",
        "debug_stick",
        "elytra",
        "enchanted_book",
        "fishing_rod",
        "flint_and_steel",
        "goat_horn",
        "knowledge_book",
        "mace",
        "minecart",
        "saddle",
        "shears",
        "shield",
        "spyglass",
        "totem_of_undying",
        "trident",
        "writable_book",
    ];
    const ONE_ENDS: [&str; 23] = [
        "_armor",
        "_axe",
        "_banner_pattern",
        "_boat",
        "_boots",
        "_bucket",
        "_bundle",
        "_chestplate",
        "_harness",
        "_helmet",
        "_hoe",
        "_leggings",
        "_minecart",
        "_on_a_stick",
        "_pickaxe",
        "_raft",
        "_shovel",
        "_spear",
        "_stew",
        "_sword",
        "potion",
        "shulker_box",
        "_bed",
    ];
    const SIXTEEN: [&str; 10] = [
        "armor_stand",
        "blue_egg",
        "brown_egg",
        "bucket",
        "egg",
        "ender_pearl",
        "honey_bottle",
        "snowball",
        "straw_bed",
        "written_book",
    ];
    const SIXTEEN_ENDS: [&str; 3] = ["_banner", "_cushion", "_sign"];
    if SIXTEEN.contains(&name) {
        return 16;
    }
    if name.starts_with("music_disc_")
        || ONE.contains(&name)
        || ONE_ENDS.iter().any(|end| name.ends_with(end))
    {
        return 1;
    }
    if SIXTEEN_ENDS.iter().any(|end| name.ends_with(end)) {
        return 16;
    }
    64
}

/// 1.13 öncesinde komuta yazılacaklar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Old {
    pub id: &'static str,
    pub number: u32,
    pub name: &'static str,
    pub data: u32,
}

/// Bu eski sürümde var olanlar. Yumurtaların türü 1.9 – 1.12'de sayıyla seçilemez.
pub fn old_items(version: &str) -> Vec<Old> {
    let now = numbers(version).map_or(0, |v| v[1]);
    (OLD.lines())
        .filter_map(|line| {
            let mut parts = line.split(' ');
            let id = parts.next()?;
            let number = parts.next()?.parse().ok()?;
            let name = parts.next()?;
            let mut next = || parts.next().and_then(|n| n.parse::<u32>().ok());
            let (data, since, until) = (next()?, next()?, next().unwrap_or(u32::MAX));
            // 1.2.5'in `give` komutu veri değeri almaz.
            let known = (since..=until).contains(&now) && (now > 2 || data == 0);
            known.then_some(Old {
                id,
                number,
                name,
                data,
            })
        })
        .collect()
}

pub fn is_old(version: &str) -> bool {
    crate::oldest::is_old(Some(version))
}

#[derive(Serialize, Deserialize)]
struct Kept {
    key: String,
    items: Vec<ItemKind>,
}

/// Oyunun eşya dosyaları ve hazır listeler.
pub struct Items {
    folder: PathBuf,
    /// Aynı büyük dosya iki kez inmesin.
    turn: tokio::sync::Mutex<()>,
}

impl Items {
    pub fn new(home: &Path) -> Self {
        Self {
            folder: home.join("esya-listesi"),
            turn: Default::default(),
        }
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// Bu sürümün simgelerinin çizileceği dosyalar. 1.13 öncesi 1.13.2'ninkini kullanır.
    pub fn models(&self, version: &str) -> Option<PathBuf> {
        self.vanilla(if is_old(version) {
            FIRST_NAMED
        } else {
            version
        })
    }

    /// Bu sürümün modelleri ve dokuları; indiyse. 1.13 öncesinde yoktur.
    pub fn vanilla(&self, version: &str) -> Option<PathBuf> {
        let plain = numbers(version).is_some() && !version.contains(['/', '\\']);
        let path = self.folder.join(format!("{version}.zip"));
        (plain && path.is_file()).then_some(path)
    }
}

/// `client.jar`'dan alınanlar.
fn wanted(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("assets/minecraft/") else {
        return false;
    };
    let starts = ["items/", "models/", "textures/block/", "textures/item/"];
    rest == "lang/en_us.json" || starts.iter().any(|start| rest.starts_with(start))
}

fn trim(jar: &Path, turkish: Option<Vec<u8>>, to: &Path) -> Result<()> {
    let failed = |_| "Oyunun eşya dosyaları açılamadı.".to_owned();
    let disk = |e: std::io::Error| format!("Eşya listesi yazılamadı: {e}");
    let mut from = open(jar)?;
    let part = files::Temporary(to.with_extension("yeni"));
    let file = fs::File::create(&part.0).map_err(disk)?;
    let mut out = zip::ZipWriter::new(std::io::BufWriter::new(file));
    let names: Vec<String> = (from.file_names())
        .filter(|name| wanted(name))
        .map(Into::into)
        .collect();
    if !names.iter().any(|name| name.ends_with("en_us.json")) {
        return Err("Bu sürümün eşya adları beklenen yerde değil.".into());
    }
    for name in names {
        let entry = from.by_name(&name).map_err(|e| failed(e.to_string()))?;
        out.raw_copy_file(entry)
            .map_err(|e| failed(e.to_string()))?;
    }
    if let Some(text) = turkish {
        let options = zip::write::SimpleFileOptions::default();
        out.start_file("assets/minecraft/lang/tr_tr.json", options)
            .map_err(|e| failed(e.to_string()))?;
        out.write_all(&text).map_err(disk)?;
    }
    let mut file = out.finish().map_err(|e| failed(e.to_string()))?;
    file.flush().map_err(disk)?;
    drop(file);
    fs::rename(&part.0, to).map_err(disk)
}

/// Bir Minecraft sunucusunun listesi neye bağlı?
struct Question {
    version: String,
    jars: Vec<Jar>,
    /// Eski Forge dünyaya kaydettiği eşyalar: kesin liste.
    registry: Vec<String>,
}

impl Question {
    fn read(folder: &Path, version: String, software: Software) -> Self {
        let modded = matches!(
            software,
            Software::Forge | Software::NeoForge | Software::Fabric
        );
        let world = map::world_folder(folder).filter(|_| modded);
        Self {
            version,
            jars: if modded {
                modtex::jars(folder)
            } else {
                Vec::new()
            },
            registry: world.map(|w| level::forge_items(&w)).unwrap_or_default(),
        }
    }

    fn key(&self) -> String {
        let mut hash = Sha1::new();
        let mut add = |text: String| {
            hash.update(text.as_bytes());
            hash.update([0]);
        };
        add(format!("{FORMAT} {}", self.version));
        self.jars.iter().for_each(|jar| add(format!("{jar:?}")));
        self.registry.iter().for_each(|id| add(id.clone()));
        files::hex(&hash.finalize())
    }

    fn answer(&self, vanilla: &Path) -> Result<Vec<ItemKind>> {
        let mut shelf = Shelf::default();
        shelf.add(&mut open(vanilla)?, true, 0);
        let mut ids = shelf.ids("minecraft");
        ids.retain(|id| id != "minecraft:air");
        if is_old(&self.version) {
            let old: HashSet<&str> = old_items(&self.version).iter().map(|old| old.id).collect();
            ids.retain(|id| old.contains(&id["minecraft:".len()..]));
        }
        let mut items = shelf.kinds(ids);
        // Oyunun kendi eşyaları önce, sonra modlarınki.
        let mut mods = Shelf::default();
        for jar in &self.jars {
            // Kütüphanenin beklemediği bir bozukluk listeyi düşürmesin; oyun da o modu açmaz.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                if let Ok(mut zip) = open(&jar.path) {
                    mods.add(&mut zip, false, 0);
                }
            }));
        }
        let known: HashSet<&str> = (self.registry.iter())
            .filter_map(|id| Some(id.split_once(':')?.0))
            .collect();
        let mut ids = self.registry.clone();
        // Kayıt son açılışındır; o günden beri silinmiş mod sayılmaz.
        ids.retain(|id| {
            let space = id.split(':').next().unwrap_or_default();
            space != "minecraft" && (mods.mods.contains(space) || mods.spaces.contains(space))
        });
        // 1.13 öncesinde yalnız kayda güvenilir: model ve ad kimlikle ilgili değildir.
        if !is_old(&self.version) {
            let spaces = mods.mods.iter().filter(|m| !known.contains(m.as_str()));
            ids.extend(spaces.flat_map(|space| mods.ids(space)));
        }
        ids.sort();
        ids.dedup();
        items.extend(mods.kinds(ids));
        Ok(items)
    }
}

/// Oyunun kendi eşya dosyaları; Carbon gerekmez.
fn rust_items(game: &Path) -> Result<Vec<ItemKind>> {
    #[derive(Deserialize)]
    struct Item {
        shortname: String,
        #[serde(rename = "Name")]
        name: String,
        stackable: i64,
    }
    let folder = game.join("Bundles/items");
    let entries = fs::read_dir(folder).map_err(|_| "Rust'ın eşya listesi bulunamadı.")?;
    let mut items: Vec<ItemKind> = (entries.flatten())
        .filter(|e| e.path().extension().is_some_and(|end| end == "json"))
        .filter_map(|e| {
            let text = fs::read(e.path()).ok()?;
            let text = text.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&text);
            let item: Item = serde_json::from_slice(text).ok()?;
            valid_short(&item.shortname).then(|| ItemKind {
                name: clean(&item.name),
                alias: None,
                stack: u32::try_from(item.stackable).unwrap_or(1).max(1),
                id: item.shortname,
            })
        })
        .collect();
    if items.is_empty() {
        return Err("Rust'ın eşya listesi okunamadı.".into());
    }
    items.sort_by(|a, b| (&a.name, &a.id).cmp(&(&b.name, &b.id)));
    Ok(items)
}

/// Rust'ın kısa adı.
pub fn valid_short(name: &str) -> bool {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"._-".contains(&b);
    (1..=80).contains(&name.len()) && name.bytes().all(plain)
}

impl Service {
    pub(crate) async fn item_kinds(&self, server: &ServerId) -> Result<Reply> {
        let items = self.items_of(&self.instance(server)?).await?;
        Ok(Reply::Items { items })
    }

    pub(crate) async fn items_of(&self, instance: &Arc<Instance>) -> Result<Vec<ItemKind>> {
        let lost = |_| "Eşya listesi okunamadı.".to_owned();
        if instance.game == Game::Rust {
            let game = steam::game_folder(self.home());
            return tokio::task::spawn_blocking(move || rust_items(&game))
                .await
                .map_err(|e| lost(e.to_string()))?;
        }
        let version = instance.version().ok_or("Önce sunucu kurulmalı.")?;
        let software = instance.lock().record.software;
        let shelf = self.item_shelf();
        let _turn = shelf.turn.lock().await;
        let own = instance.clone();
        let question =
            tokio::task::spawn_blocking(move || Question::read(own.folder(), version, software))
                .await
                .map_err(|e| lost(e.to_string()))?;
        let (key, kept) = (question.key(), self.kept_items(&instance.id));
        if let Some(kept) = read_kept(&kept, &key) {
            return Ok(kept);
        }
        let version = if is_old(&question.version) {
            FIRST_NAMED
        } else {
            &question.version
        };
        let vanilla = self.vanilla_items(version).await?;
        let items = tokio::task::spawn_blocking(move || question.answer(&vanilla))
            .await
            .map_err(|e| lost(e.to_string()))??;
        self.sweep_items();
        let list = Kept { key, items };
        if let Ok(text) = serde_json::to_vec(&list) {
            let _ = files::write_atomic(&kept, &text);
        }
        Ok(list.items)
    }

    /// Saklanan listenin özeti: sürüm ve modlar aynıysa aynıdır.
    pub(crate) fn kept_key(&self, id: &ServerId) -> Option<String> {
        #[derive(Deserialize)]
        struct Key {
            key: String,
        }
        let text = fs::read(self.kept_items(id)).ok()?;
        Some(serde_json::from_slice::<Key>(&text).ok()?.key)
    }

    fn kept_items(&self, id: &ServerId) -> PathBuf {
        self.item_shelf().folder.join(format!("{}.json", id.0))
    }

    /// Silinmiş sunucuların listeleri.
    fn sweep_items(&self) {
        let kept: HashSet<PathBuf> = (self.all().iter())
            .map(|instance| self.kept_items(&instance.id))
            .collect();
        let entries = fs::read_dir(&self.item_shelf().folder);
        for entry in entries.into_iter().flatten().flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|end| end == "json") && !kept.contains(&path) {
                let _ = fs::remove_file(path);
            }
        }
    }

    /// Sürümün eşya dosyaları; yoksa indirir.
    async fn vanilla_items(&self, version: &str) -> Result<PathBuf> {
        let shelf = self.item_shelf();
        if let Some(path) = shelf.vanilla(version) {
            return Ok(path);
        }
        let to = shelf.folder.join(format!("{version}.zip"));
        let jar = self.web().client_jar(version).await?;
        let free = self.config().free_space;
        backup::check_space(free(self.home()), jar.size.unwrap_or(0) * 2)?;
        fs::create_dir_all(&shelf.folder).map_err(|e| format!("Klasör açılamadı: {e}"))?;
        let turkish = self.web().turkish(version).await?;
        let file = files::Temporary(shelf.folder.join(format!(".{}", files::random_hex(8)?)));
        self.web().download(&jar, &file.0, |_| ()).await?;
        let done = to.clone();
        tokio::task::spawn_blocking(move || trim(&file.0, turkish, &to))
            .await
            .map_err(|_| "Oyunun eşya dosyaları açılamadı.")??;
        Ok(done)
    }
}

fn read_kept(path: &Path, key: &str) -> Option<Vec<ItemKind>> {
    let kept: Kept = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    (kept.key == key).then_some(kept.items)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pack(path: &Path, entries: &[(&str, &[u8])]) {
        let mut zip = zip::ZipWriter::new(fs::File::create(path).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        for (name, text) in entries {
            zip.start_file(*name, options).unwrap();
            zip.write_all(text).unwrap();
        }
        zip.finish().unwrap();
    }

    fn place(name: &str) -> files::Temporary {
        let name = format!("slice-esya-{name}-{}", files::random_hex(6).unwrap());
        let home = files::Temporary(std::env::temp_dir().join(name));
        fs::create_dir_all(home.0.join("mods")).unwrap();
        home
    }

    fn ask(home: &Path, version: &str, vanilla: &Path) -> Vec<ItemKind> {
        let question = Question::read(home, version.into(), Software::NeoForge);
        question.answer(vanilla).unwrap()
    }

    fn said(items: &[ItemKind]) -> Vec<(&str, &str, Option<&str>)> {
        (items.iter())
            .map(|i| (i.id.as_str(), i.name.as_str(), i.alias.as_deref()))
            .collect()
    }

    #[test]
    fn only_real_items_of_the_game_and_its_mods_are_listed() {
        let home = place("liste");
        let vanilla = home.0.join("26.3.zip");
        pack(
            &vanilla,
            &[
                ("assets/minecraft/items/stone.json", b"{}"),
                ("assets/minecraft/items/air.json", b"{}"),
                ("assets/minecraft/items/music_disc_cat.json", b"{}"),
                ("assets/minecraft/items/music_disc_13.json", b"{}"),
                ("assets/minecraft/models/item/bow_pulling_0.json", b"{}"),
                (
                    "assets/minecraft/lang/en_us.json",
                    br#"{"block.minecraft.stone": "Stone", "item.minecraft.music_disc_cat": "Music Disc",
                        "item.minecraft.music_disc_13": "Music Disc", "jukebox_song.minecraft.cat": "C418 - cat"}"#,
                ),
                (
                    "assets/minecraft/lang/tr_tr.json",
                    "{\"block.minecraft.stone\": \"Taş\"}".as_bytes(),
                ),
            ],
        );
        let inner = home.0.join("ic.jar");
        pack(
            &inner,
            &[
                ("META-INF/neoforge.mods.toml", b"[[mods]]\nmodId=\"ic\""),
                ("assets/ic/items/gear.json", b"{}"),
            ],
        );
        pack(
            &home.0.join("mods/a.jar"),
            &[
                ("META-INF/neoforge.mods.toml", b"[[mods]]\nmodId=\"dis\""),
                ("META-INF/jarjar/ic.jar", &fs::read(&inner).unwrap()),
                ("assets/dis/items/plank.json", b"{}"),
                ("assets/minecraft/items/uydurma.json", b"{}"),
                ("assets/baska/items/yuklu_degil.json", b"{}"),
                (
                    "assets/dis/lang/tr_tr.json",
                    "{\"block.dis.plank\": \"§aTahta\"}".as_bytes(),
                ),
                (
                    "assets/dis/lang/en_us.json",
                    b"{\"block.dis.plank\": \"Plank\"}",
                ),
            ],
        );
        fs::write(home.0.join("mods/bozuk.jar"), "zip değil").unwrap();
        let items = ask(&home.0, "26.3", &vanilla);
        assert_eq!(
            said(&items),
            [
                ("minecraft:music_disc_13", "Music Disc", None),
                ("minecraft:music_disc_cat", "Music Disc (C418 - cat)", None),
                ("minecraft:stone", "Taş", Some("Stone")),
                ("dis:plank", "Tahta", Some("Plank")),
                ("ic:gear", "Gear", None),
            ]
        );
        assert_eq!((items[0].stack, items[2].stack), (1, 64));

        let key = |home: &Path| Question::read(home, "26.3".into(), Software::NeoForge).key();
        let before = key(&home.0);
        assert_eq!(before, key(&home.0));
        fs::remove_file(home.0.join("mods/a.jar")).unwrap();
        assert_ne!(before, key(&home.0));
    }

    #[test]
    fn the_worlds_own_register_wins() {
        use level::tests::{compound, write};
        let home = place("kayit");
        let text = |t: &str| [&(t.len() as u16).to_be_bytes()[..], t.as_bytes()].concat();
        let list = |entries: Vec<Vec<u8>>| {
            let count = (entries.len() as i32).to_be_bytes();
            [&[10][..], &count, &entries.concat()].concat()
        };
        fs::create_dir_all(home.0.join("world")).unwrap();
        let entry = |id: &str| compound(&[("K", 8, text(id))]);
        let ids = list(vec![
            entry("minecraft:stone"),
            entry("eski:gear"),
            entry("giden:x"),
        ]);
        let table = compound(&[("minecraft:items", 10, compound(&[("ids", 9, ids)]))]);
        let fml = compound(&[("Registries", 10, table)]);
        write(
            &home.0.join("world/level.dat"),
            &compound(&[("FML", 10, fml)]),
        );
        let vanilla = home.0.join("v.zip");
        let lang = br#"{"block.minecraft.stone": "Stone", "block.minecraft.granite": "Granite",
            "item.minecraft.trident": "Trident"}"#;
        pack(
            &vanilla,
            &[
                ("assets/minecraft/models/item/stone.json", b"{}"),
                ("assets/minecraft/models/item/granite.json", b"{}"),
                ("assets/minecraft/models/item/trident.json", b"{}"),
                ("assets/minecraft/models/item/template_fence.json", b"{}"),
                ("assets/minecraft/lang/en_us.json", lang),
            ],
        );
        pack(
            &home.0.join("mods/eski.jar"),
            &[
                ("assets/eski/models/item/parca.json", b"{}"),
                ("assets/eski/lang/en_us.lang", b"item.gear.name=Old Gear\n"),
            ],
        );
        let found = |version| {
            let items = ask(&home.0, version, &vanilla);
            items.into_iter().map(|i| i.id).collect::<Vec<_>>()
        };
        assert_eq!(
            found("1.12.2"),
            ["minecraft:granite", "minecraft:stone", "eski:gear"]
        );
        assert_eq!(found("1.7.10"), ["minecraft:stone", "eski:gear"]);
        assert!(found("1.16.5").contains(&"minecraft:trident".to_owned()));
    }

    #[test]
    fn old_numbers_are_whole() {
        assert_eq!(OLD.lines().count(), old_count());
        let find = |version, id| old_items(version).into_iter().find(|old| old.id == id);
        let granite = find("1.12.2", "granite").unwrap();
        assert_eq!(
            (granite.number, granite.name, granite.data),
            (1, "stone", 1)
        );
        assert_eq!(find("1.7.10", "granite"), None);
        assert_eq!(find("1.8.9", "cow_spawn_egg").unwrap().data, 92);
        assert_eq!(find("1.12.2", "cow_spawn_egg"), None);
        assert_eq!(find("1.11.2", "red_bed").unwrap().data, 0);
        assert_eq!(find("1.12.2", "red_bed").unwrap().data, 14);
        assert_eq!(find("1.2.5", "charcoal"), None);
        assert!(old_items("1.12.2").len() > 550);
    }

    fn old_count() -> usize {
        let whole = |line: &&str| {
            let parts: Vec<&str> = line.split(' ').collect();
            let numbers = [1, 3, 4].map(|i| parts[i].parse::<u32>().is_ok());
            matches!(parts.len(), 5 | 6) && numbers == [true; 3]
        };
        OLD.lines().filter(whole).count()
    }

    /// `SLICE_MC`: `client-<sürüm>.jar` ve `rep-<sürüm>/generated/reports` (oyunun `--reports`
    /// çıktısı) duran klasör.
    #[test]
    #[ignore = "gerçek oyun dosyaları ister"]
    fn the_games_own_register_agrees() {
        let from = PathBuf::from(std::env::var_os("SLICE_MC").unwrap());
        for version in ["26.3", "1.21.3", "1.20.1", "1.13.2"] {
            let home = place("gercek");
            let vanilla = home.0.join("v.zip");
            trim(&from.join(format!("client-{version}.jar")), None, &vanilla).unwrap();
            let items = ask(&home.0, version, &vanilla);
            let reports = from.join(format!("rep-{version}/generated/reports"));
            let json = |name: &str| -> Option<serde_json::Value> {
                serde_json::from_slice(&fs::read(reports.join(name)).ok()?).ok()
            };
            let all = json("registries.json").map(|all| all["minecraft:item"]["entries"].clone());
            let all = all.or_else(|| json("items.json")).unwrap();
            let mut real: BTreeSet<&str> = all
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect();
            real.remove("minecraft:air");
            let found: BTreeSet<&str> = items.iter().map(|i| i.id.as_str()).collect();
            assert_eq!(found, real, "{version}");
            let names: HashSet<&str> = items.iter().map(|i| i.name.as_str()).collect();
            println!(
                "{version}: {} eşya, {} ayrı ad, {} KB",
                items.len(),
                names.len(),
                fs::metadata(&vanilla).unwrap().len() / 1024
            );
            for item in &items {
                let id = &item.id["minecraft:".len()..];
                let new = json(&format!("minecraft/components/item/{id}.json"));
                let old = json("items.json").filter(|_| version == "1.21.3");
                let part = new.or_else(|| Some(old?[&item.id].clone()));
                if let Some(part) = part {
                    let size = &part["components"]["minecraft:max_stack_size"];
                    assert_eq!(size.as_u64().unwrap_or(64), u64::from(item.stack), "{id}");
                }
            }
        }
    }
}
