//! Ayarlar'daki "Dosyalar" sekmesi: durumu ve servisle işleri. Çizimi `filedraw.rs`'tedir.

use std::{collections::VecDeque, path::PathBuf};

use gpui::{Context, Entity, PathPromptOptions, SharedString, Window, prelude::*};
use slice_proto::{Ask, FileItem, Game, Reply, ServerId, TrashItem};

use crate::{
    editor::{Editor, Told},
    game::Tab,
    link,
    live::{Status, Wait},
    shell::{Field, Page, Shell},
    sound::{self, Sound},
};

/// Kaydedilmemiş değişiklik sorulduktan sonra yapılacak iş.
#[derive(Clone, Debug, PartialEq)]
pub enum Next {
    Open(String),
    Close,
    /// Diskteki hâlini aç.
    Reload,
    Server(ServerId),
    Quit,
}

/// Ad kutusu ne için açık?
#[derive(Clone, Debug, PartialEq)]
pub enum Naming {
    File,
    Folder,
    /// Adı değişecek yol.
    Rename(String),
}

/// Servisten beklenen değişiklik.
#[derive(Clone, Debug, PartialEq)]
pub enum Work {
    New,
    Folder,
    Rename(String),
    Delete(String),
    Bring,
    Unzip,
    Untrash,
    Empty,
}

pub struct Open {
    pub path: String,
    pub stamp: String,
    pub locked: Option<String>,
    /// Kaydedilmek üzere yollanan metin.
    pub sent: Option<String>,
    /// Dosya diskte de değişti.
    pub stale: bool,
    /// Bu açılışta kaydedildi; açık sunucuda yeniden başlatmayı bekliyor olabilir.
    pub saved: bool,
}

/// Servisten gelip ekranı bekleyen dosya; açmak için pencerenin bağlamı gerekir.
struct Arrived {
    path: String,
    text: String,
    stamp: String,
    locked: Option<String>,
    quiet: bool,
}

#[derive(Default)]
pub struct Files {
    pub server: Option<ServerId>,
    pub folder: String,
    pub list: Option<Vec<FileItem>>,
    pub more: bool,
    /// Aranan yazı ve bulunanlar.
    pub asked: String,
    pub typed: (String, u32),
    pub found: Option<Vec<FileItem>>,
    /// Düzenleyicide açılmayan seçili dosya.
    pub picked: Option<FileItem>,
    pub open: Option<Open>,
    pub editor: Option<Entity<Editor>>,
    pub dirty: bool,
    arrived: Vec<Arrived>,
    pub naming: Option<Naming>,
    pub leaving: Option<Next>,
    /// Kaydedince yapılacak.
    pub then: Option<Next>,
    pub trash: Option<Vec<TrashItem>>,
    pub emptying: bool,
    pub busy: Option<SharedString>,
    pub queue: VecDeque<PathBuf>,
    /// Aynı adlısı olan, onay bekleyen dosya.
    pub replacing: Option<PathBuf>,
    /// Mac'te getirilen dosyanın geçici kopyası.
    pub copy: Option<PathBuf>,
    pub finding: bool,
    /// Sıradaki çizimde odak: 0 düzenleyici, 1 bul kutusu, 2 ad kutusu.
    pub focus: Option<u8>,
    pub quit: bool,
}

impl Files {
    /// Bu sunucuya geçilir. Aynısıysa bağlantı kopup gelmiştir: yazılanlar ve açık dosya durur,
    /// yalnız yanıtı artık gelmeyecek işler bırakılır.
    pub fn serve(&mut self, id: &ServerId) {
        if self.server.as_ref() != Some(id) {
            self.clear();
            self.server = Some(id.clone());
            return;
        }
        if let Some(open) = &mut self.open {
            open.sent = None;
        }
        self.asked.clear();
        self.then = None;
        self.busy = None;
        self.queue.clear();
        self.copy = None;
    }

    /// Sunucu değişince; düzenleyicinin kendisi yeniden kullanılır.
    pub fn clear(&mut self) {
        *self = Self {
            editor: self.editor.take(),
            ..Self::default()
        };
    }
}

