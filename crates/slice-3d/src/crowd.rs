//! Oyuncuların ekran kartı tarafı: gövdeler, görünümlerin ortak dizisi, kişi başına bir satır.
//! İlk oyuncu gelene kadar hiçbiri kurulmaz.

use std::{collections::HashMap, ops::Range, sync::Arc};

use bytemuck::{Pod, Zeroable, cast_slice};
use glam::{DVec3, Vec3, Vec4};
use image::RgbaImage;

use crate::{
    atlas,
    detail::Detail,
    human,
    people::{self, Corner, Crowd, OUTFITS, TALL},
};

/// Kendi görünümü tutulan en çok kişi; fazlası sade kıyafetle görünür.
const SKINS: u32 = 120;
/// Görünümün küçültülmüş kopyaları. Daha küçüğünde yüzün parçaları birbirine karışır.
const LEVELS: usize = 3;
/// Kişilerin kendi gölge haritasının kenarı.
pub const SHADOW: u32 = 1024;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Row {
    place: [f32; 4],
    pose: [f32; 4],
    look: [f32; 4],
    /// Yalnız insan gövdesinde: renkler ve neler var ([`human::Wear`]).
    wear: [[u32; 4]; 2],
}

/// Görünümün dizideki yeri. Resmi elde tutar ki adresi başka resme geçmesin.
struct Seat {
    layer: u32,
    skin: Arc<RgbaImage>,
    used: bool,
}

/// Gövde çeşitleri: kalın kollu, ince kollu, insan, uzaktaki insan. İlk ikisi küplüdür.
const KINDS: usize = 4;
const BLOCKY: usize = 2;
/// Bundan uzaktaki insan seyrek örülmüş gövdeyle çizilir, metre.
const FAR: f64 = 45.0;

/// Bir karede çizilecek satır aralıkları: her çeşitte seçililer sonda.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rows([(Range<u32>, Range<u32>); KINDS]);

impl Rows {
    pub fn is_empty(&self) -> bool {
        self.0.iter().all(|(all, _)| all.is_empty())
    }
}

/// Küplü ve insan gövdenin çizgileri.
pub struct Lines([Line; 2]);

struct Line {
    person: wgpu::RenderPipeline,
    ghost: wgpu::RenderPipeline,
    halo: wgpu::RenderPipeline,
    shadow: wgpu::RenderPipeline,
}

struct Body {
    corners: wgpu::Buffer,
    order: wgpu::Buffer,
    /// Sıra sayısı ve dış katmansız hâli.
    count: u32,
    inner: u32,
}

pub struct Stage {
    /// Uzunca örülen insan gövdeleri ilk Rust oyuncusuyla gelir.
    bodies: [Option<Body>; KINDS],
    rows: wgpu::Buffer,
    skins: wgpu::Texture,
    group: wgpu::BindGroup,
    seats: HashMap<usize, Seat>,
    free: Vec<u32>,
    layout: wgpu::BindGroupLayout,
}

/// Kişilerin kaynakları; ortak bağlar `render.rs`'tekilerdir. Önce küplü, sonra insan gövde.
pub fn sources(head: &str) -> [[(&'static str, String); 2]; 2] {
    let common = include_str!("shaders/common.wgsl");
    let read = include_str!("shaders/shadow_read.wgsl");
    let people = include_str!("shaders/people.wgsl");
    let shadow = include_str!("shaders/people_shadow.wgsl");
    let of = |names: [&'static str; 2], pose: &str, paint: &str| {
        [
            (names[0], [head, common, read, pose, people, paint].concat()),
            (names[1], [pose, shadow].concat()),
        ]
    };
    [
        of(
            ["people", "people_shadow"],
            include_str!("shaders/people_pose.wgsl"),
            include_str!("shaders/people_paint.wgsl"),
        ),
        of(
            ["human", "human_shadow"],
            include_str!("shaders/human_pose.wgsl"),
            include_str!("shaders/human_paint.wgsl"),
        ),
    ]
}

impl Body {
    fn new(device: &wgpu::Device, corners: &[Corner], order: &[u32], inner: u32) -> Self {
        use wgpu::util::DeviceExt as _;
        let filled = |label, bytes: &[u8], usage| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents: bytes,
                usage,
            })
        };
        Self {
            corners: filled("gövde", cast_slice(corners), wgpu::BufferUsages::VERTEX),
            order: filled("gövde sırası", cast_slice(order), wgpu::BufferUsages::INDEX),
            count: order.len() as u32,
            inner,
        }
    }

    fn blocky(device: &wgpu::Device, slim: bool) -> Self {
        let corners = people::body(slim);
        let order: Vec<u32> = (0..corners.len() as u32 / 4)
            .flat_map(|q| [0, 1, 2, 0, 2, 3].map(|i| q * 4 + i))
            .collect();
        // İkinci yarı dış katmandır.
        Self::new(device, &corners, &order, order.len() as u32 / 2)
    }

    fn human(device: &wgpu::Device, coarse: f32) -> Self {
        let (corners, order) = human::body(coarse);
        Self::new(device, &corners, &order, order.len() as u32)
    }
}

