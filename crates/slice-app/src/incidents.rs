//! Rust sunucusunda olanlar: oyuncu ölümleri ve F7 ihbarları.

use gpui::{AnyElement, Context, FontWeight, SharedString, div, prelude::*, px};
use slice_proto::{Ask, Death, DeathCause, Report, ReportKind};

use crate::{
    backups::when,
    icons::icon,
    live::{Wait, now_ms},
    map::Spot,
    shell::{Page, Shell},
    sound::Taps,
    ui::{bold, c, soft, tip, white},
};

/// Haritada bu kadar yeni ölümler durur.
const RECENT_MS: u64 = 60 * 60 * 1000;

/// Haritada yeri gösterilen ölümler, yeniden eskiye.
pub fn recent(deaths: &[Death]) -> impl Iterator<Item = &Death> {
    let now = now_ms();
    let all = deaths.iter().rev().take(60);
    all.filter(move |d| d.position.is_some() && now.saturating_sub(d.at_ms) < RECENT_MS)
}
/// Servisin tuttuğu kadar.
const DEATHS: usize = 500;
const REPORTS: usize = 100;

/// Oyunun söylediği nedenlerden bilinenler. Ötekiler olduğu gibi yazılır.
const CAUSES: [(&str, &str); 8] = [
    ("hunger", "Açlıktan öldü"),
    ("thirst", "Susuzluktan öldü"),
    ("cold", "Soğuktan dondu"),
    ("heat", "Sıcaktan öldü"),
    ("bleeding", "Kan kaybından öldü"),
    ("radiation", "Radyasyondan öldü"),
    ("drowned", "Boğuldu"),
    ("explosion", "Patlamada öldü"),
];

fn victim(death: &Death) -> &str {
    death.victim_name.as_deref().unwrap_or(&death.victim)
}

/// Ölümün tek satırlık anlatımı.
fn story(death: &Death) -> String {
    let by = death.by_name.as_deref().or(death.by.as_deref());
    match (death.cause, by) {
        (DeathCause::Player | DeathCause::Npc, Some(by)) => format!("Öldüren: {by}"),
        (DeathCause::Player, None) => "Bir oyuncu öldürdü".into(),
        (DeathCause::Npc, None) => "Oyunun bir varlığı öldürdü".into(),
        (DeathCause::Suicide, _) => "Kendini öldürdü".into(),
        (DeathCause::Fall, _) => "Düşerek öldü".into(),
        (DeathCause::Other, reason) => {
            let reason = reason.unwrap_or_default();
            let known = CAUSES.iter().find(|k| k.0.eq_ignore_ascii_case(reason));
            match known {
                Some((_, text)) => (*text).into(),
                None if reason.is_empty() => "Nedeni bilinmiyor".into(),
                None => format!("Neden: {reason}"),
            }
        }
    }
}

fn topic(kind: Option<ReportKind>) -> &'static str {
    match kind {
        Some(ReportKind::Bug) => "Hata",
        Some(ReportKind::Cheat) => "Hile",
        Some(ReportKind::Abuse) => "Kötü davranış",
        Some(ReportKind::Idea) => "Öneri",
        Some(ReportKind::General) | None => "İhbar",
    }
}

/// Okunabilen parçalar; hiçbiri okunamadıysa sunucunun yazdığı satır.
fn words(report: &Report) -> String {
    let parts = [&report.subject, &report.message];
    let parts = parts.into_iter().flatten().filter(|t| !t.is_empty());
    let text = parts.cloned().collect::<Vec<_>>().join(": ");
    if text.is_empty() {
        report.raw.clone()
    } else {
        text
    }
}

/// Aynı kimlikle gelen ihbar öncekinin tamamlanmışıdır.
fn file(all: &mut Vec<Report>, new: Report) {
    match all.iter_mut().find(|r| r.id == new.id) {
        Some(old) => *old = new,
        None => all.push(new),
    }
    all.drain(..all.len().saturating_sub(REPORTS));
}

fn place(death: &Death) -> Option<Spot> {
    let at = death.position.as_ref()?;
    Some((at.x as f32, at.z as f32))
}