pub fn name_of(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}
pub fn above(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(above, _)| above)
}
pub fn join(folder: &str, name: &str) -> String {
    if folder.is_empty() {
        name.to_owned()
    } else {
        format!("{folder}/{name}")
    }
}
/// `path`, `old`'un kendisi ya da içindeyse yeni yolu.
fn follow(path: &str, old: &str, new: &str) -> Option<String> {
    let rest = path.strip_prefix(old)?;
    (rest.is_empty() || rest.starts_with('/')).then(|| format!("{new}{rest}"))
}

/// Boş ekranda önerilenler.
pub fn favorites(game: Game) -> &'static [&'static str] {
    match game {
        Game::Minecraft => &[
            "server.properties",
            "ops.json",
            "whitelist.json",
            "spigot.yml",
            "config/paper-global.yml",
            "config/paper-world-defaults.yml",
        ],
        Game::Rust => &[
            "server/dunya/cfg/server.cfg",
            "server/dunya/cfg/users.cfg",
            "server/dunya/cfg/bans.cfg",
            "carbon/config.json",
        ],
    }
}

impl Shell {
    pub fn files_open(&self) -> bool {
        self.page == Page::Settings
            && self.real()
            && self.live.as_ref().is_some_and(|l| l.tab == Tab::Files)
    }

    pub fn file_ask(&mut self, ask: impl FnOnce(ServerId) -> Ask, wait: Wait) {
        if let Some(live) = &mut self.live
            && let Some(server) = live.current.clone()
        {
            live.ask(ask(server), wait);
        }
    }

    pub fn file_work(&mut self, told: &'static str, ask: impl FnOnce(ServerId) -> Ask, work: Work) {
        if self.files.busy.is_none() {
            self.files.busy = Some(told.into());
            self.file_ask(ask, Wait::FileWork(work));
        }
    }

    pub fn list_files(&mut self) {
        let folder = self.files.folder.clone();
        let asking = |w: &Wait| matches!(w, Wait::Files(f) if *f == folder);
        if self
            .live
            .as_ref()
            .is_some_and(|l| l.waits.values().any(asking))
        {
            return;
        }
        let wait = Wait::Files(folder.clone());
        self.file_ask(|server| Ask::Files { server, folder }, wait);
    }

    pub fn enter_folder(&mut self, folder: String) {
        if self.files.folder != folder {
            self.files.folder = folder;
            self.files.list = None;
        }
        self.files.found = None;
        self.files.asked.clear();
        self.files.trash = None;
        self.files.picked = None;
        self.files.naming = None;
        self.take_text(Field::FileSearch);
        self.list_files();
    }

    fn read_file(&mut self, path: String, quiet: bool) {
        let wait = Wait::FileRead(path.clone(), quiet);
        self.file_ask(|server| Ask::ReadFile { server, path }, wait);
    }

    /// Kaydedilmemiş değişiklik varsa önce sorar.
    pub fn leave_file(&mut self, next: Next, cx: &mut Context<Self>) {
        if self.files.dirty {
            self.files.leaving = Some(next);
            self.page = Page::Settings;
            if let Some(live) = &mut self.live {
                live.tab = Tab::Files;
            }
        } else {
            self.go_next(next);
        }
        cx.notify();
    }

    /// Sunucu değişmeden önce; bağlam gerekmez. `false`: kullanıcının kararı bekleniyor.
    pub fn may_switch(&mut self, id: &ServerId) -> bool {
        let live = self.live.as_mut().filter(|l| l.current.is_some());
        let Some(live) = live.filter(|_| self.files.dirty) else {
            return true;
        };
        live.tab = Tab::Files;
        self.files.leaving = Some(Next::Server(id.clone()));
        self.picker = false;
        self.page = Page::Settings;
        false
    }

    pub fn go_next(&mut self, next: Next) {
        self.files.leaving = None;
        self.files.then = None;
        self.files.dirty = false;
        match next {
            Next::Open(path) => self.read_file(path, false),
            Next::Close => self.files.open = None,
            Next::Reload => {
                if let Some(path) = self.files.open.as_ref().map(|open| open.path.clone()) {
                    self.read_file(path, false);
                }
            }
            Next::Server(id) => self.open_server(id),
            Next::Quit => self.files.quit = true,
        }
    }