impl Stage {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let skins = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("görünümler"),
            size: wgpu::Extent3d {
                width: 64,
                height: 64,
                depth_or_array_layers: OUTFITS as u32 + SKINS,
            },
            mip_level_count: LEVELS as u32,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("görünümler"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let view = skins.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        // Pikseller yakında keskin kalır.
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("görünümler"),
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("görünümler"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        });
        let stage = Self {
            bodies: [
                Some(Body::blocky(device, false)),
                Some(Body::blocky(device, true)),
                None,
                None,
            ],
            rows: rows_buffer(device, 64),
            free: (OUTFITS as u32..OUTFITS as u32 + SKINS).rev().collect(),
            seats: HashMap::new(),
            skins,
            group,
            layout,
        };
        for which in 0..OUTFITS {
            stage.paint(queue, which as u32, &people::plain(which));
        }
        stage
    }

    fn paint(&self, queue: &wgpu::Queue, layer: u32, skin: &RgbaImage) {
        for (i, level) in atlas::levels(skin).iter().take(LEVELS).enumerate() {
            let (width, height) = level.size;
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.skins,
                    mip_level: i as u32,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: 0,
                        z: layer,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                &level.pixels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(width * 4),
                    rows_per_image: None,
                },
                wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
            );
        }
    }

    /// Kişinin görünümünün katmanı; ilk görüşte yükler.
    fn layer(&mut self, queue: &wgpu::Queue, id: u64, skin: Option<&Arc<RgbaImage>>) -> u32 {
        let plain = (id % OUTFITS as u64) as u32;
        let Some(skin) = skin.filter(|s| s.dimensions() == (64, 64)) else {
            return plain;
        };
        let key = Arc::as_ptr(skin) as usize;
        if let Some(seat) = self.seats.get_mut(&key) {
            seat.used = true;
            return seat.layer;
        }
        let Some(layer) = self.free.pop() else {
            return plain;
        };
        self.paint(queue, layer, skin);
        let skin = skin.clone();
        let used = true;
        self.seats.insert(key, Seat { layer, skin, used });
        layer
    }

    /// Satırları yazar. `sees`: kutu görüş alanında mı; gölgesi düşebilecek yakındakiler hep yazılır.
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        (crowd, time): (&Crowd, f32),
        anchor: DVec3,
        eye: DVec3,
        sees: impl Fn(DVec3, DVec3) -> bool,
    ) -> Rows {
        for seat in self.seats.values_mut() {
            seat.used = false;
        }
        let mut lists: [[Vec<Row>; 2]; KINDS] = Default::default();
        for walker in crowd.iter() {
            let person = &walker.person;
            let away = walker.at.distance_squared(eye);
            let (kind, layer) = match &person.wear {
                Some(_) => (BLOCKY + usize::from(away > FAR * FAR), 0),
                None => (
                    usize::from(person.slim),
                    self.layer(queue, person.id, person.skin.as_ref()),
                ),
            };
            let low = walker.at - DVec3::new(1.0, 0.2, 1.0);
            let high = walker.at + DVec3::new(1.0, TALL + 0.3, 1.0);
            if !sees(low, high) && away > 80.0 * 80.0 {
                continue;
            }
            let at: Vec3 = (walker.at - anchor).as_vec3();
            let [sky, lamp] = walker.light.map(|v| v as f32);
            // Herkes aynı anda nefes almasın.
            let own = (person.id % 97) as f32 * 1.7;
            let picked = f32::from(u8::from(person.picked));
            lists[kind][usize::from(person.picked)].push(Row {
                place: at.extend(walker.yaw as f32).into(),
                pose: [
                    walker.phase as f32,
                    walker.swing as f32,
                    walker.shown as f32,
                    time + own,
                ],
                look: Vec4::new(layer as f32, sky, lamp, picked).into(),
                wear: person.wear.map_or([[0; 4]; 2], |w| w.row()),
            });
        }
        for (kind, coarse) in [(BLOCKY, 1.0), (BLOCKY + 1, 2.4)] {
            if lists[kind].iter().any(|l| !l.is_empty()) && self.bodies[kind].is_none() {
                self.bodies[kind] = Some(Body::human(device, coarse));
            }
        }
        let free = &mut self.free;
        self.seats.retain(|_, seat| {
            if !seat.used {
                debug_assert_eq!(seat.skin.dimensions(), (64, 64));
                free.push(seat.layer);
            }
            seat.used
        });
        let mut all: Vec<Row> = Vec::new();
        let ranges = lists.map(|[others, picked]| {
            let start = all.len() as u32;
            all.extend(others);
            let middle = all.len() as u32;
            all.extend(picked);
            let end = all.len() as u32;
            (start..end, middle..end)
        });
        let bytes: &[u8] = cast_slice(&all);
        if bytes.len() as u64 > self.rows.size() {
            self.rows = rows_buffer(device, all.len().next_power_of_two());
        }
        queue.write_buffer(&self.rows, 0, bytes);
        Rows(ranges)
    }

    fn bodies(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        rows: &Rows,
        (lines, line): (&Lines, fn(&Line) -> &wgpu::RenderPipeline),
        inner_only: bool,
        picked_only: bool,
    ) {
        pass.set_vertex_buffer(1, self.rows.slice(..));
        for (kind, (body, (all, picked))) in self.bodies.iter().zip(&rows.0).enumerate() {
            let who = if picked_only { picked } else { all };
            let Some(body) = body.as_ref().filter(|_| !who.is_empty()) else {
                continue;
            };
            pass.set_pipeline(line(&lines.0[usize::from(kind >= BLOCKY)]));
            pass.set_index_buffer(body.order.slice(..), wgpu::IndexFormat::Uint32);
            pass.set_vertex_buffer(0, body.corners.slice(..));
            let count = if inner_only { body.inner } else { body.count };
            pass.draw_indexed(0..count, 0, who.clone());
        }
    }

    /// Dünya çizildikten sonra: önce arkada kalanların silueti, sonra kişiler. Siluet önce
    /// gelir ki kimse kendi kolunun arkasında kalmış sayılmasın.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>, lines: &Lines, rows: &Rows) {
        pass.set_bind_group(1, &self.group, &[]);
        self.bodies(pass, rows, (lines, |l| &l.ghost), true, false);
        // Çizgi kişiden önce: gövdenin üstüne düşen kısmını kişi örter, yalnızca dış hat kalır.
        self.bodies(pass, rows, (lines, |l| &l.halo), true, true);
        self.bodies(pass, rows, (lines, |l| &l.person), false, false);
    }

    pub fn draw_shadow(&self, pass: &mut wgpu::RenderPass<'_>, lines: &Lines, rows: &Rows) {
        self.bodies(pass, rows, (lines, |l| &l.shadow), true, false);
    }

    /// `shared`: karenin ve gölgelerin bağ düzenleri; `matrix`: ışığın dizeyi.
    pub fn lines(
        &self,
        device: &wgpu::Device,
        head: &str,
        detail: &Detail,
        [globals, shadow, matrix]: [&wgpu::BindGroupLayout; 3],
        [light, depth]: [wgpu::TextureFormat; 2],
    ) -> Lines {
        let layouts = ([globals, shadow, matrix], [light, depth]);
        Lines(sources(head).map(|sources| self.line(device, sources, detail, layouts)))
    }

    fn line(
        &self,
        device: &wgpu::Device,
        sources: [(&'static str, String); 2],
        detail: &Detail,
        ([globals, shadow, matrix], [light, depth]): (
            [&wgpu::BindGroupLayout; 3],
            [wgpu::TextureFormat; 2],
        ),
    ) -> Line {
        let [people, caster] = sources.map(|(label, source)| {
            device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(source.into()),
            })
        });
        let layout = |groups: &[Option<&wgpu::BindGroupLayout>]| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("kişiler"),
                bind_group_layouts: groups,
                immediate_size: 0,
            })
        };
        let main = layout(&[Some(globals), Some(&self.layout), Some(shadow)]);
        let cast = layout(&[None, None, Some(matrix)]);
        let attribute = |location: u32, offset: u64| wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x4,
            offset,
            shader_location: location,
        };
        let corner = [attribute(0, 0), attribute(1, 16)];
        let number = |location, offset| wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Uint32x4,
            ..attribute(location, offset)
        };
        let row = [
            attribute(2, 0),
            attribute(3, 16),
            attribute(4, 32),
            number(5, 48),
            number(6, 64),
        ];
        let buffers = [
            Some(wgpu::VertexBufferLayout {
                array_stride: size_of::<Corner>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &corner,
            }),
            Some(wgpu::VertexBufferLayout {
                array_stride: size_of::<Row>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &row,
            }),
        ];
        let target = [Some(wgpu::ColorTargetState {
            format: light,
            blend: None,
            write_mask: wgpu::ColorWrites::ALL,
        })];
        struct Kind<'a> {
            vertex: &'a str,
            fragment: Option<&'a str>,
            cull: wgpu::Face,
            compare: wgpu::CompareFunction,
            write: bool,
            coverage: bool,
        }
        let build = |kind: Kind| {
            let shadow = kind.fragment.is_none();
            let module = if shadow { &caster } else { &people };
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(kind.fragment.unwrap_or(kind.vertex)),
                layout: Some(if shadow { &cast } else { &main }),
                vertex: wgpu::VertexState {
                    module,
                    entry_point: Some(kind.vertex),
                    compilation_options: Default::default(),
                    buffers: &buffers,
                },
                primitive: wgpu::PrimitiveState {
                    cull_mode: Some(kind.cull),
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: depth,
                    depth_write_enabled: Some(kind.write),
                    depth_compare: Some(kind.compare),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState {
                    count: if shadow { 1 } else { detail.samples },
                    alpha_to_coverage_enabled: kind.coverage && detail.samples > 1,
                    ..Default::default()
                },
                fragment: kind.fragment.map(|entry| wgpu::FragmentState {
                    module,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &target,
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        use wgpu::{CompareFunction as Compare, Face};
        let kind = |vertex, fragment, cull, compare, write| Kind {
            vertex,
            fragment,
            cull,
            compare,
            write,
            coverage: fragment == Some("fs_ghost"),
        };
        // Derinlik terstir: `Greater` öndeki, `Less` bir şeyin arkasında kalan.
        Line {
            person: build(kind(
                "vs_person",
                Some("fs_person"),
                Face::Back,
                Compare::Greater,
                true,
            )),
            ghost: build(kind(
                "vs_person",
                Some("fs_ghost"),
                Face::Back,
                Compare::Less,
                false,
            )),
            halo: build(kind(
                "vs_halo",
                Some("fs_halo"),
                Face::Front,
                Compare::Greater,
                false,
            )),
            shadow: build(kind(
                "vs_person_shadow",
                None,
                Face::Back,
                Compare::Less,
                true,
            )),
        }
    }
}

fn rows_buffer(device: &wgpu::Device, count: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("kişiler"),
        size: (count * size_of::<Row>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}
