//! Bilgisayardaki dosyadan eklenti: seçerek ya da mağazanın sitesinden indirerek (Minecraft'ta
//! CurseForge, Rust'ta uMod ve Codefling).
//!
//! CurseForge'un API'si, uygulamaya konamayacak kişisel bir anahtar ister. Bu yüzden site
//! kullanıcının tarayıcısında açılır, indirmeyi kullanıcı yapar; burada yalnızca İndirilenler
//! klasörüne yeni bir eklenti dosyası geldi mi diye bakılır. Rust mağazalarının nedeni `store.rs`'te.

use std::{
    collections::HashMap,
    env, fs, io,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

use gpui::{AnyElement, Context, IntoElement, PathPromptOptions, div, prelude::*, px};
use slice_proto::{Ask, Software};

use crate::{
    link,
    live::Wait,
    shell::{Field, Shell},
    ui::{bold, c, pill, soft, white},
};

/// Klasöre bu kadar süre bakılır.
const PATIENCE: Duration = Duration::from_secs(30 * 60);
const MOST: u64 = 256 * 1024 * 1024;

type Files = HashMap<PathBuf, (u64, SystemTime)>;

/// İndirilenler'e bakılıyor.
pub struct Watch {
    /// Eski döngü yenisinin işine karışmasın.
    turn: u64,
    since: Instant,
    site: &'static str,
    /// Zaten orada duranlar ve sorulmuş olanlar.
    known: Files,
    last: Files,
}

impl Watch {
    /// Yeni gelen ve iki bakışta da aynı kalan, yani inmesi bitmiş dosya.
    fn arrived(&mut self, now: Files) -> Option<PathBuf> {
        let done = |(path, stamp): &(&PathBuf, &(u64, SystemTime))| {
            stamp.0 > 0
                && self.known.get(*path) != Some(stamp)
                && self.last.get(*path) == Some(stamp)
        };
        let found = now.iter().filter(done).min_by_key(|(_, stamp)| stamp.1);
        let found = found.map(|(path, stamp)| (path.clone(), *stamp));
        self.last = now;
        let (path, stamp) = found?;
        self.known.insert(path.clone(), stamp);
        Some(path)
    }
}

fn downloads() -> Option<PathBuf> {
    if cfg!(windows) {
        return Some(PathBuf::from(env::var_os("USERPROFILE")?).join("Downloads"));
    }
    let home = PathBuf::from(env::var_os("HOME")?);
    let named = if cfg!(target_os = "linux") {
        fs::read_to_string(home.join(".config/user-dirs.dirs")).ok()
    } else {
        None
    };
    // Klasörün adı masaüstünün diline göre değişir.
    let named = named.and_then(|text| {
        let line = text
            .lines()
            .find_map(|l| l.strip_prefix("XDG_DOWNLOAD_DIR="))?;
        let path = line.trim_matches('"');
        Some(match path.strip_prefix("$HOME/") {
            Some(rest) => home.join(rest),
            None => PathBuf::from(path),
        })
    });
    Some(named.unwrap_or_else(|| home.join("Downloads")))
}

/// `ends`: eklenti dosyasının uzantıları.
fn files(folder: &Path, ends: &[&str]) -> io::Result<Files> {
    let mut found = Files::new();
    for entry in fs::read_dir(folder)?.flatten() {
        let path = entry.path();
        if right(&path, ends)
            && let Ok(data) = entry.metadata()
            && data.is_file()
        {
            found.insert(path, (data.len(), data.modified()?));
        }
    }
    Ok(found)
}

fn right(path: &Path, ends: &[&str]) -> bool {
    path.extension()
        .is_some_and(|e| ends.iter().any(|end| e.eq_ignore_ascii_case(end)))
}

/// Dosyayı servisin okuyabileceği yere kopyalar: Mac, İndirilenler'i yalnızca izin verilen
/// programa açar.
fn copied(path: &Path, place: &Path) -> io::Result<PathBuf> {
    let name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    let from = fs::File::open(path)?;
    if from.metadata()?.len() > MOST {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    fs::create_dir_all(place)?;
    let to = place.join(name);
    io::copy(&mut io::Read::take(from, MOST), &mut fs::File::create(&to)?)?;
    Ok(to)
}

/// Önceki açılıştan kalan kopyalar.
pub fn sweep() {
    if let Some(home) = link::home() {
        let _ = fs::remove_dir_all(home.join("gelen"));
    }
}

/// CurseForge'da bu sunucuya uyanların araması.
fn search(software: Software, minecraft: &str, text: &str) -> String {
    let (class, loader) = match software {
        Software::Fabric => ("mc-mods", Some(4)),
        Software::Forge => ("mc-mods", Some(1)),
        Software::NeoForge => ("mc-mods", Some(6)),
        _ => ("bukkit-plugins", None),
    };
    let gate = loader.map(|n: u32| n.to_string());
    let mut parts = vec![("class", class), ("version", minecraft)];
    parts.extend(gate.as_deref().map(|gate| ("gameVersionTypeId", gate)));
    if !text.is_empty() {
        parts.push(("search", text));
    }
    ask_address("https://www.curseforge.com/minecraft/search", &parts)
}

/// Sorgusu olan adres; değerler kaçışlanır.
pub fn ask_address(page: &str, parts: &[(&str, &str)]) -> String {
    let mut url = page.to_owned();
    for (i, (key, value)) in parts.iter().enumerate() {
        url.push(if i == 0 { '?' } else { '&' });
        url.push_str(key);
        url.push('=');
        for byte in value.bytes() {
            if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
                url.push(byte as char);
            } else {
                url.push_str(&format!("%{byte:02X}"));
            }
        }
    }
    url
}

impl Shell {
    pub fn plugin_files(&self) -> &'static [&'static str] {
        if self.on_rust() {
            &["cs", "zip"]
        } else {
            &["jar"]
        }
    }

    pub fn pick_plugin(&mut self, cx: &mut Context<Self>) {
        let ends = self.plugin_files();
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Dosyayı seç".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let right = right(&path, ends);
            let _ = this.update(cx, |this, cx| {
                if right {
                    this.bring(path, cx);
                } else {
                    this.tell(format!(
                        "Eklenti dosyası .{} uzantılıdır",
                        ends.join(" ya da .")
                    ));
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Dosyayı servise okutur; kullanıcı görüp onaylayınca eklenir.
    fn bring(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let Some(live) = &mut self.live else { return };
        let (Some(server), Some(home)) = (live.current.clone(), link::home()) else {
            return;
        };
        live.mods.busy = true;
        self.turn_file += 1;
        let place = home.join("gelen").join(self.turn_file.to_string());
        let copy = cx.background_spawn(async move { copied(&path, &place) });
        cx.spawn(async move |this, cx| {
            let copy = copy.await;
            let _ = this.update(cx, |this, cx| {
                let Some(live) = &mut this.live else { return };
                live.mods.busy = false;
                match copy {
                    Ok(path) if live.current.as_ref() == Some(&server) => {
                        this.ask_file(path);
                    }
                    Ok(_) => {}
                    Err(e) => this.tell(format!("Dosya okunamadı: {e}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Bizim klasörümüzdeki dosyayı servise okutur; içindekiler gösterilip sorulur.
    pub fn ask_file(&mut self, path: PathBuf) {
        let Some(live) = &mut self.live else { return };
        let Some(server) = live.current.clone() else {
            return;
        };
        live.mods.path = Some(path.clone());
        let inside = None;
        live.ask(
            Ask::ReadPlugin {
                server,
                path,
                inside,
            },
            Wait::PluginFile,
        );
    }

    pub fn asking_file(&self) -> bool {
        let live = self.live.as_ref();
        live.is_some_and(|l| l.mods.asking() || l.plugins.work.is_some())
    }

    pub fn curseforge_address(&self) -> Option<String> {
        let text = self.text(Field::Plugin).trim();
        let server = self.live.as_ref()?.server()?;
        Some(search(server.software, &server.minecraft, text))
    }

    /// Uygulamanın içinde; olmuyorsa tarayıcıda.
    fn browse_curseforge(&mut self, cx: &mut Context<Self>) {
        if !self.open_web(true, cx)
            && let Some(url) = self.curseforge_address()
        {
            self.browse("CurseForge", url, cx);
        }
    }

    pub fn store_address(&self) -> String {
        let mods = self.live.as_ref().map(|l| &l.mods);
        let store = mods.and_then(|m| m.store).unwrap_or_default();
        let kind = mods.and_then(|m| m.installed()).map(|f| f.kind);
        store.address(self.text(Field::Plugin), kind)
    }

    pub fn browse_store(&mut self, cx: &mut Context<Self>) {
        if self.open_web(false, cx) {
            return;
        }
        let store = self.live.as_ref().and_then(|l| l.mods.store);
        let url = self.store_address();
        self.browse(store.unwrap_or_default().site.name(), url, cx);
    }

    /// Adresi açar, inecek dosyayı bekler.
    pub fn browse(&mut self, site: &'static str, url: String, cx: &mut Context<Self>) {
        let ends = self.plugin_files();
        let Some(folder) = downloads() else {
            cx.open_url(&url);
            return;
        };
        self.turn_file += 1;
        let turn = self.turn_file;
        cx.spawn(async move |this, cx| {
            let look = |cx: &mut gpui::AsyncApp| {
                let folder = folder.clone();
                cx.background_spawn(async move { files(&folder, ends) })
            };
            // Önce bakılır: site açılmadan inmiş olanlar sorulmasın.
            let before = look(cx).await;
            let going = this.update(cx, |this, cx| {
                cx.open_url(&url);
                let Some(live) = &mut this.live else {
                    return false;
                };
                let Ok(known) = before else {
                    this.tell(
                        "İndirilenler klasörü okunamadı. İndirince \"Dosyadan ekle\"yi kullan",
                    );
                    return false;
                };
                live.watch = Some(Watch {
                    turn,
                    since: Instant::now(),
                    site,
                    last: known.clone(),
                    known,
                });
                cx.notify();
                true
            });
            if !going.unwrap_or(false) {
                return;
            }
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let now = look(cx).await.unwrap_or_default();
                let going = this.update(cx, |this, cx| {
                    let Some(live) = &mut this.live else {
                        return false;
                    };
                    let asking = live.mods.asking() || live.plugins.work.is_some();
                    let Some(watch) = live.watch.as_mut().filter(|w| w.turn == turn) else {
                        return false;
                    };
                    if watch.since.elapsed() > PATIENCE {
                        live.watch = None;
                        cx.notify();
                        return false;
                    }
                    // Bir dosya sorulurken gelenler sırasını bekler.
                    if !asking && let Some(path) = watch.arrived(now) {
                        this.bring(path, cx);
                    }
                    true
                });
                if !going.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
    }

    /// Modrinth'te olmayanlar için iki yol.
    pub fn other_ways(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .flex_none()
            .gap(px(10.))
            .child(
                pill(
                    "curseforge",
                    "CurseForge'da ara",
                    c(0xF16436),
                    gpui::white(),
                )
                .flex_1()
                .h(px(48.))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.browse_curseforge(cx);
                    cx.notify();
                })),
            )
            .child(
                pill("from-file", "Dosyadan ekle", white(0.16), gpui::white())
                    .flex_1()
                    .h(px(48.))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.pick_plugin(cx);
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    /// İndirilenler'e bakılırken alttaki şerit.
    pub fn watch_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let site = self.live.as_ref()?.watch.as_ref()?.site;
        let stop = pill("watch-stop", "Bitti", white(0.16), gpui::white())
            .h(px(44.))
            .on_click(cx.listener(|this, _, _, cx| {
                if let Some(live) = &mut this.live {
                    live.watch = None;
                }
                cx.notify();
            }));
        let bar = self
            .glass(22.)
            .relative()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(16.))
            .pl(px(24.))
            .pr(px(10.))
            .py(px(10.))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .child(bold(16., format!("{site} tarayıcında açıldı")))
                    .child(soft(
                        14.5,
                        "Sitede indir. İndirilenler'e gelince burada soracağım.",
                    )),
            )
            .child(div().relative().child(stop));
        Some(bar.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_finished_new_download_is_asked_once() {
        let at = SystemTime::UNIX_EPOCH;
        let files = |list: &[(&str, u64)]| -> Files {
            let one = |(name, size): &(&str, u64)| (PathBuf::from(name), (*size, at));
            list.iter().map(one).collect()
        };
        let known = files(&[("eski.jar", 5)]);
        let mut watch = Watch {
            turn: 1,
            since: Instant::now(),
            site: "CurseForge",
            last: known.clone(),
            known,
        };
        assert_eq!(watch.arrived(files(&[("eski.jar", 5)])), None);
        // Yarım inen dosya büyürken sorulmaz.
        assert_eq!(
            watch.arrived(files(&[("eski.jar", 5), ("yeni.jar", 0)])),
            None
        );
        assert_eq!(
            watch.arrived(files(&[("eski.jar", 5), ("yeni.jar", 3)])),
            None
        );
        assert_eq!(
            watch.arrived(files(&[("eski.jar", 5), ("yeni.jar", 9)])),
            None
        );
        let done = files(&[("eski.jar", 5), ("yeni.jar", 9)]);
        assert_eq!(watch.arrived(done.clone()), Some("yeni.jar".into()));
        assert_eq!(watch.arrived(done), None);
    }

    #[test]
    fn the_site_opens_for_this_server() {
        let url = search(Software::NeoForge, "1.21.1", "çok & güzel");
        assert_eq!(
            url,
            "https://www.curseforge.com/minecraft/search?class=mc-mods&version=1.21.1\
             &gameVersionTypeId=6&search=%C3%A7ok%20%26%20g%C3%BCzel"
        );
        let url = search(Software::Paper, "1.21.1", "");
        assert!(
            url.ends_with("class=bukkit-plugins&version=1.21.1"),
            "{url}"
        );
    }
}
