//! Bloğun 3B biçimi: dörtgenler, komşuyu örten yanlar ve birleştirilebilir küp yüzleri.

use slice_proto::solid::UNIT;

use crate::blocks::Tint;

/// Yönler sözleşmedeki sırayla: −x, +x, −y, +y, −z, +z. 6 çapraz bitkidir.
pub const WEST: usize = 0;
pub const EAST: usize = 1;
pub const DOWN: usize = 2;
pub const UP: usize = 3;
pub const NORTH: usize = 4;
pub const SOUTH: usize = 5;
pub const CROSS: u8 = 6;

pub fn opposite(dir: usize) -> usize {
    dir ^ 1
}

/// Bloğun kimliği ve özellikleri.
#[derive(Clone, Debug, Default)]
pub struct State<'a> {
    pub name: &'a str,
    pub props: Vec<(&'a str, &'a str)>,
}

impl State<'_> {
    /// Özellik yoksa boş metin.
    pub fn get(&self, key: &str) -> &str {
        let found = self.props.iter().find(|(name, _)| *name == key);
        found.map_or("", |(_, value)| value)
    }

    pub fn is(&self, key: &str, value: &str) -> bool {
        self.get(key) == value
    }
}

/// Dokuyla çarpılacak renk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Paint {
    Fixed([u8; 3]),
    Grass,
    Foliage,
    Water,
    /// Renk dokunun içinde: biyom başına bir doku, ilki bu yuvada.
    Baked(u16),
}

impl Paint {
    pub fn of(tint: Tint, rgb: [u8; 3]) -> Self {
        match tint {
            Tint::None => Self::Fixed(rgb),
            Tint::Grass => Self::Grass,
            Tint::Foliage => Self::Foliage,
        }
    }
}

