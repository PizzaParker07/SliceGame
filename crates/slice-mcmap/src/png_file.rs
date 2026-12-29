//! PNG yazma ve okuma.

/// Sekiz bitlik RGBA; bütünüyle opaksa RGB yazılır.
pub fn encode(rgba: &[u8], width: usize) -> Option<Vec<u8>> {
    let height = rgba.len() / 4 / width;
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width as u32, height as u32);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    let (pixels, _) = rgba.as_chunks::<4>();
    let opaque: Option<Vec<u8>> = pixels.iter().all(|p| p[3] == 255).then(|| {
        let rgb = pixels.iter().flat_map(|p| [p[0], p[1], p[2]]);
        rgb.collect()
    });
    encoder.set_color(match opaque {
        Some(_) => png::ColorType::Rgb,
        None => png::ColorType::Rgba,
    });
    let mut writer = encoder.write_header().ok()?;
    writer
        .write_image_data(opaque.as_deref().unwrap_or(rgba))
        .ok()?;
    writer.finish().ok()?;
    Some(out)
}
