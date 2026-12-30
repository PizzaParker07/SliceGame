//! Tohumdan hesaplanan arazinin 3B parçaları.
//!
//! Burada yüz örülmez: tahmin, gerçek dünyadan okunmuş gibi kurulup gerçek parçaların örücüsüne
//! verilir. Ağaçlar 2B tahmin karosundakilerle aynı yerdedir.

use slice_proto::World;
use slice_proto::solid::{Piece, SIDE};

use crate::atlas::Atlas;
use crate::blocks::{Layer, Texture};
use crate::draw::BLOCKS;
use crate::far;
use crate::guess::{Area, Guess, Tree, band, corner, each_tree, terrain};
use crate::numbers::State;
use crate::solid;
use crate::surface::{Block, Chunk, Made};

/// [`Map::far`](crate::Map::far) biçiminde ve ızgarasında kaba parça: 128×128 blok, 4 blokluk
/// hücreler. `atlas` öbür parçalarınki olmalıdır: [`Map::atlas`](crate::Map::atlas).
///
/// Yalnızca Overworld: Nether ve End'de, dünyanın dışında ve `guess` eksik nokta verirse `None`.
pub fn guess_far(guess: &dyn Guess, atlas: &Atlas, world: World, x: i32, z: i32) -> Option<Piece> {
    if world != World::Overworld {
        return None;
    }
    let terrain = terrain(guess, world, corner(x, z, BLOCKS)?, BLOCKS)?;
    let piece = far::piece((x, z), atlas, |x, z| terrain.get(&(x, z)));
    (!piece.solid.is_empty()).then_some(piece)
}

/// Örücü parçanın çevresinden bir chunk daha okur.
const MARGIN: i32 = 16;
const WIDE: i32 = SIDE + 2 * MARGIN;
/// Çevrede, tacı içeri uzanabilen ağaçların payı.
const CROWN: i32 = 4;
/// Yüzeyin altına en az bu kadar taş konur; daha derini görünmez.
const UNDER: i32 = 4;
/// Örücünün kabul ettiği yükseklikler, ağaç payıyla.
const LOWEST: i32 = -1900;
const HIGHEST: i32 = 1900;

/// [`Map::solid`](crate::Map::solid) biçiminde ve ızgarasında ayrıntılı parça: 32×32 blok, blok
/// blok arazi, dokulu; ağaçların gövdesi ve yaprakları vardır. Mağara ve yapı yoktur.
///
/// `None` döndüğü yerler [`guess_far`] ile aynıdır.
pub fn guess_near(guess: &dyn Guess, atlas: &Atlas, world: World, x: i32, z: i32) -> Option<Piece> {
    let ground = Ground::guess(guess, world, x, z)?;
    let palette = ground.palette();
    let chunks = std::array::from_fn(|i| Some(ground.chunk(i, &palette)));
    let piece = solid::piece(&chunks, world, atlas)?;
    (!piece.solid.is_empty()).then_some(piece)
}

/// Yakın parçanın ve çevresinin tahmini blokları; ondan gerçek chunk'ların arasına konabilen
/// chunk'lar çıkar.
pub(crate) struct Ground {
    blocks: Blocks,
    states: Vec<State>,
}

impl Ground {
    pub fn guess(guess: &dyn Guess, world: World, x: i32, z: i32) -> Option<Self> {
        if world != World::Overworld {
            return None;
        }
        let (x, z) = corner(x, z, SIDE)?;
        let edge = MARGIN + CROWN;
        let area = Area::take(guess, world, (x - edge, z - edge), SIDE + 2 * edge)?;
        let blocks = Blocks::build(area, (x - MARGIN, z - MARGIN))?;
        let states = blocks.names.iter().map(|name| state(name)).collect();
        Some(Self { blocks, states })
    }

