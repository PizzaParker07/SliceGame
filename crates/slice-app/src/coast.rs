//! Rust oyununa özgü harita parçaları: önemli yerlerin simgesi ve oyundaki ızgara.

use gpui::{AnyElement, IntoElement, canvas, div, fill, point, prelude::*, px, size};

use slice_proto::Thing;

use crate::{
    icons::icon,
    map::Spot,
    shell::Shell,
    ui::{bold, c, tip, white},
};

/// Prefab adında geçen söz, simge, renk. Önce yazılan kazanır ve sıkışınca o kalır. Mağara,
/// su kuyusu gibi küçük yerler listede yoktur, haritada gösterilmez.
pub const MONUMENTS: [(&str, &str, u32); 27] = [
    ("launch_site", "rocket-launch", 0xCE422B),
    ("nuclear_missile_silo", "radioactive", 0xC9A227),
    ("military_tunnel", "skull", 0x8C2A2A),
    ("oilrig", "drop", 0xB5542B),
    ("oil_rig", "drop", 0xB5542B),
    ("compound", "storefront", 0x3E8E5A),
    ("bandit_town", "hand-coins", 0x3E8E5A),
    ("airfield", "airplane-tilt", 0x4F7FBF),
    ("powerplant", "lightning", 0xC9A227),
    ("trainyard", "train-simple", 0x7A6248),
    ("water_treatment", "drop", 0x2C8FB0),
    ("excavator", "shovel", 0xB5542B),
    ("military_base", "shield", 0x6B7340),
    ("arctic_research", "snowflake", 0x5E9CC4),
    ("ferry_terminal", "boat", 0x2C6FA8),
    ("harbor", "anchor", 0x2C6FA8),
    ("satellite_dish", "broadcast", 0x7A8188),
    ("sphere_tank", "globe-hemisphere-west", 0x7A8188),
    ("junkyard", "car", 0x7A6248),
    ("radtown", "radioactive", 0x7A6248),
    ("ziggurat", "sun", 0x4F7A3A),
    ("fishing_village", "fish", 0x2C8FB0),
    ("stables", "horse", 0x8A6242),
    ("lighthouse", "lighthouse", 0x7A8188),
    ("mining_quarry", "shovel", 0x7A6248),
    ("supermarket", "storefront", 0x7A8188),
    ("gas_station", "gas-pump", 0x7A8188),
];

/// Prefab adında geçen söz, Türkçe adı, simge, renk. Önce yazılan kazanır ve üstte durur.
const THINGS: [(&str, &str, &str, u32); 24] = [
    ("patrolhelicopter", "Devriye helikopteri", "fan", 0xCE2B2B),
    ("cargoship", "Kargo gemisi", "boat", 0xCE6A2B),
    ("ch47", "Chinook", "fan", 0xCE6A2B),
    ("bradleyapc", "Bradley", "shield-warning", 0xCE2B2B),
    ("travellingvendor", "Gezgin satıcı", "truck", 0x3E8E5A),
    ("attackhelicopter", "Saldırı helikopteri", "fan", 0x4F7FBF),
    ("scraptransport", "Nakliye helikopteri", "fan", 0x4F7FBF),
    ("minicopter", "Minikopter", "fan", 0x4F7FBF),
    ("hotairballoon", "Balon", "balloon", 0x4F7FBF),
    ("mlrs", "MLRS", "rocket-launch", 0x7A8188),
    ("submarine", "Denizaltı", "anchor", 0x2C6FA8),
    ("tugboat", "Römorkör", "boat", 0x2C6FA8),
    ("boat", "Tekne", "sailboat", 0x2C6FA8),
    ("rhib", "Bot", "sailboat", 0x2C6FA8),
    ("kayak", "Kano", "sailboat", 0x2C6FA8),
    ("car_spawned", "Araba", "car", 0x7A6248),
    ("horse", "At", "horse", 0x8A6242),
    ("motorbike", "Motosiklet", "moped", 0x7A6248),
    ("bike", "Bisiklet", "moped", 0x7A6248),
    ("trike", "Bisiklet", "moped", 0x7A6248),
    ("snowmobile", "Kar motosikleti", "moped", 0x5E9CC4),
    ("workcart", "Vagon", "train-simple", 0x7A6248),
    ("crane", "Vinç", "truck", 0xC9A227),
    ("cupboard.tool", "Alet dolabı", "toolbox", 0xA8743A),
];

/// Oyundaki harita ızgarası; kuralı docs/rust.md'de.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
    size: f32,
    /// Hücrenin kenarı, metre.
    side: f32,
}

impl Grid {
    pub fn new(world: u32) -> Option<Self> {
        let count = (world as f32 / 146.285_72 + 0.001).floor() as u32;
        let side = world.checked_div(count)?;
        Some(Self {
            size: world as f32,
            side: side as f32,
        })
    }

    /// Konumun hücresi, örneğin "K12". Haritanın dışında `None`.
    pub fn name(self, at: Spot) -> Option<String> {
        let part = |v: f32| ((v + self.size / 2.0) / self.side).floor() as i32;
        let inside = |v: f32| v.abs() <= self.size / 2.0;
        (inside(at.0) && inside(at.1)).then(|| format!("{}{}", letters(part(at.0)), part(at.1)))
    }
}

/// 0 → A, 25 → Z, 26 → AA.
fn letters(mut column: i32) -> String {
    let mut out = String::new();
    loop {
        out.insert(0, (b'A' + (column % 26) as u8) as char);
        column = column / 26 - 1;
        if column < 0 {
            return out;
        }
    }
}

