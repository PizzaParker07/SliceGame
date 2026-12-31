//! SliceGame arka plan servisi: oyun sunucularını kurar, çalıştırır, izler ve
//! arayüze `slice-proto` diliyle anlatır. Ayrıntılar: docs/mimari.md

mod allow;
pub mod api;
pub mod backup;
pub mod carbon;
mod carbonwork;
pub mod console;
pub mod deeds;
mod facepunch;
mod faces;
pub mod files;
mod flood;
mod gauge;
pub mod harm;
mod harmwork;
mod hold;
pub mod install;
pub mod items;
pub mod java;
mod leftover;
mod level;
mod manage;
mod map;
mod mcstaff;
pub mod modrinth;
mod modtex;
mod oldest;
mod past;
mod plugfile;
pub mod plugins;
mod plugwork;
mod process;
mod rcon;
pub mod replace;
mod restart;
pub mod rules;
mod rustdeath;
mod rustdeed;
mod rustmaps;
mod rustreport;
mod rustrun;
mod rustsave;
mod rustset;
mod ruststaff;
mod rustthings;
mod rusttrack;
mod seedmap;
mod service;
mod settle;
pub mod snbt;
pub mod software;
mod steam;
mod textures;
mod told;
pub mod track;
mod wine;
mod wipe;
mod wipeplan;
mod work;

pub use api::{PieceRequest, TileRequest, TileSource};
pub use map::Maps;
pub use service::{Config, Service};

/// Hata metinleri doğrudan kullanıcıya gösterilir, bu yüzden Türkçe cümledir.
pub type Result<T, E = String> = std::result::Result<T, E>;
