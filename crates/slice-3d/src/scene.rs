//! Parçaların işlemci tarafı: ekran kartına gidecek köşeler, çizim öbekleri ve
//! imleç ile kamera için dolu blokların kaydı.

use std::{collections::HashMap, ops::Range, sync::Arc};

use glam::{DVec3, IVec3, Vec3};
use slice_proto::solid::{Piece, SIDE, UNIT, Vertex};

/// Parçanın adresi: blok konumunun 32'ye bölümü.
pub type Place = (i32, i32);

/// Köşe, gölgelendiricinin okuduğu biçimde: dört sözcük.
pub type Packed = [u32; 4];

/// Aynı yöne bakan, aynı yükseklikteki yüzler. Kameraya arkası dönük öbekler hiç çizilmez.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    /// 0..=5 yönler, 6 her yönden görünen.
    pub face: u8,
    /// Ne gök ne blok ışığı alan yüzler: yalnızca yakından çizilir.
    pub dark: bool,
    /// Alt ve üst yükseklik, blok.
    pub low: i32,
    pub high: i32,
    pub quads: Range<u32>,
}

pub struct Prepared {
    /// Önce katı yüzler (öbek sırasıyla), sonra saydamlar.
    pub vertices: Vec<Packed>,
    pub groups: Vec<Group>,
    pub solid_quads: u32,
    /// Gölge düşürenler: karanlık olmayan katı yüzler.
    pub lit_quads: u32,
    /// Saydam yüzlerin ortaları, parçanın köşesine göre.
    pub clear: Vec<Vec3>,
    pub low: f32,
    pub high: f32,
    pub cells: Cells,
    /// Karo giydirilen arazi (Rust).
    pub draped: bool,
}

/// Bir dörtgenin köşeleri. Örücü eş yüzleri birleştirdiği için büyük yüzün kenarına küçüklerin
/// köşesi denk gelir; oradaki yuvarlama farkından arka görünmesin diye gölgelendirici her köşeyi
/// kıl payı dışarı iter. İtilecek yön `spare`'in üst altı bitinde taşınır.
///
/// `draped`: Rust arazisi. Orada yüzler köşe paylaşır, itmek boşluk kapatmaz, açar.
fn pack_quad(quad: &[Vertex; 4], draped: bool) -> [Packed; 4] {
    // Eğik üst yüz (arazi, akan su) komşusuyla köşe paylaşır, arada zaten boşluk yoktur; itilirse
    // iki kenar başka yükseklikte kalır ve asıl delik o zaman açılır.
    let sloped = quad.iter().any(|v| v.at[1] != quad[0].at[1]);
    if draped || matches!(quad[0].face & 7, 2 | 3) && sloped {
        return quad.map(|v| pack(&v));
    }
    let sum = [0, 1, 2].map(|axis| quad.iter().map(|v| i32::from(v.at[axis])).sum::<i32>());
    quad.map(|v| {
        let mut out = pack(&v);
        for (axis, sum) in sum.iter().enumerate() {
            let way = match (i32::from(v.at[axis]) * 4).cmp(sum) {
                std::cmp::Ordering::Less => 2,
                std::cmp::Ordering::Equal => 0,
                std::cmp::Ordering::Greater => 1,
            };
            out[3] |= way << (26 + axis * 2);
        }
        out
    })
}

fn pack(v: &Vertex) -> Packed {
    let half = |n: i16| u32::from(n as u16);
    let byte = |n: u8| u32::from(n);
    [
        half(v.at[0]) | half(v.at[1]) << 16,
        half(v.at[2]) | u32::from(v.uv[0]) << 16,
        u32::from(v.uv[1]) | byte(v.tint[0]) << 16 | byte(v.tint[1]) << 24,
        byte(v.tint[2]) | byte(v.face) << 8 | byte(v.light) << 16 | byte(v.spare & 3) << 24,
    ]
}

