//! Dünyanın 3B görünümü. Arayüzden ve ağdan habersizdir: parçaları ve atlası alır, kendi iş
//! parçacığında çizer, kareyi belleğe verir.
//!
//! ```no_run
//! # fn show(_: slice_3d::Frame) {}
//! # fn ask_server(_: i32, _: i32) {}
//! use slice_3d::{Size, Viewer};
//!
//! let viewer = Viewer::start(Size { width: 1440.0, height: 900.0, scale: 2.0 });
//! viewer.on_frame(|| { /* arayüze "yeniden çiz" de */ });
//! viewer.land([120.0, 64.0, -40.0], 0.5);
//! for (x, z) in viewer.wanted() {
//!     ask_server(x, z); // gelince: viewer.put(x, z, piece)
//! }
//! if let Some(frame) = viewer.frame() {
//!     show(frame);
//! }
//! ```
//!
//! - Ekran noktaları görünümün sol üstüne göre mantıksal pikseldir.
//! - Komutlar beklemez; hepsi arayüzün iş parçacığından çağrılabilir.
//! - `project` ve `pick`, `frame()` ile son alınan kareye göredir: etiketler resimden kaymaz.

mod atlas;
mod camera;
mod crowd;
mod detail;
mod drape;
mod guard;
mod human;
mod people;
mod render;
mod scene;
mod shadow;
mod sky;
mod track;
mod viewer;

pub use camera::{Pose, Steer};
pub use detail::Quality;
pub use glam::DVec3;
pub use human::Wear;
pub use people::{Person, outfit};
pub use scene::Hit;
pub use sky::{World, hour_from_ticks};
pub use track::{Moment, Track};
pub use viewer::{Frame, Size, Spot, Stats, Viewer};