    pub fn save_file(&mut self, cx: &mut Context<Self>) {
        let (Some(open), Some(editor)) = (&mut self.files.open, &self.files.editor) else {
            return;
        };
        if open.sent.is_some() || open.locked.is_some() || !self.files.dirty {
            return;
        }
        let text = editor.read(cx).sheet.text();
        open.sent = Some(text.clone());
        let (path, stamp) = (open.path.clone(), Some(open.stamp.clone()));
        self.file_ask(
            |server| Ask::SaveFile {
                server,
                path,
                text,
                stamp,
            },
            Wait::FileSaved,
        );
        cx.notify();
    }

    /// Bu sayfanın yanıtları.
    pub fn file_answered(&mut self, wait: Wait, reply: Reply) {
        match (reply, wait) {
            (Reply::Files { files, more, .. }, Wait::Files(folder)) => {
                if folder == self.files.folder {
                    self.files.list = Some(files);
                    self.files.more = more;
                }
            }
            (Reply::Files { files, more, .. }, Wait::FilesFound(text)) => {
                if text == self.files.asked {
                    self.files.found = Some(files);
                    self.files.more = more;
                }
            }
            (
                Reply::File {
                    path,
                    text,
                    stamp,
                    locked,
                },
                Wait::FileRead(_, quiet),
            ) => self.files.arrived.push(Arrived {
                path,
                text,
                stamp,
                locked,
                quiet,
            }),
            (Reply::FileSaved { stamp, warning, .. }, Wait::FileSaved) => {
                if let Some(open) = &mut self.files.open {
                    open.stamp = stamp;
                    open.stale = false;
                    open.saved = true;
                }
                sound::play(if warning.is_some() {
                    Sound::Fail
                } else {
                    Sound::On
                });
                if let Some(warning) = warning {
                    self.tell(warning);
                }
                self.files.arrived.push(Arrived {
                    path: String::new(),
                    text: String::new(),
                    stamp: String::new(),
                    locked: None,
                    quiet: true,
                });
                self.list_files();
            }
            (Reply::Trash { items }, Wait::Trash) => {
                if self.files.trash.is_some() {
                    self.files.trash = Some(items);
                }
            }
            (reply, Wait::FileWork(work)) => {
                self.files.busy = None;
                self.worked(work, reply);
            }
            _ => {}
        }
    }

    fn worked(&mut self, work: Work, reply: Reply) {
        let path = match reply {
            Reply::FilePlace { path } | Reply::FileSaved { path, .. } => path,
            _ => String::new(),
        };
        match work {
            Work::New => {
                self.files.naming = None;
                self.list_files();
                self.read_file(path, false);
            }
            Work::Folder | Work::Unzip => self.enter_folder(path),
            Work::Rename(old) => {
                self.files.naming = None;
                if let Some(open) = &mut self.files.open
                    && let Some(new) = follow(&open.path, &old, &path)
                {
                    open.path = new;
                }
                if let Some(new) = follow(&self.files.folder, &old, &path) {
                    self.files.folder = new;
                }
                self.files.picked = None;
                self.files.found = None;
                self.files.asked.clear();
                self.list_files();
            }
            Work::Delete(old) => {
                let gone = |path: &str| follow(path, &old, "").is_some();
                if self
                    .files
                    .open
                    .as_ref()
                    .is_some_and(|open| gone(&open.path))
                {
                    self.files.open = None;
                    self.files.dirty = false;
                }
                self.files.picked = None;
                if let Some(found) = &mut self.files.found {
                    found.retain(|item| !gone(&item.path));
                }
                self.tell("Çöpe taşındı. Çöpten geri alabilirsin");
                if gone(&self.files.folder) {
                    self.enter_folder(above(&old).to_owned());
                } else {
                    self.list_files();
                }
            }
            Work::Bring => {
                if let Some(copy) = self.files.copy.take() {
                    let _ = std::fs::remove_file(copy);
                }
                self.tell(format!("{} getirildi", name_of(&path)));
                self.list_files();
            }
            Work::Untrash => {
                self.tell("Eski yerine konuldu");
                // Açık dosyanın eski hâline dönüldüyse yenisi okunur.
                let same = self
                    .files
                    .open
                    .as_ref()
                    .is_some_and(|open| open.path == path);
                if same && !self.files.dirty {
                    self.read_file(path, false);
                }
                self.files.list = None;
                self.list_files();
                self.file_ask(|server| Ask::Trash { server }, Wait::Trash);
            }
            Work::Empty => {
                self.files.emptying = false;
                self.file_ask(|server| Ask::Trash { server }, Wait::Trash);
            }
        }
    }

