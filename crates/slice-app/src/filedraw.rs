//! "Dosyalar" sekmesinin çizimi; durumu ve işleri `filepage.rs`'tedir.

use gpui::{
    AnyElement, Context, Div, Entity, ExternalPaths, FontWeight, IntoElement, SharedString,
    Stateful, Window, div, prelude::*, px,
};
use slice_proto::{Ask, FileItem, Game, State};

use crate::{
    editor::Editor,
    filepage::{Naming, Next, Open, Work, above, favorites, join, name_of},
    icons::icon,
    live::Wait,
    motion::rise,
    shell::{Field, Shell},
    sound::Taps,
    ui::{AMBER, LIME, RED, bold, c, pill, round, soft, tip, white},
};

const REVEAL: &str = if cfg!(target_os = "macos") {
    "Finder'da göster"
} else if cfg!(windows) {
    "Gezgin'de göster"
} else {
    "Klasöründe göster"
};

fn weight(bytes: u64) -> String {
    let text = match bytes {
        0..1024 => return format!("{bytes} bayt"),
        1024..1_048_576 => format!("{:.0} KB", bytes as f64 / 1024.0),
        1_048_576..1_073_741_824 => format!("{:.1} MB", bytes as f64 / 1_048_576.0),
        _ => format!("{:.1} GB", bytes as f64 / 1_073_741_824.0),
    };
    text.replace('.', ",").replace(",0 ", " ")
}

fn date(ms: u64) -> String {
    const MONTHS: [&str; 12] = [
        "Oca", "Şub", "Mar", "Nis", "May", "Haz", "Tem", "Ağu", "Eyl", "Eki", "Kas", "Ara",
    ];
    let zone = jiff::tz::TimeZone::system();
    let at = jiff::Timestamp::from_millisecond(ms as i64).unwrap_or_default();
    let at = at.to_zoned(zone.clone());
    let clock = format!("{:02}.{:02}", at.hour(), at.minute());
    let now = jiff::Timestamp::now().to_zoned(zone);
    let month = MONTHS[at.month() as usize - 1];
    if at.date() == now.date() {
        format!("bugün {clock}")
    } else if at.year() == now.year() {
        format!("{} {month} {clock}", at.day())
    } else {
        format!("{} {month} {}", at.day(), at.year())
    }
}

/// Bilinen dosyaların ne işe yaradığı.
fn about(path: &str) -> Option<&'static str> {
    let name = name_of(path);
    let top = path.split('/').next().unwrap_or(path);
    let known = match name {
        "server.properties" => "Sunucunun ana ayarları: port, kişi sayısı, zorluk, görüş uzaklığı",
        "ops.json" | "ops.txt" => "Yetkililer. Ayarlar'daki Yetkililer kartı da bunu yazar",
        "whitelist.json" | "white-list.txt" => "İzin listesi: davetli sunucuya girebilenler",
        "banned-players.json" | "banned-players.txt" => "Yasaklanan oyuncular",
        "banned-ips.json" | "banned-ips.txt" => "Yasaklanan ağ adresleri",
        "usercache.json" => "Görülen oyuncuların adları. Oyun kendisi yazar",
        "bukkit.yml" => "Bukkit ayarları: canavar sınırları, doğma sıklığı",
        "spigot.yml" => "Spigot ayarları: iletiler, büyüme hızı, varlık uzaklıkları",
        "paper-global.yml" => "Paper'ın bütün sunucu için ayarları",
        "paper-world-defaults.yml" => "Paper'ın dünya ayarları: hile koruması, varlıklar, hız",
        "paper.yml" => "Paper ayarları",
        "commands.yml" => "Komutlara takma ad vermek için",
        "eula.txt" => "Minecraft sözleşmesine verdiğin onay",
        "server-icon.png" => "Oyunun listesinde görünen resim, 64×64",
        "latest.log" => "Sunucunun bu açılıştaki günlüğü",
        "server.cfg" => "Senin Rust ayarların. Oyun her açılışta okur, üstüne yazmaz",
        "serverauto.cfg" => {
            "Oyunun kendisinin yazdığı ayarlar. Elle değiştirme, server.cfg'yi kullan"
        }
        "users.cfg" => "Rust yetkilileri. Ayarlar'daki Yetkililer kartı da bunu yazar",
        "bans.cfg" => "Rust'ta yasaklananlar",
        "level.dat" => "Dünyanın temel bilgileri: tohum, saat, hava",
        "config.json" if top == "carbon" => "Carbon'un kendi ayarları",
        "pack.mcmeta" => "Veri paketinin tanıtımı",
        _ => "",
    };
    if !known.is_empty() {
        return Some(known);
    }
    if path == top {
        return match top {
            "plugins" => Some("Eklentiler ve ayarları"),
            "mods" => Some("Modlar"),
            "config" => Some("Ayar dosyaları"),
            "logs" => Some("Günlükler"),
            "crash-reports" => Some("Çökme raporları"),
            "libraries" | "versions" => Some("Sunucunun çalışması için gereken dosyalar"),
            "world" | "world_nether" | "world_the_end" => Some("Dünya"),
            "server" => Some("Rust dünyası ve ayarları"),
            "carbon" => Some("Carbon: eklentiler, ayarları ve kayıtları"),
            "oxide" => Some("Oxide eklentileri ve ayarları"),
            _ => None,
        };
    }
    match (top, name) {
        ("carbon", "plugins") => Some("Eklentilerin kendisi, .cs"),
        ("carbon", "configs") | ("oxide", "config") => Some("Eklentilerin ayarları"),
        ("server", "cfg") => Some("Rust ayarları"),
        (_, "datapacks") => Some("Veri paketleri"),
        _ => None,
    }
}