    pub fn palette(&self) -> Vec<Block<'_>> {
        self.states.iter().map(Block::from_state).collect()
    }

    /// Örücünün sırasıyla (`z * 4 + x`) `i`'inci chunk.
    pub fn chunk<'a>(&self, i: usize, palette: &[Block<'a>]) -> Chunk<'a> {
        let blocks = &self.blocks;
        let (cx, cz) = (i % 4 * 16, i / 4 * 16);
        let column = |k: usize| (cz + k / 16) * WIDE as usize + cx + k % 16;
        let biomes = std::array::from_fn(|k| blocks.biomes[column(k)]);
        let layer = (WIDE * WIDE) as usize;
        let sections = blocks.cells.chunks(layer * 16).enumerate();
        let sections = sections.map(|(y, cells)| Made {
            y: blocks.bottom / 16 + y as i32,
            blocks: (0..4096)
                .map(|cell| cells[(cell >> 8) * layer + column(cell & 255)])
                .collect(),
        });
        let sections = sections.filter(|made| made.blocks.iter().any(|b| *b != 0));
        Chunk::made(sections.collect(), palette, &biomes, World::Overworld)
    }
}

/// "leaves[persistent=true]" → ad alanlı durum.
fn state(text: &str) -> State {
    let (name, props) = text.split_once('[').unwrap_or((text, ""));
    let props = props.trim_end_matches(']').split(',');
    let name = match name.contains(':') {
        true => name.to_owned(),
        false => format!("minecraft:{name}"),
    };
    State {
        name,
        props: props
            .filter_map(|prop| prop.split_once('='))
            .map(|(key, value)| (key.to_owned(), value.to_owned()))
            .collect(),
    }
}

/// Çevresiyle birlikte parçanın bütün blokları.
struct Blocks {
    /// En alttaki katın yüksekliği; 16'nın katı.
    bottom: i32,
    height: i32,
    from: (i32, i32),
    /// `(y * WIDE + z) * WIDE + x` → `names` içindeki yeri; 0 hava.
    cells: Vec<u16>,
    names: Vec<String>,
    biomes: Vec<u8>,
}

impl Blocks {
    fn build(area: Area, from: (i32, i32)) -> Option<Self> {
        let Area {
            samples,
            looks,
            columns,
            from: outer,
            wide,
        } = area;
        let inner = |k: i32| {
            let (x, z) = (from.0 + k % WIDE - outer.0, from.1 + k / WIDE - outer.1);
            &columns[(z * wide + x) as usize]
        };
        let shown = || (0..WIDE * WIDE).map(inner).filter(|c| !c.is_void());
        let floor = |height: i16, depth: u8| height as i32 - depth as i32;
        let low = shown().map(|c| floor(c.height, c.depth)).min()?;
        let high = shown().map(|c| c.height as i32).max()?;
        let bottom = (low.max(LOWEST) - UNDER).div_euclid(16) * 16;
        // En uzun ağaç 20 bloğu geçmez.
        let top = (high.min(HIGHEST) + 24).max(bottom + 16);
        let height = (top - bottom + 15) / 16 * 16;
        let mut blocks = Self {
            bottom,
            height,
            from,
            cells: vec![0; (height * WIDE * WIDE) as usize],
            names: vec!["air".into()],
            biomes: (0..WIDE * WIDE).map(|k| inner(k).biome).collect(),
        };

        let water = blocks.name("water[level=0]");
        for k in 0..WIDE * WIDE {
            let column = inner(k);
            if column.is_void() {
                continue;
            }
            let (x, z) = (from.0 + k % WIDE, from.1 + k / WIDE);
            let surface = &looks.names[column.ground_look as usize];
            let mut ground = floor(column.height, column.depth);
            for y in ground + 1..=column.height as i32 {
                blocks.set(x, y, z, water);
            }
            let own = blocks.name(surface);
            blocks.set(x, ground, z, own);
            if column.ground.texture == Texture::Ice {
                // Buzun altından su görünür.
                (1..=3).for_each(|deep| blocks.set(x, ground - deep, z, water));
                ground -= 3;
            }
            blocks.fill_under(x, ground, z, surface);
            if column.over.layer == Layer::Over {
                let over = blocks.name(&looks.names[column.over_look as usize]);
                blocks.set(x, column.height as i32 + 1, z, over);
            }
        }

        let biome = |x, z| samples.nearest(x, z).biome;
        each_tree(outer, wide, biome, |x, z, _, tree| {
            let (a, b) = (x - outer.0, z - outer.1);
            // Kenardaki hücrelerin ağacı alanın dışında kalabilir; tacı da içeri yetişmez.
            if !(0..wide).contains(&a) || !(0..wide).contains(&b) {
                return;
            }
            let base = &columns[(b * wide + a) as usize];
            if base.ground.layer == Layer::Solid && base.depth == 0 {
                let ground = samples.height(x as f32, z as f32).round() as i32;
                blocks.grow(x, ground, z, &tree);
            }
        });
        Some(blocks)
    }