    fn is_missing_favorite(&self, path: &str) -> bool {
        let all = [Game::Minecraft, Game::Rust]
            .into_iter()
            .flat_map(favorites);
        let server = self.live.as_ref().and_then(|l| l.current.as_ref());
        let place = link::home().zip(server).map(|(home, server)| {
            let root = home.join("servers").join(&server.0);
            path.split('/').fold(root, |at, part| at.join(part))
        });
        all.into_iter().any(|one| *one == path) && place.is_some_and(|place| !place.exists())
    }

    /// İstek olmadı. `true`: mesaj kullanıcıya gösterilsin.
    pub fn file_failed(&mut self, wait: &Wait) -> bool {
        match wait {
            Wait::Files(folder) => {
                // Klasör silinmiş olabilir; bir üsttekine dönülür.
                if *folder == self.files.folder && !folder.is_empty() {
                    self.enter_folder(above(folder).to_owned());
                } else if self.files.list.is_none() {
                    self.files.list = Some(Vec::new());
                }
                false
            }
            Wait::FilesFound(_) => {
                self.files.found = Some(Vec::new());
                false
            }
            Wait::FileRead(path, true) => {
                let open = self.files.open.as_mut().filter(|open| open.path == *path);
                if let Some(open) = open {
                    open.stale = true;
                }
                false
            }
            Wait::FileSaved => {
                if let Some(open) = &mut self.files.open {
                    open.sent = None;
                }
                self.files.then = None;
                true
            }
            Wait::FileWork(_) => {
                self.files.busy = None;
                self.files.queue.clear();
                if let Some(copy) = self.files.copy.take() {
                    let _ = std::fs::remove_file(copy);
                }
                true
            }
            // Önerilen dosya henüz oluşmamış olabilir.
            Wait::FileRead(path, _) if self.is_missing_favorite(path) => {
                self.tell(if name_of(path) == "server.cfg" {
                    "Bu dosya henüz yok. server/dunya/cfg klasöründe \"Yeni dosya\" ile açabilirsin"
                } else {
                    "Bu dosya henüz yok. Sunucu açılınca kendisi oluşturur"
                });
                false
            }
            Wait::FileRead(..) => true,
            _ => false,
        }
    }

    /// Saniyede 30 kez; gelen dosyaları açar, listeyi taze tutar.
    pub fn files_tick(&mut self, frame: u32, cx: &mut Context<Self>) {
        for new in std::mem::take(&mut self.files.arrived) {
            self.arrive(new, cx);
        }
        if !self.files_open() {
            return;
        }
        let online = self
            .live
            .as_ref()
            .is_some_and(|l| l.status == Status::Online);
        if !online {
            return;
        }
        if self.files.list.is_none() || frame.is_multiple_of(120) {
            self.list_files();
        }
        if frame.is_multiple_of(150)
            && let Some(open) = self.files.open.as_ref().filter(|open| open.sent.is_none())
        {
            self.read_file(open.path.clone(), true);
        }
        let text = self.text(Field::FileSearch).trim().to_owned();
        if self.files.typed.0 != text {
            self.files.typed = (text.clone(), 0);
        }
        self.files.typed.1 += 1;
        if text.is_empty() {
            self.files.found = None;
            self.files.asked.clear();
        } else if self.files.typed.1 > 8 && self.files.asked != text {
            self.files.asked.clone_from(&text);
            let wait = Wait::FilesFound(text.clone());
            self.file_ask(|server| Ask::FindFiles { server, text }, wait);
        }
        if self.files.finding
            && let Some(editor) = self.files.editor.clone()
        {
            let needle = self.text(Field::Find).to_owned();
            editor.update(cx, |editor, cx| {
                editor.seek(&needle);
                cx.notify();
            });
        }
        if self.files.busy.is_none() && self.files.replacing.is_none() {
            self.bring_next(cx);
        }
    }

