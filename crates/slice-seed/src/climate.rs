//! İklim değerlerinden biyom: oyunun arama ağacının aynısı.
//!
//! Ağacın kuruluşu ve gezilme sırası önemlidir, çünkü eşit uzaklıkta ilk bulunan kazanır.

use std::sync::atomic::{AtomicU16, Ordering};

use serde_json::Value;

/// Sıcaklık, nem, kıtasallık, aşınma, derinlik, tuhaflık. Oyundaki gibi on binle çarpılmış tam
/// sayılardır.
pub type Target = [i32; 6];
pub const EROSION: usize = 3;
pub const DEPTH: usize = 4;
const DIMENSIONS: usize = 7;

pub fn quantize(value: f32) -> i32 {
    (value * 10_000.0) as i32
}

/// Bir biyomun geçerli olduğu iklim kutusu.
#[derive(Clone, Debug, PartialEq)]
pub struct Rule {
    pub biome: String,
    /// Yedinci boyut, kuralın kendi uzaklığıdır (`offset`).
    range: [[i32; 2]; DIMENSIONS],
}

impl Rule {
    pub fn read(value: &Value) -> Option<Self> {
        let parameters = &value["parameters"];
        let range = |name: &str| {
            let number = |v: &Value| v.as_f64().map(|v| quantize(v as f32));
            match &parameters[name] {
                Value::Array(pair) => Some([number(pair.first()?)?, number(pair.get(1)?)?]),
                one => number(one).map(|v| [v, v]),
            }
        };
        Some(Self {
            biome: value["biome"].as_str()?.to_owned(),
            range: [
                range("temperature")?,
                range("humidity")?,
                range("continentalness")?,
                range("erosion")?,
                range("depth")?,
                range("weirdness")?,
                range("offset")?,
            ],
        })
    }
}

#[derive(Clone, Copy)]
struct Node {
    range: [[i32; 2]; DIMENSIONS],
    /// Dalda ilk çocuğun yeri, yaprakta biyom.
    first: u32,
    /// Yaprakta sıfır.
    count: u32,
}

/// Kurulurken kullanılan ağaç.
enum Branch {
    Leaf([[i32; 2]; DIMENSIONS], u16),
    Tree([[i32; 2]; DIMENSIONS], Vec<Branch>),
}

impl Branch {
    fn range(&self) -> &[[i32; 2]; DIMENSIONS] {
        match self {
            Self::Leaf(range, _) | Self::Tree(range, _) => range,
        }
    }

    fn tree(children: Vec<Branch>) -> Self {
        let mut range = *children[0].range();
        for child in &children {
            for (all, one) in range.iter_mut().zip(child.range()) {
                *all = [all[0].min(one[0]), all[1].max(one[1])];
            }
        }
        Self::Tree(range, children)
    }
}

pub struct Climate {
    pub biomes: Vec<String>,
    nodes: Vec<Node>,
    surface: Option<Surface>,
}

impl Climate {
    /// `open_end`: 26.4'ten beri aralığın üst ucu aralığa dahil değildir.
    /// `width`: bir dalın en çok çocuğu. Sonucu yalnız eşitlikte değiştirir.
    pub fn new(rules: &[Rule], width: usize, open_end: bool) -> Self {
        let mut biomes: Vec<String> = Vec::new();
        let mut leaves = Vec::with_capacity(rules.len());
        for rule in rules {
            let id = biomes.iter().position(|b| *b == rule.biome);
            let id = id.unwrap_or_else(|| {
                biomes.push(rule.biome.clone());
                biomes.len() - 1
            });
            leaves.push(Branch::Leaf(rule.range, id as u16));
        }
        let mut nodes = Vec::with_capacity(rules.len() * 11 / 10);
        flatten(vec![build(leaves, width)], &mut nodes);
        if open_end {
            for node in &mut nodes {
                node.range.iter_mut().for_each(|range| range[1] -= 1);
            }
        }
        let surface = Surface::new(&nodes);
        Self {
            biomes,
            nodes,
            surface,
        }
    }

