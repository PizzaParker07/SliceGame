//! Oyunun kural dosyalarını okur: sunucunun jar'ındaki `worldgen` JSON'ları ve veri üreticisinin
//! çıkardığı raporlar.
//!
//! 1.18 ve 1.19 kuralları jar'da değil, yalnız raporlardadır; sonraki sürümlerde jar'dadır.
//! İkisi de aynı sözlüğe girer, bu yüzden gerisi farkı bilmez.

use std::collections::HashMap;
use std::fmt;
use std::fs::{self, File};
use std::io::{Cursor, Read, Seek};
use std::path::Path;

use serde_json::{Value, json};
use zip::ZipArchive;

use crate::climate::Rule;

/// Okunan klasörler. Gerisi (özellikler, şablonlar) büyüktür ve gerekmez.
const WANTED: [&str; 8] = [
    "worldgen/density_function/",
    "worldgen/noise/",
    "worldgen/noise_settings/",
    "worldgen/structure_set/",
    "worldgen/structure/",
    "worldgen/configured_structure_feature/",
    "worldgen/multi_noise_biome_source_parameter_list/",
    "tags/worldgen/biome/",
];
/// Kural dosyalarının en büyüğü 1 MB'ın altındadır; bozuk jar belleği doldurmasın.
const MAX_JSON: u64 = 32 << 20;
const MAX_JAR: u64 = 512 << 20;

/// Bir sürümün dünya üretim kuralları. Bir kez okunur, bütün dünyalar paylaşır.
pub struct Rules {
    /// `worldgen/noise/minecraft:offset` gibi anahtarlar.
    files: HashMap<String, Value>,
    /// Boyutun biyom kuralları: `minecraft:overworld`, `minecraft:nether`.
    biomes: HashMap<String, Vec<Rule>>,
}

#[derive(Debug)]
pub struct Error(String);

