//! TPS ve belleğin geçmişi, eşik uyarıları.

use std::{cell::Cell, rc::Rc};

use gpui::{
    AnyElement, Bounds, Context, Div, FontWeight, IntoElement, MouseMoveEvent, PathBuilder, Pixels,
    canvas, div, point, prelude::*, px,
};
use slice_proto::{AlarmKind, Alarms, Ask, Game, StatPoint};

use crate::{
    icons::icon,
    live::{Wait, now_ms},
    motion::rise,
    rustgame::knob,
    shell::Shell,
    sound::{self, Sound, Taps},
    ui::{AMBER, bold, c, ink, round, soft, white},
};

const SPANS: [(u32, &str); 4] = [
    (1, "1 saat"),
    (6, "6 saat"),
    (24, "24 saat"),
    (168, "7 gün"),
];
/// Grafiklerin çizgi renkleri.
const SPEED: u32 = 0x7DDB4F;
const MEMORY: u32 = 0x8FB4FF;

/// Grafiklerin yeri; fareyle gezmek için.
pub type Plot = Rc<Cell<Bounds<Pixels>>>;

/// Haritada açılan geçmiş penceresi.
pub struct Pulse {
    pub hours: u32,
    /// Farenin grafikteki yeri, 0..=1.
    at: Option<f32>,
    plot: Plot,
}

/// Bir grafiğin çizilecek hâli: zaman 0..=1, değer.
struct Series {
    points: Vec<(f32, f32)>,
    low: f32,
    high: f32,
}

type Read = fn(&StatPoint) -> Option<f32>;

/// `from..to` arasındaki ölçümler. Tavan yuvarlaktır, çizgi kenara yapışmaz.
fn series(all: &[StatPoint], read: Read, span: (u64, u64), least_top: f32) -> Series {
    let (from, to) = span;
    let long = (to - from).max(1) as f32;
    let points: Vec<_> = all
        .iter()
        .filter(|p| (from..=to).contains(&p.at_ms))
        .filter_map(|p| Some(((p.at_ms - from) as f32 / long, read(p)?)))
        .collect();
    let most = points.iter().map(|p| p.1).fold(least_top, f32::max);
    let step = [0.5, 1.0, 2.0, 5.0, 10.0, 25.0, 50.0, 100.0, 250.0];
    let step = step.into_iter().find(|s| most / s <= 5.0).unwrap_or(500.0);
    Series {
        points,
        low: 0.0,
        high: (most / step).ceil() * step,
    }
}

impl Series {
    /// Ölçülmeyen aralıkta çizgi kopar: sunucu kapalıydı.
    fn runs(&self) -> Vec<&[(f32, f32)]> {
        let mut gaps: Vec<f32> = self.points.windows(2).map(|w| w[1].0 - w[0].0).collect();
        gaps.sort_by(f32::total_cmp);
        let usual = gaps.get(gaps.len() / 2).copied().unwrap_or(1.0);
        self.points
            .chunk_by(|a, b| b.0 - a.0 <= usual * 3.5)
            .collect()
    }

    /// Fareye en yakın ölçüm; uzaktaysa yok.
    fn near(&self, at: f32) -> Option<(f32, f32)> {
        let far = |p: &&(f32, f32)| (p.0 - at).abs();
        let found = self
            .points
            .iter()
            .min_by(|a, b| far(a).total_cmp(&far(b)))?;
        (far(&found) < 0.03).then_some(*found)
    }
}

/// "14.05" ya da uzun aralıkta "Pzt 14.05".
fn clock(at_ms: u64, days: bool) -> String {
    let at = jiff::Timestamp::from_millisecond(at_ms as i64).unwrap_or_default();
    let at = at.to_zoned(jiff::tz::TimeZone::system());
    let time = format!("{:02}.{:02}", at.hour(), at.minute());
    if !days {
        return time;
    }
    const DAYS: [&str; 7] = ["Pzt", "Sal", "Çar", "Per", "Cum", "Cmt", "Paz"];
    let day = DAYS[at.weekday().to_monday_zero_offset() as usize];
    format!("{day} {time}")
}

fn short(value: f32) -> String {
    format!("{value:.1}").replace(".0", "").replace('.', ",")
}

