mod synth;

use slice_rustmap::{Error, LineKind, MapFile, prefab_id, splat, topology};
use synth::{Synth, island, wrap};

#[test]
fn reads_what_was_written() {
    let map = MapFile::read(&Synth::default().file()).unwrap();
    assert_eq!((map.size, map.saved), (1024, 1_798_618_521_778));
    // x doğu, z kuzey: ikisi karışırsa ya da ters dönerse tutmaz.
    for (x, z) in [(0.0, 0.0), (130.0, 40.0), (-130.0, 40.0), (33.0, -210.0)] {
        let (got, want) = (map.height(x, z), island(x, z));
        assert!((got - want).abs() < 0.3, "{x} {z}: {got} {want}");
    }
    assert_eq!(map.topology_at(0.0, 0.0), topology::FIELD);
    assert_eq!(map.topology_at(-500.0, 500.0), topology::OCEAN);
    assert_eq!(map.splat.at(128, 10)[splat::GRASS], 255);
    assert_eq!(map.splat.at(128, 250)[splat::SNOW], 255);
    let prefab = &map.prefabs[0];
    assert_eq!(map.category(prefab), "Monument");
    assert_eq!((prefab.at, prefab.turn[1]), ([100.0, 12.5, -40.0], 90.0));
    let kinds: Vec<_> = map.lines.iter().map(|l| (l.kind, l.width)).collect();
    assert_eq!(kinds, [(LineKind::Road, 10.0), (LineKind::Rail, 4.0)]);
    assert_eq!((map.lines[0].rank, map.lines[0].nodes.len()), (1, 3));
}

#[test]
fn prefab_ids_are_the_games() {
    // Gerçek `.map` ile `world.monuments` aynı yerde bunları söyledi.
    let path = "assets/bundled/prefabs/autospawn/monument/harbor/ferry_terminal_1.prefab";
    assert_eq!(prefab_id(path), 779_654_519);
}

#[test]
fn four_biomes_are_enough() {
    let old = Synth {
        biomes: 4,
        ..Synth::default()
    };
    let map = MapFile::read(&old.file()).unwrap();
    assert_eq!(map.biome.at(0, 250), [0, 0, 0, 255, 0]);
}

#[test]
fn broken_files_are_errors() {
    let small = Synth {
        size: 200,
        side: 16,
        ..Synth::default()
    };
    let whole = small.file();
    assert!(MapFile::read(&whole).is_ok());
    for cut in 0..whole.len() {
        assert!(MapFile::read(&whole[..cut]).is_err(), "{cut}");
    }
    let mut other = whole.clone();
    other[0] = 9;
    assert!(matches!(MapFile::read(&other), Err(Error::Version(9))));
    // Her baytı sırayla boz: sonuç ne olursa olsun çökmemeli.
    for at in 0..whole.len() {
        for flip in [0x01, 0x80, 0xff] {
            let mut bad = whole.clone();
            bad[at] ^= flip;
            if let Ok(map) = MapFile::read(&bad) {
                map.height(12.0, -7.0);
            }
        }
    }
    assert!(MapFile::read(&wrap(b"")).is_err());
}