    /// En yakın kuralın biyomu. `last`, önceki aramanın sonucudur: oyun da oradan başlar.
    pub fn find(&self, target: &Target, last: &mut u32) -> u16 {
        *last = self.leaf(target, *last);
        self.nodes[*last as usize].first as u16
    }

    fn leaf(&self, target: &Target, last: u32) -> u32 {
        let target = [
            target[0], target[1], target[2], target[3], target[4], target[5], 0,
        ];
        if self.nodes[0].count == 0 {
            return 0;
        }
        let (mut best, mut least) = (last, i64::MAX);
        if last != 0 {
            least = distance(&self.nodes[last as usize], &target);
        }
        self.search(0, &target, &mut best, &mut least);
        best
    }

    fn search(&self, node: usize, target: &[i32; DIMENSIONS], best: &mut u32, least: &mut i64) {
        let node = &self.nodes[node];
        for child in node.first..node.first + node.count {
            let near = distance(&self.nodes[child as usize], target);
            if near < *least {
                if self.nodes[child as usize].count == 0 {
                    (*best, *least) = (child, near);
                } else {
                    self.search(child as usize, target, best, least);
                }
            }
        }
    }

    /// Bulunan yaprağa tam eşit uzaklıkta başka biyom var mı? Varsa oyun, önceki aramasının
    /// sonucuna yakın duranı seçer.
    pub fn is_tied(&self, target: &Target, leaf: u32) -> bool {
        let mut wide = [0; DIMENSIONS];
        wide[..6].copy_from_slice(target);
        let own = &self.nodes[leaf as usize];
        self.has_rival(0, &wide, distance(own, &wide), own.first)
    }

    fn has_rival(&self, node: u32, target: &[i32; DIMENSIONS], least: i64, biome: u32) -> bool {
        let node = &self.nodes[node as usize];
        (node.first..node.first + node.count).any(|at| {
            let child = &self.nodes[at as usize];
            distance(child, target) <= least
                && if child.count == 0 {
                    child.first != biome
                } else {
                    self.has_rival(at, target, least, biome)
                }
        })
    }

    pub fn biome_of(&self, leaf: u32) -> u16 {
        self.nodes[leaf as usize].first as u16
    }

    /// [`Self::find`] ile aynı sonuç, yüzeyde çok daha hızlı.
    pub fn find_surface(&self, target: &Target, last: &mut u32) -> u16 {
        let slot = self.surface.as_ref().and_then(|s| s.slot(target));
        let Some(slot) = slot else {
            return self.find(target, last);
        };
        let known = slot.load(Ordering::Relaxed);
        if known < Surface::UNSURE {
            return known;
        }
        let biome = self.find(target, last);
        if known == Surface::UNKNOWN {
            let sure = Surface::covers(&self.nodes[*last as usize], target);
            slot.store(
                if sure { biome } else { Surface::UNSURE },
                Ordering::Relaxed,
            );
        }
        biome
    }
}

fn distance(node: &Node, target: &[i32; DIMENSIONS]) -> i64 {
    let mut sum = 0;
    for (range, value) in node.range.iter().zip(target) {
        let away = i64::from((value - range[1]).max(range[0] - value).max(0));
        sum += away * away;
    }
    sum
}

/// Çocuklar art arda dursun diye ağacı katman katman dizer.
fn flatten(level: Vec<Branch>, nodes: &mut Vec<Node>) {
    let mut waiting: std::collections::VecDeque<(usize, Vec<Branch>)> = Default::default();
    let mut place = |level: Vec<Branch>, waiting: &mut std::collections::VecDeque<_>| {
        for branch in level {
            let at = nodes.len();
            match branch {
                Branch::Leaf(range, biome) => nodes.push(Node {
                    range,
                    first: u32::from(biome),
                    count: 0,
                }),
                Branch::Tree(range, children) => {
                    nodes.push(Node {
                        range,
                        first: 0,
                        count: children.len() as u32,
                    });
                    waiting.push_back((at, children));
                }
            }
        }
        nodes.len()
    };
    let mut next = place(level, &mut waiting);
    let mut firsts = Vec::new();
    while let Some((parent, children)) = waiting.pop_front() {
        firsts.push((parent, next));
        next = place(children, &mut waiting);
    }
    for (parent, first) in firsts {
        nodes[parent].first = first as u32;
    }
}

