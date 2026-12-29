//! Ufku dolduran kaba 3B parça: 128×128 blok, 4×4 blokluk hücreler, yalnızca yüzey.
//!
//! Alanı ve koordinatı zoom 0 karosuyla aynıdır; aynı yüzeylerden örülür. Doku yoktur, renk
//! köşenin `tint`'indedir. Dörtgenler 32 blokluk kareleri aşmaz ve listelerde kare kare sıralıdır:
//! yakın parçası yüklenen kare tek başına gizlenebilir.

use slice_proto::solid::{Piece, UNIT};

use crate::atlas::Atlas;
use crate::blocks::{Layer, Texture};
use crate::draw::{self, BLOCKS};
use crate::model::{self, EAST, NORTH, SOUTH, UP, WEST};
use crate::solid::{self, GLOWING, Mark, PLAIN, WATER};
use crate::surface::{Column, Surface};

/// Hücrenin kenarı, blok.
const CELL: i32 = 4;
/// Karedeki ve parçadaki hücre.
const ZONE: i32 = 32 / CELL;
const CELLS: i32 = BLOCKS / CELL;
/// Kare kenarındaki yüzler en az bu kadar aşağı iner: yakın parçayla arada gök görünmez. Ağaç
/// tepesindeki hücre de zemine yetişmeli.
const SKIRT: i32 = 20;
/// Komşusu olmayan yan (dünyanın kenarı, End adası) bu kadar kalındır.
const CLIFF: i32 = 16;
/// Nether'da kaya sütunları yakın parçada bu yükseklikte kesilir.
const BURIED: i32 = 96;
/// Renkler bu adımla yuvarlanır ki komşu hücreler birleşebilsin.
const STEP: f32 = 5.0;

#[derive(Clone, Copy, PartialEq)]
struct Cell {
    /// Üst yüzün yüksekliği, blok.
    height: i32,
    tint: [u8; 3],
    mark: Mark,
}

struct Cells {
    /// Bir hücre kenarlıkla.
    all: Vec<Option<Cell>>,
}

impl Cells {
    fn at(&self, x: i32, z: i32) -> Option<Cell> {
        self.all[((z + 1) * (CELLS + 2) + x + 1) as usize]
    }
}

pub fn piece<'a>(
    tile: (i32, i32),
    atlas: &Atlas,
    surfaces: impl Fn(i32, i32) -> Option<&'a Surface>,
) -> Piece {
    let origin = (tile.0 * BLOCKS, tile.1 * BLOCKS);
    let mut colours = draw::Colours::new(atlas);
    let mut all = Vec::with_capacity(((CELLS + 2) * (CELLS + 2)) as usize);
    for z in -1..=CELLS {
        for x in -1..=CELLS {
            let (x, z) = (origin.0 + x * CELL, origin.1 + z * CELL);
            // Hücre dört blok: tek chunk'ın içindedir.
            let surface = surfaces(x >> 4, z >> 4);
            all.push(surface.and_then(|surface| cell(surface, x & 15, z & 15, &mut colours)));
        }
    }
    let cells = Cells { all };
    let mut piece = Piece::default();
    let (white, water) = (atlas.white(), atlas.plain_water());
    for zone in 0..(CELLS / ZONE).pow(2) {
        let count = CELLS / ZONE;
        let corner = (zone % count * ZONE, zone / count * ZONE);
        tops(&cells, corner, [white, water], &mut piece);
        for dir in [WEST, EAST, NORTH, SOUTH] {
            sides(&cells, corner, dir, white, &mut piece);
        }
    }
    piece
}

/// Dört bloğun ortalaması; yarısından çoğu suysa su.
fn cell(surface: &Surface, x: i32, z: i32, colours: &mut draw::Colours) -> Option<Cell> {
    let columns = (0..CELL * CELL).map(|i| {
        let at = (z + i / CELL) * 16 + x + i % CELL;
        &surface.columns[at as usize]
    });
    let columns: Vec<&Column> = columns.filter(|c| !c.is_void()).collect();
    let half = (CELL * CELL / 2) as usize;
    if columns.len() < half {
        return None;
    }
    let wet = columns.iter().filter(|c| c.depth > 0).count() * 2 > columns.len();
    let lava = |c: &&Column| c.ground.texture == Texture::Lava && c.ground.glow_far();
    let burning = columns.iter().filter(|c| c.depth == 0 && lava(c)).count() * 2 > columns.len();
    let used = columns.iter().filter(|c| (c.depth > 0) == wet);
    let count = used.clone().count().max(1) as f32;
    let top = |c: &Column| {
        if c.buried {
            BURIED
        } else {
            c.height as i32 + 1
        }
    };
    let height = used.clone().map(|c| top(c)).sum::<i32>() as f32 / count;
    let mut sum = [0.0; 3];
    for column in used {
        let colour = if wet {
            colours.water(column)
        } else {
            colours.ground(surface, column)
        };
        (0..3).for_each(|i| sum[i] += colour[i] / count);
    }
    Some(Cell {
        height: height.round() as i32,
        tint: sum.map(|v| ((v / STEP).round() * STEP).clamp(0.0, 255.0) as u8),
        mark: match (wet, burning) {
            (true, _) => WATER,
            (_, true) => GLOWING,
            _ => PLAIN,
        },
    })
}