impl Prepared {
    pub fn new(piece: &Piece) -> Self {
        let solid = piece.solid.as_chunks::<4>().0;
        let clear = piece.clear.as_chunks::<4>().0;
        let mut cells = Cells::new(piece);
        let draped = is_draped(piece);
        // Öbek anahtarı: karanlık, yön, 32 blokluk kat.
        let key = |quad: &[Vertex; 4]| {
            let low = quad.iter().map(|v| v.at[1]).min().unwrap_or(0);
            let dark = quad.iter().all(|v| v.light == 0);
            let floor = i32::from(low).div_euclid(32 * i32::from(UNIT));
            // Eğik yüz söylediği yönün arkasından da görülebilir (yukarı bakan yamaç, aşağıdan).
            let face = (quad[0].face & 7).min(6);
            let axis = usize::from(face / 2);
            let flat = axis > 2 || quad.iter().all(|v| v.at[axis] == quad[0].at[axis]);
            (dark, if flat { face } else { 6 }, floor)
        };
        let mut order: Vec<_> = solid
            .iter()
            .enumerate()
            .map(|(i, q)| (key(q), i as u32))
            .collect();
        order.sort_unstable();

        let mut vertices = Vec::with_capacity((solid.len() + clear.len()) * 4);
        let mut groups: Vec<Group> = Vec::new();
        let mut last = None;
        let mut lit_quads = 0;
        for (at, (key, index)) in order.iter().enumerate() {
            let quad = &solid[*index as usize];
            let at = at as u32;
            let high = quad.iter().map(|v| v.at[1]).max().unwrap_or(0);
            let high = i32::from(high).div_euclid(i32::from(UNIT)) + 1;
            if last != Some(*key) {
                last = Some(*key);
                groups.push(Group {
                    face: key.1,
                    dark: key.0,
                    low: key.2 * 32,
                    high,
                    quads: at..at,
                });
            }
            let group = groups.last_mut().expect("az önce eklendi");
            group.quads.end = at + 1;
            group.high = group.high.max(high);
            if !key.0 {
                lit_quads = at + 1;
            }
            vertices.extend(pack_quad(quad, draped));
            cells.mark(quad, false);
        }
        let mut middles = Vec::with_capacity(clear.len());
        for quad in clear {
            vertices.extend(pack_quad(quad, draped));
            cells.mark(quad, true);
            let sum: Vec3 = quad.iter().map(|v| Vec3::from(v.at.map(f32::from))).sum();
            middles.push(sum / (4.0 * f32::from(UNIT)));
        }
        cells.floors.sort_unstable();
        cells.floors.dedup_by_key(|f| f.0);
        let (low, high) = span(piece);
        Self {
            vertices,
            groups,
            solid_quads: solid.len() as u32,
            lit_quads,
            clear: middles,
            low: low as f32,
            high: high as f32,
            cells,
            draped,
        }
    }
}

fn is_draped(piece: &Piece) -> bool {
    piece.solid.iter().any(|v| v.spare == DRAPED)
}

/// Parçanın alt ve üst yüksekliği, blok.
fn span(piece: &Piece) -> (i32, i32) {
    let all = || {
        let vertices = piece.solid.iter().chain(&piece.clear);
        vertices.map(|v| i32::from(v.at[1]))
    };
    let unit = i32::from(UNIT);
    let low = all().min().unwrap_or(0).div_euclid(unit);
    (low, all().max().unwrap_or(0).div_euclid(unit) + 1)
}

/// Yüzü görünen blokların kaydı. İçerideki bloklar bilinmez; ışın zaten önce bir yüze çarpar.
pub struct Cells {
    low: i32,
    /// Her satır 32 blok: `(y - low) * 32 + z`, bitler x.
    solid: Vec<u32>,
    clear: Vec<u32>,
    /// Her sütunun en üstteki bloğunun üstü.
    tops: Vec<i16>,
    /// Yukarı bakan yüzlerin ışığı, `spot` sırasıyla: üstünde duran oyuncu bununla aydınlanır.
    floors: Vec<(u32, u8)>,
}

/// Parçadaki hücrenin tek sayıya sığmış yeri.
fn spot(x: i32, y: i32, z: i32) -> u32 {
    ((y + 2048).clamp(0, 4095) << 10 | z << 5 | x) as u32
}

