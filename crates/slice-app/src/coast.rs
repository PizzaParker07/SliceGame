//! Rust oyununa özgü harita parçaları: önemli yerlerin simgesi ve oyundaki ızgara.

use gpui::{IntoElement, canvas, div, fill, point, prelude::*, px, size};

use crate::{
    map::Spot,
    shell::Shell,
    ui::{bold, white},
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