fn build(mut children: Vec<Branch>, width: usize) -> Branch {
    if children.len() == 1 {
        return children.remove(0);
    }
    let center = |branch: &Branch, d: usize| {
        let [low, high] = branch.range()[d];
        (low + high) / 2
    };
    if children.len() <= width {
        children.sort_by_key(|branch| {
            (0..DIMENSIONS)
                .map(|d| i64::from(center(branch, d).abs()))
                .sum::<i64>()
        });
        return Branch::tree(children);
    }
    let count = (children.len() as f64 - 0.01).ln() / (width as f64).ln();
    let size = width.pow(count.floor() as u32);
    let (mut best, mut least) = (0, i64::MAX);
    // Sıralama kararlıdır ve üst üste yapılır; eşitlerin sırası önceki turdan kalır.
    let mut order: Vec<usize> = (0..children.len()).collect();
    let mut best_order = Vec::new();
    for d in 0..DIMENSIONS {
        order.sort_by_cached_key(|&i| -> [i32; DIMENSIONS] {
            std::array::from_fn(|k| center(&children[i], (d + k) % DIMENSIONS))
        });
        let mut cost = 0;
        for bucket in order.chunks(size) {
            for k in 0..DIMENSIONS {
                let ranges = || bucket.iter().map(|&i| children[i].range()[k]);
                let low = ranges().map(|r| r[0]).min().unwrap_or(0);
                let high = ranges().map(|r| r[1]).max().unwrap_or(0);
                cost += i64::from((high - low).abs());
            }
        }
        if cost < least {
            (best, least) = (d, cost);
            best_order.clone_from(&order);
        }
    }
    let mut slots: Vec<Option<Branch>> = children.into_iter().map(Some).collect();
    let mut buckets: Vec<Branch> = best_order
        .chunks(size)
        .map(|bucket| Branch::tree(bucket.iter().filter_map(|&i| slots[i].take()).collect()))
        .collect();
    buckets.sort_by_cached_key(|bucket| -> [i32; DIMENSIONS] {
        std::array::from_fn(|k| center(bucket, (best + k) % DIMENSIONS).abs())
    });
    let build_bucket = |bucket| match bucket {
        Branch::Tree(_, children) => build(children, width),
        leaf @ Branch::Leaf(..) => leaf,
    };
    Branch::tree(buckets.into_iter().map(build_bucket).collect())
}

/// Yüzey için sonuç defteri.
///
/// Yüzeyde derinlik sıfıra yakındır ve beş iklim ekseni kuralların kutularıyla boşluksuz
/// kaplıdır. İki iklim bütün kuralların aynı yanına düşüyorsa biyomları da aynıdır; her
/// birleşim bir kez aranır ve yazılır.
struct Surface {
    /// Eksen başına: değerin düştüğü sınıf.
    classes: Vec<Vec<u8>>,
    counts: Vec<usize>,
    known: Vec<AtomicU16>,
    /// Derinlik sıfıra bundan yakınsa mağara kuralları yarışamaz.
    limit: i32,
}

impl Surface {
    const AXES: [usize; 5] = [0, 1, 2, 3, 5];
    const SPAN: i32 = 20_000;
    const UNKNOWN: u16 = u16::MAX;
    /// Bu birleşimi kutular kaplamıyor; her seferinde aranır.
    const UNSURE: u16 = u16::MAX - 1;
    const MAX_CELLS: usize = 8 << 20;

