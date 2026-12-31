//! Rust sunucusunun yetkilileri: SteamID ile yönetici yapmak ve yetkiyi almak.

use gpui::{Context, Div, FontWeight, Window, div, prelude::*, px};
use slice_proto::{Ask, Role, Staff};

use crate::{
    live::Wait,
    motion::thumb,
    shell::{Field, Shell},
    sound::Taps,
    ui::{LIME, bold, c, ink, pill, round, soft, white},
};

/// SteamID64 mü? Hepsi 17 hanelidir ve 7656119 ile başlar; profil adresi de yapıştırılabilir.
fn steam_id(text: &str) -> Option<String> {
    let text = text.trim().trim_end_matches('/');
    let id = text.rsplit('/').next()?;
    let good =
        id.len() == 17 && id.starts_with("7656119") && id.bytes().all(|b| b.is_ascii_digit());
    good.then(|| id.to_owned())
}

/// Minecraft oyuncu adı mı?
fn player_name(text: &str) -> Option<String> {
    let name = text.trim();
    let good = (1..=16).contains(&name.len())
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    good.then(|| name.to_owned())
}

impl Shell {
    pub fn ask_staff(&mut self) {
        let Some(live) = &mut self.live else { return };
        if let Some(server) = live.current.clone() {
            live.ask(Ask::Staff { server }, Wait::Staff);
        }
    }

    pub fn set_staff(&mut self, player: String, name: Option<String>, role: Option<Role>) {
        let Some(live) = &mut self.live else { return };
        let Some(server) = live.current.clone() else {
            return;
        };
        let ask = Ask::SetStaff {
            server,
            player,
            name,
            role,
        };
        live.ask(ask, Wait::StaffSet);
    }

    pub fn add_staff(&mut self) {
        let text = self.text(Field::Staff);
        let (player, wrong) = if self.on_rust() {
            let wrong = "SteamID 17 haneli bir sayıdır ve 7656119 ile başlar";
            (steam_id(text), wrong)
        } else {
            let wrong = "Oyuncu adı harf, rakam ve alt çizgiden oluşur";
            (player_name(text), wrong)
        };
        let Some(player) = player else {
            self.tell(wrong);
            return;
        };
        self.take_text(Field::Staff);
        let name = self
            .people
            .iter()
            .find(|p| p.steam.as_ref() == Some(&player));
        let name = name.map(|p| p.name.to_string());
        let role = self.staff_role;
        self.set_staff(player, name, Some(role));
    }

    pub fn staff_card(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let staff: &[Staff] = self.live.as_ref().map_or(&[], |l| &l.staff);
        let rows = staff.iter().enumerate().map(|(i, person)| {
            let (id, name) = (person.player.clone(), person.name.clone());
            let role = match person.role {
                Role::Owner => "Yönetici",
                Role::Moderator => "Moderatör",
            };
            div()
                .relative()
                .flex()
                .items_center()
                .gap(px(12.))
                .px(px(16.))
                .py(px(9.))
                .rounded(px(16.))
                .bg(white(0.1))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            bold(16., person.name.clone().unwrap_or(person.player.clone()))
                                .truncate(),
                        )
                        .child(
                            soft(
                                14.,
                                match &person.name {
                                    _ if person.waits => {
                                        format!("{role}, yeniden başlayınca")
                                    }
                                    Some(name) if *name != person.player => {
                                        format!("{role}, {}", person.player)
                                    }
                                    _ => role.into(),
                                },
                            )
                            .truncate(),
                        ),
                )
                .child(
                    round(("staff-out", i), "x", "Yetkisini al", white(0.14))
                        .size(px(38.))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.set_staff(id.clone(), name.clone(), None);
                            cx.notify();
                        })),
                )
        });
        let rows: Vec<_> = rows.collect();
        let part = |label: &'static str, role: Role, cx: &mut Context<Self>| {
            div()
                .id(label)
                .relative()
                .flex_1()
                .flex()
                .justify_center()
                .py(px(10.))
                .rounded(px(15.))
                .cursor_pointer()
                .taps()
                .when(self.staff_role == role, |d| d.text_color(ink()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.staff_role = role;
                    cx.notify();
                }))
                .child(bold(15., label))
        };
        self.glass(30.)
            .relative()
            .p(px(30.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .relative()
                    .text_size(px(25.))
                    .font_weight(FontWeight::BOLD)
                    .child("Yetkililer"),
            )
            .when(rows.is_empty(), |d| {
                d.child(soft(
                    15.5,
                    if self.on_rust() {
                        "Oyunda yönetici olmak için kendi SteamID'ni ekle. Steam'de profil adresinin sonundaki 17 haneli sayıdır."
                    } else {
                        "Yönetici bütün komutları kullanır. Moderatör oyuncuları atar ve yasaklar."
                    },
                ))
            })
            .children(rows)
            .child(
                div()
                    .relative()
                    .h(px(50.))
                    .px(px(18.))
                    .rounded(px(16.))
                    .bg(white(0.13))
                    .text_size(px(16.))
                    .overflow_hidden()
                    .child(self.input(
                        Field::Staff,
                        if self.on_rust() {
                            "SteamID ya da profil adresi"
                        } else {
                            "Oyuncunun adı"
                        },
                        window,
                        cx,
                    )),
            )
            .child(
                div()
                    .relative()
                    .p(px(5.))
                    .rounded(px(19.))
                    .bg(white(0.12))
                    .child(
                        div()
                            .relative()
                            .flex()
                            .child(thumb(
                                "staff-role",
                                usize::from(self.staff_role == Role::Moderator),
                                2,
                                gpui::white(),
                                15.,
                            ))
                            .child(part("Yönetici", Role::Owner, cx))
                            .child(part("Moderatör", Role::Moderator, cx)),
                    ),
            )
            .child(
                pill("staff-add", "Yetki ver", c(LIME), c(0x10200A))
                    .relative()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.add_staff();
                        cx.notify();
                    })),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_checked_too() {
        assert_eq!(player_name(" Baran_07 ").as_deref(), Some("Baran_07"));
        for bad in ["", "iki kelime", "çınar", "on_yedi_harfli_ad", "@a"] {
            assert_eq!(player_name(bad), None, "{bad}");
        }
    }

    #[test]
    fn only_real_steam_ids_get_power() {
        let id = "76561198000000001";
        assert_eq!(steam_id(&format!(" {id} ")).as_deref(), Some(id));
        let page = format!("https://steamcommunity.com/profiles/{id}/");
        assert_eq!(steam_id(&page).as_deref(), Some(id));
        for bad in [
            "",
            "12345",
            "7656119800000000a",
            "https://steamcommunity.com/id/ad",
        ] {
            assert_eq!(steam_id(bad), None, "{bad}");
        }
    }
}