    fn arrive(&mut self, new: Arrived, cx: &mut Context<Self>) {
        let editor = match &self.files.editor {
            Some(editor) => editor.clone(),
            None => {
                let editor = cx.new(Editor::new);
                cx.subscribe(&editor, |this, editor, told, cx| {
                    match told {
                        Told::Changed => this.files.dirty = editor.read(cx).sheet.dirty(),
                        Told::Save => this.save_file(cx),
                        Told::Find => {
                            this.files.finding = true;
                            this.files.focus = Some(1);
                        }
                    }
                    cx.notify();
                })
                .detach();
                self.files.editor = Some(editor.clone());
                editor
            }
        };
        if new.path.is_empty() {
            // Kayıt bitti. O arada yazılanlar hâlâ kaydedilmemiştir.
            let sent = self.files.open.as_mut().and_then(|open| open.sent.take());
            editor.update(cx, |editor, cx| {
                if sent.is_some_and(|sent| sent == editor.sheet.text()) {
                    editor.sheet.mark_saved();
                }
                cx.notify();
            });
            self.files.dirty = editor.read(cx).sheet.dirty();
            if let Some(next) = self.files.then.take().filter(|_| !self.files.dirty) {
                self.go_next(next);
            }
            return;
        }
        if new.quiet {
            let Some(open) = &mut self.files.open else {
                return;
            };
            if open.path != new.path || open.sent.is_some() {
                return;
            }
            let (locked, moved) = (new.locked.is_some(), open.stamp != new.stamp);
            // Yanıtı yolda kaybolan kendi kaydımız olabilir.
            if moved && self.files.dirty && editor.read(cx).sheet.text() == new.text {
                editor.update(cx, |editor, _| editor.sheet.mark_saved());
                self.files.dirty = false;
            }
            open.locked = new.locked;
            open.stale = moved && self.files.dirty;
            if moved && !self.files.dirty {
                open.stamp = new.stamp;
            }
            let fresh = (moved && !self.files.dirty).then_some(new.text);
            editor.update(cx, |editor, cx| {
                editor.locked = locked;
                if let Some(text) = fresh {
                    editor.reload(&text);
                }
                cx.notify();
            });
            return;
        }
        // Çok uzun tek satır (sıkıştırılmış JSON) her karede yeniden dizilir, ekranı dondurur.
        if new.text.split('\n').any(|line| line.len() > 20_000) {
            self.tell("Bu dosyanın satırları çok uzun, burada düzenlenemez");
            return;
        }
        let locked = new.locked.is_some();
        editor.update(cx, |editor, cx| {
            editor.open(name_of(&new.path), &new.text, locked);
            cx.notify();
        });
        self.take_text(Field::Find);
        self.files.finding = false;
        self.files.dirty = false;
        self.files.picked = None;
        self.files.focus = Some(0);
        self.files.open = Some(Open {
            path: new.path,
            stamp: new.stamp,
            locked: new.locked,
            sent: None,
            stale: false,
            saved: false,
        });
        cx.notify();
    }

