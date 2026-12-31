//! Rust eşyalarının simgeleri.
//!
//! Sunucunun dosyalarında eşya resmi yoktur. Bu bilgisayarda Rust oyunu kuruluysa resimler oradan
//! okunur ve hiçbir şey inmez. Değilse yalnızca ekranda görünen eşya, Carbon'un açık adresinden
//! (`Sources::rust_items`) iner ve küçültülüp saklanır: hepsi 250 MB tutar, topluca indirilmez.
//! Resimler Facepunch'ındır; repoya ve kurulum paketine konmaz.

use std::{
    env, fs,
    path::{Path, PathBuf},
};

use image::RgbaImage;
use slice_proto::icons::{self, Icon, Rest};

use crate::{
    iconpack::{self, Pack},
    itemlist::valid_short,
    items::Items,
    service::Service,
};

/// Oyunun kendi resimleri 512 pikseldir.
pub const SIDE: u32 = 64;
const GAME: &str = "steamapps/common/Rust/Bundles/items";

/// Steam'in olağan yerleri.
fn steams() -> Vec<PathBuf> {
    let var = |name: &str| env::var_os(name).map(PathBuf::from);
    let mut all = Vec::new();
    if cfg!(windows) {
        let programs = ["ProgramFiles(x86)", "ProgramFiles"];
        all.extend(
            programs
                .iter()
                .filter_map(|name| Some(var(name)?.join("Steam"))),
        );
        // Başka diske kurulan kitaplıklar; asıl liste `libraryfolders.vdf`'dedir.
        all.extend(('C'..='H').map(|disk| PathBuf::from(format!("{disk}:\\SteamLibrary"))));
    } else if let Some(home) = var("HOME") {
        let places = [
            ".local/share/Steam",
            ".steam/steam",
            "Library/Application Support/Steam",
        ];
        all.extend(places.map(|place| home.join(place)));
    }
    all
}

/// `libraryfolders.vdf` içindeki `"path" "D:\\Oyunlar"` satırları.
fn libraries(text: &str) -> Vec<PathBuf> {
    let paths = text.lines().filter_map(|line| {
        let value = line.trim().strip_prefix("\"path\"")?.trim();
        let value = value.strip_prefix('"')?.strip_suffix('"')?;
        Some(PathBuf::from(value.replace("\\\\", "\\")))
    });
    paths.collect()
}

/// Kurulu Rust oyununun eşya resimleri.
fn game_folder(steams: Vec<PathBuf>) -> Option<PathBuf> {
    let more = steams.iter().flat_map(|steam| {
        let text = fs::read_to_string(steam.join("steamapps/libraryfolders.vdf"));
        libraries(&text.unwrap_or_default())
    });
    let more: Vec<PathBuf> = more.collect();
    (steams.into_iter().chain(more))
        .map(|library| library.join(GAME))
        .find(|items| items.join("wood.png").is_file())
}

fn small(path: &Path) -> Option<RgbaImage> {
    Items::picture(&fs::read(path).ok()?)
}

/// Klasördeki bütün `<kısa ad>.png` dosyaları.
fn read_all(folder: &Path) -> Vec<Icon> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    let names: Vec<String> = entries
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let name = name.strip_suffix(".png")?;
            valid_short(name).then(|| name.to_owned())
        })
        .collect();
    iconpack::shared(&names, || {
        |name: &String| {
            let image = small(&folder.join(format!("{name}.png")))?;
            Some(iconpack::icon(name, image, SIDE))
        }
    })
}

impl Service {
    pub(crate) async fn rust_pack(&self) -> Pack {
        let name = "rust".to_owned();
        let Some(turn) = self.begin(&name) else {
            return Pack::Later;
        };
        let kept = self.item_shelf().folder().join("rust-oyun.paket");
        let folder = self.rust_items().folder().to_owned();
        let work = tokio::task::spawn_blocking(move || {
            let _turn = turn;
            let Some(game) = game_folder(steams()) else {
                // Şimdiye kadar görülenler; gerisi görüldükçe tek tek istenir.
                return icons::write(&read_all(&folder), Rest::Ask);
            };
            let changed = |path: &Path| fs::metadata(path).and_then(|about| about.modified()).ok();
            // Oyun güncellenince yeni eşya gelir, klasörün zamanı değişir.
            if changed(&kept) > changed(&game)
                && let Some(bytes) = iconpack::load(&kept)
            {
                return bytes;
            }
            let bytes = icons::write(&read_all(&game), Rest::Ask);
            let _ = kept.parent().map(fs::create_dir_all);
            let _ = iconpack::save(&kept, &bytes);
            bytes
        });
        match tokio::time::timeout(iconpack::PATIENCE, work).await {
            Ok(Ok(bytes)) => Pack::Ready(bytes),
            _ => Pack::Later,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files;

    #[test]
    fn the_installed_game_is_found_in_any_library() {
        let name = format!("slice-steam-{}", files::random_hex(6).unwrap());
        let home = files::Temporary(env::temp_dir().join(name));
        let (steam, other) = (home.0.join("Steam"), home.0.join("Oyunlar"));
        fs::create_dir_all(steam.join("steamapps")).unwrap();
        assert_eq!(game_folder(vec![steam.clone()]), None);
        let list = format!(
            "\"libraryfolders\"\n{{\n\t\"0\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n}}\n",
            other.display().to_string().replace('\\', "\\\\")
        );
        fs::write(steam.join("steamapps/libraryfolders.vdf"), list).unwrap();
        let items = other.join(GAME);
        fs::create_dir_all(&items).unwrap();
        assert_eq!(game_folder(vec![steam.clone()]), None, "resim yok");
        RgbaImage::from_pixel(512, 512, image::Rgba([9, 8, 7, 255]))
            .save(items.join("wood.png"))
            .unwrap();
        fs::write(items.join("wood.json"), "{}").unwrap();
        fs::write(items.join("bozuk.png"), "resim değil").unwrap();
        assert_eq!(game_folder(vec![steam]), Some(items.clone()));
        let all = read_all(&items);
        assert_eq!(all.len(), 1);
        assert_eq!((all[0].name.as_str(), all[0].width), ("wood", 64));
        assert_eq!(all[0].rgba[..4], [9, 8, 7, 255]);
        assert_eq!(
            libraries(r#"  "path"  "D:\\Oyun Kutusu""#),
            [PathBuf::from(r"D:\Oyun Kutusu")]
        );
    }
}