    /// Yamaçta görünen katmanlar: birkaç blok toprak, altı taş.
    fn fill_under(&mut self, x: i32, ground: i32, z: i32, surface: &str) {
        let has = |part: &str| surface.contains(part);
        let banded = has("terracotta") || has("red_sand");
        let soil = match () {
            _ if has("grass_block") || has("podzol") || has("mycelium") || has("moss") => "dirt",
            _ if has("coarse_dirt") => "dirt",
            _ if has("snow_block") => "snow_block",
            _ if has("mud") => "mud",
            _ if has("sand") => "sandstone",
            _ => "stone",
        };
        let (soil, stone) = (self.name(soil), self.name("stone"));
        for y in self.bottom..ground {
            let block = match ground - y {
                _ if banded => self.name(band(y)),
                ..=3 => soil,
                _ => stone,
            };
            self.set(x, y, z, block);
        }
    }

    fn grow(&mut self, x: i32, ground: i32, z: i32, tree: &Tree) {
        let name = tree.leaves;
        let mushroom = name.contains("mushroom");
        let trunk = match name.split_once("_leaves") {
            Some((wood, _)) => format!("{wood}_log[axis=y]"),
            None => "mushroom_stem".into(),
        };
        let (leaves, trunk) = (self.name(name), self.name(&trunk));
        // Tacın altı: iğne yapraklılarda aşağı iner, mantarda şapka incedir.
        let deep = match () {
            _ if mushroom => 0,
            _ if name.starts_with("spruce") => 4,
            _ => 1,
        };
        // Mantarın sapı şapkayı delmez.
        for y in 1..=tree.trunk - mushroom as i32 {
            // Otun üstüne de dikilir.
            self.set(x, ground + y, z, trunk);
        }
        tree.crown(x, z, |x, z, top| {
            for y in tree.trunk - deep..=top {
                if self
                    .at(x, ground + y, z)
                    .is_some_and(|at| self.cells[at] == 0)
                {
                    self.set(x, ground + y, z, leaves);
                }
            }
        });
    }

    fn name(&mut self, name: &str) -> u16 {
        let found = self.names.iter().position(|known| known == name);
        found.unwrap_or_else(|| {
            self.names.push(name.to_owned());
            self.names.len() - 1
        }) as u16
    }

    fn at(&self, x: i32, y: i32, z: i32) -> Option<usize> {
        let (x, y, z) = (x - self.from.0, y - self.bottom, z - self.from.1);
        let inside = (0..WIDE).contains(&x) && (0..WIDE).contains(&z);
        (inside && (0..self.height).contains(&y)).then_some(((y * WIDE + z) * WIDE + x) as usize)
    }

    fn set(&mut self, x: i32, y: i32, z: i32, block: u16) {
        if let Some(at) = self.at(x, y, z) {
            self.cells[at] = block;
        }
    }
}
