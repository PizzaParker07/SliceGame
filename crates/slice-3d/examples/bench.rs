//! Hız ölçümü: dönen kamerayla 1440×900'de her basamağın ortanca kare süresi.
//! `cargo run --release -p slice-3d --example bench`

mod demo;

use std::time::{Duration, Instant};

use slice_3d::{Quality, Size, Viewer, World};

/// Bir basamağa ayrılan süre ve en çok kare.
const TIME: Duration = Duration::from_secs(12);
const FRAMES: usize = 300;

fn main() {
    let viewer = Viewer::start(Size {
        width: 1440.0,
        height: 900.0,
        scale: 1.0,
    });
    viewer.animate(false);
    viewer.set_quality(Quality::Low);
    viewer.set_atlas(demo::atlas());
    let demo = demo::Demo::new(World::Overworld, 14);
    let pieces: Vec<_> = demo
        .places()
        .into_iter()
        .map(|(x, z)| (x, z, demo.piece(x, z)))
        .collect();
    let vertices: usize = pieces
        .iter()
        .map(|p| p.2.solid.len() + p.2.clear.len())
        .sum();
    println!("{} parça, {} dörtgen", pieces.len(), vertices / 4);
    let start = Instant::now();
    for (x, z, piece) in pieces {
        viewer.put(x, z, piece);
    }
    let next = |settled: bool| loop {
        if let Some(why) = viewer.trouble() {
            panic!("{why}");
        }
        match viewer.frame() {
            Some(frame) if frame.settled || !settled => return,
            _ => std::thread::sleep(Duration::from_micros(200)),
        }
    };
    while viewer.stats().pieces == 0 {
        next(false);
    }
    println!("ilk parçalı kare: {:?}", start.elapsed());
    next(true);
    println!("hepsi yüklendi: {:?}", start.elapsed());
    for quality in [Quality::Low, Quality::Medium, Quality::High, Quality::Ultra] {
        viewer.set_quality(quality);
        next(true);
        let mut times = Vec::new();
        let start = Instant::now();
        while start.elapsed() < TIME && times.len() < FRAMES {
            let from = Instant::now();
            viewer.look(3.0, 0.0);
            next(false);
            times.push(from.elapsed());
        }
        times.sort_unstable();
        println!("{:?} → {:?}", times[times.len() / 2], viewer.stats());
    }
}