impl Error {
    pub(crate) fn new(text: impl Into<String>) -> Self {
        Self(text.into())
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

/// Adı eksiksiz yazar: `offset` → `minecraft:offset`.
pub fn full_name(name: &str) -> String {
    if name.contains(':') {
        name.to_owned()
    } else {
        format!("minecraft:{name}")
    }
}

impl Rules {
    /// `server_jar`, Mojang'ın sunucu jar'ıdır (Paper'da `cache/` altındaki). `reports_dir`, veri
    /// üreticisinin `--output` klasörü ya da onun içindeki `reports` klasörüdür.
    pub fn load(server_jar: &Path, reports_dir: &Path) -> Result<Self> {
        let mut rules = Self {
            files: HashMap::new(),
            biomes: HashMap::new(),
        };
        let inner = reports_dir.join("reports");
        let reports = if inner.is_dir() { &inner } else { reports_dir };
        rules.read_reports(reports);
        rules.read_jar(server_jar)?;
        if rules.biomes.is_empty() {
            return Err(Error::new(format!(
                "{} içinde biyom kuralları yok",
                reports_dir.display()
            )));
        }
        rules.fill_1_18();
        Ok(rules)
    }

    pub(crate) fn file(&self, folder: &str, name: &str) -> Option<&Value> {
        self.files
            .get(&format!("worldgen/{folder}/{}", full_name(name)))
    }

    pub(crate) fn biome_rules(&self, preset: &str) -> Option<&[Rule]> {
        self.biomes.get(&full_name(preset)).map(Vec::as_slice)
    }

    fn read_reports(&mut self, reports: &Path) {
        // 1.19 ve sonrası: `biome_parameters/minecraft/overworld.json`.
        for (space, dir) in folders(&reports.join("biome_parameters")) {
            for (name, value) in json_files(&dir) {
                self.add_biomes(&format!("{space}:{name}"), &value);
            }
        }
        // 1.19: `minecraft/worldgen/noise/offset.json`. 1.18: `worldgen/minecraft/worldgen/...`.
        for root in [reports.to_owned(), reports.join("worldgen")] {
            for (space, dir) in folders(&root) {
                for folder in WANTED {
                    let path = dir.join(folder.trim_end_matches('/'));
                    for (name, value) in json_files(&path) {
                        self.files.insert(format!("{folder}{space}:{name}"), value);
                    }
                }
                for (name, value) in json_files(&dir.join("dimension")) {
                    let name = name.trim_start_matches("the_");
                    let source = &value["generator"]["biome_source"];
                    self.add_biomes(&format!("{space}:{name}"), source);
                }
            }
        }
    }

    fn add_biomes(&mut self, name: &str, source: &Value) {
        let list = source["biomes"].as_array().into_iter().flatten();
        let rules: Vec<Rule> = list.filter_map(Rule::read).collect();
        if !rules.is_empty() {
            self.biomes.insert(name.to_owned(), rules);
        }
    }

    fn read_jar(&mut self, path: &Path) -> Result<()> {
        let bad = |what: &dyn fmt::Display| Error::new(format!("{}: {what}", path.display()));
        let file = File::open(path).map_err(|e| bad(&e))?;
        let mut outer = ZipArchive::new(file).map_err(|e| bad(&e))?;
        let inner = outer
            .file_names()
            .find(|name| name.starts_with("META-INF/versions/") && name.ends_with(".jar"))
            .map(str::to_owned);
        let Some(inner) = inner else {
            // 1.17 ve öncesi iç jar kullanmaz; elle verilmiş iç jar da buraya düşer.
            return self.read_data(&mut outer).map_err(|e| bad(&e));
        };
        let entry = outer.by_name(&inner).map_err(|e| bad(&e))?;
        let mut bytes = Vec::with_capacity(entry.size().min(MAX_JAR) as usize);
        entry
            .take(MAX_JAR)
            .read_to_end(&mut bytes)
            .map_err(|e| bad(&e))?;
        let mut inner = ZipArchive::new(Cursor::new(bytes)).map_err(|e| bad(&e))?;
        self.read_data(&mut inner).map_err(|e| bad(&e))
    }

    fn read_data<R: Read + Seek>(
        &mut self,
        jar: &mut ZipArchive<R>,
    ) -> std::result::Result<(), zip::result::ZipError> {
        for index in 0..jar.len() {
            let entry = jar.by_index(index)?;
            let Some(key) = data_key(entry.name()) else {
                continue;
            };
            let mut text = Vec::new();
            entry.take(MAX_JSON).read_to_end(&mut text)?;
            if let Ok(value) = serde_json::from_slice(&text) {
                self.files.insert(key, value);
            }
        }
        Ok(())
    }

    /// 1.18 ve 1.18.1'de yoğunluk işlevleri JSON değil, kodda gömülüdür. İklim ve kaba arazi
    /// 1.18.2 ile aynı olduğu için eksik dosyaları onun biçiminde biz yazarız.
    fn fill_1_18(&mut self) {
        let settings = |key: &String| key.starts_with("worldgen/noise_settings/");
        let keys: Vec<String> = self.files.keys().filter(|k| settings(k)).cloned().collect();
        for key in keys {
            let file = &self.files[&key];
            if file.get("noise_router").is_some() {
                continue;
            }
            let large = file["noise"]["large_biomes"] == json!(true);
            let climate = |name: &str, sized: bool| {
                let suffix = if large && sized { "_large" } else { "" };
                json!({
                    "type": "shifted_noise", "noise": format!("{name}{suffix}"),
                    "xz_scale": 0.25, "y_scale": 0.0, "shift_y": 0.0,
                    "shift_x": { "type": "shift_a", "argument": "offset" },
                    "shift_z": { "type": "shift_b", "argument": "offset" },
                })
            };
            let (continents, erosion) =
                (climate("continentalness", true), climate("erosion", true));
            let ridges = climate("ridge", false);
            let shaper = |spline: &str| {
                json!({
                    "type": "terrain_shaper_spline", "spline": spline,
                    "continentalness": continents, "erosion": erosion, "weirdness": ridges,
                })
            };
            let depth = json!({
                "type": "add", "argument2": shaper("offset"),
                "argument1": {
                    "type": "y_clamped_gradient",
                    "from_y": -64, "to_y": 320, "from_value": 1.5, "to_value": -1.5,
                },
            });
            let jagged = json!({
                "type": "mul", "argument1": shaper("jaggedness"),
                "argument2": {
                    "type": "half_negative",
                    "argument": {
                        "type": "noise", "noise": "jagged", "xz_scale": 1500.0, "y_scale": 0.0,
                    },
                },
            });
            let router = json!({
                "temperature": climate("temperature", true),
                "vegetation": climate("vegetation", true),
                "continents": continents,
                "erosion": erosion,
                "ridges": ridges,
                "depth": depth,
                "final_density": { "type": "add", "argument1": depth, "argument2": jagged },
            });
            if let Some(Value::Object(file)) = self.files.get_mut(&key) {
                file.insert("noise_router".to_owned(), router);
            }
        }
    }
}

/// `data/minecraft/worldgen/noise/offset.json` → `worldgen/noise/minecraft:offset`.
fn data_key(path: &str) -> Option<String> {
    let (space, rest) = path.strip_prefix("data/")?.split_once('/')?;
    let rest = rest.strip_suffix(".json")?;
    let folder = WANTED.iter().find(|folder| rest.starts_with(**folder))?;
    Some(format!("{folder}{space}:{}", &rest[folder.len()..]))
}

fn folders(root: &Path) -> Vec<(String, std::path::PathBuf)> {
    let entries = fs::read_dir(root).into_iter().flatten().flatten();
    entries
        .filter(|entry| entry.path().is_dir())
        .filter_map(|entry| Some((entry.file_name().into_string().ok()?, entry.path())))
        .collect()
}

/// Klasörün altındaki bütün JSON'lar; ad, alt klasörüyle birliktedir (`overworld/depth`).
fn json_files(root: &Path) -> Vec<(String, Value)> {
    let mut found = Vec::new();
    let mut waiting = vec![(String::new(), root.to_owned())];
    while let Some((prefix, dir)) = waiting.pop() {
        for (name, path) in folders(&dir) {
            waiting.push((format!("{prefix}{name}/"), path));
        }
        for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
            let name = entry.file_name().into_string().unwrap_or_default();
            let Some(name) = name.strip_suffix(".json") else {
                continue;
            };
            let text = fs::read(entry.path()).unwrap_or_default();
            if let Ok(value) = serde_json::from_slice(&text) {
                found.push((format!("{prefix}{name}"), value));
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jar_paths_become_keys() {
        assert_eq!(
            data_key("data/minecraft/worldgen/density_function/overworld/depth.json").as_deref(),
            Some("worldgen/density_function/minecraft:overworld/depth")
        );
        assert_eq!(
            data_key("data/mod/tags/worldgen/biome/has_structure/x.json").as_deref(),
            Some("tags/worldgen/biome/mod:has_structure/x")
        );
        assert_eq!(data_key("data/minecraft/worldgen/biome/plains.json"), None);
        assert_eq!(data_key("net/minecraft/Main.class"), None);
    }
}