impl Shell {
    pub fn ask_incidents(&mut self) {
        let Some(live) = &mut self.live else { return };
        if let Some(server) = live.current.clone() {
            live.ask(
                Ask::Deaths {
                    server: server.clone(),
                },
                Wait::Deaths,
            );
            live.ask(Ask::Reports { server }, Wait::Reports);
        }
    }

    pub fn take_death(&mut self, death: Death) {
        if let Some(live) = &mut self.live {
            live.deaths.push(death);
            let extra = live.deaths.len().saturating_sub(DEATHS);
            live.deaths.drain(..extra);
        }
    }

    pub fn take_report(&mut self, report: Report) {
        let looking = self.page == Page::Damage;
        if let Some(live) = &mut self.live {
            let new = live.reports.iter().all(|r| r.id != report.id);
            live.fresh_reports += u32::from(new && !looking);
            file(&mut live.reports, report);
        }
    }

    pub fn incident_titles(&self) -> (SharedString, SharedString) {
        let count = self.live.as_ref();
        let (deaths, reports) = count.map_or((0, 0), |l| (l.deaths.len(), l.reports.len()));
        let about = match (deaths, reports) {
            (0, 0) => "Kim öldü, kim ihbar etti?".into(),
            _ => format!("{deaths} ölüm, {reports} ihbar"),
        };
        ("Olaylar".into(), about.into())
    }

    /// Olayın yerini haritada açar.
    fn show_place(&mut self, at: Spot) {
        self.surface();
        self.selected = None;
        self.follow = false;
        self.page = Page::Map;
        let view = &mut self.views[self.dim];
        view.center = at;
        view.scale = view.scale.max(1.0);
        if let Some(live) = &mut self.live {
            live.filters.deaths = true;
        }
    }

    pub fn incidents_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(live) = &self.live else {
            return div().into_any_element();
        };
        let grid = self.grid();
        let deaths = live.deaths.iter().rev().take(100).enumerate();
        let deaths = deaths.map(|(i, death)| {
            let at = place(death);
            let cell = at.and_then(|at| grid?.name(at));
            let (glyph, color) = match death.cause {
                DeathCause::Player => ("sword", 0xCE2B2B),
                DeathCause::Npc => ("skull", 0xB5542B),
                _ => ("skull", 0x5B6166),
            };
            div()
                .id(("death", i))
                .relative()
                .flex()
                .items_center()
                .gap(px(14.))
                .px(px(12.))
                .py(px(9.))
                .rounded(px(18.))
                .when_some(at, |d, at| {
                    d.cursor_pointer()
                        .taps()
                        .hover(|s| s.bg(white(0.1)))
                        .tooltip(tip("Haritada göster"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.show_place(at);
                            cx.notify();
                        }))
                })
                .child(badge(glyph, color))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(bold(17., victim(death).to_owned()).truncate())
                        .child(soft(14.5, story(death)).truncate()),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_end()
                        .child(bold(15., cell.unwrap_or_default()))
                        .child(soft(13.5, when(death.at_ms))),
                )
        });
        let deaths: Vec<_> = deaths.map(IntoElement::into_any_element).collect();
        let reports = live.reports.iter().rev().map(|report| {
            let name =
                |name: &Option<String>, id: &Option<String>| name.clone().or_else(|| id.clone());
            let by = name(&report.by_name, &report.by);
            let about = match (name(&report.target_name, &report.target), by) {
                (Some(target), Some(by)) => format!("{target} hakkında, ihbar eden {by}"),
                (Some(target), None) => format!("{target} hakkında"),
                (None, Some(by)) => format!("İhbar eden {by}"),
                (None, None) => String::new(),
            };
            div()
                .relative()
                .px(px(18.))
                .py(px(14.))
                .rounded(px(18.))
                .bg(white(0.1))
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .child(bold(16., topic(report.kind)))
                        .child(soft(13.5, when(report.at_ms))),
                )
                .when(!about.is_empty(), |d| d.child(soft(14.5, about)))
                .child(div().text_size(px(16.)).child(words(report)))
        });
        let reports: Vec<_> = reports.map(IntoElement::into_any_element).collect();
        let column = |id: &'static str, title: &'static str, none: &'static str, rows: Vec<_>| {
            let empty = rows.is_empty();
            self.glass(30.)
                .relative()
                .flex_1()
                .min_w_0()
                .h_full()
                .p(px(20.))
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(
                    div()
                        .relative()
                        .px(px(12.))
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
                        .gap(px(if id == "reports" { 10. } else { 2. }))
                        .when(empty, |d| d.child(soft(16., none).px(px(12.))))
                        .children(rows),
                )
        };
        div()
            .absolute()
            .top(px(112.))
            .bottom(px(140.))
            .left(px(72.))
            .right(px(72.))
            .flex()
            .gap(px(20.))
            .child(column(
                "deaths",
                "Ölümler",
                "Henüz kimse ölmedi. Sıfırlayınca bu liste de sıfırlanır.",
                deaths,
            ))
            .child(column(
                "reports",
                "İhbarlar",
                "Oyuncular oyunda F7'ye basıp ihbar edince burada görünür.",
                reports,
            ))
            .into_any_element()
    }

    /// Son bir saatte ölünen yerler.
    pub fn death_pins(&self) -> Vec<AnyElement> {
        let Some(live) = self.live.as_ref().filter(|l| l.filters.deaths) else {
            return Vec::new();
        };
        let area = self.area;
        recent(&live.deaths)
            .enumerate()
            .filter_map(|(i, death)| {
                let height = death.position.as_ref()?.y as f32;
                let (x, y) = self.spot_of(place(death)?, height)?;
                let seen = (-20.0..area.0 + 20.0).contains(&x) && (-20.0..area.1).contains(&y);
                seen.then(|| {
                    let about =
                        format!("{}: {}, {}", victim(death), story(death), when(death.at_ms));
                    div()
                        .id(("death-pin", i))
                        .absolute()
                        .left(px(x - 13.))
                        .top(px(y - 13.))
                        .size(px(26.))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(c(0x17191C))
                        .border_1()
                        .border_color(c(0xFF6A55))
                        .shadow_md()
                        .tooltip(tip(about))
                        .child(icon("skull", 16., gpui::white()))
                        .into_any_element()
                })
            })
            .collect()
    }
}