impl Shell {
    /// Bakılan Rust sunucusunun ızgarası.
    pub fn grid(&self) -> Option<Grid> {
        let server = self.live.as_ref()?.server()?;
        Grid::new(server.world_size.filter(|_| self.on_rust())?)
    }

    /// Araçlar, helikopterler ve oyuncuların dolapları; önemli yerlerden küçük durur.
    pub fn thing_pins(&self) -> Vec<AnyElement> {
        let Some(live) = self.live.as_ref().filter(|l| l.show_things) else {
            return Vec::new();
        };
        let (area, grid) = (self.area, self.grid());
        let deep = self.deep().is_some_and(|d| d.picture.is_some());
        let near = deep || grid.is_none_or(|g| g.side * self.view().scale > 90.0);
        let mut seen: Vec<_> = live
            .things
            .iter()
            .filter_map(|thing| {
                let rank = THINGS.iter().position(|t| thing.kind.contains(t.0))?;
                // Uzaktan yalnızca olaylar, helikopterler ve dolaplar; arabalar yaklaşınca.
                let always = rank < 8 || rank == THINGS.len() - 1;
                always.then_some(()).or(near.then_some(()))?;
                let at = self.spot_of((thing.x, thing.z), thing.y)?;
                let inside =
                    (-20.0..area.0 + 20.0).contains(&at.0) && (-20.0..area.1).contains(&at.1);
                inside.then_some((rank, at, thing))
            })
            .collect();
        seen.sort_by_key(|(rank, _, thing)| (*rank, thing.id));
        let mut kept: Vec<(usize, Spot, &Thing)> = Vec::new();
        for new in seen {
            let far = |o: &(usize, Spot, &Thing)| (o.1.0 - new.1.0).hypot(o.1.1 - new.1.1) > 20.0;
            if kept.len() < 160 && kept.iter().all(far) {
                kept.push(new);
            }
        }
        // Önemliler en son çizilir, üstte kalır.
        kept.into_iter()
            .rev()
            .map(|(rank, (x, y), thing)| {
                let (_, name, glyph, color) = THINGS[rank];
                let cell = grid.and_then(|g| g.name((thing.x, thing.z)));
                let about = cell.map_or(name.into(), |cell| format!("{name}, {cell}"));
                let side = if rank < 5 { 32.0 } else { 23.0 };
                div()
                    .id(("thing", thing.id as usize))
                    .absolute()
                    .left(px(x - side / 2.0))
                    .top(px(y - side / 2.0))
                    .size(px(side))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(c(color))
                    .border_1()
                    .border_color(gpui::white().opacity(0.85))
                    .shadow_md()
                    .tooltip(tip(about))
                    .child(icon(glyph, side * 0.58, gpui::white()))
                    .into_any_element()
            })
            .collect()
    }

    /// Haritanın üstünde ince çizgiler ve köşelerde hücre adları.
    pub fn grid_lines(&self) -> Option<impl IntoElement> {
        let grid = self.grid().filter(|_| self.charted())?;
        let (view, area) = (self.view(), self.area);
        let side = grid.side * view.scale;
        // Uzaktan bakınca çizgiler, biraz yaklaşana kadar da adlar haritayı kapatır.
        if side < 26.0 {
            return None;
        }
        let half = grid.size / 2.0;
        let (low, high) = (
            view.place((-half, -half), area),
            view.place((half, half), area),
        );
        let count = (grid.size / grid.side).ceil() as i32;
        let line = move |i: i32, from: f32| from + (i as f32 * side);
        let names = (0..count).flat_map(move |row| (0..count).map(move |column| (column, row)));
        let named = side > 58.0;
        let names = names
            .filter(move |_| named)
            .filter_map(move |(column, row)| {
                let (x, y) = (line(column, low.0), line(row, low.1));
                let seen = x > -side && y > -side && x < area.0 && y < area.1;
                seen.then(|| {
                    div()
                        .absolute()
                        .left(px(x + 6.))
                        .top(px(y + 4.))
                        .child(bold(12.5, format!("{}{row}", letters(column))).opacity(0.62))
                })
            });
        let lines = canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                let tone = white(0.13);
                for i in 0..=count {
                    let (x, y) = (line(i, low.0).min(high.0), line(i, low.1).min(high.1));
                    let across = size(px(high.0 - low.0), px(1.));
                    let down = size(px(1.), px(high.1 - low.1));
                    let at = |x, y, side| gpui::bounds(point(px(x), px(y)), side);
                    window.paint_quad(fill(at(low.0, y, across), tone));
                    window.paint_quad(fill(at(x, low.1, down), tone));
                }
            },
        );
        Some(
            div()
                .absolute()
                .inset_0()
                .child(lines.absolute().size_full())
                .children(names),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cells_are_named_like_the_game() {
        let grid = Grid::new(1500).unwrap();
        assert_eq!(grid.side, 150.0);
        // Kuzeybatı köşesi; z güneye artar.
        assert_eq!(grid.name((-749.0, -749.0)).as_deref(), Some("A0"));
        assert_eq!(grid.name((749.0, 749.0)).as_deref(), Some("J9"));
        assert_eq!(grid.name((900.0, 0.0)), None);
        assert_eq!(Grid::new(4000).unwrap().side, 148.0);
        assert_eq!(Grid::new(0), None);
    }

    #[test]
    fn columns_go_past_z() {
        assert_eq!(
            [0, 25, 26, 27, 52].map(letters),
            ["A", "Z", "AA", "AB", "BA"]
        );
    }
}