fn tops(cells: &Cells, corner: (i32, i32), [white, water]: [model::Spot; 2], piece: &mut Piece) {
    let mut done = [false; (ZONE * ZONE) as usize];
    for i in 0..ZONE * ZONE {
        let (a, b) = (i % ZONE, i / ZONE);
        let at = |a: i32, b: i32| cells.at(corner.0 + a, corner.1 + b);
        let Some(cell) = at(a, b).filter(|_| !done[i as usize]) else {
            continue;
        };
        let free = |a: i32, b: i32| !done[(b * ZONE + a) as usize] && at(a, b) == Some(cell);
        let mut w = 1;
        while a + w < ZONE && free(a + w, b) {
            w += 1;
        }
        let mut h = 1;
        while b + h < ZONE && (a..a + w).all(|a| free(a, b + h)) {
            h += 1;
        }
        for b in b..b + h {
            done[(b * ZONE + a) as usize..][..w as usize].fill(true);
        }
        let (x, z) = (corner.0 + a, corner.1 + b);
        let ground = [x, cell.height, z, x + w, cell.height, z + h];
        if cell.mark == WATER {
            // Dip yerine suyun hemen altında koyu bir taban: derin deniz tek dörtgendir.
            let deep = shaded(cell.tint);
            let below = [x, cell.height - 1, z, x + w, cell.height - 1, z + h];
            let bed = Cell {
                tint: deep,
                mark: PLAIN,
                ..cell
            };
            quad(piece, below, 0, UP, bed, white, false);
            quad(piece, ground, 2, UP, cell, water, true);
        } else {
            quad(piece, ground, 0, UP, cell, white, false);
        }
    }
}

/// Bir yöndeki yan yüzler; yan yana aynı olanlar birleşir.
fn sides(cells: &Cells, corner: (i32, i32), dir: usize, white: model::Spot, piece: &mut Piece) {
    let (dx, dz) = match dir {
        WEST => (-1, 0),
        EAST => (1, 0),
        NORTH => (0, -1),
        _ => (0, 1),
    };
    let across = dx != 0;
    for row in 0..ZONE {
        // `row` yüzün baktığı eksende, `k` yüz boyunca.
        let place = |k: i32| {
            let (a, b) = if across { (row, k) } else { (k, row) };
            (corner.0 + a, corner.1 + b)
        };
        let edge = row == if dx + dz > 0 { ZONE - 1 } else { 0 };
        let wall = |k: i32| -> Option<(Cell, i32)> {
            let (x, z) = place(k);
            let mut cell = cells.at(x, z)?;
            if cell.mark == WATER {
                // Suyun yanı tabanının rengindedir.
                cell = Cell {
                    height: cell.height - 1,
                    tint: shaded(cell.tint),
                    mark: PLAIN,
                };
            }
            let mut low = match cells.at(x + dx, z + dz) {
                Some(next) => next.height - (next.mark == WATER) as i32,
                None => cell.height - CLIFF,
            };
            if edge {
                low = low.min(cell.height - SKIRT);
            }
            (low < cell.height).then_some((cell, low))
        };
        let mut k = 0;
        while k < ZONE {
            let Some((cell, low)) = wall(k) else {
                k += 1;
                continue;
            };
            let start = k;
            while k < ZONE && wall(k) == Some((cell, low)) {
                k += 1;
            }
            let (x, z) = place(start);
            let long = k - start;
            let (w, h) = if across { (1, long) } else { (long, 1) };
            quad(
                piece,
                [x, low, z, x + w, cell.height, z + h],
                0,
                dir,
                cell,
                white,
                false,
            );
        }
    }
}

/// Suyun altındaki taban.
fn shaded(tint: [u8; 3]) -> [u8; 3] {
    tint.map(|v| (v as u16 * 4 / 5) as u8)
}

/// `bounds`: x ve z hücre, y blok.
fn quad(
    piece: &mut Piece,
    bounds: [i32; 6],
    drop: i16,
    dir: usize,
    cell: Cell,
    [u, v]: model::Spot,
    clear: bool,
) {
    let unit = UNIT as i32;
    let scale = [CELL * unit, unit, CELL * unit];
    let mut bounds: model::Bounds = std::array::from_fn(|i| {
        (bounds[i] * scale[i % 3]).clamp(i16::MIN as i32, i16::MAX as i32) as i16
    });
    bounds[4] -= drop;
    let light = if cell.mark == GLOWING { 0xff } else { 0xf0 };
    solid::push(
        piece,
        clear,
        cell.mark,
        model::corners(bounds, dir),
        // Bütün yüz dokunun tek noktasıdır: desen yok, birleşme sınırsız.
        [[u + 8, v + 8]; 4],
        dir as u8,
        cell.tint,
        [3; 4],
        [light; 4],
    );
}

impl crate::blocks::Style {
    /// Uzaktan ışıldayan yüzey: lav.
    fn glow_far(&self) -> bool {
        self.layer == Layer::Solid && self.rgb == crate::blocks::LAVA
    }
}