impl Cells {
    pub fn empty() -> Self {
        Self {
            low: 0,
            solid: Vec::new(),
            clear: Vec::new(),
            tops: Vec::new(),
            floors: Vec::new(),
        }
    }

    fn new(piece: &Piece) -> Self {
        let (low, high) = span(piece);
        // En alttaki yüzün bloğu yüzün altındadır.
        let low = low - 1;
        let rows = ((high - low + 1) * SIDE) as usize;
        Self {
            low,
            solid: vec![0; rows],
            clear: vec![0; rows],
            tops: vec![i16::MIN; (SIDE * SIDE) as usize],
            floors: Vec::new(),
        }
    }

    fn mark(&mut self, quad: &[Vertex; 4], clear: bool) {
        let unit = i32::from(UNIT);
        let face = usize::from(quad[0].face & 7);
        let mut from = [0; 3];
        let mut to = [0; 3];
        for axis in 0..3 {
            let all = quad.map(|v| i32::from(v.at[axis]));
            let (low, high) = (all.into_iter().min(), all.into_iter().max());
            let (low, high) = (low.unwrap_or(0), high.unwrap_or(0));
            (from[axis], to[axis]) = if face > 5 {
                let middle = (low + high) / 2;
                (middle.div_euclid(unit), middle.div_euclid(unit))
            } else if axis == face / 2 {
                // Yüz bloğun hangi yanındaysa blok öbür yandadır.
                let cell = (low - (face as i32 & 1)).div_euclid(unit);
                (cell, cell)
            } else {
                let last = (high - 1).max(low);
                (low.div_euclid(unit), last.div_euclid(unit))
            };
        }
        let inside = |n: i32| n.clamp(0, SIDE - 1);
        let light = quad[0].light;
        for y in from[1]..=to[1] {
            for z in inside(from[2])..=inside(to[2]) {
                let row = (y - self.low) * SIDE + z;
                let rows = if clear {
                    &mut self.clear
                } else {
                    &mut self.solid
                };
                let Some(row) = usize::try_from(row).ok().and_then(|r| rows.get_mut(r)) else {
                    continue;
                };
                for x in inside(from[0])..=inside(to[0]) {
                    *row |= 1 << x;
                    let top = &mut self.tops[(z * SIDE + x) as usize];
                    *top = (*top).max(y as i16 + 1);
                    if face == 3 {
                        self.floors.push((spot(x, y, z), light));
                    }
                }
            }
        }
    }

    fn has(&self, x: i32, y: i32, z: i32, clear: bool) -> bool {
        let row = (y - self.low) * SIDE + z;
        let Some(row) = usize::try_from(row).ok().filter(|r| *r < self.solid.len()) else {
            return false;
        };
        let bits = self.solid[row] | if clear { self.clear[row] } else { 0 };
        bits >> x & 1 == 1
    }
}

/// Işının çarptığı blok.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub block: [i32; 3],
    /// Çarpılan yüz: 0 -x, 1 +x, 2 -y, 3 +y, 4 -z, 5 +z.
    pub face: u8,
    /// Kameraya uzaklık, blok.
    pub distance: f64,
}

/// Yüklü parçalar. `None`: yolda (ekran kartına henüz geçmedi).
#[derive(Default)]
pub struct Loaded {
    pub near: HashMap<Place, Option<Arc<Cells>>>,
    /// Uzak parçaların yüzey yüksekliği; yakını yüklü olmayan yerde kullanılır.
    pub far: HashMap<Place, Option<Arc<Heights>>>,
}

/// Uzak parçanın kenarı, blok; bir karesi yakın parça kadardır.
pub const FAR_SIDE: i32 = 128;
const ZONES: i32 = FAR_SIDE / SIDE;
const CELL: i32 = 4;

/// Vertex::spare: üstüne 2B harita karosu serilen yüz.
const DRAPED: u8 = 3;

/// 4×4 blokluk hücrelerin üst yüksekliği.
pub struct Heights {
    tops: Vec<i16>,
    /// Parçada karo giydirilecek yüz var.
    pub draped: bool,
}