fn badge(glyph: &'static str, color: u32) -> impl IntoElement {
    div()
        .size(px(44.))
        .flex_none()
        .rounded(px(14.))
        .bg(c(color))
        .flex()
        .items_center()
        .justify_center()
        .child(icon(glyph, 23., gpui::white()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn death(cause: DeathCause, by_name: Option<&str>) -> Death {
        Death {
            at_ms: 0,
            victim: "76561198000000001".into(),
            victim_name: None,
            by: None,
            by_name: by_name.map(Into::into),
            cause,
            position: None,
            raw: String::new(),
        }
    }

    #[test]
    fn deaths_read_like_sentences() {
        let told = |cause, by| story(&death(cause, by));
        assert_eq!(
            told(DeathCause::Npc, Some("Scientist")),
            "Öldüren: Scientist"
        );
        // Oyunun söylediği neden, öldüren biri gibi yazılmaz.
        assert_eq!(told(DeathCause::Other, Some("Hunger")), "Açlıktan öldü");
        assert_eq!(told(DeathCause::Other, Some("Laser")), "Neden: Laser");
        assert_eq!(told(DeathCause::Other, None), "Nedeni bilinmiyor");
        assert_eq!(victim(&death(DeathCause::Fall, None)), "76561198000000001");
    }

    #[test]
    fn a_completed_report_replaces_the_first_one() {
        let report = |id: u64, message: Option<&str>| Report {
            id,
            at_ms: 0,
            by: None,
            by_name: None,
            target: None,
            target_name: None,
            kind: None,
            subject: None,
            message: message.map(Into::into),
            raw: "ham satır".into(),
        };
        let mut all = vec![report(1, None), report(2, None)];
        assert_eq!(words(&all[0]), "ham satır");
        file(&mut all, report(1, Some("duvardan geçiyor")));
        assert_eq!(
            (all.len(), words(&all[0]).as_str()),
            (2, "duvardan geçiyor")
        );
        for id in 3..200 {
            file(&mut all, report(id, None));
        }
        assert_eq!((all.len(), all[0].id), (REPORTS, 100));
    }
}
