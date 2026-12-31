//! Oyunculara yapılanlar: eşya vermek, yetki, yasaklar ve işlem geçmişi.

use gpui::{
    AnyElement, Context, Div, FontWeight, IntoElement, SharedString, Window, div, prelude::*, px,
};
use slice_proto::{Ask, Ban, Deed, DeedKind, ItemKind, Role};

use crate::{
    backups::when,
    data::Stack,
    icons::icon,
    live::Wait,
    motion::thumb,
    shell::{Field, Shell},
    sound::Taps,
    ui::{LIME, RED, bold, c, ink, pill, round, slot, soft, tip, white},
};

/// Oyuncular sayfasının bölümleri.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Here,
    Past,
    Banned,
}
const TABS: [(Tab, &str); 3] = [
    (Tab::Here, "Oyunda"),
    (Tab::Past, "Geçmiş"),
    (Tab::Banned, "Yasaklılar"),
];

/// Bir oyuncuya açılmış bölme.
#[derive(Clone, Debug, PartialEq)]
pub enum Desk {
    Give {
        item: Option<String>,
        count: u32,
    },
    Rank,
    /// Yasaklama onayı.
    Ban,
}

/// Servisin tuttuğu kadar.
const DEEDS: usize = 500;
/// Listede bir anda görünen eşya; gerisi aranarak bulunur.
const SHOWN: usize = 90;
/// Rust'ta yöneticinin en çok verdikleri; arama boşken önce bunlar.
const COMMON: [&str; 40] = [
    "wood",
    "stones",
    "metal.fragments",
    "metal.refined",
    "scrap",
    "cloth",
    "leather",
    "lowgradefuel",
    "sulfur",
    "charcoal",
    "gunpowder",
    "hatchet",
    "pickaxe",
    "jackhammer",
    "chainsaw",
    "building.planner",
    "hammer",
    "cupboard.tool",
    "lock.code",
    "sleepingbag",
    "furnace",
    "workbench1",
    "workbench2",
    "workbench3",
    "rifle.ak",
    "rifle.bolt",
    "rifle.semiauto",
    "smg.2",
    "shotgun.pump",
    "pistol.semiauto",
    "ammo.rifle",
    "ammo.pistol",
    "ammo.shotgun",
    "syringe.medical",
    "largemedkit",
    "metal.facemask",
    "metal.plate.torso",
    "explosive.satchel",
    "explosive.timed",
    "rocket.launcher",
];
const COUNTS: [u32; 5] = [1, 8, 16, 32, 64];

/// Aramada büyük küçük harf ve Türkçe harfler fark etmesin.
fn plain(text: &str) -> String {
    let fold = |c: char| match c {
        'İ' | 'I' | 'ı' => 'i',
        'Ş' | 'ş' => 's',
        'Ğ' | 'ğ' => 'g',
        'Ü' | 'ü' => 'u',
        'Ö' | 'ö' => 'o',
        'Ç' | 'ç' => 'c',
        '_' => ' ',
        c => c.to_lowercase().next().unwrap_or(c),
    };
    text.chars().map(fold).collect()
}

/// Aranana uyanlar; adı onunla başlayan önce, sonra kısa adlı.
pub fn matching<'a>(items: &'a [ItemKind], text: &str) -> Vec<&'a ItemKind> {
    let text = plain(text.trim());
    // Oyunun çevirmediği, "#" ile başlayan iç eşyalar.
    let items = items.iter().filter(|item| !item.name.starts_with('#'));
    if text.is_empty() {
        let mut all: Vec<_> = items.collect();
        let rank = |item: &&ItemKind| COMMON.iter().position(|id| *id == item.id);
        all.sort_by_key(|item| rank(item).unwrap_or(COMMON.len()));
        all.truncate(SHOWN);
        return all;
    }
    let words: Vec<_> = text.split_whitespace().collect();
    let mut found: Vec<_> = items
        .filter_map(|item| {
            let name = plain(&item.name);
            let all = format!(
                "{name} {} {}",
                item.alias.as_deref().map(plain).unwrap_or_default(),
                plain(&item.id)
            );
            let fits = words.iter().all(|word| all.contains(word));
            fits.then(|| ((!name.starts_with(&text), name.chars().count()), item))
        })
        .collect();
    found.sort_by_key(|found| found.0);
    found
        .into_iter()
        .take(SHOWN)
        .map(|(_, item)| item)
        .collect()
}