impl Heights {
    pub fn empty(draped: bool) -> Self {
        Self {
            tops: Vec::new(),
            draped,
        }
    }

    fn top(&self, x: i32, z: i32) -> Option<i32> {
        let cells = FAR_SIDE / CELL;
        let at = z.rem_euclid(FAR_SIDE) / CELL * cells + x.rem_euclid(FAR_SIDE) / CELL;
        let top = self.tops[at as usize];
        (top != i16::MIN).then_some(i32::from(top))
    }
}

/// Uzak parça: kare kare sıralı köşeler, yakını gelen kare tek başına gizlenir.
pub struct Distant {
    pub vertices: Vec<Packed>,
    /// Karelerin (z * 4 + x) dörtgenleri: katı ve saydam. Saydamlar katıların ardındadır,
    /// numaraları kendi içindedir.
    pub zones: [[Range<u32>; 2]; (ZONES * ZONES) as usize],
    pub solid_quads: u32,
    pub low: f32,
    pub high: f32,
    pub heights: Heights,
}

impl Distant {
    pub fn new(piece: &Piece) -> Self {
        let draped = is_draped(piece);
        let mut vertices = Vec::with_capacity(piece.solid.len() + piece.clear.len());
        let mut zones: [[Range<u32>; 2]; (ZONES * ZONES) as usize] = Default::default();
        let cells = FAR_SIDE / CELL;
        let mut heights = vec![i16::MIN; (cells * cells) as usize];
        for (which, list) in [&piece.solid, &piece.clear].into_iter().enumerate() {
            let quads = list.as_chunks::<4>().0;
            let mut order: Vec<(usize, usize)> = quads
                .iter()
                .enumerate()
                .map(|(i, quad)| (zone_of(quad), i))
                .collect();
            order.sort_unstable();
            for (zone, own) in zones.iter_mut().enumerate() {
                let start = order.partition_point(|(z, _)| *z < zone) as u32;
                own[which] = start..order.partition_point(|(z, _)| *z <= zone) as u32;
            }
            for (_, i) in order {
                let quad = &quads[i];
                vertices.extend(pack_quad(quad, draped));
                if quad[0].face & 7 == 3 {
                    raise_heights(&mut heights, quad);
                }
            }
        }
        let (low, high) = span(piece);
        Self {
            vertices,
            zones,
            solid_quads: piece.solid.len() as u32 / 4,
            low: low as f32,
            high: high as f32,
            heights: Heights {
                tops: heights,
                draped,
            },
        }
    }
}

/// Dörtgenin iki eksendeki en küçük ve en büyük yeri, blok.
fn reach_of(quad: &[Vertex; 4], axis: usize) -> (i32, i32) {
    let all = quad.map(|v| i32::from(v.at[axis]).div_euclid(i32::from(UNIT)));
    let low = all.into_iter().min().unwrap_or(0);
    (low, all.into_iter().max().unwrap_or(0))
}

/// Kare sınırındaki yan yüz, baktığı yönün tersindeki kareye aittir.
fn zone_of(quad: &[Vertex; 4]) -> usize {
    let zone = |axis: usize, outward: u8| {
        let (low, high) = reach_of(quad, axis);
        let shift = i32::from(low == high && quad[0].face & 7 == outward);
        ((low - shift).div_euclid(SIDE)).clamp(0, ZONES - 1)
    };
    (zone(2, 5) * ZONES + zone(0, 1)) as usize
}

fn raise_heights(heights: &mut [i16], quad: &[Vertex; 4]) {
    let cells = FAR_SIDE / CELL;
    let part = |axis| {
        let (low, high) = reach_of(quad, axis);
        (low / CELL).max(0)..(high / CELL).min(cells)
    };
    let top = reach_of(quad, 1).1 as i16;
    for z in part(2) {
        for x in part(0) {
            let height = &mut heights[(z * cells + x) as usize];
            *height = (*height).max(top);
        }
    }
}

