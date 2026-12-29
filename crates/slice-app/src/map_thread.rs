//! Harita kendi iş parçacığında çizilir; yavaşlasa bile arayüz akıcı kalır.

use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use futures::channel::mpsc;
use gpui::RenderImage;
use slice_map::{Camera, MapRenderer, View, world::World};

use crate::theme;

/// Arayüzün en son isteği.
#[derive(Clone)]
pub struct Request {
    pub camera: Camera,
    pub size: (u32, u32),
    pub night: bool,
    pub show_bases: bool,
    pub show_players: bool,
    pub selected: Option<usize>,
    pub visible: bool,
}

/// Bir kare ve o karedeki dünya. Etiketler buradan yerleşir, görüntüyle hep aynı ana aittir.
pub struct Frame {
    pub image: Arc<RenderImage>,
    pub camera: Camera,
    pub aspect: f32,
    pub players: Vec<glam::Vec3>,
    pub fps: f32,
}

pub enum Update {
    Ready {
        monuments: Vec<(&'static str, glam::Vec3)>,
        parts: usize,
    },
    Frame(Frame),
    Failed(String),
}

pub fn spawn(
    names: Vec<&'static str>,
    extra_parts: usize,
    request: Arc<Mutex<Request>>,
) -> mpsc::Receiver<Update> {
    let (mut send, receive) = mpsc::channel(1);
    std::thread::Builder::new()
        .name("harita".into())
        .spawn(move || {
            let mut world = World::demo(&names, extra_parts);
            let mut map = match MapRenderer::standalone(&world) {
                Ok(map) => map,
                Err(error) => {
                    let _ = send.try_send(Update::Failed(error));
                    return;
                }
            };
            let monuments = world.monuments.iter().map(|m| (m.name, m.pos)).collect();
            let _ = send.try_send(Update::Ready {
                monuments,
                parts: map.static_count,
            });
            let (start, mut last) = (Instant::now(), Instant::now());
            let (mut fps, mut daylight) = (0.0, 1.0f32);
            loop {
                let ask = request.lock().expect("istek kilidi").clone();
                let dt = last.elapsed().as_secs_f32();
                last = Instant::now();
                world.step(dt.min(0.25));
                if ask.visible && ask.size.0 > 1 && ask.size.1 > 1 {
                    let goal = if ask.night { 0.0 } else { 1.0 };
                    daylight += (goal - daylight) * (dt * 4.0).min(1.0);
                    let view = View {
                        camera: ask.camera,
                        daylight,
                        time: start.elapsed().as_secs_f32(),
                        show_bases: ask.show_bases,
                        show_players: ask.show_players,
                        selected: ask.selected,
                        background: theme::GROUND,
                    };
                    let bytes = match map.render_to_bytes(&world, &view, ask.size) {
                        Ok(bytes) => bytes,
                        Err(error) => {
                            let _ = send.try_send(Update::Failed(error));
                            return;
                        }
                    };
                    fps += (1.0 / dt.max(0.001) - fps) * 0.1;
                    let buffer = image::RgbaImage::from_raw(ask.size.0, ask.size.1, bytes)
                        .expect("piksel sayısı boyutla aynı");
                    let frame = Frame {
                        image: Arc::new(RenderImage::new([image::Frame::new(buffer)])),
                        camera: ask.camera,
                        aspect: ask.size.0 as f32 / ask.size.1 as f32,
                        players: world.players.iter().map(|p| p.pos).collect(),
                        fps,
                    };
                    // Arayüz yetişemezse kareyi atla, kapandıysa bitir.
                    if send
                        .try_send(Update::Frame(frame))
                        .is_err_and(|e| e.is_disconnected())
                    {
                        return;
                    }
                }
                let spare = Duration::from_micros(16_600).saturating_sub(last.elapsed());
                std::thread::sleep(spare.max(Duration::from_millis(1)));
            }
        })
        .expect("harita iş parçacığı");
    receive
}
