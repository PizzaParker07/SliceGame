//! Rust oyununun `.map` dosyasını okur ve kuşbakışı harita karosu üretir.
//!
//! Konumlar oyundaki gibidir: orta (0, 0), x doğu, z kuzey, metre. Yalnızca karo adresinde z
//! güneye artar.

mod file;
mod lz4;
mod md5;
pub mod topology;
mod wire;

pub use file::{Error, Grid, Line, LineKind, MapFile, Prefab, biome, prefab_id, splat};