pub fn rank_name(role: Option<Role>) -> &'static str {
    match role {
        Some(Role::Owner) => "Yönetici",
        Some(Role::Moderator) => "Moderatör",
        None => "Oyuncu",
    }
}

/// "64 minecraft:golden_apple" yerine "64 Altın Elma". Listede yoksa kimliği okunur yazılır.
fn gift(note: &str, items: &[ItemKind]) -> String {
    let Some((count, id)) = note.split_once(' ') else {
        return note.to_owned();
    };
    // Oyundan verilen İngilizce adıyla yazılır.
    let same = |item: &&ItemKind| item.id == id || item.alias.as_deref() == Some(id);
    match items.iter().find(same) {
        Some(item) => format!("{count} {}", item.name),
        None if !id.contains(':') => note.to_owned(),
        None => {
            let bare = id.rsplit(':').next().unwrap_or(id);
            format!("{count} {}", bare.replace('_', " "))
        }
    }
}

/// İşlemin anlatımı, simgesi ve rengi.
fn told(deed: &Deed, items: &[ItemKind]) -> (String, &'static str, u32) {
    let note = deed.note.as_deref().filter(|n| !n.is_empty());
    let why = |text: &str| match note {
        Some(note) => format!("{text}: {note}"),
        None => text.to_owned(),
    };
    match deed.kind {
        DeedKind::Kick => (why("Atıldı"), "sign-out", 0xF08A2C),
        DeedKind::Ban => (why("Yasaklandı"), "gavel", 0xCE2B2B),
        DeedKind::Unban => ("Yasağı kaldırıldı".into(), "lock-key-open", 0x3E8E5A),
        DeedKind::Promote => (
            format!("{} yapıldı", rank_name(deed.role)),
            "crown",
            0xC9A227,
        ),
        DeedKind::Demote => ("Yetkisi alındı".into(), "crown", 0x5B6166),
        DeedKind::Give => (
            format!("Verildi: {}", gift(note.unwrap_or("eşya"), items)),
            "gift",
            0x3F7DF0,
        ),
    }
}

impl Shell {
    /// Sunucunun bu oyuncu için kullandığı kimlik.
    pub fn player_id(&self, i: usize) -> Option<String> {
        let person = &self.people[i];
        if self.on_rust() {
            person.steam.clone()
        } else {
            Some(person.name.to_string())
        }
    }

    fn staff_of(&self, i: usize) -> Option<&slice_proto::Staff> {
        let id = self.player_id(i)?;
        let staff = &self.live.as_ref()?.staff;
        staff.iter().find(|s| s.player.eq_ignore_ascii_case(&id))
    }

    fn rank(&self, i: usize) -> Option<Role> {
        self.staff_of(i).map(|s| s.role)
    }

    fn rank_waits(&self, i: usize) -> bool {
        self.staff_of(i).is_some_and(|s| s.waits)
    }

    pub fn ask_past(&mut self) {
        let Some(live) = &mut self.live else { return };
        if let Some(server) = live.current.clone() {
            let again = server.clone();
            live.ask(Ask::Deeds { server }, Wait::Deeds);
            live.ask(Ask::Bans { server: again }, Wait::Bans);
        }
    }

    pub fn take_deed(&mut self, deed: Deed) {
        let bans = matches!(deed.kind, DeedKind::Ban | DeedKind::Unban);
        let ranks = matches!(deed.kind, DeedKind::Promote | DeedKind::Demote);
        if let Some(live) = &mut self.live {
            live.deeds.retain(|d| d.id != deed.id);
            live.deeds.push(deed);
            let extra = live.deeds.len().saturating_sub(DEEDS);
            live.deeds.drain(..extra);
            if bans && let Some(server) = live.current.clone() {
                live.ask(Ask::Bans { server }, Wait::Bans);
            }
        }
        if ranks {
            self.ask_staff();
        }
    }