/// Listede bir ileri ya da geri; `None` listenin başıdır: kapalı.
fn step_speed(now: Option<f32>, up: bool, rust: bool) -> Option<f32> {
    let all: &[f32] = if rust {
        &[10.0, 15.0, 20.0, 30.0, 45.0, 60.0]
    } else {
        &[5.0, 10.0, 12.0, 15.0, 17.0, 18.0, 19.0]
    };
    match (now, up) {
        (None, true) => Some(all[0]),
        (None, false) => None,
        (Some(now), true) => all.iter().copied().find(|v| *v > now).or(Some(now)),
        (Some(now), false) => all.iter().rev().copied().find(|v| *v < now),
    }
}

impl Shell {
    pub fn toggle_pulse(&mut self) {
        self.power = None;
        if self.pulse.take().is_none() {
            self.pulse = Some(Pulse {
                hours: 1,
                at: None,
                plot: Rc::default(),
            });
            self.ask_stats();
        }
    }

    pub fn ask_stats(&mut self) {
        let Some(hours) = self.pulse.as_ref().map(|p| p.hours) else {
            return;
        };
        let Some(live) = &mut self.live else { return };
        if let Some(server) = live.current.clone() {
            live.ask(Ask::StatsPast { server, hours }, Wait::StatsPast);
        }
    }

    pub fn take_alarm(&mut self, kind: AlarmKind, on: bool, value: f32) {
        let rust = self.on_rust();
        let Some(live) = &mut self.live else { return };
        let slot = &mut live.alarmed[kind as usize];
        if std::mem::replace(slot, on) == on || !on {
            return;
        }
        let text = match kind {
            AlarmKind::Speed if rust => format!("Kare hızı {} oldu", short(value)),
            AlarmKind::Speed => format!("TPS {} oldu, sunucu yavaşladı", short(value)),
            AlarmKind::Memory => format!("Bellek {} GB oldu", short(value / 1024.0)),
        };
        sound::play(Sound::Fail);
        self.tell(text);
    }

    fn set_alarms(&mut self, change: impl FnOnce(&mut Alarms)) {
        let now = self.live.as_ref().and_then(|l| l.server());
        let mut alarms = now.map_or_else(Default::default, |s| s.alarms);
        change(&mut alarms);
        self.order(|server| Ask::SetAlarms { server, alarms });
    }