/// Atlastaki bir dokunun sol üst pikseli. Doku orada `atlas::REPEAT` kez yinelenir.
pub type Spot = [u16; 2];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Side {
    pub spot: Spot,
    pub paint: Paint,
    /// Dokunun çeyrek dönüş sayısı (yatık kütük).
    pub turn: u8,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quad {
    /// Bloğun köşesine göre, bloğun 1/16'sı.
    pub at: [[i16; 3]; 4],
    /// Atlas pikseli.
    pub uv: [[u16; 2]; 4],
    pub dir: u8,
    /// Bu yöndeki komşu örtüyorsa çizilmez.
    pub cull: Option<u8>,
    pub paint: Paint,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fluid {
    None,
    Water,
    Lava,
}

#[derive(Clone, Debug)]
pub struct Model {
    /// Tam küpse altı yüzü; birleştirilerek örülür.
    pub cube: Option<[Side; 6]>,
    /// `cube` bu kadar alçaktır (1/16 blok): kar, halı, patika, alt basamak.
    pub drop: i16,
    /// Dörtgenlerin hepsi tam boy dikey levha: üst üste aynı bloklar tek dörtgende birleşir.
    pub stack: bool,
    pub quads: Vec<Quad>,
    /// Komşunun yüzünü bütünüyle kapatan yanlar.
    pub covers: [bool; 6],
    /// Yaprak: komşu yüzü örter ama ışık ve bakış arasından geçer.
    pub airy: bool,
    /// Yarı saydam: `Piece::clear` listesine gider.
    pub clear: bool,
    /// Sıfırdan farklıysa aynı kümedeki komşuya bakan yüz çizilmez (cam, yaprak, buz).
    pub group: u32,
    /// Işık yayar: kendi yüzleri hep aydınlıktır.
    pub glows: bool,
    /// Yalnızca bu yandan ışık çıkar (fırın ağzı); `None` her yandan.
    pub mouth: Option<u8>,
    /// Bloğun kendisi sıvıdır ya da içinde su vardır.
    pub fluid: Fluid,
    /// Sıvının yüzeyi, 1/16 blok: kaynakta 14.
    pub level: i16,
}

impl Model {
    pub fn empty() -> Self {
        Self {
            cube: None,
            drop: 0,
            stack: false,
            quads: Vec::new(),
            covers: [false; 6],
            airy: false,
            clear: false,
            group: 0,
            glows: false,
            mouth: None,
            fluid: Fluid::None,
            level: 14,
        }
    }

    pub fn cube(sides: [Side; 6]) -> Self {
        Self {
            cube: Some(sides),
            covers: [true; 6],
            ..Self::empty()
        }
    }

    /// Görünüşü bozmadan dörtgen sayısını düşürür.
    pub fn tidy(&mut self) {
        self.drop_backs();
        // Taç yaprağı sapı gibi iğne kadar parçalar: yalnızca çok parçalı modellerde atılır.
        if self.quads.len() > 12 && self.cube.is_none() {
            self.quads.retain(|quad| size(quad) >= 10.0);
        }
        self.find_low_box();
        self.stack = !self.quads.is_empty() && self.quads.iter().all(full_height);
    }

    /// Aynı yerdeki ön ve arka yüzden birini atar. Yatayda üstteki kalır; dikeyde kalan yüz çapraz
    /// bitki gibi işaretlenir, çizen taraf onu iki yandan da gösterir.
    fn drop_backs(&mut self) {
        let mut kept: Vec<Quad> = Vec::with_capacity(self.quads.len());
        for quad in self.quads.drain(..) {
            let same = |old: &&mut Quad| {
                old.at.iter().all(|p| quad.at.contains(p))
                    && quad.at.iter().all(|p| old.at.contains(p))
            };
            match kept.iter_mut().find(same) {
                None => kept.push(quad),
                Some(old) if quad.dir as usize == UP => *old = quad,
                Some(old) if old.dir as usize == UP || old.dir == quad.dir => {}
                Some(old) => old.dir = CROSS,
            }
        }
        self.quads = kept;
    }

    /// Tabanı tam, boyu kısa tek kutuyu `cube` + `drop` yapar.
    fn find_low_box(&mut self) {
        if self.cube.is_some() || self.quads.len() != 6 || !self.covers[DOWN] {
            return;
        }
        let height = self.quads.iter().flat_map(|q| q.at).map(|p| p[1]).max();
        let Some(height @ 1..16) = height else {
            return;
        };
        let bounds = [0, 0, 0, UNIT, height, UNIT];
        let short = (UNIT - height) as u16;
        let sides: [Option<Side>; 6] = std::array::from_fn(|dir| {
            let quad = self.quads.iter().find(|q| q.dir as usize == dir)?;
            let top = if matches!(dir, UP | DOWN) { 0 } else { short };
            let [u, v] = [quad.uv[0][0], quad.uv[0][1].checked_sub(top)?];
            let straight = [
                [u, v + top],
                [u, v + 16],
                [u + 16, v + 16],
                [u + 16, v + top],
            ];
            let whole = quad.at == corners(bounds, dir) && quad.uv == straight;
            // Doku yuvasının başından başlamalı ki yinelenebilsin.
            (whole && u % 64 == 0 && v % 64 == 0).then_some(Side {
                spot: [u, v],
                paint: quad.paint,
                turn: 0,
            })
        });
        if sides.iter().all(Option::is_some) {
            self.cube = Some(sides.map(|side| side.expect("az önce bakıldı")));
            self.drop = UNIT - height;
            self.quads.clear();
        }
    }

    /// Işığı ve bakışı kesen tam blok mu?
    pub fn blocks_view(&self) -> bool {
        self.covers == [true; 6] && !self.airy
    }
}

/// Dörtgenin alanı, 1/16 blok kare.
fn size(quad: &Quad) -> f32 {
    let far = |a: usize, b: usize| {
        let step = |k: usize| (quad.at[a][k] - quad.at[b][k]) as f32;
        (step(0).powi(2) + step(1).powi(2) + step(2).powi(2)).sqrt()
    };
    far(0, 1) * far(1, 2)
}

/// Bloğun altından üstüne uzanan, dokusu düz duran dikey levha mı?
fn full_height(quad: &Quad) -> bool {
    let top = quad.uv.iter().map(|uv| uv[1]).min().unwrap_or(0);
    top.is_multiple_of(64)
        && quad.cull.is_none()
        && !matches!(quad.dir as usize, UP | DOWN)
        && quad
            .at
            .iter()
            .zip(&quad.uv)
            .all(|(p, uv)| (p[1] == UNIT && uv[1] == top) || (p[1] == 0 && uv[1] == top + 16))
}

/// `[x0, y0, z0, x1, y1, z1]`, 1/16 blok.
pub type Bounds = [i16; 6];
pub const FULL: Bounds = [0, 0, 0, UNIT, UNIT, UNIT];

/// Kutunun bir yüzünün köşeleri: dokunun sol üstü, sol altı, sağ altı, sağ üstü. Dışarıdan
/// bakınca saat yönünün tersinedir.
pub fn corners([x0, y0, z0, x1, y1, z1]: Bounds, dir: usize) -> [[i16; 3]; 4] {
    [(0, 0), (0, 1), (1, 1), (1, 0)].map(|(s, t)| {
        let pick = |low, high, at| if at == 0 { low } else { high };
        match dir {
            WEST => [x0, pick(y1, y0, t), pick(z0, z1, s)],
            EAST => [x1, pick(y1, y0, t), pick(z1, z0, s)],
            DOWN => [pick(x0, x1, s), y0, pick(z1, z0, t)],
            UP => [pick(x0, x1, s), y1, pick(z0, z1, t)],
            NORTH => [pick(x1, x0, s), pick(y1, y0, t), z0],
            _ => [pick(x0, x1, s), pick(y1, y0, t), z1],
        }
    })
}

/// Doku üstünde, köşenin blok içindeki yerine düşen piksel.
pub fn natural_uv([x, y, z]: [i16; 3], dir: usize) -> [i16; 2] {
    match dir {
        WEST => [z, UNIT - y],
        EAST => [UNIT - z, UNIT - y],
        DOWN => [x, UNIT - z],
        UP => [x, z],
        NORTH => [UNIT - x, UNIT - y],
        _ => [x, UNIT - y],
    }
}

/// Yüzü blok sınırındaysa o yön: orada komşu örtebilir.
pub fn touching(bounds: Bounds, dir: usize) -> Option<u8> {
    let [x0, y0, z0, x1, y1, z1] = bounds;
    let edge = [
        x0 == 0,
        x1 == UNIT,
        y0 == 0,
        y1 == UNIT,
        z0 == 0,
        z1 == UNIT,
    ];
    edge[dir].then_some(dir as u8)
}

/// Kutuyu modele ekler; bir yanı bütünüyle kaplıyorsa örtücü sayar.
pub fn add_box(model: &mut Model, bounds: Bounds, sides: [Side; 6]) {
    for (dir, side) in sides.into_iter().enumerate() {
        let at = corners(bounds, dir);
        let uv = at.map(|corner| {
            let [u, v] = natural_uv(corner, dir);
            [
                side.spot[0] + u.clamp(0, 16) as u16,
                side.spot[1] + v.clamp(0, 16) as u16,
            ]
        });
        let cull = touching(bounds, dir);
        model.quads.push(Quad {
            at,
            uv,
            dir: dir as u8,
            cull,
            paint: side.paint,
        });
        let whole = at.iter().zip(corners(FULL, dir)).all(|(a, b)| *a == b);
        model.covers[dir] |= whole;
    }
}

/// Her iki yüzü de görünen düz levha; köşeler sol üst, sol alt, sağ alt, sağ üst.
pub fn add_sheet(model: &mut Model, at: [[i16; 3]; 4], side: Side, dir: u8) {
    let [u, v] = side.spot;
    let uv = [[u, v], [u, v + 16], [u + 16, v + 16], [u + 16, v]];
    let front = Quad {
        at,
        uv,
        dir,
        cull: None,
        paint: side.paint,
    };
    let turn = |c: [[i16; 3]; 4]| [c[3], c[2], c[1], c[0]];
    let back = Quad {
        at: turn(at),
        uv: [uv[3], uv[2], uv[1], uv[0]],
        dir: if dir == CROSS {
            CROSS
        } else {
            opposite(dir as usize) as u8
        },
        ..front
    };
    model.quads.extend([front, back]);
}

pub fn add_cross(model: &mut Model, side: Side) {
    for [x0, z0, x1, z1] in [[1, 1, 15, 15], [1, 15, 15, 1]] {
        let at = [[x0, 16, z0], [x0, 0, z0], [x1, 0, z1], [x1, 16, z1]];
        add_sheet(model, at, side, CROSS);
    }
}

// ---- Adından biçim: dokular yokken ----

/// Bloğun kaba biçimi.
pub enum Shape {
    Cube,
    Boxes(Vec<Bounds>),
    Cross,
    /// Bir yüzeye yapışık levhalar.
    Flat(Vec<usize>),
}

/// "north" gibi bir yön adı.
pub fn facing(name: &str) -> Option<usize> {
    Some(match name {
        "west" => WEST,
        "east" => EAST,
        "down" => DOWN,
        "up" => UP,
        "north" => NORTH,
        "south" => SOUTH,
        _ => return None,
    })
}

/// Kuzeye göre yazılmış kutuyu `dir` yönüne çevirir.
fn turned(bounds: Bounds, dir: usize) -> Bounds {
    let [x0, y0, z0, x1, y1, z1] = bounds;
    match dir {
        EAST => [UNIT - z1, y0, x0, UNIT - z0, y1, x1],
        SOUTH => [UNIT - x1, y0, UNIT - z1, UNIT - x0, y1, UNIT - z0],
        WEST => [z0, y0, UNIT - x1, z1, y1, UNIT - x0],
        _ => bounds,
    }
}

/// Ortadaki direk ve bağlı olduğu yönlere uzanan kollar (kuzeye göre yazılmış).
fn connected(state: &State, post: Option<Bounds>, arms: &[Bounds]) -> Shape {
    let mut boxes: Vec<Bounds> = post.into_iter().collect();
    for (name, dir) in [
        ("north", NORTH),
        ("east", EAST),
        ("south", SOUTH),
        ("west", WEST),
    ] {
        if !matches!(state.get(name), "" | "false" | "none") {
            boxes.extend(arms.iter().map(|arm| turned(*arm, dir)));
        }
    }
    Shape::Boxes(boxes)
}

fn stairs(state: &State) -> Shape {
    let front = facing(state.get("facing")).unwrap_or(NORTH);
    let (x, z): (i16, i16) = match front {
        WEST => (-1, 0),
        EAST => (1, 0),
        SOUTH => (0, 1),
        _ => (0, -1),
    };
    // Yüzü öne dönükken sol: kuzeyde batı.
    let left = (z, -x);
    let raised = |qx: i16, qz: i16| {
        let ahead = qx * x + qz * z > 0;
        let beside = qx * left.0 + qz * left.1 > 0;
        match state.get("shape") {
            "outer_left" => ahead && beside,
            "outer_right" => ahead && !beside,
            "inner_left" => ahead || beside,
            "inner_right" => ahead || !beside,
            _ => ahead,
        }
    };
    let (base, step) = if state.is("half", "top") {
        (8, 0)
    } else {
        (0, 8)
    };
    let mut boxes = vec![[0, base, 0, UNIT, base + 8, UNIT]];
    let quarter = |qx: i16, qz: i16| {
        let from = |q: i16| if q < 0 { 0 } else { 8 };
        let (x, z) = (from(qx), from(qz));
        [x, step, z, x + 8, step + 8, z + 8]
    };
    // Yan yana çeyrekler tek kutu olsun.
    for qz in [-1, 1] {
        match (raised(-1, qz), raised(1, qz)) {
            (true, true) => {
                let row = quarter(-1, qz);
                boxes.push([0, row[1], row[2], UNIT, row[4], row[5]]);
            }
            (true, false) => boxes.push(quarter(-1, qz)),
            (false, true) => boxes.push(quarter(1, qz)),
            _ => {}
        }
    }
    if let [_, a, b] = boxes[..]
        && (a[0], a[3]) == (b[0], b[3])
    {
        boxes.truncate(1);
        boxes.push([a[0], a[1], 0, a[3], a[4], UNIT]);
    }
    Shape::Boxes(boxes)
}

fn door(state: &State) -> Shape {
    // Kapalıyken levha, bakılan yönün tersindeki kenardadır; açılınca menteşe yanına döner.
    let closed = opposite(facing(state.get("facing")).unwrap_or(NORTH));
    let clockwise = |dir| match dir {
        NORTH => EAST,
        EAST => SOUTH,
        SOUTH => WEST,
        _ => NORTH,
    };
    let side = match (state.is("open", "true"), state.is("hinge", "right")) {
        (false, _) => closed,
        (true, false) => clockwise(closed),
        (true, true) => opposite(clockwise(closed)),
    };
    Shape::Boxes(vec![turned([0, 0, 0, UNIT, UNIT, 3], side)])
}

pub fn shape(state: &State) -> Shape {
    let name = state
        .name
        .rsplit_once(':')
        .map_or(state.name, |(_, name)| name);
    let one = |bounds| Shape::Boxes(vec![bounds]);
    let height = |height| one([0, 0, 0, UNIT, height, UNIT]);
    let ends = |end: &str| name.ends_with(end);
    let front = facing(state.get("facing")).unwrap_or(NORTH);
    let wall = opposite(front);

    if ends("_slab") {
        return match state.get("type") {
            "double" => Shape::Cube,
            "top" => one([0, 8, 0, UNIT, UNIT, UNIT]),
            _ => height(8),
        };
    }
    if ends("_stairs") {
        return stairs(state);
    }
    if ends("_fence") {
        let arms = [[7, 12, 0, 9, 15, 6], [7, 6, 0, 9, 9, 6]];
        return connected(state, Some([6, 0, 6, 10, UNIT, 10]), &arms);
    }
    if ends("_fence_gate") {
        return one(if state.is("open", "true") {
            turned([0, 5, 1, 2, UNIT, 9], front)
        } else {
            turned([0, 5, 7, UNIT, UNIT, 9], front)
        });
    }
    if ends("_wall") {
        let post = (!state.is("up", "false")).then_some([4, 0, 4, 12, UNIT, 12]);
        return connected(state, post, &[[5, 0, 0, 11, 14, 8]]);
    }
    if ends("glass_pane") || ends("_bars") {
        return connected(state, Some([7, 0, 7, 9, UNIT, 9]), &[[7, 0, 0, 9, UNIT, 7]]);
    }
    if ends("_door") {
        return door(state);
    }
    if ends("trapdoor") {
        return one(match (state.is("open", "true"), state.is("half", "top")) {
            (true, _) => turned([0, 0, 0, UNIT, UNIT, 3], wall),
            (_, true) => [0, 13, 0, UNIT, UNIT, UNIT],
            _ => [0, 0, 0, UNIT, 3, UNIT],
        });
    }
    if ends("_carpet") {
        return height(1);
    }
    if ends("_pressure_plate") {
        return one([1, 0, 1, 15, 1, 15]);
    }
    if ends("_button") || name == "lever" {
        return one(match state.get("face") {
            "wall" => turned([5, 6, 0, 11, 10, 2], wall),
            "ceiling" => [5, 14, 6, 11, UNIT, 10],
            _ => [5, 0, 6, 11, 2, 10],
        });
    }
    if ends("_bed") || ends("daylight_detector") {
        return height(9);
    }
    if ends("wall_hanging_sign") || ends("_wall_sign") {
        return one(turned([0, 4, 0, UNIT, 12, 2], wall));
    }
    if ends("_sign") {
        return Shape::Boxes(vec![[0, 8, 7, UNIT, UNIT, 9], [7, 0, 7, 9, 8, 9]]);
    }
    if ends("_head") || ends("_skull") {
        return one([4, 0, 4, 12, 8, 12]);
    }
    if ends("chest") {
        return one([1, 0, 1, 15, 14, 15]);
    }
    if ends("lantern") && name != "sea_lantern" && name != "jack_o_lantern" {
        let up = if state.is("hanging", "true") { 1 } else { 0 };
        return one([5, up, 5, 11, up + 8, 11]);
    }
    if ends("wall_torch") {
        return one(turned([7, 3, 1, 9, 13, 3], wall));
    }
    if ends("torch") {
        return one([7, 0, 7, 9, 10, 9]);
    }
    if ends("campfire") {
        return height(7);
    }
    if ends("candle") {
        return one([7, 0, 7, 9, 6, 9]);
    }
    if ends("rail") {
        return Shape::Flat(vec![DOWN]);
    }
    if ends("anvil") {
        return one([2, 0, 2, 14, UNIT, 14]);
    }
    match name {
        "snow" => {
            let layers: i16 = state.get("layers").parse().unwrap_or(1);
            if layers >= 8 {
                Shape::Cube
            } else {
                height(layers.max(1) * 2)
            }
        }
        "farmland" | "dirt_path" | "grass_path" => height(15),
        "soul_sand" => Shape::Cube,
        "cactus" => one([1, 0, 1, 15, UNIT, 15]),
        "enchanting_table" => height(12),
        "end_portal_frame" => height(13),
        "end_portal" => height(12),
        "stonecutter" => height(9),
        "cake" => one([1, 0, 1, 15, 8, 15]),
        "ladder" => Shape::Flat(vec![wall]),
        "redstone_wire" | "lily_pad" | "leaf_litter" | "pink_petals" | "wildflowers"
        | "frogspawn" => Shape::Flat(vec![DOWN]),
        "repeater" | "comparator" => height(2),
        "vine" | "glow_lichen" | "sculk_vein" | "resin_clump" => {
            let names = ["west", "east", "down", "up", "north", "south"];
            let sides = (0..6).filter(|dir| state.is(names[*dir], "true"));
            Shape::Flat(sides.collect())
        }
        "nether_portal" => {
            let across = if state.is("axis", "z") { WEST } else { NORTH };
            one(turned([0, 0, 6, UNIT, UNIT, 10], across))
        }
        "chain" | "iron_chain" | "end_rod" | "lightning_rod" | "bamboo" => {
            one([6, 0, 6, 10, UNIT, 10])
        }
        "bell" | "conduit" | "dragon_egg" => one([4, 0, 4, 12, 12, 12]),
        "flower_pot" => one([5, 0, 5, 11, 6, 11]),
        _ if name.starts_with("potted_") => one([5, 0, 5, 11, 6, 11]),
        "scaffolding" => one([0, 14, 0, UNIT, UNIT, UNIT]),
        "sugar_cane" | "cobweb" => Shape::Cross,
        _ => Shape::Cube,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boxes(name: &str, props: &[(&'static str, &'static str)]) -> Vec<Bounds> {
        let props = props.to_vec();
        match shape(&State { name, props }) {
            Shape::Boxes(boxes) => boxes,
            _ => panic!("{name} kutu değil"),
        }
    }

    #[test]
    fn faces_look_outwards() {
        for dir in 0..6 {
            let c = corners([2, 3, 4, 9, 10, 11], dir);
            let edge =
                |i: usize| -> [i32; 3] { std::array::from_fn(|k| (c[i][k] - c[0][k]) as i32) };
            let (a, b) = (edge(1), edge(2));
            let cross = [
                a[1] * b[2] - a[2] * b[1],
                a[2] * b[0] - a[0] * b[2],
                a[0] * b[1] - a[1] * b[0],
            ];
            let sign = if dir % 2 == 0 { -1 } else { 1 };
            assert!(cross[dir / 2] * sign > 0, "yön {dir}");
            assert_eq!(cross.iter().filter(|v| **v != 0).count(), 1);
        }
    }

    #[test]
    fn stairs_rise_towards_their_facing() {
        let east = boxes("oak_stairs", &[("facing", "east"), ("half", "bottom")]);
        assert_eq!(east, [[0, 0, 0, 16, 8, 16], [8, 8, 0, 16, 16, 16]]);
        let top = boxes("oak_stairs", &[("facing", "north"), ("half", "top")]);
        assert_eq!(top, [[0, 8, 0, 16, 16, 16], [0, 0, 0, 16, 8, 8]]);
        let outer = [("facing", "north"), ("shape", "outer_left")];
        assert_eq!(boxes("oak_stairs", &outer)[1..], [[0, 8, 0, 8, 16, 8]]);
        let inner = [("facing", "north"), ("shape", "inner_right")];
        let expected = [[0, 8, 0, 16, 16, 8], [8, 8, 8, 16, 16, 16]];
        assert_eq!(boxes("oak_stairs", &inner)[1..], expected);
    }

    #[test]
    fn slabs_cover_only_their_side() {
        let side = Side {
            spot: [0, 0],
            paint: Paint::Grass,
            turn: 0,
        };
        let mut model = Model::empty();
        for bounds in boxes("stone_slab", &[("type", "bottom")]) {
            add_box(&mut model, bounds, [side; 6]);
        }
        assert_eq!(model.covers, [false, false, true, false, false, false]);
        assert_eq!(model.quads.iter().filter(|q| q.cull.is_none()).count(), 1);
    }

    #[test]
    fn tidying_keeps_what_is_seen() {
        let side = Side {
            spot: [64, 128],
            paint: Paint::Grass,
            turn: 0,
        };
        // Alt basamak: alçak küp.
        let mut slab = Model::empty();
        add_box(&mut slab, [0, 0, 0, 16, 8, 16], [side; 6]);
        slab.tidy();
        assert!(slab.cube.is_some() && slab.quads.is_empty());
        assert_eq!(slab.drop, 8);
        // Kenardan içeride duran kutu olduğu gibi kalır.
        let mut chest = Model::empty();
        add_box(&mut chest, [1, 0, 1, 15, 14, 15], [side; 6]);
        chest.tidy();
        assert_eq!((chest.cube, chest.quads.len()), (None, 6));
        // Sarmaşık: iki yüz tek olur, üst üste birleşir.
        let mut vine = Model::empty();
        add_sheet(
            &mut vine,
            corners([0, 0, 1, 16, 16, 15], NORTH),
            side,
            NORTH as u8,
        );
        vine.tidy();
        assert_eq!((vine.quads.len(), vine.quads[0].dir), (1, CROSS));
        assert!(vine.stack && !chest.stack);
    }

    #[test]
    fn fences_reach_their_neighbours() {
        let fence = boxes("oak_fence", &[("east", "true"), ("north", "false")]);
        assert_eq!(fence.len(), 3);
        assert_eq!(fence[1], [10, 12, 7, 16, 15, 9]);
    }
}