pub fn place_of(x: f64, z: f64) -> Place {
    let side = f64::from(SIDE);
    ((x / side).floor() as i32, (z / side).floor() as i32)
}

impl Loaded {
    /// Sütunun üst yüksekliği. Parça yoksa ya da sütun boşsa `None`.
    pub fn top(&self, x: f64, z: f64) -> Option<i32> {
        let near = self.near.get(&place_of(x, z)).and_then(|c| c.as_ref());
        let (x, z) = (x.floor() as i32, z.floor() as i32);
        let Some(cells) = near.filter(|c| !c.solid.is_empty()) else {
            return self.far_at(x, z)?.top(x, z);
        };
        let at = z.rem_euclid(SIDE) * SIDE + x.rem_euclid(SIDE);
        let top = cells.tops[at as usize];
        (top != i16::MIN).then_some(i32::from(top))
    }

    fn far_at(&self, x: i32, z: i32) -> Option<&Heights> {
        let place = (x.div_euclid(FAR_SIDE), z.div_euclid(FAR_SIDE));
        self.far.get(&place)?.as_deref()
    }

    /// Zemin: çevredeki 5×5 sütunun en alçağı. Tek ağaç ve direk zemini yükseltmez.
    pub fn floor(&self, x: f64, z: f64) -> Option<i32> {
        (0..25)
            .filter_map(|i| self.top(x + f64::from(i % 5 - 2), z + f64::from(i / 5 - 2)))
            .min()
    }

    /// Verilen yerin gök ve blok ışığı, 0..=1: ayağın altındaki ilk zemininki. Bilinmiyorsa açık hava.
    pub fn light(&self, at: DVec3) -> [f64; 2] {
        let cells = self
            .near
            .get(&place_of(at.x, at.z))
            .and_then(|c| c.as_ref());
        let [x, y, z] = (at + DVec3::Y * 0.3).floor().as_ivec3().into();
        let (x, z) = (x.rem_euclid(SIDE), z.rem_euclid(SIDE));
        let found = cells.and_then(|cells| {
            (0..5).find_map(|down| {
                let key = spot(x, y - down, z);
                let at = cells.floors.binary_search_by_key(&key, |f| f.0).ok()?;
                Some(cells.floors[at].1)
            })
        });
        let light = found.unwrap_or(0xF0);
        [light >> 4, light & 15].map(|v| f64::from(v) / 15.0)
    }

    /// Blok yüzeyde ve dolu mu.
    pub fn solid(&self, at: DVec3) -> bool {
        let cells = self
            .near
            .get(&place_of(at.x, at.z))
            .and_then(|c| c.as_ref());
        let [x, y, z] = at.floor().as_ivec3().into();
        cells.is_some_and(|c| c.has(x.rem_euclid(SIDE), y, z.rem_euclid(SIDE), false))
    }

    /// `clear`: su ve cam da durdursun mu. `ceiling`: üstü çizilmeyen yükseklik.
    pub fn cast(
        &self,
        from: DVec3,
        way: DVec3,
        reach: f64,
        clear: bool,
        ceiling: Option<f64>,
    ) -> Option<Hit> {
        let mut cell = from.floor().as_ivec3();
        let step = IVec3::new(sign(way.x), sign(way.y), sign(way.z));
        let mut next = [0.0; 3];
        let mut each = [f64::INFINITY; 3];
        for axis in 0..3 {
            if way[axis] == 0.0 {
                next[axis] = f64::INFINITY;
                continue;
            }
            let edge = f64::from(cell[axis]) + f64::from(step[axis].max(0));
            next[axis] = (edge - from[axis]) / way[axis];
            each[axis] = (1.0 / way[axis]).abs();
        }
        let mut near: Option<(Place, Option<&Cells>)> = None;
        loop {
            let axis = (0..3).min_by(|a, b| next[*a].total_cmp(&next[*b]))?;
            let distance = next[axis];
            if distance > reach {
                return None;
            }
            cell[axis] += step[axis];
            next[axis] += each[axis];
            if ceiling.is_some_and(|top| f64::from(cell.y) >= top) {
                continue;
            }
            let place = (cell.x.div_euclid(SIDE), cell.z.div_euclid(SIDE));
            let cells = match near {
                Some((have, cells)) if have == place => cells,
                _ => {
                    let cells = self.near.get(&place).and_then(|c| c.as_deref());
                    near = Some((place, cells));
                    cells
                }
            };
            let (x, z) = (cell.x.rem_euclid(SIDE), cell.z.rem_euclid(SIDE));
            let full = match cells {
                Some(cells) => cells.has(x, cell.y, z, clear),
                // Uzak parçada yalnızca yüzey bilinir; altı doludur.
                None => self
                    .far_at(cell.x, cell.z)
                    .and_then(|far| far.top(cell.x, cell.z))
                    .is_some_and(|top| cell.y < top),
            };
            if full {
                return Some(Hit {
                    block: cell.into(),
                    face: (axis * 2) as u8 + u8::from(step[axis] < 0),
                    distance,
                });
            }
        }
    }
}

