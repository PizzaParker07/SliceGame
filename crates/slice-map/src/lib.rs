//! 3D harita motoru. Arayüzden habersizdir: bir wgpu device'ı alır, bir dokuya çizer.

mod camera;
mod mesh;
pub mod world;

use std::{ops::Range, sync::mpsc};

use bytemuck::{Pod, Zeroable, bytes_of, cast_slice};
pub use camera::Camera;
use glam::{Mat4, Vec3, Vec4};
pub use mesh::Shape;
pub use wgpu;
use wgpu::util::DeviceExt as _;
use world::World;

const COLOR: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const SAMPLES: u32 = 4;
const SHADOW_SIZE: u32 = 2048;
const MAX_PLAYERS: usize = 1024;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct Vertex {
    pub pos: [f32; 3],
    pub normal: [f32; 3],
    pub color: [f32; 3],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct Instance {
    pub pos_yaw: [f32; 4],
    pub scale_glow: [f32; 4],
    /// w: hangi şekil. Gruplamak için kullanılır, gölgelendirici okumaz.
    pub color_shape: [f32; 4],
}

impl Instance {
    pub fn new(shape: Shape, pos: Vec3, yaw: f32, scale: Vec3, color: Vec3) -> Self {
        Self {
            pos_yaw: pos.extend(yaw).into(),
            scale_glow: scale.extend(0.0).into(),
            color_shape: color.extend(shape as u32 as f32).into(),
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Globals {
    view_proj: Mat4,
    inv_view_proj: Mat4,
    light_proj: Mat4,
    eye: Vec4,
    sun_dir: Vec4,
    sun_color: Vec4,
    sky_color: Vec4,
    void_color: Vec4,
    fade: Vec4,
    accent: Vec4,
}

#[derive(Clone, Copy, Debug)]
pub struct View {
    pub camera: Camera,
    /// Oyun içi saat, 0..24. Güneş buna göre döner.
    pub hour: f32,
    pub time: f32,
    pub show_bases: bool,
    pub show_players: bool,
    pub selected: Option<usize>,
    /// Haritanın eridiği arka plan, arayüzle aynı sRGB renk (0..1).
    pub background: [f32; 3],
    /// Arayüzün vurgu rengi, sRGB. Oyuncular ve tek tonlu görünüm bunu kullanır.
    pub accent: [f32; 3],
    /// 0 doğal renkler, 1 tek tonlu taktik harita.
    pub grade: f32,
}

fn linear(srgb: [f32; 3]) -> Vec3 {
    Vec3::from(srgb.map(|v| v.powf(2.2)))
}

/// Günün saatine göre ışık.
struct Sky {
    dir: Vec3,
    power: f32,
    sun: Vec3,
    ambient: Vec3,
}

impl Sky {
    fn at(hour: f32) -> Self {
        // 06.00 doğuş, 20.00 batış; gece aynı yerden ay ışığı gelir.
        let day = (hour - 6.0) / 14.0;
        let up = if (0.0..1.0).contains(&day) {
            (day * std::f32::consts::PI).sin()
        } else {
            0.0
        };
        if up <= 0.0 {
            return Self {
                dir: Vec3::new(-0.45, 0.8, 0.35).normalize(),
                power: 0.34,
                sun: Vec3::new(0.50, 0.62, 0.95),
                ambient: Vec3::new(0.055, 0.075, 0.13),
            };
        }
        let across = (day * std::f32::consts::PI).cos();
        let warm = (up * 2.2).min(1.0);
        Self {
            dir: Vec3::new(across, 0.24 + up * 0.72, 0.38).normalize(),
            power: 0.34 + 0.66 * warm,
            sun: Vec3::new(1.42, 0.78, 0.42).lerp(Vec3::new(1.42, 1.22, 0.98), warm),
            ambient: Vec3::new(0.09, 0.10, 0.17).lerp(Vec3::new(0.20, 0.26, 0.35), warm),
        }
    }
}

/// Şekle göre sıralanmış kopyalar: her şekil tek çizim komutu.
#[derive(Default)]
struct Batch(Vec<(Shape, Range<u32>)>);

impl Batch {
    fn sort(instances: &mut [Instance], first: u32) -> Self {
        instances.sort_by(|a, b| a.color_shape[3].total_cmp(&b.color_shape[3]));
        let mut runs: Vec<(Shape, Range<u32>)> = Vec::new();
        for (i, instance) in instances.iter().enumerate() {
            let shape = Shape::ALL[instance.color_shape[3] as usize];
            let at = first + i as u32;
            match runs.last_mut() {
                Some((last, range)) if *last == shape => range.end = at + 1,
                _ => runs.push((shape, at..at + 1)),
            }
        }
        Self(runs)
    }
}

struct Targets {
    size: (u32, u32),
    color: wgpu::Texture,
    msaa: wgpu::TextureView,
    depth: wgpu::TextureView,
}

/// Haritaların paylaştığı ekran kartı bağlantısı.
#[derive(Clone)]
pub struct Gpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
}

impl Gpu {
    pub fn open() -> Result<Self, String> {
        block_on(async {
            let instance = wgpu::Instance::new(
                wgpu::InstanceDescriptor::new_without_display_handle_from_env(),
            );
            let adapter = instance
                .request_adapter(&wgpu::RequestAdapterOptions {
                    power_preference: wgpu::PowerPreference::HighPerformance,
                    ..Default::default()
                })
                .await
                .map_err(|e| format!("ekran kartı bulunamadı: {e}"))?;
            let (device, queue) = adapter
                .request_device(&wgpu::DeviceDescriptor {
                    label: Some("slice-map"),
                    required_limits: wgpu::Limits::downlevel_defaults()
                        .using_resolution(adapter.limits()),
                    ..Default::default()
                })
                .await
                .map_err(|e| format!("ekran kartı açılamadı: {e}"))?;
            Ok(Self { device, queue })
        })
    }
}

pub struct MapRenderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    mesh_pipeline: wgpu::RenderPipeline,
    shadow_pipeline: wgpu::RenderPipeline,
    water_pipeline: wgpu::RenderPipeline,
    sky_pipeline: wgpu::RenderPipeline,
    globals: wgpu::Buffer,
    globals_group: wgpu::BindGroup,
    shadow_view: wgpu::TextureView,
    shadow_group: wgpu::BindGroup,
    shapes: wgpu::Buffer,
    shape_ranges: Vec<Range<u32>>,
    terrain: wgpu::Buffer,
    terrain_vertices: u32,
    /// 0: arazi için birim kopya, sonra dünya, sonra üsler.
    statics: wgpu::Buffer,
    scenery: Batch,
    bases: Batch,
    players: wgpu::Buffer,
    targets: Option<Targets>,
    readback: Option<(u64, wgpu::Buffer)>,
    pub static_count: usize,
}

fn attribute(offset: u64, location: u32, format: wgpu::VertexFormat) -> wgpu::VertexAttribute {
    wgpu::VertexAttribute {
        format,
        offset,
        shader_location: location,
    }
}

impl MapRenderer {
    pub fn new(gpu: &Gpu, world: &World) -> Self {
        let Gpu { device, queue } = gpu.clone();
        let shader = device.create_shader_module(wgpu::include_wgsl!("shader.wgsl"));

        let globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("globals"),
            size: size_of::<Globals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let globals_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("globals"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let globals_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("globals"),
            layout: &globals_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: globals.as_entire_binding(),
            }],
        });

        let shadow_view = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("shadow"),
                size: wgpu::Extent3d {
                    width: SHADOW_SIZE,
                    height: SHADOW_SIZE,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: DEPTH,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
            .create_view(&Default::default());
        let shadow_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("shadow"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                    count: None,
                },
            ],
        });
        let shadow_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("shadow"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });
        let shadow_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("shadow"),
            layout: &shadow_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&shadow_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&shadow_sampler),
                },
            ],
        });

        let layout = |groups: &[Option<&wgpu::BindGroupLayout>]| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("map"),
                bind_group_layouts: groups,
                immediate_size: 0,
            })
        };
        let lit_layout = layout(&[Some(&globals_layout), Some(&shadow_layout)]);
        let shadow_only_layout = layout(&[Some(&globals_layout)]);

        use wgpu::VertexFormat::{Float32x3, Float32x4};
        let vertex_attributes = [
            attribute(0, 0, Float32x3),
            attribute(12, 1, Float32x3),
            attribute(24, 2, Float32x3),
        ];
        let instance_attributes = [
            attribute(0, 3, Float32x4),
            attribute(16, 4, Float32x4),
            attribute(32, 5, Float32x4),
        ];
        let mesh_buffers = [
            Some(wgpu::VertexBufferLayout {
                array_stride: size_of::<Vertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &vertex_attributes,
            }),
            Some(wgpu::VertexBufferLayout {
                array_stride: size_of::<Instance>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &instance_attributes,
            }),
        ];

        struct Kind<'a> {
            vertex: &'a str,
            fragment: Option<&'a str>,
            mesh: bool,
            depth_write: bool,
            blend: bool,
        }
        let pipeline = |kind: Kind| {
            let shadow = kind.fragment.is_none();
            let target = [Some(wgpu::ColorTargetState {
                format: COLOR,
                blend: kind.blend.then_some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })];
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(kind.vertex),
                layout: Some(if shadow {
                    &shadow_only_layout
                } else {
                    &lit_layout
                }),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(kind.vertex),
                    compilation_options: Default::default(),
                    buffers: if kind.mesh { &mesh_buffers } else { &[] },
                },
                primitive: wgpu::PrimitiveState {
                    cull_mode: kind.mesh.then_some(wgpu::Face::Back),
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH,
                    depth_write_enabled: Some(kind.depth_write),
                    depth_compare: Some(wgpu::CompareFunction::LessEqual),
                    stencil: Default::default(),
                    bias: if shadow {
                        wgpu::DepthBiasState {
                            constant: 2,
                            slope_scale: 2.0,
                            clamp: 0.0,
                        }
                    } else {
                        Default::default()
                    },
                }),
                multisample: wgpu::MultisampleState {
                    count: if shadow { 1 } else { SAMPLES },
                    ..Default::default()
                },
                fragment: kind.fragment.map(|entry| wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &target,
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let kind = Kind {
            vertex: "vs_mesh",
            fragment: Some("fs_mesh"),
            mesh: true,
            depth_write: true,
            blend: false,
        };
        let mesh_pipeline = pipeline(kind);
        let kind = Kind {
            vertex: "vs_shadow",
            fragment: None,
            mesh: true,
            depth_write: true,
            blend: false,
        };
        let shadow_pipeline = pipeline(kind);
        let kind = Kind {
            vertex: "vs_water",
            fragment: Some("fs_water"),
            mesh: false,
            depth_write: false,
            blend: true,
        };
        let water_pipeline = pipeline(kind);
        let kind = Kind {
            vertex: "vs_sky",
            fragment: Some("fs_sky"),
            mesh: false,
            depth_write: false,
            blend: false,
        };
        let sky_pipeline = pipeline(kind);

        let vertex_buffer = |label, data: &[u8]| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents: data,
                usage: wgpu::BufferUsages::VERTEX,
            })
        };
        let (shape_vertices, shape_ranges) = mesh::all();
        let shapes = vertex_buffer("shapes", cast_slice(&shape_vertices));
        let land: Vec<Vertex> = world
            .terrain
            .mesh(300)
            .into_iter()
            .map(|[p, n, c]| Vertex {
                pos: p.into(),
                normal: n.into(),
                color: c.into(),
            })
            .collect();
        let terrain = vertex_buffer("terrain", cast_slice(&land));

        let mut instances = vec![Instance::new(
            Shape::Cube,
            Vec3::ZERO,
            0.0,
            Vec3::ONE,
            Vec3::ONE,
        )];
        instances.extend_from_slice(&world.statics);
        let split = 1 + world.bases_from;
        let scenery = Batch::sort(&mut instances[1..split], 1);
        let bases = Batch::sort(&mut instances[split..], split as u32);
        let statics = vertex_buffer("statics", cast_slice(&instances));

        let players = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("players"),
            size: (MAX_PLAYERS * 2 * size_of::<Instance>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        Self {
            mesh_pipeline,
            shadow_pipeline,
            water_pipeline,
            sky_pipeline,
            globals,
            globals_group,
            shadow_view,
            shadow_group,
            shapes,
            shape_ranges,
            terrain,
            terrain_vertices: land.len() as u32,
            statics,
            scenery,
            bases,
            players,
            targets: None,
            readback: None,
            static_count: world.statics.len(),
            device,
            queue,
        }
    }

    fn resize(&mut self, size: (u32, u32)) {
        if self.targets.as_ref().is_some_and(|t| t.size == size) {
            return;
        }
        let texture = |label, format, sample_count, usage| {
            self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: size.0,
                    height: size.1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        };
        use wgpu::TextureUsages as Usage;
        self.targets = Some(Targets {
            size,
            color: texture("map", COLOR, 1, Usage::RENDER_ATTACHMENT | Usage::COPY_SRC),
            msaa: texture("map msaa", COLOR, SAMPLES, Usage::RENDER_ATTACHMENT)
                .create_view(&Default::default()),
            depth: texture("map depth", DEPTH, SAMPLES, Usage::RENDER_ATTACHMENT)
                .create_view(&Default::default()),
        });
    }

    fn draw_batch(&self, pass: &mut wgpu::RenderPass<'_>, buffer: &wgpu::Buffer, batch: &Batch) {
        pass.set_vertex_buffer(0, self.shapes.slice(..));
        pass.set_vertex_buffer(1, buffer.slice(..));
        for (shape, range) in &batch.0 {
            pass.draw(self.shape_ranges[*shape as usize].clone(), range.clone());
        }
    }

    fn draw_world(&self, pass: &mut wgpu::RenderPass<'_>, view: &View, players: &Batch) {
        pass.set_vertex_buffer(0, self.terrain.slice(..));
        pass.set_vertex_buffer(1, self.statics.slice(..));
        pass.draw(0..self.terrain_vertices, 0..1);
        self.draw_batch(pass, &self.statics, &self.scenery);
        if view.show_bases {
            self.draw_batch(pass, &self.statics, &self.bases);
        }
        if view.show_players {
            self.draw_batch(pass, &self.players, players);
        }
    }

    fn globals_for(&self, view: &View, aspect: f32) -> Globals {
        let sky = Sky::at(view.hour);
        // Gölge haritası yalnızca görünen alanı kaplar; yakınlaşınca gölge keskinleşir.
        let reach = (view.camera.distance * 0.72).clamp(26.0, 235.0);
        let center = if reach > 200.0 {
            Vec3::ZERO
        } else {
            view.camera.target
        };
        let light = Mat4::orthographic_rh(-reach, reach, -reach, reach, 1.0, 900.0)
            * Mat4::look_at_rh(center + sky.dir * 450.0, center, Vec3::Y);
        // `to_screen` eğrisini geri alır ki kenarlar arayüz rengiyle birebir eşleşsin.
        let undo = |srgb: f32| {
            let y = srgb.powf(2.2);
            let (a, b, c) = (2.43 * y - 2.51, 0.59 * y - 0.03, 0.14 * y);
            ((-b - (b * b - 4.0 * a * c).sqrt()) / (2.0 * a)).max(0.0)
        };
        let view_proj = view.camera.view_proj(aspect);
        Globals {
            view_proj,
            inv_view_proj: view_proj.inverse(),
            light_proj: light,
            eye: view.camera.eye().extend(view.time),
            sun_dir: sky.dir.extend(sky.power),
            sun_color: sky.sun.extend(0.0),
            sky_color: sky.ambient.extend(0.0),
            void_color: Vec3::from(view.background.map(undo)).extend(1.0),
            fade: Vec4::new(world::HALF * 0.92, world::HALF * 1.30, 0.0, 0.0),
            accent: linear(view.accent).extend(view.grade.clamp(0.0, 1.0)),
        }
    }

    /// Haritayı iç dokuya çizer ve dokuyu döndürür (Bgra8Unorm, opak).
    pub fn render(&mut self, world: &World, view: &View, size: (u32, u32)) -> &wgpu::Texture {
        let size = (size.0.max(1), size.1.max(1));
        self.resize(size);
        let globals = self.globals_for(view, size.0 as f32 / size.1 as f32);
        self.queue
            .write_buffer(&self.globals, 0, bytes_of(&globals));

        let mut players =
            world.player_instances(view.selected, view.camera.distance, linear(view.accent));
        players.truncate(MAX_PLAYERS * 2);
        let player_batch = Batch::sort(&mut players, 0);
        self.queue
            .write_buffer(&self.players, 0, cast_slice(&players));

        let targets = self.targets.as_ref().expect("resize hedefleri kurar");
        let resolved = targets.color.create_view(&Default::default());
        let mut encoder = self.device.create_command_encoder(&Default::default());
        let depth = |view| wgpu::RenderPassDepthStencilAttachment {
            view,
            depth_ops: Some(wgpu::Operations {
                load: wgpu::LoadOp::Clear(1.0),
                store: wgpu::StoreOp::Store,
            }),
            stencil_ops: None,
        };
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("shadow"),
                depth_stencil_attachment: Some(depth(&self.shadow_view)),
                ..Default::default()
            });
            pass.set_pipeline(&self.shadow_pipeline);
            pass.set_bind_group(0, &self.globals_group, &[]);
            self.draw_world(&mut pass, view, &player_batch);
        }
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("map"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &targets.msaa,
                    depth_slice: None,
                    resolve_target: Some(&resolved),
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Discard,
                    },
                })],
                depth_stencil_attachment: Some(depth(&targets.depth)),
                ..Default::default()
            });
            pass.set_bind_group(0, &self.globals_group, &[]);
            pass.set_bind_group(1, &self.shadow_group, &[]);
            pass.set_pipeline(&self.sky_pipeline);
            pass.draw(0..3, 0..1);
            pass.set_pipeline(&self.mesh_pipeline);
            self.draw_world(&mut pass, view, &player_batch);
            pass.set_pipeline(&self.water_pipeline);
            pass.draw(0..6, 0..1);
        }
        self.queue.submit([encoder.finish()]);
        &self.targets.as_ref().expect("hedefler yerinde").color
    }

    /// Çizip pikselleri işlemciye kopyalar. GPUI'ye doğrudan doku verene kadarki geçici yol.
    pub fn render_to_bytes(
        &mut self,
        world: &World,
        view: &View,
        size: (u32, u32),
    ) -> Result<Vec<u8>, String> {
        let size = (size.0.max(1), size.1.max(1));
        self.render(world, view, size);
        let row = size.0 * 4;
        let padded = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let length = padded as u64 * size.1 as u64;
        if self
            .readback
            .as_ref()
            .is_none_or(|(have, _)| *have != length)
        {
            let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("readback"),
                size: length,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            self.readback = Some((length, buffer));
        }
        let buffer = &self.readback.as_ref().expect("az önce kuruldu").1;
        let texture = &self.targets.as_ref().expect("render kurdu").color;
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: None,
                },
            },
            texture.size(),
        );
        self.queue.submit([encoder.finish()]);
        let (done, wait) = mpsc::channel();
        buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                let _ = done.send(result);
            });
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| format!("ekran kartı yanıt vermedi: {e}"))?;
        wait.recv()
            .map_err(|e| e.to_string())?
            .map_err(|e| format!("görüntü okunamadı: {e}"))?;
        let mut pixels = Vec::with_capacity((row * size.1) as usize);
        {
            let mapped = buffer
                .slice(..)
                .get_mapped_range()
                .map_err(|e| e.to_string())?;
            for line in mapped.chunks_exact(padded as usize) {
                pixels.extend_from_slice(&line[..row as usize]);
            }
        }
        buffer.unmap();
        Ok(pixels)
    }
}

/// wgpu'nun kurulum çağrıları için küçük bir bekleyici; bütün bir async çalıştırıcı gerekmesin.
fn block_on<F: Future>(future: F) -> F::Output {
    struct Unpark(std::thread::Thread);
    impl std::task::Wake for Unpark {
        fn wake(self: std::sync::Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = std::sync::Arc::new(Unpark(std::thread::current())).into();
    let mut context = std::task::Context::from_waker(&waker);
    let mut future = std::pin::pin!(future);
    loop {
        match future.as_mut().poll(&mut context) {
            std::task::Poll::Ready(value) => return value,
            std::task::Poll::Pending => std::thread::park(),
        }
    }
}
