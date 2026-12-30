//! Gerçek dünyalarla karşılaştırma.
//!
//! Oyunun dosyaları depoda durmaz. `SLICE_SEED_RULES`, içinde `<sürüm>/server.jar` ve
//! `<sürüm>/reports/` olan bir klasörü göstermelidir; yoksa bu testler atlanır.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use slice_seed::{Dimension, Preset, Rules, World};

fn folder(version: &str) -> Option<PathBuf> {
    let folder = Path::new(&std::env::var_os("SLICE_SEED_RULES")?).join(version);
    folder.join("server.jar").is_file().then_some(folder)
}

fn rules(version: &str) -> Option<Rules> {
    let folder = folder(version)?;
    let start = Instant::now();
    let rules = Rules::load(&folder.join("server.jar"), &folder.join("reports"));
    println!("{version}: kurallar {:?}", start.elapsed());
    Some(rules.expect("kurallar okunmalı"))
}

/// Tohum ve satırlar.
fn rows(name: &str) -> (i64, Vec<Vec<String>>) {
    let path = format!("{}/tests/veri/{name}.csv", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(path).expect("veri dosyası");
    let (head, body) = text.split_once('\n').expect("başlık satırı");
    let seed = head.trim_start_matches("# tohum ");
    let seed = seed[..seed.find(';').expect("tohum")]
        .parse()
        .expect("sayı");
    let row = |line: &str| line.split(',').map(str::to_owned).collect();
    let lines = body.lines().filter(|line| !line.is_empty());
    (seed, lines.map(row).collect())
}

/// Tohum ve hücreler: dört blokluk x, y, z ve biyom.
fn cells(version: &str) -> (i64, Vec<([i32; 3], String)>) {
    let path = format!("{}/tests/veri/{version}.csv", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(path).expect("veri dosyası");
    let (head, body) = text.split_once('\n').expect("başlık satırı");
    let seed = head.trim_start_matches("# tohum ");
    let seed = seed[..seed.find(';').expect("tohum")]
        .parse()
        .expect("sayı");
    let cells = body
        .lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| {
            let mut parts = line.splitn(4, ',');
            let mut next = || parts.next().expect("dört sütun");
            let at = [(); 3].map(|()| next().parse().expect("sayı"));
            (at, next().to_owned())
        });
    (seed, cells.collect())
}

fn check(version: &str) {
    let Some(rules) = rules(version) else {
        return eprintln!("{version}: SLICE_SEED_RULES yok, atlandı");
    };
    compare(version, Some(&rules));
}

fn compare(version: &str, rules: Option<&Rules>) {
    let (seed, cells) = cells(version);
    let start = Instant::now();
    let world = World::new(version, seed, Dimension::Overworld, Preset::Normal, rules)
        .expect("dünya kurulmalı");
    println!("{version}: dünya {:?}", start.elapsed());
    let mut wrong = BTreeMap::new();
    for ([x, y, z], biome) in &cells {
        let got = world.biome(x * 4, y * 4, z * 4);
        // 1.16.5 dosyasında ad değil numara yazar.
        let number = biome.strip_prefix('#').map(|number| {
            let at = world.biomes().iter().position(|b| b == got);
            let known = at.zip(world.numbers()).map(|(at, all)| all[at]);
            number.parse().ok() == known
        });
        if !number.unwrap_or(got == biome) {
            *wrong.entry(format!("{biome} yerine {got}")).or_insert(0) += 1;
        }
    }
    let bad: i32 = wrong.values().sum();
    let right = 100.0 - 100.0 * f64::from(bad) / cells.len() as f64;
    println!(
        "{version}: %{right:.2} ({bad}/{} yanlış) {wrong:?}",
        cells.len()
    );
    assert!(right >= 99.0, "{version}: %{right:.2}");
}

/// Sayısal kimlikli eski dünyalar: blok x, z ve biyom.
#[test]
fn old_worlds() {
    for version in ["1.2.5", "1.7.10", "1.12.2"] {
        let (seed, rows) = rows(version);
        let world = World::new(version, seed, Dimension::Overworld, Preset::Normal, None);
        let world = world.expect("dünya kurulmalı");
        let numbers = world.numbers().expect("eski sürüm");
        let mut bad = 0;
        for row in &rows {
            let [x, z, biome] = [0, 1, 2].map(|i| row[i].parse::<i32>().expect("sayı"));
            let got = world.biome(x, 0, z);
            let at = world.biomes().iter().position(|b| b == got);
            bad += i32::from(at.map(|at| numbers[at]) != Some(biome));
        }
        println!("{version}: {bad}/{} yanlış", rows.len());
        assert!(bad as usize * 100 <= rows.len(), "{version}");
    }
}

/// Gerçek dünyalarda kayıtlı yapılar. Liste yalnız "var" der; olmayanı kanıtlamaz.
#[test]
fn real_structures() {
    for version in ["1.16.5", "1.20.1", "26.1.2", "26.3", "26.4.1"] {
        let old = version == "1.16.5";
        let rules = if old { None } else { rules(version) };
        if rules.is_none() && !old {
            continue;
        }
        let (seed, rows) = rows(&format!("yapilar-{version}"));
        let mut missed = Vec::new();
        for (name, dimension) in [
            ("overworld", Dimension::Overworld),
            ("nether", Dimension::Nether),
            ("end", Dimension::End),
        ] {
            let world = World::new(version, seed, dimension, Preset::Normal, rules.as_ref());
            let world = world.expect("dünya kurulmalı");
            for row in rows.iter().filter(|row| row[0] == name) {
                let [x, z] = [2, 3].map(|i| row[i].parse::<i32>().expect("sayı"));
                // Kayıtlı yer ilk parçanın ortasıdır; başlangıç chunk'ından biraz kayabilir.
                let [cx, cz] = [x, z].map(|v| (v >> 4) * 16);
                let area = [cx - 32, cz - 32, cx + 48, cz + 48];
                let near = world.places(area, true, &AtomicBool::new(false));
                let near = near.expect("durdurulmadı");
                if !near.iter().any(|place| place.kind == row[1]) {
                    let near: Vec<_> = near.iter().map(|p| (&p.kind[10..], p.x, p.z)).collect();
                    missed.push(format!("{} {x},{z}; yakında {near:?}", row[1]));
                }
            }
        }
        println!(
            "{version}: yapı {} / {} bulundu %",
            rows.len() - missed.len(),
            rows.len()
        );
        missed.iter().for_each(|m| println!("  yok % {m}"));
        // Maden ocağının derinliği parçaları kurulmadan bilinmez; çorak toprakta türü şaşabilir.
        assert!(
            missed
                .iter()
                .all(|m| m.starts_with("minecraft:mineshaft_mesa"))
        );
    }
}

/// Katmanlı üretim oyunun dosyasını istemez; bu test her yerde çalışır.
#[test]
fn v1_16_5() {
    compare("1.16.5", None);
}

/// cubiomes ile aynı çıkan sayılar. Alan: başlangıç noktasının 8000 blok çevresi.
#[test]
fn old_structures_stay_put() {
    let stop = AtomicBool::new(false);
    let count = |version, seed, dimension, kinds: &[&str]| {
        let world = World::new(version, seed, dimension, Preset::Normal, None).expect("dünya");
        let places = world.places([-8000, -8000, 8000, 8000], false, &stop);
        let places = places.expect("durdurulmadı");
        let of = |kind: &&str| places.iter().filter(|p| p.kind.ends_with(*kind)).count();
        kinds.iter().map(of).collect::<Vec<_>>()
    };
    let kinds = ["village", "monument", "stronghold", "desert_pyramid"];
    assert_eq!(
        count("1.8.9", 777, Dimension::Overworld, &kinds),
        [132, 135, 3, 68]
    );
    assert_eq!(
        count("1.12.2", -99, Dimension::Overworld, &kinds),
        [201, 43, 17, 49]
    );
    assert_eq!(
        count("1.17.1", -4, Dimension::Overworld, &kinds),
        [187, 70, 15, 38]
    );
    assert_eq!(count("1.12.2", 5, Dimension::Nether, &["fortress"]), [1257]);
    let nether = ["fortress", "bastion_remnant"];
    assert_eq!(count("1.16.5", 5, Dimension::Nether, &nether), [547, 674]);
    assert_eq!(count("1.12.2", 5, Dimension::End, &["endcity"]), [250]);
}

/// Ölçüm, eski sürümler.
#[test]
fn old_speed() {
    let stop = AtomicBool::new(false);
    for version in ["1.2.5", "1.12.2", "1.16.5"] {
        let world = World::new(version, 1, Dimension::Overworld, Preset::Normal, None);
        let world = world.expect("dünya kurulmalı");
        for step in [4, 16, 64, 256] {
            let start = Instant::now();
            let tile = world
                .surface(-9000, 5000, step, 256, &stop)
                .expect("durdurulmadı");
            let high = tile.iter().map(|s| s.height).max();
            let wet = tile.iter().filter(|s| s.water).count();
            println!(
                "{version} adım {step}: {:?}, {high:?}, su {wet}",
                start.elapsed()
            );
        }
    }
}

#[test]
fn v1_20_1() {
    check("1.20.1");
}

#[test]
fn v1_21_1() {
    check("1.21.1");
}

#[test]
fn v26_1_2() {
    check("26.1.2");
}

#[test]
fn v26_3() {
    check("26.3");
}

#[test]
fn v26_4_1() {
    check("26.4.1");
}

/// 1.18–1.20 arasında üretim aynıdır, yalnız biyom eklenmiştir. Gerçek dünyası elde olmayan
/// sürüm, ölçülmüş olan 1.20.1 ile karşılaştırılır.
#[test]
fn neighbours_agree() {
    let Some(known) = rules("1.20.1") else {
        return;
    };
    for seed in [1, -8_812_345_678_901] {
        let make = |version: &str, rules: &Rules| {
            World::new(
                version,
                seed,
                Dimension::Overworld,
                Preset::Normal,
                Some(rules),
            )
            .expect("dünya kurulmalı")
        };
        let known = make("1.20.1", &known);
        for version in ["1.18", "1.18.1", "1.18.2", "1.19.2", "1.21.1", "1.21.11"] {
            let Some(rules) = rules(version) else {
                continue;
            };
            let world = make(version, &rules);
            // 1.19 ayrıca iki çorak toprağın yerini değiştirdi.
            let added = [
                "cherry_grove",
                "mangrove_swamp",
                "deep_dark",
                "pale_garden",
                "badlands",
            ];
            let (mut bad, mut all) = (0, 0);
            for i in 0..4000 {
                let (x, y, z) = (i * 397 - 800_000, (i * 28) % 380 - 64, (i * 7919) % 90_000);
                let (a, b) = (world.biome(x, y, z), known.biome(x, y, z));
                if !added.iter().any(|new| a.ends_with(new) || b.ends_with(new)) {
                    all += 1;
                    bad += i32::from(a != b);
                }
            }
            println!("{version} ile 1.20.1: {bad}/{all} farklı %");
            assert!(bad * 200 < all, "{version}: {bad}/{all}");
        }
    }
}

/// cubiomes ile aynı çıkan bir alandan (1.20.1, tohum 12345) sayılar; bir şey kayarsa bozulur.
#[test]
fn structures_stay_put() {
    let Some(rules) = rules("1.20.1") else {
        return;
    };
    let stop = AtomicBool::new(false);
    let count = |dimension, kinds: &[&str]| {
        let world = World::new("1.20.1", 12_345, dimension, Preset::Normal, Some(&rules))
            .expect("dünya kurulmalı");
        let start = Instant::now();
        let places = world
            .places([-6000, -6000, 6000, 6000], false, &stop)
            .expect("durdurulmadı");
        println!(
            "{dimension:?}: {} yapı {:?} adım",
            places.len(),
            start.elapsed()
        );
        let of = |kind: &&str| places.iter().filter(|p| p.kind.contains(*kind)).count();
        kinds.iter().map(of).collect::<Vec<_>>()
    };
    let kinds = [
        "village",
        "monument",
        "stronghold",
        "outpost",
        "ocean_ruin",
        "mansion",
    ];
    assert_eq!(
        count(Dimension::Overworld, &kinds),
        [115, 69, 9, 18, 477, 0]
    );
    assert_eq!(
        count(Dimension::Nether, &["fortress", "bastion"]),
        [374, 403]
    );
    assert_eq!(count(Dimension::End, &["end_city"]), [121]);
}

#[test]
fn nether_and_end_tiles() {
    for version in ["1.18.2", "26.4.1"] {
        let Some(rules) = rules(version) else {
            return;
        };
        for dimension in [Dimension::Nether, Dimension::End] {
            let world = World::new(version, 5, dimension, Preset::Normal, Some(&rules))
                .expect("dünya kurulmalı");
            for (at, step) in [(-512, 4), (1500, 4), (-8000, 64)] {
                let start = Instant::now();
                let tile = world.surface(at, at, step, 256, &AtomicBool::new(false));
                let tile = tile.expect("durdurulmadı");
                println!("{version} {dimension:?} adım {step}: {:?}", start.elapsed());
                // Karo ile tek tek sorgu aynı biyomu vermeli.
                for i in (0..tile.len()).step_by(997) {
                    let (x, z) = (at + i as i32 % 256 * step, at + i as i32 / 256 * step);
                    let y = i32::from(tile[i].height).max(0);
                    assert_eq!(
                        world.biomes()[usize::from(tile[i].biome)],
                        world.biome(x, y, z)
                    );
                }
            }
        }
    }
}

/// Ölçüm: `cargo test --release -- --nocapture speed`.
#[test]
fn speed() {
    let Some(rules) = rules("26.4.1") else {
        return;
    };
    let world = World::new(
        "26.4.1",
        1,
        Dimension::Overworld,
        Preset::Normal,
        Some(&rules),
    )
    .expect("dünya kurulmalı");
    let stop = AtomicBool::new(false);
    for step in [4, 4, 16, 64] {
        for at in [-512, 20_000, 100_000] {
            let start = Instant::now();
            let tile = world
                .surface(at, at, step, 256, &stop)
                .expect("durdurulmadı");
            let high = tile.iter().map(|s| s.height).max();
            println!(
                "adım {step}, {at}: {:?}, en yüksek {high:?}",
                start.elapsed()
            );
        }
    }
}
