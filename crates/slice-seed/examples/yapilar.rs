//! Bir alandaki yapıları listeler; başka bir hesaplayıcıyla karşılaştırmak içindir.
//!
//! `cargo run --release -p slice-seed --example yapilar -- <kural klasörü> <sürüm> <tohum>
//! <yarıçap> [nether|end] [sık]`

use std::path::Path;
use std::sync::atomic::AtomicBool;

use slice_seed::{Dimension, Preset, Rules, World, parse_seed};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [root, version, seed, radius, rest @ ..] = &args[..] else {
        return Err("eksik bağımsız değişken".into());
    };
    let dimension = match rest.first().map(String::as_str) {
        Some("nether") => Dimension::Nether,
        Some("end") => Dimension::End,
        _ => Dimension::Overworld,
    };
    let folder = Path::new(root).join(version);
    let rules = Rules::load(&folder.join("server.jar"), &folder.join("reports")).ok();
    let world = World::new(
        version,
        parse_seed(seed),
        dimension,
        Preset::Normal,
        rules.as_ref(),
    )?;
    let r: i32 = radius.parse()?;
    let start = std::time::Instant::now();
    let dense = rest.iter().any(|arg| arg == "sık");
    let places = world.places([-r, -r, r + 1, r + 1], dense, &AtomicBool::new(false));
    eprintln!("{:?}", start.elapsed());
    for place in places.unwrap_or_default() {
        println!("{} {} {}", place.kind, place.x, place.z);
    }
    Ok(())
}