    /// Eşya bölmesi açılınca liste bir kez istenir.
    fn open_gifts(&mut self) {
        self.desk = Some(Desk::Give {
            item: None,
            count: 1,
        });
        self.ask_items();
    }

    pub fn ask_items(&mut self) {
        let Some(live) = &mut self.live else { return };
        if live.items.is_none()
            && !live.waits.values().any(|w| matches!(w, Wait::Items))
            && let Some(server) = live.current.clone()
        {
            live.ask(Ask::Items { server }, Wait::Items);
        }
    }

    /// Geçmişte eşya kimliği varsa adları da gerekir; liste o eşya verilirken inmiştir.
    pub fn name_gifts(&mut self) {
        let given =
            |d: &Deed| d.kind == DeedKind::Give && d.note.as_ref().is_some_and(|n| n.contains(':'));
        if self
            .live
            .as_ref()
            .is_some_and(|l| l.deeds.iter().any(given))
        {
            self.ask_items();
        }
    }

    /// Simgesi istenecek eşyalar.
    pub fn gift_keys(&self) -> Vec<SharedString> {
        let shop =
            self.page == crate::shell::Page::Players && self.tab == Tab::Here && self.bag_opens();
        let open = shop || matches!(self.desk, Some(Desk::Give { .. }));
        let items = self.live.as_ref().and_then(|l| l.items.as_deref());
        let items = items.filter(|_| open).unwrap_or_default();
        let found = matching(items, self.text(Field::Item));
        found.iter().map(|i| Stack::from_id(&i.id, 1).key).collect()
    }

    fn give(&mut self, i: usize, item: String, count: u32) {
        let Some(player) = self.player_id(i) else {
            return;
        };
        let Some(live) = &mut self.live else { return };
        let Some(server) = live.current.clone() else {
            return;
        };
        let name = live.items.as_deref().unwrap_or_default();
        let name = name.iter().find(|k| k.id == item);
        let name = name.map_or(item.clone(), |k| k.name.clone());
        let told = format!("{}: {count} {name} verildi", self.people[i].name);
        let ask = Ask::Give {
            server,
            player,
            item,
            count,
        };
        live.ask(ask, Wait::Given(told.into()));
    }