    fn new(nodes: &[Node]) -> Option<Self> {
        let leaves = || nodes.iter().filter(|n| n.count == 0);
        let flat = |n: &&Node| Self::is_flat(n);
        // Boş yüzey ya da az kural: defter kazandırmaz.
        if leaves().filter(flat).count() < 64 {
            return None;
        }
        let away = |n: &Node| {
            let [low, high] = n.range[DEPTH];
            low.max(-high).max(0)
        };
        let limit = leaves().filter(|n| !flat(n)).map(away).min();
        let mut classes = Vec::new();
        let mut counts = Vec::new();
        for axis in Self::AXES {
            // `low` ile başlayan ve `high`dan sonra gelen değerlerde yeni sınıf açılır.
            let mut edges: Vec<i32> = leaves()
                .flat_map(|n| [n.range[axis][0], n.range[axis][1] + 1])
                .collect();
            edges.sort_unstable();
            edges.dedup();
            if edges.len() > 250 {
                return None;
            }
            let class = |v: i32| edges.partition_point(|edge| *edge <= v) as u8;
            classes.push((-Self::SPAN..=Self::SPAN).map(class).collect());
            counts.push(edges.len() + 1);
        }
        let cells = counts.iter().product::<usize>();
        (cells <= Self::MAX_CELLS).then(|| Self {
            classes,
            counts,
            known: (0..cells).map(|_| AtomicU16::new(Self::UNKNOWN)).collect(),
            limit: limit.unwrap_or(Self::SPAN) / 2,
        })
    }

    /// Yüzey kuralı: derinliği ve kendi uzaklığı sıfır.
    fn is_flat(node: &Node) -> bool {
        node.range[DEPTH][0] == 0 && node.range[DEPTH][1] <= 0 && node.range[6][0] == 0
    }

    fn covers(leaf: &Node, target: &Target) -> bool {
        let inside = |&axis: &usize| {
            let [low, high] = leaf.range[axis];
            (low..=high).contains(&target[axis])
        };
        Self::is_flat(leaf) && Self::AXES.iter().all(inside)
    }

    fn slot(&self, target: &Target) -> Option<&AtomicU16> {
        if target[DEPTH].abs() >= self.limit {
            return None;
        }
        let mut index = 0;
        for ((axis, classes), count) in Self::AXES.iter().zip(&self.classes).zip(&self.counts) {
            let at = target[*axis].clamp(-Self::SPAN, Self::SPAN) + Self::SPAN;
            index = index * count + usize::from(classes[at as usize]);
        }
        self.known.get(index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules() -> Vec<Rule> {
        // Beş eksende boşluksuz ızgara, iki derinlik ve bir mağara kuralı.
        let cut = [-10_000, -3_000, 2_000, 10_000];
        let mut rules = Vec::new();
        for i in 0..243_usize {
            let part = |k: u32| {
                let at = i / 3_usize.pow(k) % 3;
                [cut[at], cut[at + 1]]
            };
            for depth in [0, 10_000] {
                rules.push(Rule {
                    biome: format!("b{}", i % 17),
                    range: [
                        part(0),
                        part(1),
                        part(2),
                        part(3),
                        [depth; 2],
                        part(4),
                        [0; 2],
                    ],
                });
            }
        }
        let all = [-10_000, 10_000];
        rules.push(Rule {
            biome: "cave".to_owned(),
            range: [[8_000, 10_000], all, all, all, [2_000, 9_000], all, [0; 2]],
        });
        rules
    }

    #[test]
    fn tree_finds_the_nearest_rule() {
        for open_end in [false, true] {
            let rules = rules();
            let climate = Climate::new(&rules, 6, open_end);
            let mut random = crate::random::Legacy::new(5);
            let mut next =
                |span: i32| crate::random::Random::next_int(&mut random, span * 2) - span;
            let (mut last, mut last_surface) = (0, 0);
            for i in 0..20_000 {
                let depth = if i % 2 == 0 { next(900) } else { next(12_000) };
                let target = [
                    next(11_000),
                    next(11_000),
                    next(11_000),
                    next(11_000),
                    depth,
                    next(11_000),
                ];
                let found = climate.find(&target, &mut last);
                let mut wide = [0; 7];
                wide[..6].copy_from_slice(&target);
                let best = climate.nodes.iter().filter(|n| n.count == 0);
                let best = best.map(|n| distance(n, &wide)).min();
                let got = distance(&climate.nodes[last as usize], &wide);
                assert_eq!(best, Some(got));
                let quick = climate.find_surface(&target, &mut last_surface);
                if open_end {
                    // Üst uç açıkken eşitlik olmaz, iki yol birebir aynıdır.
                    let same = quick == found
                        || got == distance(&climate.nodes[last_surface as usize], &wide);
                    assert!(same, "{target:?}");
                }
            }
        }
    }
}
