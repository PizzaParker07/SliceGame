//! Haritayı pencere açmadan PNG'ye çizer: `cargo run -p slice-map --example snapshot -- cikti.png`
use slice_map::{
    Camera, Gpu, MapRenderer, View,
    world::{Terrain, World},
};

fn main() {
    let path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "harita.png".into());
    let number = |name: &str, or: f32| {
        std::env::var(name)
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(or)
    };
    let land = Terrain {
        seed: number("SEED", 0.0) as u32,
        climate: number("CLIMATE", 0.0),
    };
    let world = World::demo(
        land,
        &["Baran", "Ece", "Kaya", "Mira", "Tuna", "Deniz"],
        number("EXTRA", 0.0) as usize,
    );
    let mut map = MapRenderer::new(&Gpu::open().expect("ekran kartı"), &world);
    let mut camera = Camera {
        distance: number("DIST", 330.0),
        ..Default::default()
    };
    camera.pitch = number("PITCH", camera.pitch);
    if let Ok(focus) = std::env::var("BASE") {
        camera.target = world.bases[focus.parse::<usize>().expect("üs numarası")].pos;
    }
    if let Ok(focus) = std::env::var("MONUMENT") {
        camera.target = world.monuments[focus.parse::<usize>().expect("anıt numarası")].pos;
    }
    let view = View {
        camera,
        hour: number("HOUR", 15.5),
        time: 3.0,
        show_bases: true,
        show_players: true,
        selected: None,
        background: [0.016, 0.031, 0.035],
        accent: [number("R", 0.54), number("G", 0.83), number("B", 0.93)],
        grade: number("GRADE", 1.0),
    };
    let size = (1200, 760);
    let start = std::time::Instant::now();
    let mut pixels = map.render_to_bytes(&world, &view, size).expect("çizim");
    println!("{} parça, {:?}", map.static_count, start.elapsed());
    for p in pixels.as_chunks_mut::<4>().0 {
        p.swap(0, 2);
    }
    image::save_buffer(path, &pixels, size.0, size.1, image::ColorType::Rgba8).expect("kayıt");
}
