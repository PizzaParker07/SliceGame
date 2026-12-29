//! Harita kendi iş parçacığında çizilir; yavaşlasa bile arayüz akıcı kalır.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use futures::{SinkExt as _, channel::mpsc, executor::block_on};
use glam::Vec3;
use gpui::RenderImage;
use slice_map::{
    Camera, Gpu, MapRenderer, View,
    world::{Terrain, World},
};

/// Arayüzün en son isteği.
#[derive(Clone)]
pub struct Request {
    /// Hangi sunucunun dünyası.
    pub world: usize,
    pub camera: Camera,
    pub size: (u32, u32),
    pub hour: f32,
    pub grade: f32,
    pub background: [f32; 3],
    pub accent: [f32; 3],
    pub show_bases: bool,
    pub show_players: bool,
    pub selected: Option<usize>,
    pub tracked: Vec<usize>,
    pub visible: bool,
}

/// Bir kare ve o karedeki dünya. Etiketler buradan yerleşir, görüntüyle hep aynı ana aittir.
pub struct Frame {
    pub world: usize,
    pub image: Arc<RenderImage>,
    pub camera: Camera,
    pub aspect: f32,
    pub players: Vec<Vec3>,
    /// Takip edilenlerin izleri.
    pub trails: Vec<Vec<Vec3>>,
    pub fps: f32,
}

/// Bir sunucunun dünyasından arayüze gerekenler.
pub struct Place {
    pub terrain: Terrain,
    pub accent: [f32; 3],
    pub background: [f32; 3],
}

pub enum Update {
    World {
        world: usize,
        monuments: Vec<(&'static str, Vec3)>,
        bases: Vec<Vec3>,
        parts: usize,
    },
    Cover(usize, Arc<RenderImage>),
    Frame(Frame),
    Failed(String),
}

fn picture(size: (u32, u32), bytes: Vec<u8>) -> Arc<RenderImage> {
    let buffer =
        image::RgbaImage::from_raw(size.0, size.1, bytes).expect("piksel sayısı boyutla aynı");
    Arc::new(RenderImage::new([image::Frame::new(buffer)]))
}

struct Maps {
    gpu: Gpu,
    names: Vec<&'static str>,
    extra_parts: usize,
    places: Vec<Place>,
    built: HashMap<usize, (World, MapRenderer)>,
}

impl Maps {
    /// Dünyayı ilk istendiğinde kurar ve arayüze bildirir.
    fn get(&mut self, world: usize, send: &mut mpsc::Sender<Update>) -> &mut (World, MapRenderer) {
        self.built.entry(world).or_insert_with(|| {
            let built = World::demo(self.places[world].terrain, &self.names, self.extra_parts);
            let map = MapRenderer::new(&self.gpu, &built);
            let monuments = built.monuments.iter().map(|m| (m.name, m.pos)).collect();
            let bases = built.bases.iter().map(|b| b.pos).collect();
            let parts = map.static_count;
            let _ = block_on(send.send(Update::World {
                world,
                monuments,
                bases,
                parts,
            }));
            (built, map)
        })
    }

    fn cover(
        &mut self,
        world: usize,
        send: &mut mpsc::Sender<Update>,
    ) -> Result<Arc<RenderImage>, String> {
        let (accent, background) = (self.places[world].accent, self.places[world].background);
        let (built, map) = self.get(world, send);
        let view = View {
            camera: Camera {
                target: Vec3::new(0.0, 0.0, 6.0),
                yaw: 0.5,
                pitch: 0.95,
                distance: 560.0,
            },
            hour: 16.0,
            time: 0.0,
            show_bases: true,
            show_players: false,
            selected: None,
            background,
            accent,
            grade: 1.0,
        };
        let size = (288, 288);
        Ok(picture(size, map.render_to_bytes(built, &view, size)?))
    }
}

pub fn spawn(
    names: Vec<&'static str>,
    extra_parts: usize,
    places: Vec<Place>,
    request: Arc<Mutex<Request>>,
) -> mpsc::Receiver<Update> {
    let (send, receive) = mpsc::channel(1);
    std::thread::Builder::new()
        .name("harita".into())
        .spawn(move || {
            let mut failed = send.clone();
            if let Err(error) = run(names, extra_parts, places, request, send) {
                let _ = block_on(failed.send(Update::Failed(error)));
            }
        })
        .expect("harita iş parçacığı");
    receive
}

fn run(
    names: Vec<&'static str>,
    extra_parts: usize,
    places: Vec<Place>,
    request: Arc<Mutex<Request>>,
    mut send: mpsc::Sender<Update>,
) -> Result<(), String> {
    let mut covers = 0..places.len();
    let mut maps = Maps {
        gpu: Gpu::open()?,
        names,
        extra_parts,
        places,
        built: HashMap::new(),
    };
    let (start, mut last, mut fps) = (Instant::now(), Instant::now(), 0.0);
    loop {
        let ask = request.lock().expect("istek kilidi").clone();
        let dt = last.elapsed().as_secs_f32();
        last = Instant::now();
        if ask.visible && ask.size.0 > 1 && ask.size.1 > 1 {
            let (world, map) = maps.get(ask.world, &mut send);
            if ask.show_players {
                world.step(dt.min(0.25));
            }
            let view = View {
                camera: ask.camera,
                hour: ask.hour,
                time: start.elapsed().as_secs_f32(),
                show_bases: ask.show_bases,
                show_players: ask.show_players,
                selected: ask.selected,
                background: ask.background,
                accent: ask.accent,
                grade: ask.grade,
            };
            let bytes = map.render_to_bytes(world, &view, ask.size)?;
            fps += (1.0 / dt.max(0.001) - fps) * 0.1;
            let frame = Frame {
                world: ask.world,
                image: picture(ask.size, bytes),
                camera: ask.camera,
                aspect: ask.size.0 as f32 / ask.size.1 as f32,
                players: world.players.iter().map(|p| p.pos).collect(),
                trails: ask
                    .tracked
                    .iter()
                    .map(|i| world.players[*i].trail.iter().copied().collect())
                    .collect(),
                fps,
            };
            // Arayüz yetişemezse kareyi atla, kapandıysa bitir.
            if send
                .try_send(Update::Frame(frame))
                .is_err_and(|e| e.is_disconnected())
            {
                return Ok(());
            }
        }
        // Küçük görseller ilk kareden sonra, birer birer.
        if let Some(world) = covers.next() {
            let image = maps.cover(world, &mut send)?;
            if block_on(send.send(Update::Cover(world, image))).is_err() {
                return Ok(());
            }
        }
        let spare = Duration::from_micros(16_600).saturating_sub(last.elapsed());
        std::thread::sleep(spare.max(Duration::from_millis(1)));
    }
}