    /// Sayfanın üstündeki sekmeler.
    pub fn people_tabs(&self, cx: &mut Context<Self>) -> Div {
        let at = TABS.iter().position(|t| t.0 == self.tab).unwrap_or(0);
        let parts = TABS.iter().map(|&(tab, label)| {
            div()
                .id(label)
                .relative()
                .w(px(112.))
                .flex()
                .justify_center()
                .py(px(9.))
                .rounded(px(17.))
                .cursor_pointer()
                .taps()
                .when(self.tab == tab, |d| d.text_color(ink()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.tab = tab;
                    this.desk = None;
                    if tab != Tab::Here {
                        this.ask_past();
                    }
                    cx.notify();
                }))
                .child(bold(16., label))
        });
        let parts: Vec<_> = parts.collect();
        let bar = div()
            .relative()
            .flex()
            .child(thumb("people-tabs", at, TABS.len(), gpui::white(), 17.))
            .children(parts);
        div()
            .absolute()
            .top(px(28.))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(self.glass(22.).relative().p(px(5.)).child(bar))
    }

    /// Oyuncunun adının sağındaki düğmeler.
    pub fn person_buttons(&self, i: usize, cx: &mut Context<Self>) -> Div {
        let shade = |on: bool| white(if on { 0.32 } else { 0.14 });
        let giving = matches!(self.desk, Some(Desk::Give { .. }));
        div()
            .flex()
            .gap(px(9.))
            // Minecraft'ta eşya envanterin yanındaki listeden verilir.
            .when(!self.bag_opens(), |d| {
                d.child(
                    round("gift", "gift", "Eşya ver", shade(giving)).on_click(cx.listener(
                        move |this, _, _, cx| {
                            if giving {
                                this.desk = None;
                            } else {
                                this.open_gifts();
                            }
                            cx.notify();
                        },
                    )),
                )
            })
            .child(
                round(
                    "rank",
                    "crown",
                    "Yetkisi",
                    shade(self.desk == Some(Desk::Rank)),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.desk = (this.desk != Some(Desk::Rank)).then_some(Desk::Rank);
                    cx.notify();
                })),
            )
            .child(
                round(
                    "ban",
                    "gavel",
                    "Yasakla",
                    shade(self.desk == Some(Desk::Ban)),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.desk = (this.desk != Some(Desk::Ban)).then_some(Desk::Ban);
                    cx.notify();
                })),
            )
            .child(
                round("out", "sign-out", "Sunucudan at", c(RED)).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.kick(i);
                        cx.notify();
                    },
                )),
            )
    }

    /// Yetki seçimi ve yasaklama onayı; adın hemen altında açılır.
    pub fn small_desk(&self, i: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let card = || {
            div()
                .relative()
                .mt(px(18.))
                .p(px(16.))
                .rounded(px(22.))
                .bg(white(0.11))
                .flex()
                .items_center()
                .gap(px(10.))
        };
        match self.desk.as_ref()? {
            Desk::Give { .. } => None,
            Desk::Rank => {
                let now = self.rank(i);
                let about = match now {
                    Some(Role::Owner) => "Bütün komutları kullanır, yetki de verir.",
                    Some(_) if self.rank_waits(i) => {
                        "Sunucu yeniden başlayınca geçerli olur; bu sürüm açıkken veremiyor."
                    }
                    Some(Role::Moderator) => "Oyuncuları atar ve yasaklar.",
                    None => "Yetkisi yok.",
                };
                let mut choices = Vec::new();
                for role in [None, Some(Role::Moderator), Some(Role::Owner)] {
                    let on = role == now;
                    let (back, front) = if on {
                        (gpui::white(), ink())
                    } else {
                        (white(0.14), gpui::white())
                    };
                    choices.push(
                        pill(rank_name(role), rank_name(role), back, front)
                            .h(px(44.))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(player) = this.player_id(i).filter(|_| !on) {
                                    let name = Some(this.people[i].name.to_string());
                                    this.set_staff(player, name, role);
                                }
                                cx.notify();
                            })),
                    );
                }
                let row = card()
                    .child(div().flex_1().min_w_0().child(soft(15.5, about)))
                    .children(choices);
                Some(row.into_any_element())
            }
            Desk::Ban => {
                let name = self.people[i].name.clone();
                let row = card()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(bold(16., format!("{name} yasaklansın mı?")))
                            .child(soft(
                                14.5,
                                "Hemen atılır. Yasağı Yasaklılar'dan kaldırabilirsin.",
                            )),
                    )
                    .child(
                        pill("ban-yes", "Yasakla", c(RED), gpui::white())
                            .h(px(44.))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(player) = this.player_id(i) {
                                    this.order(|server| Ask::Ban {
                                        server,
                                        player,
                                        reason: None,
                                    });
                                }
                                this.desk = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        pill("ban-no", "Vazgeç", white(0.16), gpui::white())
                            .h(px(44.))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.desk = None;
                                cx.notify();
                            })),
                    );
                Some(row.into_any_element())
            }
        }
    }

    /// Eşya listesi; envanterin yerinde açılır.
    pub fn gift_desk(&self, i: usize, window: &Window, cx: &mut Context<Self>) -> Option<Div> {
        let Some(Desk::Give { item, count }) = &self.desk else {
            return None;
        };
        let count = *count;
        let all = self.live.as_ref()?.items.as_deref();
        let found = matching(all.unwrap_or_default(), self.text(Field::Item));
        let chosen = item.as_ref();
        let picked = all
            .unwrap_or_default()
            .iter()
            .find(|k| Some(&k.id) == chosen);
        let note = match all {
            None => Some("Eşyalar okunuyor"),
            Some([]) => Some("Bu sunucunun eşyaları okunamadı"),
            Some(_) if found.is_empty() => Some("Bu adla bir eşya yok"),
            _ => None,
        };
        let cells = found.iter().enumerate().map(|(n, kind)| {
            let on = chosen == Some(&kind.id);
            let id = kind.id.clone();
            let from = kind.id.split_once(':').map_or("", |(from, _)| from);
            let about = match from {
                "" | "minecraft" => kind.name.clone(),
                from => format!("{} ({from})", kind.name),
            };
            div()
                .id(("gift-item", n))
                .cursor_pointer()
                .taps()
                .rounded(px(13.))
                .border_2()
                .border_color(if on {
                    c(LIME)
                } else {
                    gpui::transparent_black()
                })
                .hover(|s| s.bg(white(0.12)))
                .tooltip(tip(about))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(Desk::Give { item, .. }) = &mut this.desk {
                        *item = Some(id.clone());
                    }
                    cx.notify();
                }))
                .child(slot(
                    &self.art,
                    Some(&Stack::from_id(&kind.id, 1)),
                    58.,
                    0.11,
                ))
        });
        let cells: Vec<_> = cells.collect();
        let counts = COUNTS.map(|n| {
            let on = n == count;
            let (back, front) = if on {
                (gpui::white(), ink())
            } else {
                (white(0.14), gpui::white())
            };
            pill(("gift-count", n as usize), n.to_string(), back, front)
                .h(px(46.))
                .px(px(15.))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(Desk::Give { count, .. }) = &mut this.desk {
                        *count = n;
                    }
                    cx.notify();
                }))
        });
        let give = picked.map(|kind| {
            let id = kind.id.clone();
            pill(
                "gift-give",
                format!("{count} {} ver", kind.name),
                c(LIME),
                c(0x10200A),
            )
            .h(px(46.))
            .min_w_0()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.give(i, id.clone(), count);
                cx.notify();
            }))
        });
        Some(
            div()
                .relative()
                .mt(px(20.))
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .gap(px(14.))
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(12.))
                        .h(px(52.))
                        .px(px(18.))
                        .rounded(px(18.))
                        .bg(white(0.13))
                        .text_size(px(16.))
                        .child(icon("magnifying-glass", 20., gpui::white()))
                        .child(self.input(Field::Item, "Eşya ara", window, cx)),
                )
                .child(
                    div()
                        .id("gifts")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .child(div().flex().flex_wrap().gap(px(5.)).children(cells))
                        .children(note.map(|text| soft(16., text).py(px(14.)))),
                )
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(8.))
                        .children(counts)
                        .child(div().flex_1())
                        .children(give),
                ),
        )
    }

    /// Kim ne zaman atıldı, yasaklandı, yetkilendirildi.
    pub fn past_page(&self) -> AnyElement {
        let deeds = self.live.as_ref().map_or(&[][..], |l| &l.deeds);
        let items = self.live.as_ref().and_then(|l| l.items.as_deref());
        let items = items.unwrap_or_default();
        let rows = deeds.iter().rev().take(200).map(|deed| {
            let (text, glyph, color) = told(deed, items);
            let by = match &deed.by {
                Some(by) => format!("Oyunda {by}"),
                None => "Panelden".into(),
            };
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(15.))
                .px(px(14.))
                .py(px(9.))
                .child(
                    div()
                        .size(px(44.))
                        .flex_none()
                        .rounded(px(14.))
                        .bg(c(color))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(glyph, 22., gpui::white())),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            bold(17., deed.name.clone().unwrap_or(deed.player.clone())).truncate(),
                        )
                        .child(soft(14.5, text).truncate()),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_end()
                        .child(bold(15., when(deed.at_ms)))
                        .child(soft(13.5, by)),
                )
                .into_any_element()
        });
        self.sheet(
            "past",
            "Oyuncu işlemleri",
            "Birini atınca, yasaklayınca ya da yetki verince burada görünür.",
            rows.collect(),
        )
    }

    pub fn banned_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let bans: &[Ban] = self.live.as_ref().map_or(&[], |l| &l.bans);
        let rows = bans.iter().enumerate().map(|(n, ban)| {
            let id = ban.player.clone();
            let why = ban.reason.clone().filter(|r| !r.is_empty());
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(15.))
                .px(px(14.))
                .py(px(9.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(bold(17., ban.name.clone().unwrap_or(ban.player.clone())).truncate())
                        .child(soft(14.5, why.unwrap_or("Neden yazılmamış".into())).truncate()),
                )
                .child(
                    pill(("unban", n), "Yasağı kaldır", white(0.16), gpui::white())
                        .h(px(44.))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let player = id.clone();
                            this.order(|server| Ask::Unban { server, player });
                            this.ask_past();
                            cx.notify();
                        })),
                )
                .into_any_element()
        });
        self.sheet("banned", "Yasaklılar", "Yasaklı kimse yok.", rows.collect())
    }

    fn sheet(
        &self,
        id: &'static str,
        title: &'static str,
        none: &'static str,
        rows: Vec<AnyElement>,
    ) -> AnyElement {
        let empty = rows.is_empty();
        let card = self
            .glass(30.)
            .w_full()
            .max_w(px(900.))
            .h_full()
            .p(px(20.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .relative()
                    .px(px(14.))
                    .text_size(px(25.))
                    .line_height(px(33.))
                    .font_weight(FontWeight::BOLD)
                    .child(title),
            )
            .child(
                div()
                    .id(id)
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .when(empty, |d| d.child(soft(16., none).px(px(14.))))
                    .children(rows),
            );
        div()
            .absolute()
            .top(px(112.))
            .bottom(px(146.))
            .left_0()
            .right_0()
            .px(px(36.))
            .flex()
            .justify_center()
            .child(card)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, name: &str, alias: Option<&str>) -> ItemKind {
        ItemKind {
            id: id.into(),
            name: name.into(),
            alias: alias.map(Into::into),
            stack: 64,
        }
    }

    #[test]
    fn items_are_found_by_either_name() {
        let items = [
            item(
                "minecraft:stripped_oak_log",
                "Soyulmuş Meşe Kütüğü",
                Some("Stripped Oak Log"),
            ),
            item("minecraft:oak_log", "Meşe Kütüğü", Some("Oak Log")),
            item("create:cogwheel", "Dişli", Some("Cogwheel")),
        ];
        let ids = |text: &str| -> Vec<_> {
            matching(&items, text)
                .iter()
                .map(|i| i.id.as_str())
                .collect()
        };
        assert_eq!(ids("mese kutugu")[0], "minecraft:oak_log");
        assert_eq!(ids("OAK LOG").len(), 2);
        assert_eq!(ids("create"), ["create:cogwheel"]);
        assert_eq!(ids("DİŞ"), ["create:cogwheel"]);
        assert!(ids("yok böyle").is_empty());
        assert_eq!(ids("").len(), 3);
    }

    #[test]
    fn deeds_read_like_sentences() {
        let deed = |kind, role, note: Option<&str>| {
            told(
                &Deed {
                    id: 1,
                    at_ms: 0,
                    kind,
                    player: "Baran".into(),
                    name: None,
                    by: None,
                    role,
                    note: note.map(Into::into),
                },
                &[ItemKind {
                    id: "minecraft:golden_apple".into(),
                    name: "Altın Elma".into(),
                    alias: Some("Golden Apple".into()),
                    stack: 64,
                }],
            )
            .0
        };
        assert_eq!(deed(DeedKind::Kick, None, Some("küfür")), "Atıldı: küfür");
        assert_eq!(deed(DeedKind::Ban, None, Some("")), "Yasaklandı");
        assert_eq!(
            deed(DeedKind::Promote, Some(Role::Moderator), None),
            "Moderatör yapıldı"
        );
        let given = |note| deed(DeedKind::Give, None, Some(note));
        assert_eq!(given("64 minecraft:golden_apple"), "Verildi: 64 Altın Elma");
        assert_eq!(given("1 mod:mavi_tas"), "Verildi: 1 mavi tas");
        assert_eq!(given("2 Golden Apple"), "Verildi: 2 Altın Elma");
        assert_eq!(given("64 Oak Log"), "Verildi: 64 Oak Log");
    }
}
