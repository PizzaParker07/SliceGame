//! Rust oyununun `.map` dosyasını okur ve kuşbakışı harita karosu üretir.
//!
//! Konumlar oyundaki gibidir: orta (0, 0), x doğu, z kuzey, metre. Yalnızca karo adresinde z
//! güneye artar.

mod draw;
mod file;
mod landmarks;
mod lines;
mod lz4;
mod map;
mod md5;
mod models;
mod no_build;
mod noise;
mod rocks;
mod scatter;
mod solid;
mod terrain;
pub mod topology;
mod wire;

pub use file::{Error, Grid, Line, LineKind, MapFile, Prefab, biome, prefab_id, splat};
pub use map::{METRES, RustMap};
pub use slice_proto::solid::Piece;
pub use solid::atlas;