fn sign(n: f64) -> i32 {
    if n > 0.0 {
        1
    } else if n < 0.0 {
        -1
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quad(at: [[i16; 3]; 4], face: u8, light: u8) -> [Vertex; 4] {
        at.map(|p| Vertex {
            at: p.map(|n| n * UNIT),
            tint: [255; 3],
            face,
            light,
            ..Default::default()
        })
    }

    /// (3, 64, 5) bloğunun üst ve doğu yüzü, altında karanlık bir taban ve bir su yüzü.
    fn piece() -> Piece {
        let top = quad([[3, 65, 5], [3, 65, 6], [4, 65, 6], [4, 65, 5]], 3, 0xF0);
        let east = quad([[4, 64, 5], [4, 65, 5], [4, 65, 6], [4, 64, 6]], 1, 0xF0);
        let floor = quad(
            [[0, -10, 0], [0, -10, 32], [32, -10, 32], [32, -10, 0]],
            3,
            0,
        );
        let water = quad([[8, 63, 8], [8, 63, 9], [9, 63, 9], [9, 63, 8]], 3, 0xF0);
        Piece {
            solid: [floor, east, top].concat(),
            clear: water.to_vec(),
        }
    }

    #[test]
    fn groups_cover_every_quad_once_with_dark_ones_last() {
        let ready = Prepared::new(&piece());
        assert_eq!((ready.solid_quads, ready.lit_quads), (3, 2));
        assert_eq!((ready.clear.len(), ready.vertices.len()), (1, 16));
        let mut next = 0;
        for group in &ready.groups {
            assert_eq!(group.quads.start, next);
            next = group.quads.end;
        }
        assert_eq!(next, 3);
        assert!(ready.groups.last().unwrap().dark);
        assert_eq!((ready.low, ready.high), (-10.0, 66.0));
    }

    #[test]
    fn sloped_faces_are_never_skipped_by_direction() {
        let slope = quad([[0, 64, 0], [0, 64, 4], [4, 70, 4], [4, 70, 0]], 3, 0xF0);
        let ready = Prepared::new(&Piece {
            solid: [
                slope,
                quad([[8, 64, 0], [8, 64, 4], [9, 64, 4], [9, 64, 0]], 3, 0xF0),
            ]
            .concat(),
            clear: Vec::new(),
        });
        let faces: Vec<u8> = ready.groups.iter().map(|g| g.face).collect();
        assert_eq!(faces, [3, 6]);
    }

    #[test]
    fn rays_find_blocks_also_in_negative_pieces() {
        let mut loaded = Loaded::default();
        let cells = Arc::new(Prepared::new(&piece()).cells);
        loaded.near.insert((-1, 2), Some(cells));
        let (x, z) = (-32.0 + 3.5, 64.0 + 5.5);
        let down =
            |x, z, clear| loaded.cast(DVec3::new(x, 100.0, z), DVec3::NEG_Y, 500.0, clear, None);
        let hit = down(x, z, true).unwrap();
        assert_eq!((hit.block, hit.face), ([-29, 64, 69], 3));
        assert_eq!(hit.distance, 35.0);
        let side = loaded.cast(DVec3::new(-20.0, 64.5, z), DVec3::NEG_X, 50.0, true, None);
        assert_eq!(side.unwrap().face, 1);
        // Su yalnızca istenirse durdurur; altındaki taban yine bulunur.
        assert_eq!(down(-23.5, 72.5, true).unwrap().block[1], 62);
        assert_eq!(down(-23.5, 72.5, false).unwrap().block[1], -11);
        let under = loaded.cast(
            DVec3::new(x, 100.0, z),
            DVec3::NEG_Y,
            500.0,
            true,
            Some(60.0),
        );
        assert_eq!(under.unwrap().block[1], -11);
        // Ayağın altındaki zeminin ışığı; aşağıda bir şey yoksa açık hava.
        assert_eq!(loaded.light(DVec3::new(x, 65.0, z)), [1.0, 0.0]);
        assert_eq!(loaded.light(DVec3::new(-23.5, -10.0, 72.5)), [0.0, 0.0]);
        assert_eq!(loaded.top(x, z), Some(65));
        assert_eq!(loaded.top(500.0, 0.0), None);
        assert!(down(200.0, 0.0, true).is_none());
    }

    #[test]
    fn far_quads_go_to_the_zone_they_belong_to() {
        // (32..64, 0..32) karesinin üstü, doğu sınırındaki duvarı ve komşunun batı duvarı.
        let top = quad(
            [[32, 70, 0], [32, 70, 32], [64, 70, 32], [64, 70, 0]],
            3,
            0xF0,
        );
        let wall = [[64, 50, 0], [64, 70, 0], [64, 70, 32], [64, 50, 32]];
        let water = quad(
            [[96, 62, 96], [96, 62, 128], [128, 62, 128], [128, 62, 96]],
            3,
            0xF0,
        );
        let far = Distant::new(&Piece {
            solid: [quad(wall, 0, 0xF0), quad(wall, 1, 0xF0), top].concat(),
            clear: water.to_vec(),
        });
        assert_eq!(far.zones[1], [0..2, 0..0]);
        assert_eq!(far.zones[2], [2..3, 0..0]);
        assert_eq!(far.zones[15], [3..3, 0..1]);

        let mut loaded = Loaded::default();
        loaded.far.insert((-1, 0), Some(Arc::new(far.heights)));
        assert_eq!(loaded.top(-128.0 + 40.0, 5.0), Some(70));
        assert_eq!(loaded.top(-128.0 + 100.0, 100.0), Some(62));
        assert_eq!(loaded.top(-100.0, 5.0), None);
        let from = DVec3::new(-88.0, 200.0, 5.0);
        let hit = loaded.cast(from, DVec3::NEG_Y, 500.0, true, None);
        assert_eq!(hit.unwrap().block, [-88, 69, 5]);
    }

    #[test]
    fn corners_point_away_from_the_middle() {
        let top = quad([[3, 65, 5], [3, 65, 6], [4, 65, 6], [4, 65, 5]], 3, 0xF0);
        let ways = pack_quad(&top, false).map(|v| v[3] >> 26);
        // x, y, z ikişer bit: 1 artı, 2 eksi, 0 yok.
        assert_eq!(ways, [0b10_00_10, 0b01_00_10, 0b01_00_01, 0b10_00_01]);
    }

    #[test]
    fn packing_keeps_negative_heights() {
        let v = Vertex {
            at: [-1, -640, 512],
            uv: [1023, 7],
            tint: [1, 2, 3],
            face: 0b11_101,
            light: 0xF4,
            spare: 2,
        };
        let [a, b, c, d] = pack(&v);
        assert_eq!((a << 16) as i32 >> 16, -1);
        assert_eq!(a as i32 >> 16, -640);
        assert_eq!((b & 0xFFFF, b >> 16, c & 0xFFFF), (512, 1023, 7));
        assert_eq!((c >> 16 & 255, c >> 24, d & 255), (1, 2, 3));
        assert_eq!((d >> 8 & 255, d >> 16 & 255, d >> 24), (0b11_101, 0xF4, 2));
    }
}