    /// Bekleyen odak ve kapanış; pencere ister.
    pub fn files_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.files.quit) {
            window.remove_window();
            return;
        }
        match self.files.focus.take() {
            Some(0) => {
                if let Some(editor) = &self.files.editor {
                    window.focus(&editor.read(cx).focus.clone(), cx);
                }
            }
            Some(1) => self.focus_field(Field::Find, window, cx),
            Some(_) => self.focus_field(Field::FileName, window, cx),
            None => {}
        }
    }

    /// Ad kutusunda Enter.
    pub fn file_named(&mut self) {
        let name = self.text(Field::FileName).trim().to_owned();
        let Some(naming) = self.files.naming.clone().filter(|_| !name.is_empty()) else {
            return;
        };
        let path = join(&self.files.folder, &name);
        match naming {
            Naming::File => self.file_work(
                "Dosya açılıyor",
                |server| Ask::SaveFile {
                    server,
                    path,
                    text: String::new(),
                    stamp: None,
                },
                Work::New,
            ),
            Naming::Folder => self.file_work(
                "Klasör açılıyor",
                |server| Ask::MakeFolder { server, path },
                Work::Folder,
            ),
            Naming::Rename(old) => {
                let path = old.clone();
                self.file_work(
                    "Adı değişiyor",
                    |server| Ask::RenameFile { server, path, name },
                    Work::Rename(old),
                );
            }
        }
    }

    /// Bul kutusunda Enter.
    pub fn next_hit(&mut self, back: bool, cx: &mut Context<Self>) {
        if let Some(editor) = &self.files.editor {
            editor.update(cx, |editor, cx| {
                editor.next_hit(back);
                cx.notify();
            });
        }
    }

    pub fn name_box(&mut self, naming: Naming) {
        self.texts[Field::FileName as usize] = match &naming {
            Naming::Rename(path) => name_of(path).to_owned(),
            _ => String::new(),
        };
        self.files.naming = Some(naming);
        self.files.focus = Some(2);
    }

    pub fn pick_files(&mut self, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Getir".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = chosen.await {
                let _ = this.update(cx, |this, cx| {
                    this.files.queue.extend(paths);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn bring_next(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.files.queue.pop_front() else {
            return;
        };
        if path.is_dir() {
            self.tell("Klasörü zip yapıp getir, burada açabilirsin");
            return;
        }
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase();
        let list = self.files.list.as_deref().unwrap_or_default();
        if list
            .iter()
            .any(|item| name_of(&item.path).to_lowercase() == name)
        {
            self.files.replacing = Some(path);
            cx.notify();
        } else {
            self.bring_file(path, false, cx);
        }
    }

    pub fn bring_file(&mut self, path: PathBuf, replace: bool, cx: &mut Context<Self>) {
        let folder = self.files.folder.clone();
        // Mac, İndirilenler gibi klasörleri yalnızca kullanıcının seçtiği programa açar; servis
        // okuyamaz. Kopyayı uygulama alır.
        if !cfg!(target_os = "macos") {
            return self.file_work(
                "Dosya getiriliyor",
                |server| Ask::BringFile {
                    server,
                    folder,
                    from: path,
                    replace,
                },
                Work::Bring,
            );
        }
        let (Some(home), Some(name)) = (link::home(), path.file_name().map(ToOwned::to_owned))
        else {
            return;
        };
        self.turn_file += 1;
        self.files.busy = Some("Dosya getiriliyor".into());
        let place = home.join("gelen").join(self.turn_file.to_string());
        let copied = cx.background_spawn(async move {
            std::fs::create_dir_all(&place)?;
            let to = place.join(name);
            std::fs::copy(&path, &to)?;
            std::io::Result::Ok(to)
        });
        cx.spawn(async move |this, cx| {
            let copied = copied.await;
            let _ = this.update(cx, |this, cx| {
                this.files.busy = None;
                match copied {
                    Ok(from) => {
                        this.files.copy = Some(from.clone());
                        this.file_work(
                            "Dosya getiriliyor",
                            |server| Ask::BringFile {
                                server,
                                folder,
                                from,
                                replace,
                            },
                            Work::Bring,
                        );
                    }
                    Err(e) => this.tell(format!("Dosya okunamadı: {e}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn reveal(&self, path: &str, cx: &mut Context<Self>) {
        let server = self.live.as_ref().and_then(|l| l.current.as_ref());
        if let (Some(home), Some(server)) = (link::home(), server) {
            let root = home.join("servers").join(&server.0);
            cx.reveal_path(&path.split('/').fold(root, |at, part| at.join(part)));
        }
    }

    pub fn delete_file(&mut self, path: String) {
        let work = Work::Delete(path.clone());
        self.file_work(
            "Çöpe taşınıyor",
            |server| Ask::DeleteFile { server, path },
            work,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renames_and_deletes_follow_the_path() {
        assert_eq!(
            follow("a/b/c.yml", "a/b", "a/x").as_deref(),
            Some("a/x/c.yml")
        );
        assert_eq!(follow("a/b", "a/b", "a/x").as_deref(), Some("a/x"));
        assert_eq!(follow("a/bc", "a/b", "a/x"), None);
        assert_eq!(
            (above("a/b/c"), name_of("a/b/c"), above("c")),
            ("a/b", "c", "")
        );
    }
}