    /// Grafikler ve eşikler; sol alttaki kartın üstünde açılır.
    pub fn pulse_card(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let pulse = self.pulse.as_ref()?;
        let live = self.live.as_ref()?;
        let server = live.server()?;
        let rust = server.game == Game::Rust;
        let to = now_ms();
        let from = to - u64::from(pulse.hours) * 3_600_000;
        let days = pulse.hours > 24;
        let all = live.stats_past.as_deref();
        let points = all.unwrap_or_default();
        // Eşik de grafiğin içinde kalsın.
        let limit = server.alarms;
        let top = limit.memory_above_mb.map(|mb| mb as f32 / 1024.0);
        let speed: Read = if rust { |p| p.fps } else { |p| p.tps };
        let usual = if rust { 30.0 } else { 20.0 };
        let least = limit.speed_below.map_or(usual, |v| v.max(usual));
        let speeds = series(points, speed, (from, to), least);
        let memory: Read = |p| Some(p.memory_mb? as f32 / 1024.0);
        let memories = series(points, memory, (from, to), top.unwrap_or(1.0).max(1.0));

        let chips = SPANS.map(|(hours, label)| {
            let on = hours == pulse.hours;
            div()
                .id(label)
                .px(px(14.))
                .py(px(7.))
                .rounded(px(13.))
                .cursor_pointer()
                .taps()
                .when(on, |d| d.bg(gpui::white()).text_color(ink()))
                .when(!on, |d| d.hover(|s| s.bg(white(0.12))))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(pulse) = &mut this.pulse {
                        pulse.hours = hours;
                    }
                    this.ask_stats();
                    cx.notify();
                }))
                .child(bold(14.5, label))
        });
        let close = round("pulse-close", "x", "Kapat", white(0.14))
            .size(px(42.))
            .on_click(cx.listener(|this, _, _, cx| {
                this.pulse = None;
                cx.notify();
            }));
        let head = div()
            .relative()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                div()
                    .flex_1()
                    .text_size(px(22.))
                    .font_weight(FontWeight::BOLD)
                    .child("Geçmiş"),
            )
            .children(chips)
            .child(div().w(px(6.)))
            .child(close);

        let names = if rust {
            ("Kare hızı", " kare/sn")
        } else {
            ("TPS", " TPS")
        };
        let first = self.graph(names.0, names.1, SPEED, &speeds, limit.speed_below, pulse);
        let second = self.graph("Bellek", " GB", MEMORY, &memories, top, pulse);
        let area = pulse.plot.clone();
        // İki grafik aynı zamanı gösterir; fare ikisinde birden okur.
        let graphs = div()
            .id("graphs")
            .relative()
            .flex()
            .flex_col()
            .gap(px(14.))
            .on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, _, cx| {
                let area = area.get();
                let at = (e.position.x - area.left()) / area.size.width.max(px(1.));
                if let Some(pulse) = &mut this.pulse {
                    pulse.at = (0.0..=1.0).contains(&at).then_some(at);
                }
                cx.notify();
            }))
            .on_hover(cx.listener(|this, on: &bool, _, cx| {
                if let Some(pulse) = this.pulse.as_mut().filter(|_| !on) {
                    pulse.at = None;
                }
                cx.notify();
            }))
            .child(first)
            .child(second);
        let read = |at: f32| from + (at * (to - from) as f32) as u64;
        let axis = div()
            .relative()
            .flex()
            .justify_between()
            .pl(px(44.))
            .child(soft(13., clock(from, days)))
            .children(pulse.at.map(|at| bold(13., clock(read(at), days))))
            .child(soft(13., "şimdi"));
        let note = match all {
            None => Some("Okunuyor"),
            Some([]) => Some("Bu aralıkta ölçüm yok. Sunucu açıkken dakikada bir ölçülür."),
            _ => None,
        };

        let used = live.stats.map_or(server.memory_mb, |s| s.memory_mb);
        let speed_text = limit.speed_below.map_or("Kapalı".into(), short);
        let memory_text = match limit.memory_above_mb {
            Some(mb) => format!("{} GB", short(mb as f32 / 1024.0)),
            None => "Kapalı".into(),
        };
        let speed_knob = knob(
            if rust {
                "Kare hızı uyarısı"
            } else {
                "TPS uyarısı"
            },
            "Altına inince",
            speed_text,
            move |this: &mut Shell, up| {
                this.set_alarms(|a| a.speed_below = step_speed(a.speed_below, up, rust));
            },
            cx,
        );
        let memory_knob = knob(
            "Bellek uyarısı",
            "Bunu geçince",
            memory_text,
            move |this: &mut Shell, up| {
                this.set_alarms(|a| {
                    // İlk eşik bugünkünden biraz yukarıda başlar.
                    let first = (used + 1024).next_multiple_of(512);
                    a.memory_above_mb = match (a.memory_above_mb, up) {
                        (None, true) => Some(first),
                        (None, false) => None,
                        (Some(mb), true) => Some(mb + 512),
                        (Some(mb), false) => Some(mb - 512).filter(|mb| *mb >= 1024),
                    };
                });
            },
            cx,
        );
        let alarms = div()
            .relative()
            .flex()
            .gap(px(22.))
            .child(div().flex_1().min_w_0().child(speed_knob))
            .child(div().flex_1().min_w_0().child(memory_knob));
        let card = self
            .glass(28.)
            .relative()
            .w(px(720.))
            .p(px(22.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(head)
            .child(graphs)
            .child(axis)
            .children(note.map(|text| soft(15., text).relative()))
            .child(alarms);
        let place = div()
            .absolute()
            .left(px(28.))
            .bottom(px(self.low() + 98.))
            .child(rise(card, "pulse-card", 0));
        Some(place.into_any_element())
    }

    /// Tek çizgilik grafik: adı ve değeri üstünde, eşiği kesik çizgi.
    fn graph(
        &self,
        name: &'static str,
        unit: &'static str,
        color: u32,
        series: &Series,
        limit: Option<f32>,
        pulse: &Pulse,
    ) -> Div {
        let near = pulse.at.and_then(|at| series.near(at));
        let shown = near.or(series.points.last().copied());
        let value = shown.map_or("–".into(), |(_, v)| format!("{}{unit}", short(v)));
        let (low, high) = (series.low, series.high);
        let up = move |v: f32| ((v - low) / (high - low).max(0.001)).clamp(0.0, 1.0);
        let runs: Vec<Vec<(f32, f32)>> = series
            .runs()
            .into_iter()
            .map(|run| run.iter().map(|(x, v)| (*x, up(*v))).collect())
            .collect();
        let limit = limit.map(up);
        let mark = near.map(|(x, v)| (x, up(v)));
        let plot = pulse.plot.clone();
        let picture = canvas(
            move |area, _, _| plot.set(area),
            move |area, _, window, _| {
                let at = |x: f32, y: f32| {
                    point(
                        area.left() + area.size.width * x,
                        area.bottom() - area.size.height * y,
                    )
                };
                let mut stroke = |width: f32, tone, path: &[(f32, f32)], dash: bool| {
                    let mut line = PathBuilder::stroke(px(width));
                    if dash {
                        line = line.dash_array(&[px(6.), px(5.)]);
                    }
                    for (i, (x, y)) in path.iter().enumerate() {
                        if i == 0 {
                            line.move_to(at(*x, *y));
                        } else {
                            line.line_to(at(*x, *y));
                        }
                    }
                    if let Ok(line) = line.build() {
                        window.paint_path(line, tone);
                    }
                };
                for y in [0.0, 0.5, 1.0] {
                    stroke(1.0, white(0.1), &[(0.0, y), (1.0, y)], false);
                }
                if let Some(y) = limit {
                    stroke(1.5, c(AMBER), &[(0.0, y), (1.0, y)], true);
                }
                for run in &runs {
                    // Tek ölçüm de görünsün.
                    match run.as_slice() {
                        [(x, y)] => {
                            stroke(4.0, c(color), &[(x - 0.002, *y), (x + 0.002, *y)], false)
                        }
                        run => stroke(2.0, c(color), run, false),
                    }
                }
                if let Some((x, y)) = mark {
                    stroke(1.0, white(0.45), &[(x, 0.0), (x, 1.0)], false);
                    let (r, middle) = (px(4.5), at(x, y));
                    let mut dot = PathBuilder::fill();
                    dot.move_to(point(middle.x - r, middle.y));
                    dot.arc_to(
                        point(r, r),
                        px(0.),
                        false,
                        true,
                        point(middle.x + r, middle.y),
                    );
                    dot.arc_to(
                        point(r, r),
                        px(0.),
                        false,
                        true,
                        point(middle.x - r, middle.y),
                    );
                    if let Ok(dot) = dot.build() {
                        window.paint_path(dot, c(color));
                    }
                }
            },
        )
        .size_full();
        div()
            .relative()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    .mb(px(7.))
                    .child(div().size(px(10.)).rounded_full().bg(c(color)))
                    .child(soft(15., name))
                    .child(bold(17., value)),
            )
            .child(
                div()
                    .flex()
                    .h(px(96.))
                    .child(
                        div()
                            .w(px(44.))
                            .flex_none()
                            .flex()
                            .flex_col()
                            .justify_between()
                            .child(soft(12.5, short(high)))
                            .child(soft(12.5, short(low))),
                    )
                    .child(div().flex_1().min_w_0().h_full().child(picture)),
            )
    }

    /// Eşiği aşılan ölçümün yanındaki simge.
    pub fn alarm_mark(&self, kind: AlarmKind) -> Option<impl IntoElement + use<>> {
        let on = self.live.as_ref()?.alarmed[kind as usize];
        on.then(|| icon("bell-ringing", 17., c(AMBER)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(at_ms: u64, tps: Option<f32>) -> StatPoint {
        StatPoint {
            at_ms,
            tps,
            fps: None,
            memory_mb: None,
            cpu: None,
            players: 0,
        }
    }

    #[test]
    fn the_line_breaks_where_nothing_was_measured() {
        let mut all: Vec<_> = (0..10).map(|i| at(i * 60, Some(20.0))).collect();
        all.extend((30..40).map(|i| at(i * 60, Some(12.0))));
        all.push(at(2390, None));
        let line = series(&all, |p| p.tps, (0, 2400), 20.0);
        assert_eq!(line.runs().len(), 2);
        assert_eq!((line.points.len(), line.high), (20, 20.0));
        // Boşluğun ortasında değer uydurulmaz.
        assert_eq!(line.near(0.5), None);
        assert_eq!(line.near(0.01).map(|p| p.1), Some(20.0));
    }

    #[test]
    fn the_scale_ends_on_a_round_number() {
        let top = |v: f32| series(&[at(0, Some(v))], |p| p.tps, (0, 1), 1.0).high;
        assert_eq!((top(0.4), top(4.3), top(23.0)), (1.0, 5.0, 25.0));
        let none = series(&[], |p| p.tps, (0, 1), 20.0);
        assert!(none.runs().is_empty() && none.high == 20.0);
    }

    #[test]
    fn alarms_step_and_switch_off() {
        assert_eq!(step_speed(None, true, false), Some(5.0));
        assert_eq!(step_speed(Some(5.0), false, false), None);
        assert_eq!(step_speed(Some(19.0), true, false), Some(19.0));
        assert_eq!(step_speed(Some(20.0), true, true), Some(30.0));
    }
}