/// Kaydettikten sonra ne zaman geçerli olur?
fn applies(path: &str) -> &'static str {
    let own = [
        "ops.json",
        "whitelist.json",
        "banned-players.json",
        "banned-ips.json",
        "usercache.json",
        "users.cfg",
        "bans.cfg",
        "serverauto.cfg",
        "level.dat",
    ];
    if own.contains(&name_of(path)) {
        "Sunucu açıkken bu dosyayı oyun yazar; değişikliğin silinebilir. Kapalıyken düzenle."
    } else if path.starts_with("carbon/plugins/") {
        "Carbon kaydedilen eklentiyi kendiliğinden yeniden yükler."
    } else if path.contains("/datapacks/") {
        "Oyunda /reload yazınca ya da yeniden başlatınca geçerli olur."
    } else {
        "Sunucu açık. Değişiklik yeniden başlatınca geçerli olur."
    }
}

fn glyph(item: &FileItem) -> (&'static str, u32) {
    let name = name_of(&item.path).to_lowercase();
    if item.folder {
        ("folder", 0xFFC83D)
    } else if name.ends_with(".zip") {
        ("file-zip", 0xF2A65A)
    } else if name.ends_with(".jar") {
        ("puzzle-piece", 0xA58BFF)
    } else if item.text {
        ("file-text", 0x8FC7FF)
    } else {
        ("file", 0x9AA196)
    }
}

fn small(id: &'static str, glyph: &'static str, label: &'static str) -> Stateful<Div> {
    round(id, glyph, label, white(0.13))
        .size(px(42.))
        .rounded(px(14.))
}

fn heading(size: f32, text: impl Into<SharedString>) -> Div {
    div()
        .relative()
        .text_size(px(size))
        .line_height(px(size * 1.25))
        .font_weight(FontWeight::BOLD)
        .child(text.into())
}

impl Shell {
    pub fn files_page(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let left = if self.files.trash.is_some() {
            self.trash_card(cx)
        } else {
            self.folder_card(window, cx)
        };
        let right = self
            .glass(28.)
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .child(self.right_card(window, cx));
        div()
            .absolute()
            .top(px(104.))
            .bottom(px(148.))
            .left_0()
            .right_0()
            .px(px(32.))
            .flex()
            .gap(px(16.))
            .child(left)
            .child(right)
            .children(self.leave_card(cx))
            .into_any_element()
    }

