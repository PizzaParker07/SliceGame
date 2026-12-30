//! Karo adresleri ve disk önbelleği.

use std::fs;
use std::path::{Path, PathBuf};

use slice_proto::solid::Piece;

use crate::draw::{SIDE, Tile};
use crate::file::{Error, MapFile};
use crate::landmarks;
use crate::no_build::NoBuild;
use crate::rocks;
use crate::solid::{self, Props};
use crate::terrain::Terrain;

/// Zoom 0 karosunun kenarı, metre.
pub const METRES: i32 = 128;
/// Deniz dünyanın dışında bu kadar sürer. Oyunun kendi haritasında 500 metredir.
pub const SEA: i32 = 1024;
/// Çizim değişince artar: eski önbellek kullanılmaz.
const DRAWING: u32 = 5;

/// Çizilmeye hazır harita. Birden çok iş parçacığından aynı anda kullanılabilir.
pub struct RustMap {
    terrain: Terrain,
    props: Props,
    no_build: NoBuild,
    cache: PathBuf,
}

impl RustMap {
    /// `file`: sunucunun yazdığı `.map`. `cache` yoksa oluşturulur; içindeki başka haritaların ve
    /// eski çizimlerin karoları silinir.
    pub fn open(file: impl AsRef<Path>, cache: impl AsRef<Path>) -> Result<Self, Error> {
        let map = MapFile::open(file)?;
        let name = format!("harita-{DRAWING}-{}-{}", map.size, map.saved);
        let cache = cache.as_ref();
        fs::create_dir_all(cache)?;
        for old in fs::read_dir(cache)?.flatten() {
            let old_name = old.file_name();
            let ours = old_name.to_str().is_some_and(|n| n.starts_with("harita-"));
            if ours && old_name != *name {
                // Silinemezse yer tutar, yanlış karo göstermez.
                let _ = fs::remove_dir_all(old.path());
            }
        }
        let cache = cache.join(name);
        fs::create_dir_all(&cache)?;
        Ok(Self {
            props: Props {
                rocks: rocks::find(&map.prefabs),
                landmarks: landmarks::find(&map.prefabs),
            },
            no_build: NoBuild::new(&map),
            terrain: Terrain::new(map),
            cache,
        })
    }

    /// Dünyanın kenarı, metre.
    pub fn size(&self) -> u32 {
        self.terrain.size as u32
    }

    /// Karo olan alan, denizle birlikte: `[x0, z0, x1, z1)`, metre. **z güneye artar.**
    pub fn area(&self) -> [i32; 4] {
        let half = (self.size() / 2) as i32 + SEA;
        // Bütün zoom 0 karoları.
        let half = (half + METRES - 1) / METRES * METRES;
        [-half, -half, half, half]
    }

    /// Bütün alanın dört karoya sığdığı zoom.
    pub fn max_zoom(&self) -> u8 {
        let half = self.area()[2];
        (0..).find(|z| METRES << z >= half).unwrap_or(0)
    }

    /// Karonun PNG'si (512×512). Alanın dışında ve [`max_zoom`](Self::max_zoom)'un üstünde `None`.
    ///
    /// `x` ve `z` konumun karo genişliğine (128 × 2^zoom metre) bölümüdür; z güneye artar.
    pub fn tile(&self, zoom: u8, x: i32, z: i32) -> Option<Vec<u8>> {
        if zoom > self.max_zoom() {
            return None;
        }
        let wide = i64::from(METRES) << zoom;
        if !self.inside(wide, x) || !self.inside(wide, z) {
            return None;
        }
        let corner = |v: i32| (i64::from(v) * wide) as f64;
        let metres = wide as f64 / SIDE as f64;
        self.kept(format!("{zoom}_{x}_{z}.png"), || {
            Tile::new(
                &self.terrain,
                &self.props.rocks,
                corner(x),
                corner(z),
                metres,
            )
            .paint()
        })
    }

