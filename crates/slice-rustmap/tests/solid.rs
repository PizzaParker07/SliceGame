mod synth;

use std::collections::HashMap;
use std::fs;

use slice_proto::solid::{Piece, Vertex};
use slice_rustmap::{RustMap, atlas};
use synth::{Synth, island};

fn open(name: &str) -> RustMap {
    let folder = std::env::temp_dir().join(format!("slice-rustmap-{name}-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    let file = folder.join("dunya.map");
    fs::write(&file, Synth::default().file()).unwrap();
    let map = RustMap::open(file, folder.join("karo")).unwrap();
    // Harita bellektedir.
    fs::remove_dir_all(folder).unwrap();
    map
}

fn normal(quad: &[Vertex; 4]) -> [f32; 3] {
    let at = |i: usize| quad[i].at.map(f32::from);
    let (a, b, c) = (at(0), at(1), at(2));
    let (u, v) = (
        [0, 1, 2].map(|i| b[i] - a[i]),
        [0, 1, 2].map(|i| c[i] - a[i]),
    );
    [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ]
}

#[test]
fn faces_look_where_they_say() {
    let map = open("yuz");
    for (x, z) in [(0, 0), (-1, 0), (-1, -2), (3, 3), (6, 0)] {
        let piece = map.far(x, z).unwrap();
        for quad in piece
            .solid
            .as_chunks::<4>()
            .0
            .iter()
            .chain(piece.clear.as_chunks::<4>().0)
        {
            let n = normal(quad);
            let face = usize::from(quad[0].face & 7);
            if face == 6 {
                // Yönsüz: ağaç ve kaya.
                continue;
            }
            let out = n[face / 2] * if face % 2 == 1 { 1.0 } else { -1.0 };
            assert!(out > 0.0, "{x} {z} yüz {face}: {n:?}");
        }
        // Karo araziye ve yola serilir; suya değil. Yol parçadan biraz taşabilir.
        let dressed = piece.solid.iter().filter(|v| v.spare == 3);
        let inside = |n: i16| (-128..=2048 + 128).contains(&n);
        assert!(dressed.clone().count() >= 64);
        for v in dressed {
            assert!(v.face & 7 == 3 && inside(v.at[0]) && inside(v.at[2]));
        }
        assert!(piece.clear.iter().all(|v| v.spare == 1));
        assert_eq!(Piece::read(&piece.write()), Some(piece));
    }
}

#[test]
fn land_has_the_real_height_and_no_cracks() {
    let map = open("arazi");
    let ground = |x: i32| -> HashMap<(i16, i16), i16> {
        let piece = map.far(x, 0).unwrap();
        let up = piece
            .solid
            .into_iter()
            .filter(|v| v.face & 7 == 3 && v.at[0] % 64 == 0);
        up.filter(|v| v.at[2] % 64 == 0)
            .map(|v| ((v.at[0], v.at[2]), v.at[1]))
            .collect()
    };
    let (left, right) = (ground(-1), ground(0));
    for step in 0..=32 {
        let z = step * 64;
        assert_eq!(left[&(2048, z)], right[&(0, z)], "{z}");
        // Karoda z güneye artar.
        let want = island(0.0, -f32::from(z) / 16.0);
        let got = f32::from(right[&(0, z)]) / 16.0;
        // Tepenin sivri ucu biraz yumuşar.
        assert!((want - got).abs() < 1.2, "{z}: {want} {got}");
    }
}

#[test]
fn quads_stay_in_their_zone() {
    let map = open("kare");
    // Yolun geçtiği parçada şerit 32 metrelik kareyi biraz taşabilir; arazi ve su taşamaz.
    for (x, z, over) in [(0, -1, 0), (-3, 1, 0), (7, 7, 0), (0, 0, 128)] {
        let piece = map.far(x, z).unwrap();
        for quad in piece
            .solid
            .as_chunks::<4>()
            .0
            .iter()
            .chain(piece.clear.as_chunks::<4>().0)
        {
            for axis in [0, 2] {
                let low = quad.iter().map(|v| v.at[axis]).min().unwrap();
                let high = quad.iter().map(|v| v.at[axis]).max().unwrap();
                let zone = (low + over).div_euclid(512) * 512;
                assert!(low >= -over && high <= 2048 + over && high <= zone + 512 + over);
            }
        }
    }
}

#[test]
fn near_pieces_are_dressed_too() {
    let map = open("yakin");
    // Yol bu parçadan geçer (güney 60, doğu 32..64).
    let piece = map.solid(1, 1).unwrap();
    let dressed = piece.solid.iter().filter(|v| v.spare == 3);
    let inside = |n: i16| (-128..=512 + 128).contains(&n);
    assert!(dressed.clone().count() >= 16 * 16 * 4);
    assert!(
        dressed
            .clone()
            .all(|v| v.face & 7 == 3 && inside(v.at[0]) && inside(v.at[2]))
    );
    assert!(map.solid(1000, 0).is_none());
}

#[test]
fn roads_lie_on_the_ground() {
    let map = open("yol");
    // Yol kuzeyin eksi 60'ında, batıdan doğuya, 10 metre geniş ve parça sınırını geçer.
    for (x, along) in [(-1, 100), (0, 0), (0, 64)] {
        let piece = map.far(x, 0).unwrap();
        let ribbon = piece.solid.as_chunks::<4>().0.iter().filter(|q| {
            let [low, high] = [
                q.iter().map(|v| v.at[0]).min(),
                q.iter().map(|v| v.at[0]).max(),
            ];
            let here = low.unwrap() <= along * 16 && high.unwrap() >= along * 16;
            // Dört metrelik ızgarada olmayan yatay dörtgen: ağaç yok, kaya yok.
            here && q[0].face & 7 == 3 && q.iter().any(|v| v.at[2] % 64 != 0)
        });
        let ribbon: Vec<_> = ribbon.flatten().collect();
        assert!(!ribbon.is_empty(), "{x} {along}");
        for v in ribbon {
            let [px, y, z] = v.at.map(|n| f32::from(n) / 16.0);
            assert!((54.5..65.5).contains(&z), "{z}");
            let ground = island(px + x as f32 * 128.0, -z);
            assert!((y - ground - 0.24).abs() < 0.6, "{y} {ground}");
        }
    }
}

#[test]
fn open_sea_is_cheap_and_wet() {
    let map = open("deniz");
    let area = map.area();
    let piece = map.far(area[2] / 128 - 1, 0).unwrap();
    // Karede bir taban, bir su.
    assert_eq!((piece.solid.len(), piece.clear.len()), (64, 64));
    assert!(piece.clear.iter().all(|v| v.spare == 1 && v.at[1] == -2));
    assert!(map.far(area[2] / 128, 0).is_none());
    assert!(map.far(i32::MAX, i32::MIN).is_none());
}

#[test]
fn atlas_has_a_white_and_a_water_square() {
    let png = atlas();
    let mut reader = png::Decoder::new(std::io::Cursor::new(png))
        .read_info()
        .unwrap();
    let mut pixels = vec![0; 32 * 16 * 4];
    let info = reader.next_frame(&mut pixels).unwrap();
    assert_eq!((info.width, info.height), (32, 16));
    let at = |x: usize, y: usize| &pixels[(y * 32 + x) * 4..][..4];
    assert_eq!(at(8, 8), [255; 4]);
    assert!(at(24, 8)[3] < 255);
}