    fn crumbs(&self, cx: &mut Context<Self>) -> Div {
        let mut path = String::new();
        let mut steps = vec![(String::new(), "Sunucu".to_owned())];
        for part in self.files.folder.split('/').filter(|part| !part.is_empty()) {
            path = join(&path, part);
            steps.push((path.clone(), part.to_owned()));
        }
        let last = steps.len() - 1;
        // Derin yolda baştaki ve sondaki iki klasör yeter.
        let shown = steps
            .into_iter()
            .enumerate()
            .filter(move |(i, _)| *i == 0 || *i + 2 > last);
        let row = shown.map(|(i, (path, name))| {
            div()
                .flex()
                .items_center()
                .min_w_0()
                .when(i > 0, |d| {
                    d.child(soft(17., if i > 1 && i + 1 == last { "… /" } else { "/" }).px(px(4.)))
                })
                .child(
                    div()
                        .id(("crumb", i))
                        .px(px(7.))
                        .py(px(4.))
                        .rounded(px(10.))
                        .min_w_0()
                        .cursor_pointer()
                        .taps()
                        .hover(|s| s.bg(white(0.14)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.enter_folder(path.clone());
                            cx.notify();
                        }))
                        .child(
                            bold(17., name)
                                .truncate()
                                .when(i != last, |d| d.text_color(white(0.7))),
                        ),
                )
        });
        div()
            .relative()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .overflow_hidden()
            .children(row.collect::<Vec<_>>())
    }

    fn folder_card(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let files = &self.files;
        let inside = !files.folder.is_empty();
        let deep = files.folder.clone();
        let top = div()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .child(self.crumbs(cx))
            .when(inside && files.found.is_none(), |d| {
                let (name, gone) = (deep.clone(), deep.clone());
                d.child(
                    small("folder-name", "pencil-simple", "Bu klasörün adını değiştir").on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.name_box(Naming::Rename(name.clone()));
                            cx.notify();
                        }),
                    ),
                )
                .child(
                    small("folder-gone", "trash", "Bu klasörü çöpe taşı").on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.delete_file(gone.clone());
                            cx.notify();
                        },
                    )),
                )
            })
            .child(
                small("folder-show", "arrow-square-out", REVEAL)
                    .on_click(cx.listener(move |this, _, _, cx| this.reveal(&deep, cx))),
            );
        let blank = || {
            div()
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(10.))
                .h(px(46.))
                .px(px(14.))
                .rounded(px(15.))
                .bg(white(0.12))
                .text_size(px(15.5))
        };
        let search = blank()
            .child(icon("magnifying-glass", 17., white(0.7)))
            .child(self.input(Field::FileSearch, "Bütün klasörlerde ara", window, cx));
        let naming = files.naming.as_ref().map(|naming| {
            let (hint, yes) = match naming {
                Naming::File => ("Yeni dosyanın adı, örneğin not.txt", "Oluştur"),
                Naming::Folder => ("Yeni klasörün adı", "Oluştur"),
                Naming::Rename(_) => ("Yeni ad", "Değiştir"),
            };
            div()
                .relative()
                .flex()
                .flex_none()
                .gap(px(8.))
                .child(blank().flex_1().min_w_0().bg(white(0.2)).child(self.input(
                    Field::FileName,
                    hint,
                    window,
                    cx,
                )))
                .child(
                    pill("name-yes", yes, c(LIME), c(0x10200A))
                        .h(px(46.))
                        .px(px(16.))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.file_named();
                            cx.notify();
                        })),
                )
                .child(
                    small("name-no", "x", "Vazgeç")
                        .size(px(46.))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.files.naming = None;
                            cx.notify();
                        })),
                )
        });
        let list = files.found.as_ref().or(files.list.as_ref());
        let looking = files.found.is_some();
        let rows: Vec<_> = list
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(i, item)| self.file_row(i, item, looking, cx))
            .collect();
        let note = match list {
            None => Some("Okunuyor"),
            Some(_) if !rows.is_empty() => files
                .more
                .then_some("Hepsi sığmadı. Arayarak bulabilirsin."),
            Some(_) if looking => Some("Bu adda bir şey bulunamadı"),
            Some(_) => Some("Bu klasör boş. Dosya sürükleyip bırakabilirsin."),
        };
        let action = |id: &'static str, glyph: &'static str, label: &'static str| {
            div()
                .id(id)
                .flex()
                .flex_1()
                .flex_col()
                .items_center()
                .gap(px(5.))
                .py(px(9.))
                .rounded(px(16.))
                .cursor_pointer()
                .taps()
                .hover(|s| s.bg(white(0.12)))
                .child(icon(glyph, 21., white(0.92)))
                .child(bold(12.5, label))
        };
        let bottom = div()
            .relative()
            .flex()
            .flex_none()
            .gap(px(4.))
            .child(
                action("bring", "upload-simple", "Getir")
                    .tooltip(tip("Bilgisayarından dosya getir"))
                    .on_click(cx.listener(|this, _, _, cx| this.pick_files(cx))),
            )
            .child(
                action("new-file", "file-plus", "Yeni dosya").on_click(cx.listener(
                    |this, _, _, cx| {
                        this.name_box(Naming::File);
                        cx.notify();
                    },
                )),
            )
            .child(
                action("new-folder", "folder-plus", "Yeni klasör").on_click(cx.listener(
                    |this, _, _, cx| {
                        this.name_box(Naming::Folder);
                        cx.notify();
                    },
                )),
            )
            .child(
                action("open-trash", "trash", "Çöp").on_click(cx.listener(|this, _, _, cx| {
                    this.files.trash = Some(Vec::new());
                    this.files.emptying = false;
                    this.file_ask(|server| Ask::Trash { server }, Wait::Trash);
                    cx.notify();
                })),
            );
        self.glass(28.)
            .relative()
            .id("folder")
            .drag_over::<ExternalPaths>(|style, _, _, _| style.border_color(c(LIME)))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.files.queue.extend(paths.paths().iter().cloned());
                cx.notify();
            }))
            .map(|d| {
                div().w(px(430.)).h_full().flex().flex_none().child(
                    d.w_full()
                        .h_full()
                        .p(px(14.))
                        .flex()
                        .flex_col()
                        .gap(px(10.))
                        .child(top)
                        .child(search)
                        .children(naming)
                        .children(
                            files
                                .replacing
                                .as_ref()
                                .map(|path| self.replace_bar(path, cx)),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("rows-{}", files.folder)))
                                .relative()
                                .flex_1()
                                .min_h_0()
                                .flex()
                                .flex_col()
                                .overflow_y_scroll()
                                .children(rows)
                                .children(note.map(|note| soft(15., note).p(px(14.)))),
                        )
                        .children(
                            files
                                .busy
                                .clone()
                                .map(|told| soft(14.5, told).relative().flex_none().px(px(8.))),
                        )
                        .child(bottom),
                )
            })
    }

    fn replace_bar(&self, path: &std::path::Path, cx: &mut Context<Self>) -> Div {
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        div()
            .relative()
            .flex_none()
            .p(px(14.))
            .rounded(px(18.))
            .bg(white(0.12))
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(bold(15., format!("{name} zaten var")))
            .child(soft(14., "Üstüne yazarsan eskisi çöpe gider."))
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(
                        pill("replace-yes", "Üstüne yaz", c(AMBER), c(0x2A1A00))
                            .h(px(42.))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(path) = this.files.replacing.take() {
                                    this.bring_file(path, true, cx);
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        pill("replace-no", "Atla", white(0.14), gpui::white())
                            .h(px(42.))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.files.replacing = None;
                                cx.notify();
                            })),
                    ),
            )
    }

    fn file_row(
        &self,
        i: usize,
        item: &FileItem,
        looking: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let open = self
            .files
            .open
            .as_ref()
            .filter(|_| self.files.picked.is_none());
        let on = open.is_some_and(|open| open.path == item.path)
            || self
                .files
                .picked
                .as_ref()
                .is_some_and(|p| p.path == item.path);
        let (glyph, color) = glyph(item);
        let place = above(&item.path);
        let said = if looking {
            Some(if place.is_empty() {
                "Sunucu".into()
            } else {
                place.to_owned()
            })
        } else if let Some(about) = about(&item.path) {
            Some(about.to_owned())
        } else if item.folder {
            None
        } else {
            let changed = item.changed_ms.map(date);
            Some(
                [Some(weight(item.bytes)), changed]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(", "),
            )
        };
        let chosen = item.clone();
        div()
            .id(("file", i))
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.))
            .min_h(px(if said.is_some() { 54. } else { 46. }))
            .px(px(12.))
            .rounded(px(15.))
            .cursor_pointer()
            .taps()
            .when(on, |d| d.bg(white(0.17)))
            .when(!on, |d| d.hover(|s| s.bg(white(0.09))))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.touch_file(chosen.clone(), cx);
                cx.notify();
            }))
            .child(icon(glyph, 23., c(color)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(bold(15.5, name_of(&item.path).to_owned()).truncate())
                    .children(said.map(|said| soft(13., said).truncate())),
            )
            .when(on && self.files.dirty, |d| {
                d.child(div().size(px(9.)).flex_none().rounded_full().bg(c(AMBER)))
            })
            .when_some(item.locked.clone(), |d, why| {
                d.child(div().id(("lock", i)).tooltip(tip(why)).child(icon(
                    "lock",
                    15.,
                    white(0.5),
                )))
            })
    }

    fn touch_file(&mut self, item: FileItem, cx: &mut Context<Self>) {
        if item.folder {
            // Bağ ya da adı okunamayan klasöre girilmez; açık dünyanın klasörüne girilir.
            self.enter_folder(item.path);
        } else if !item.text {
            self.files.picked = Some(item);
        } else if self
            .files
            .open
            .as_ref()
            .is_some_and(|open| open.path == item.path)
        {
            self.files.picked = None;
        } else {
            self.leave_file(Next::Open(item.path), cx);
        }
    }

    fn trash_card(&self, cx: &mut Context<Self>) -> Div {
        let items = self.files.trash.as_deref().unwrap_or_default();
        let rows = items.iter().enumerate().map(|(i, item)| {
            let own = item.id.clone();
            let kind = if item.old { "önceki hâli" } else { "silindi" };
            div()
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(12.))
                .min_h(px(58.))
                .px(px(12.))
                .child(icon(
                    if item.folder {
                        "folder"
                    } else if item.old {
                        "clock-counter-clockwise"
                    } else {
                        "file"
                    },
                    22.,
                    white(0.8),
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(bold(15., item.path.clone()).truncate())
                        .child(
                            soft(
                                13.,
                                format!("{} {kind}, {}", date(item.at_ms), weight(item.bytes)),
                            )
                            .truncate(),
                        ),
                )
                .child(
                    pill(("untrash", i), "Geri al", white(0.15), gpui::white())
                        .h(px(38.))
                        .px(px(14.))
                        .rounded(px(13.))
                        .text_size(px(14.))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let item = own.clone();
                            this.file_work(
                                "Geri alınıyor",
                                |server| Ask::Untrash { server, item },
                                Work::Untrash,
                            );
                            cx.notify();
                        })),
                )
        });
        let rows: Vec<_> = rows.collect();
        let empty = rows.is_empty();
        let sure = self.files.emptying;
        self.glass(28.)
            .relative()
            .w(px(430.))
            .h_full()
            .flex_none()
            .p(px(14.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(small("trash-back", "arrow-left", "Dosyalara dön").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.files.trash = None;
                            cx.notify();
                        },
                    )))
                    .child(heading(20., "Çöp")),
            )
            .child(
                soft(14., "Sildiklerin ve kaydettiğin dosyaların önceki hâlleri. 5 GB'ı aşınca en eskiler silinir.")
                    .relative()
                    .flex_none()
                    .px(px(8.)),
            )
            .child(
                div()
                    .id("trash-rows")
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .overflow_y_scroll()
                    .children(rows)
                    .when(empty, |d| d.child(soft(15., "Çöp boş").p(px(12.)))),
            )
            .children(self.files.busy.clone().map(|told| soft(14.5, told).relative().px(px(8.))))
            .when(!empty, |d| {
                let (label, color) = if sure {
                    ("Hepsini kalıcı olarak sil", c(RED))
                } else {
                    ("Çöpü boşalt", white(0.14))
                };
                d.child(pill("trash-empty", label, color, gpui::white()).relative().on_click(
                    cx.listener(move |this, _, _, cx| {
                        if sure {
                            this.file_work(
                                "Çöp boşaltılıyor",
                                |server| Ask::EmptyTrash { server, item: None },
                                Work::Empty,
                            );
                        } else {
                            this.files.emptying = true;
                        }
                        cx.notify();
                    }),
                ))
            })
    }

    fn right_card(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        if let Some(item) = &self.files.picked {
            return self.picked_card(item, cx);
        }
        match (&self.files.open, &self.files.editor) {
            (Some(open), Some(editor)) => self.editor_card(open, editor, window, cx),
            _ => self.welcome_card(cx),
        }
    }

    /// Hiçbir dosya açık değilken: en çok aranan dosyalar.
    fn welcome_card(&self, cx: &mut Context<Self>) -> AnyElement {
        let game = self.live.as_ref().and_then(|l| l.server()).map(|s| s.game);
        let cards = favorites(game.unwrap_or(Game::Minecraft))
            .iter()
            .map(|path| {
                div()
                    .id(*path)
                    .w(px(290.))
                    .p(px(18.))
                    .rounded(px(20.))
                    .bg(white(0.09))
                    .cursor_pointer()
                    .taps()
                    .hover(|s| s.bg(white(0.16)))
                    .flex()
                    .flex_col()
                    .gap(px(7.))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.leave_file(Next::Open((*path).to_owned()), cx);
                    }))
                    .child(icon("file-text", 26., c(0x8FC7FF)))
                    .child(bold(16., name_of(path)))
                    .child(soft(13.5, about(path).unwrap_or("")))
            });
        div()
            .id("welcome")
            .relative()
            .size_full()
            .overflow_y_scroll()
            .p(px(34.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(heading(26., "Bir dosya seç"))
            .child(
                soft(
                    16.,
                    "Ayar dosyalarını burada açıp düzenleyebilirsin. En çok aranan dosyalar:",
                )
                .max_w(px(620.))
                .mb(px(10.)),
            )
            .child(div().flex().flex_wrap().gap(px(12.)).children(cards))
            .into_any_element()
    }

    /// Düzenleyicide açılmayan dosya.
    fn picked_card(&self, item: &FileItem, cx: &mut Context<Self>) -> AnyElement {
        let zip = item.path.to_lowercase().ends_with(".zip");
        let (glyph, color) = glyph(item);
        let [show, open, name, gone] = std::array::from_fn(|_| item.path.clone());
        let free = item.locked.is_none();
        let changed = item.changed_ms.map(|at| format!(", {} değişti", date(at)));
        let button = |id, label| pill(id, label, white(0.14), gpui::white());
        rise(
            div()
                .relative()
                .size_full()
                .p(px(40.))
                .flex()
                .flex_col()
                .justify_center()
                .items_center()
                .gap(px(14.))
                .child(icon(glyph, 74., c(color)))
                .child(heading(24., name_of(&item.path).to_owned()).max_w_full().truncate())
                .child(soft(16., format!("{}{}", weight(item.bytes), changed.unwrap_or_default())))
                .children(about(&item.path).map(|text| soft(16., text)))
                .child(
                    soft(
                        15.5,
                        item.locked.clone().unwrap_or(if zip {
                            "Açınca yanında, zip'in adıyla yeni bir klasör oluşur.".into()
                        } else {
                            "Bu dosya yazı olarak açılmaz. Bilgisayarındaki uygun programla açabilirsin.".into()
                        }),
                    )
                    .max_w(px(520.))
                    .text_center(),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .justify_center()
                        .gap(px(10.))
                        .mt(px(8.))
                        .when(zip, |d| {
                            d.child(pill("unzip", "Zip'i aç", c(LIME), c(0x10200A)).on_click(cx.listener(
                                move |this, _, _, cx| {
                                    let path = open.clone();
                                    this.file_work(
                                        "Zip açılıyor",
                                        |server| Ask::Unzip { server, path },
                                        Work::Unzip,
                                    );
                                    cx.notify();
                                },
                            )))
                        })
                        .child(button("picked-show", REVEAL).on_click(cx.listener(
                            move |this, _, _, cx| this.reveal(&show, cx),
                        )))
                        .when(free, |d| {
                            d.child(button("picked-name", "Adını değiştir").on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.name_box(Naming::Rename(name.clone()));
                                    cx.notify();
                                },
                            )))
                            .child(button("picked-gone", "Çöpe taşı").on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.delete_file(gone.clone());
                                    cx.notify();
                                },
                            )))
                        }),
                ),
            SharedString::from(item.path.clone()),
            0,
        )
        .into_any_element()
    }

    fn editor_card(
        &self,
        open: &Open,
        editor: &Entity<Editor>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let files = &self.files;
        let running = self
            .live
            .as_ref()
            .and_then(|l| l.server())
            .is_some_and(|s| matches!(s.state, State::Running { .. } | State::Starting { .. }));
        let (caret, (hit, hits)) = {
            let editor = editor.read(cx);
            (editor.sheet.caret, editor.hits())
        };
        let [show, name, gone] = std::array::from_fn(|_| open.path.clone());
        let free = open.locked.is_none();
        let ready = files.dirty && free && open.sent.is_none();
        let place = above(&open.path);
        let said = about(&open.path).map_or_else(
            || {
                if place.is_empty() {
                    "Sunucu klasöründe".into()
                } else {
                    place.to_owned()
                }
            },
            str::to_owned,
        );
        let head = div()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .pl(px(22.))
            .pr(px(14.))
            .pt(px(14.))
            .pb(px(10.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(9.))
                            .child(heading(20., name_of(&open.path).to_owned()).truncate())
                            .when(files.dirty, |d| {
                                d.child(div().size(px(10.)).flex_none().rounded_full().bg(c(AMBER)))
                                    .child(soft(13.5, "kaydedilmedi").flex_none())
                            }),
                    )
                    .child(soft(14., said).truncate()),
            )
            .child(
                small("file-find", "magnifying-glass", "Bul").on_click(cx.listener(
                    |this, _, _, cx| {
                        this.files.finding ^= true;
                        if this.files.finding {
                            this.files.focus = Some(1);
                        } else {
                            this.take_text(Field::Find);
                            if let Some(editor) = &this.files.editor {
                                editor.update(cx, |editor, _| editor.seek(""));
                            }
                        }
                        cx.notify();
                    },
                )),
            )
            .child(
                small("file-show", "arrow-square-out", REVEAL)
                    .on_click(cx.listener(move |this, _, _, cx| this.reveal(&show, cx))),
            )
            .when(free, |d| {
                d.child(
                    small("file-name", "pencil-simple", "Adını değiştir").on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.name_box(Naming::Rename(name.clone()));
                            cx.notify();
                        },
                    )),
                )
                .child(
                    small("file-gone", "trash", "Çöpe taşı").on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.delete_file(gone.clone());
                            cx.notify();
                        },
                    )),
                )
            })
            .child(
                small("file-close", "x", "Dosyayı kapat")
                    .on_click(cx.listener(|this, _, _, cx| this.leave_file(Next::Close, cx))),
            )
            .when(free, |d| {
                d.child(
                    pill("file-save", "Kaydet", c(LIME), c(0x10200A))
                        .h(px(42.))
                        .px(px(20.))
                        .rounded(px(14.))
                        .when(!ready, |d| d.opacity(0.45))
                        .on_click(cx.listener(|this, _, _, cx| this.save_file(cx))),
                )
            });
        let find = files.finding.then(|| {
            let count = if self.text(Field::Find).is_empty() {
                String::new()
            } else if hits == 0 {
                "yok".into()
            } else {
                format!("{hit} / {hits}")
            };
            div()
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .mx(px(14.))
                .mb(px(8.))
                .h(px(44.))
                .pl(px(16.))
                .pr(px(4.))
                .rounded(px(15.))
                .bg(white(0.13))
                .child(self.input(Field::Find, "Dosyada bul", window, cx))
                .child(soft(14., count).flex_none())
                .child(
                    small("hit-back", "caret-up", "Önceki")
                        .size(px(36.))
                        .bg(white(0.0))
                        .on_click(cx.listener(|this, _, _, cx| this.next_hit(true, cx))),
                )
                .child(
                    small("hit-next", "caret-down", "Sonraki")
                        .size(px(36.))
                        .bg(white(0.0))
                        .on_click(cx.listener(|this, _, _, cx| this.next_hit(false, cx))),
                )
        });
        let note = |color, text: String| {
            div()
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(10.))
                .mx(px(14.))
                .mb(px(8.))
                .px(px(16.))
                .py(px(11.))
                .rounded(px(15.))
                .bg(white(0.1))
                .child(div().size(px(9.)).flex_none().rounded_full().bg(c(color)))
                .child(div().flex_1().min_w_0().child(bold(14.5, text)))
        };
        let stale = open.stale.then(|| {
            note(
                RED,
                "Bu dosya diskte de değişti. Kaydedersen kabul edilmez.".into(),
            )
            .child(
                pill(
                    "file-reload",
                    "Diskteki hâlini aç",
                    white(0.16),
                    gpui::white(),
                )
                .h(px(38.))
                .text_size(px(14.))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.leave_file(Next::Reload, cx);
                })),
            )
        });
        let locked = open
            .locked
            .clone()
            .map(|why| note(AMBER, format!("Yalnızca okunur. {why}")));
        let waits = running && free && locked.is_none();
        let foot = div()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap(px(14.))
            .px(px(22.))
            .py(px(12.))
            .child(
                div().flex_1().min_w_0().child(
                    soft(
                        14.,
                        if waits {
                            applies(&open.path)
                        } else if open.saved && !files.dirty {
                            "Kaydedildi. Önceki hâli çöpte."
                        } else {
                            "Kaydedince önceki hâli çöpte saklanır."
                        },
                    )
                    .truncate(),
                ),
            )
            .when(
                waits && open.saved && applies(&open.path).starts_with("Sunucu açık."),
                |d| {
                    d.child(
                        pill("file-restart", "Yeniden başlat", white(0.15), gpui::white())
                            .h(px(36.))
                            .px(px(14.))
                            .text_size(px(14.))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.order(|server| Ask::Restart { server });
                                if let Some(open) = &mut this.files.open {
                                    open.saved = false;
                                }
                                cx.notify();
                            })),
                    )
                },
            )
            .child(soft(14., format!("Satır {}", caret.line + 1)).flex_none());
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .child(head)
            .children(stale)
            .children(locked)
            .children(find)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .mx(px(10.))
                    .rounded(px(18.))
                    .bg(gpui::black().opacity(0.28))
                    .overflow_hidden()
                    .py(px(8.))
                    .child(editor.clone()),
            )
            .child(foot)
            .into_any_element()
    }

    /// "Kaydedilmemiş değişiklik var" sorusu.
    fn leave_card(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let next = self.files.leaving.clone()?;
        let open = self.files.open.as_ref()?;
        let skip = next.clone();
        let card = self
            .glass(30.)
            .relative()
            .w(px(500.))
            .p(px(32.))
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(heading(25., "Değişiklikler kaydedilsin mi?"))
            .child(
                soft(
                    16.,
                    format!(
                        "{} dosyasında kaydetmediğin değişiklikler var.",
                        name_of(&open.path)
                    ),
                )
                .relative(),
            )
            // Diskte de değişen dosya kaydedilemez; önerilmesin.
            .when(!open.stale, |d| {
                d.child(
                    pill("leave-save", "Kaydet", c(LIME), c(0x10200A))
                        .relative()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.files.leaving = None;
                            this.files.then = Some(next.clone());
                            this.save_file(cx);
                        })),
                )
            })
            .child(
                pill(
                    "leave-drop",
                    "Kaydetmeden devam et",
                    white(0.14),
                    gpui::white(),
                )
                .relative()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.go_next(skip.clone());
                    cx.notify();
                })),
            )
            .child(
                pill("leave-stay", "Düzenlemeye dön", white(0.14), gpui::white())
                    .relative()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.files.leaving = None;
                        this.files.focus = Some(0);
                        cx.notify();
                    })),
            );
        Some(
            div()
                .id("leave")
                .occlude()
                .absolute()
                .top(px(-104.))
                .bottom(px(-148.))
                .left_0()
                .right_0()
                .bg(gpui::black().opacity(0.45))
                .flex()
                .items_center()
                .justify_center()
                .child(rise(card, "leave-card", 0))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_short() {
        for (bytes, text) in [
            (12, "12 bayt"),
            (2048, "2 KB"),
            (1_572_864, "1,5 MB"),
            (1_048_576, "1 MB"),
        ] {
            assert_eq!(weight(bytes), text);
        }
    }

    #[test]
    fn favorites_are_explained() {
        for game in [Game::Minecraft, Game::Rust] {
            for path in favorites(game) {
                assert!(about(path).is_some(), "{path}");
            }
        }
    }
}