    /// Zoom 0 karosunun ağaçsız, kayasız ve telsiz hâli; [`far`](Self::far) parçasının üstüne
    /// serilmek için. Boyu ve adresi `tile(0, x, z)` ile aynıdır.
    pub fn ground(&self, x: i32, z: i32) -> Option<Vec<u8>> {
        let wide = i64::from(METRES);
        if !self.inside(wide, x) || !self.inside(wide, z) {
            return None;
        }
        let corner = |v: i32| f64::from(v) * f64::from(METRES);
        let metres = f64::from(METRES) / SIDE as f64;
        self.kept(format!("zemin_{x}_{z}.png"), || {
            Tile::new(
                &self.terrain,
                &self.props.rocks,
                corner(x),
                corner(z),
                metres,
            )
            .paint_ground()
        })
    }

    /// Önbellekteki resim; yoksa ya da yarımsa çizilir.
    fn kept(&self, name: String, paint: impl FnOnce() -> Vec<u8>) -> Option<Vec<u8>> {
        let path = self.cache.join(name);
        if let Ok(png) = fs::read(&path)
            && png.ends_with(b"IEND\xae\x42\x60\x82")
        {
            return Some(png);
        }
        let png = encode(&paint(), png::ColorType::Rgb)?;
        // Disk doluysa karo yine gösterilir. Yarım yazılan dosya yukarıda anlaşılır.
        let _ = fs::write(path, &png);
        Some(png)
    }

    /// İnşaat yasağı olan yerler, [`tile`](Self::tile) ile aynı adreste saydam PNG. Karoda hiç yasak
    /// yoksa `None`. Saklanmaz, her çağrıda çizilir.
    ///
    /// Yeri değişen engeller (hurda yığını, dalış noktası, oyuncunun kurduğu dolap) yoktur.
    pub fn no_build(&self, zoom: u8, x: i32, z: i32) -> Option<Vec<u8>> {
        let wide = i64::from(METRES) << zoom.min(self.max_zoom());
        if zoom > self.max_zoom() || !self.inside(wide, x) || !self.inside(wide, z) {
            return None;
        }
        let corner = [x, z].map(|v| (i64::from(v) * wide) as f64);
        let metres = wide as f64 / SIDE as f64;
        let picture = self.no_build.paint(&self.terrain, corner, metres, SIDE)?;
        encode(&picture, png::ColorType::Rgba)
    }

    /// [`no_build`](Self::no_build) bütün önemli yerleri biliyor mu. Değilse (oyuna yeni eklenen ya da
    /// elle yapılmış haritadaki bir yer) gösterilen yasak eksiktir: "yaklaşık" denmeli.
    pub fn no_build_complete(&self) -> bool {
        self.no_build.complete
    }

    /// 3B parça: 128×128 metre, adresi zoom 0 karosununkiyle aynı. Alanın dışında `None`.
    ///
    /// Birim metrenin 1/16'sıdır (oyunun bir metresi, biçimin bir bloğudur). Doku yerleri
    /// [`atlas`](crate::atlas) resmine göredir. Saklanmaz, her çağrıda örülür.
    pub fn far(&self, x: i32, z: i32) -> Option<Piece> {
        let wide = i64::from(METRES);
        let inside = self.inside(wide, x) && self.inside(wide, z);
        inside.then(|| solid::far(&self.terrain, &self.props, x, z))
    }

    /// Yakından bakılan 3B parça: 32×32 metre, `x` ve `z` konumun 32'ye bölümü. Aynı arazi, daha
    /// sık köşe ve ayrıntılı ağaç ve kayalar; [`far`](Self::far) parçasının bir karesinin yerine geçer.
    pub fn solid(&self, x: i32, z: i32) -> Option<Piece> {
        let inside = self.inside(32, x) && self.inside(32, z);
        inside.then(|| solid::near(&self.terrain, &self.props, x, z))
    }

    fn inside(&self, wide: i64, v: i32) -> bool {
        let half = i64::from(self.area()[2]);
        i64::from(v) * wide < half && (i64::from(v) + 1) * wide > -half
    }
}

fn encode(pixels: &[u8], colour: png::ColorType) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, SIDE as u32, SIDE as u32);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_color(colour);
    encoder.set_compression(png::Compression::Fast);
    let mut writer = encoder.write_header().ok()?;
    writer.write_image_data(pixels).ok()?;
    writer.finish().ok()?;
    Some(out)
}
