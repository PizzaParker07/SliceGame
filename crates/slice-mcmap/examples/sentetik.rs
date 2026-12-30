//! Sentetik bir dünya klasörü yazar (26.x düzeni):
//! `cargo run --release -p slice-mcmap --example sentetik -- <yeni klasör>`

#[path = "../tests/synth/mod.rs"]
mod synth;

use std::path::Path;
use synth::Format;

fn main() {
    let Some(target) = std::env::args().nth(1) else {
        eprintln!("Kullanım: sentetik <yeni klasör>");
        std::process::exit(2);
    };
    let target = Path::new(&target);
    // Gerçek bir dünyanın üstüne yazma.
    if target.exists() {
        eprintln!("{} zaten var; olmayan bir klasör ver.", target.display());
        std::process::exit(1);
    }
    let dimensions = target.join("dimensions/minecraft");
    // `sentetik <klasör> orman`: sık orman, obruk ve mağaralar.
    let kind = std::env::args().nth(2);
    if kind.as_deref() == Some("orman") {
        synth::wilds().write(&dimensions.join("overworld/region"), Format::New);
        println!("{} yazıldı", target.display());
        return;
    }
    synth::overworld().write(&dimensions.join("overworld/region"), Format::New);
    synth::nether().write(&dimensions.join("the_nether/region"), Format::New);
    synth::end().write(&dimensions.join("the_end/region"), Format::New);
    println!("{} yazıldı", target.display());
}
