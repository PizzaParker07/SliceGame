//! Ekran kartı tarafı: aygıt, kaynaklar ve bir karenin geçişleri.
//!
//! Sıra: gölge basamakları → katı bloklar ve gök → su ve cam → ışıma → ton eşleme → kopya.

use std::{
    collections::HashMap,
    sync::{
        Arc,
        mpsc::{Receiver, channel},
    },
    time::Duration,
};

use bytemuck::{Pod, Zeroable, bytes_of, cast_slice};
use glam::{DVec3, Mat4, Vec3, Vec4};
use image::RgbaImage;

use crate::{
    atlas,
    camera::{FOV, View},
    crowd::{self, Lines, Rows, Stage},
    detail::Detail,
    drape::{Drapes, Sheet},
    people::Crowd,
    scene::{Distant, FAR_SIDE, Packed, Place, Prepared},
    shadow::{self, Cascade},
    sky::Sky,
};

const FINAL: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;
const LIGHT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const GLOWS: u32 = 6;
const SIDE: f64 = slice_proto::solid::SIDE as f64;
/// Karanlık (mağara) yüzler bu uzaklıktan sonra çizilmez.
const DARK_REACH: f64 = 160.0;
/// Yakın parçaların kenarında kaba zemin bu kadar alçalır, blok.
const EDGE_DROP: f32 = 3.0;
/// Yeni parçanın sisten çıkma süresi, saniye.
const APPEAR: f32 = 0.8;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Globals {
    view_proj: Mat4,
    inv_view_proj: Mat4,
    shadow: [Mat4; 4],
    shadow_texel: Vec4,
    eye: Vec4,
    forward: Vec4,
    light: Vec4,
    light_color: Vec4,
    sun: Vec4,
    zenith: Vec4,
    horizon: Vec4,
    glow: Vec4,
    ambient: Vec4,
    base: Vec4,
    edge: Vec4,
    offset: Vec4,
    screen: Vec4,
}

/// Bir çizimin gölgelendiriciye giden satırı.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Pod, Zeroable)]
struct Row {
    /// Köşenin yeri ve belirişi.
    at: Vec4,
    /// Giydirilen karolar, `Drapes::row`.
    sheets: Vec4,
}

/// Bir kare için gereken her şey.
pub struct Shot<'a> {
    pub view: View,
    pub sky: &'a Sky,
    pub time: f32,
    pub crowd: &'a Crowd,
    pub focus: DVec3,
    /// Görüntünün sise eridiği uzaklık, blok.
    pub reach: f64,
    pub ceiling: Option<f64>,
    /// Işıksız yer de görünüyor mu (Nether ve End).
    pub glowing: bool,
    pub size: (u32, u32),
}

struct Mesh {
    ready: Prepared,
    vertices: Option<wgpu::Buffer>,
    /// Yakındaki saydam yüzlerin uzaktan yakına sırası ve sıralandığı göz.
    order: Option<(wgpu::Buffer, DVec3)>,
    age: f32,
}

struct FarMesh {
    ready: Distant,
    vertices: Option<wgpu::Buffer>,
    age: f32,
}

impl FarMesh {
    fn bounds(&self, place: Place) -> (DVec3, DVec3) {
        let side = f64::from(FAR_SIDE);
        let corner = far_corner(place);
        (
            corner + DVec3::Y * f64::from(self.ready.low),
            corner + DVec3::new(side, f64::from(self.ready.high), side),
        )
    }
}

fn far_corner(place: Place) -> DVec3 {
    DVec3::new(f64::from(place.0), 0.0, f64::from(place.1)) * f64::from(FAR_SIDE)
}

/// Uzak parçanın bir çizimi: yan yana, aynı görünen kareler birlikte.
struct FarDraw {
    place: Place,
    quads: [std::ops::Range<u32>; 2],
    slot: u32,
    shown: bool,
}

/// Kutu görüş alanında mı. Modeller parçadan biraz taşabilir.
pub fn in_sight(planes: &[Vec4], eye: DVec3, (low, high): (DVec3, DVec3)) -> bool {
    let middle = ((low + high) * 0.5 - eye).as_vec3();
    let half = ((high - low) * 0.5).as_vec3() + Vec3::splat(1.0);
    planes.iter().all(|plane| {
        let n = plane.truncate();
        n.dot(middle) + n.abs().dot(half) >= 0.0
    })
}

fn corner_of(place: Place) -> DVec3 {
    DVec3::new(f64::from(place.0), 0.0, f64::from(place.1)) * SIDE
}

impl Mesh {
    fn bounds(&self, place: Place) -> (DVec3, DVec3) {
        let corner = corner_of(place);
        (
            corner + DVec3::Y * f64::from(self.ready.low),
            corner + DVec3::new(SIDE, f64::from(self.ready.high), SIDE),
        )
    }
}

struct Targets {
    size: (u32, u32),
    full: (u32, u32),
    samples: u32,
    /// Çoklu örnekli renk; yoksa doğrudan `base`.
    many: Option<wgpu::TextureView>,
    depth: wgpu::TextureView,
    base: wgpu::Texture,
    lit: wgpu::Texture,
    tone: wgpu::TextureView,
    last: wgpu::Texture,
    clear_group: wgpu::BindGroup,
    glows: Vec<wgpu::TextureView>,
    /// Işımanın kaynağı ya `base` ya `lit`.
    bright_groups: [wgpu::BindGroup; 2],
    shrink_groups: Vec<wgpu::BindGroup>,
    grow_groups: Vec<wgpu::BindGroup>,
    tone_groups: [wgpu::BindGroup; 2],
    smooth_group: wgpu::BindGroup,
}

struct Pipelines {
    solid: wgpu::RenderPipeline,
    sky: wgpu::RenderPipeline,
    clear: wgpu::RenderPipeline,
    shadow: wgpu::RenderPipeline,
    bright: wgpu::RenderPipeline,
    shrink: wgpu::RenderPipeline,
    grow: wgpu::RenderPipeline,
    tone: wgpu::RenderPipeline,
    smooth: Option<wgpu::RenderPipeline>,
}

struct Shadows {
    layers: Vec<wgpu::TextureView>,
    /// Kişilerin gölgesi, basamak basamak; kimse gelmediyse boş.
    people: Vec<wgpu::TextureView>,
    group: wgpu::BindGroup,
    cascades: Vec<Cascade>,
    matrices: Vec<(wgpu::Buffer, wgpu::BindGroup)>,
}

struct Layouts {
    globals: wgpu::BindGroupLayout,
    atlas: wgpu::BindGroupLayout,
    shadow: wgpu::BindGroupLayout,
    matrix: wgpu::BindGroupLayout,
    behind: wgpu::BindGroupLayout,
    post: wgpu::BindGroupLayout,
}

/// Ekran kartından dönmekte olan kare.
pub struct Pending {
    buffer: wgpu::Buffer,
    size: (u32, u32),
    index: Option<wgpu::SubmissionIndex>,
    done: Receiver<Result<(), wgpu::BufferAsyncError>>,
}

pub struct Renderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pub adapter: wgpu::AdapterInfo,
    layouts: Layouts,
    detail: Detail,
    pipelines: Pipelines,
    shadows: Shadows,
    targets: Option<Targets>,
    globals: wgpu::Buffer,
    globals_group: wgpu::BindGroup,
    atlas: wgpu::TextureView,
    /// Oyuncular; ilki gelince kurulur. Çizim hatları kaliteye bağlıdır.
    stage: Option<Stage>,
    lines: Option<Lines>,
    pub people_seen: bool,
    drapes: Drapes,
    atlas_group: wgpu::BindGroup,
    linear: wgpu::Sampler,
    indices: wgpu::Buffer,
    index_quads: u32,
    pieces: wgpu::Buffer,
    meshes: HashMap<Place, Mesh>,
    far: HashMap<Place, FarMesh>,
    /// Boşa çıkan okuma ara bellekleri, yeniden kullanılmak üzere.
    spare: Vec<wgpu::Buffer>,
    /// Gölgesi değişen yerler: gelen, giden ve belirmekte olan parçaların kutuları.
    stale: Vec<(DVec3, DVec3)>,
    /// Son karede çizilen dörtgen sayısı (gölgeler hariç).
    pub drawn: u32,
    pub water_seen: bool,
}

/// wgpu'nun kurulum çağrıları için küçük bir bekleyici.
fn block_on<F: Future>(future: F) -> F::Output {
    struct Unpark(std::thread::Thread);
    impl std::task::Wake for Unpark {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = Arc::new(Unpark(std::thread::current())).into();
    let mut context = std::task::Context::from_waker(&waker);
    let mut future = std::pin::pin!(future);
    loop {
        match future.as_mut().poll(&mut context) {
            std::task::Poll::Ready(value) => return value,
            std::task::Poll::Pending => std::thread::park(),
        }
    }
}

/// Önce işletim sisteminin kendi yolu denenir: Windows'ta DX12, macOS'ta Metal, Linux'ta Vulkan.
/// OpenGL denenmez; çok örnekli derinliği okuyamıyor.
async fn adapter() -> Result<wgpu::Adapter, String> {
    let mut tries = vec![wgpu::Backends::PRIMARY];
    if cfg!(windows) && std::env::var_os("WGPU_BACKEND").is_none() {
        tries.insert(0, wgpu::Backends::DX12);
    }
    let mut why = String::new();
    for backends in tries {
        let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle_from_env();
        descriptor.backends &= backends;
        // Windows'la gelen derleyici. Kendi hâline bırakılırsa PATH'te bulduğu herhangi bir
        // `dxcompiler.dll`'i alır; pakette ek dosya da istemeyiz.
        if std::env::var_os("WGPU_DX12_COMPILER").is_none() {
            descriptor.backend_options.dx12.shader_compiler = wgpu::Dx12Compiler::Fxc;
        }
        let instance = wgpu::Instance::new(descriptor);
        let options = wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        };
        match instance.request_adapter(&options).await {
            Ok(adapter) => return Ok(adapter),
            Err(e) => why = e.to_string(),
        }
    }
    Err(format!(
        "3B görünüm için uygun bir ekran kartı bulunamadı. Ekran kartı sürücüsünü güncellemek \
         çözebilir. ({why})"
    ))
}

fn entry(
    binding: u32,
    stages: wgpu::ShaderStages,
    ty: wgpu::BindingType,
) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: stages,
        ty,
        count: None,
    }
}

fn picture(sample_type: wgpu::TextureSampleType) -> wgpu::BindingType {
    wgpu::BindingType::Texture {
        sample_type,
        view_dimension: wgpu::TextureViewDimension::D2,
        multisampled: false,
    }
}

fn depth_picture(array: bool, multisampled: bool) -> wgpu::BindingType {
    wgpu::BindingType::Texture {
        sample_type: wgpu::TextureSampleType::Depth,
        view_dimension: if array {
            wgpu::TextureViewDimension::D2Array
        } else {
            wgpu::TextureViewDimension::D2
        },
        multisampled,
    }
}

const UNIFORM: wgpu::BindingType = wgpu::BindingType::Buffer {
    ty: wgpu::BufferBindingType::Uniform,
    has_dynamic_offset: false,
    min_binding_size: None,
};
const SMOOTH_COLOR: wgpu::TextureSampleType = wgpu::TextureSampleType::Float { filterable: true };
const FILTER: wgpu::BindingType = wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering);

impl Layouts {
    fn new(device: &wgpu::Device, samples: u32) -> Self {
        use wgpu::ShaderStages as Stage;
        let layout = |label, entries: &[wgpu::BindGroupLayoutEntry]| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries,
            })
        };
        let sheets = wgpu::BindingType::Texture {
            sample_type: SMOOTH_COLOR,
            view_dimension: wgpu::TextureViewDimension::D2Array,
            multisampled: false,
        };
        Self {
            globals: layout("kare", &[entry(0, Stage::VERTEX_FRAGMENT, UNIFORM)]),
            atlas: layout(
                "atlas",
                &[
                    entry(0, Stage::VERTEX_FRAGMENT, picture(SMOOTH_COLOR)),
                    entry(1, Stage::FRAGMENT, FILTER),
                    entry(2, Stage::FRAGMENT, sheets),
                    entry(3, Stage::FRAGMENT, sheets),
                    entry(4, Stage::FRAGMENT, FILTER),
                ],
            ),
            shadow: layout(
                "gölge",
                &[
                    entry(0, Stage::FRAGMENT, depth_picture(true, false)),
                    entry(
                        1,
                        Stage::FRAGMENT,
                        wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                    ),
                    entry(2, Stage::FRAGMENT, depth_picture(true, false)),
                ],
            ),
            matrix: layout("ışık", &[entry(0, Stage::VERTEX, UNIFORM)]),
            behind: layout(
                "arka",
                &[
                    entry(0, Stage::FRAGMENT, picture(SMOOTH_COLOR)),
                    entry(1, Stage::FRAGMENT, depth_picture(false, samples > 1)),
                    entry(2, Stage::FRAGMENT, FILTER),
                ],
            ),
            post: layout(
                "son",
                &[
                    entry(0, Stage::FRAGMENT, picture(SMOOTH_COLOR)),
                    entry(1, Stage::FRAGMENT, picture(SMOOTH_COLOR)),
                    entry(2, Stage::FRAGMENT, FILTER),
                ],
            ),
        }
    }
}

/// Kalite değerleri: kaynakların başına sabit olarak yazılır.
fn head(detail: &Detail) -> String {
    format!(
        "const COVERAGE: bool = {};\nconst CASCADES: i32 = {};\nconst STEPS: i32 = {};\nconst BLOOM: f32 = {};\nconst SMOOTH: i32 = {};\nalias DepthMap = {};\n",
        detail.samples > 1,
        detail.cascades,
        detail.steps,
        if detail.bloom { "0.55" } else { "0.0" },
        i32::from(softens(detail)),
        if detail.samples > 1 {
            "texture_depth_multisampled_2d"
        } else {
            "texture_depth_2d"
        },
    )
}

/// Gölgelendirici kaynakları.
pub fn sources(detail: &Detail) -> [(&'static str, String); 4] {
    let head = head(detail);
    let common = include_str!("shaders/common.wgsl");
    let vertex = include_str!("shaders/vertex.wgsl");
    let read = include_str!("shaders/shadow_read.wgsl");
    [
        (
            "shadow",
            [&head, vertex, include_str!("shaders/shadow.wgsl")].concat(),
        ),
        (
            "world",
            [
                &head,
                common,
                vertex,
                read,
                include_str!("shaders/drape.wgsl"),
                include_str!("shaders/world.wgsl"),
            ]
            .concat(),
        ),
        (
            "water",
            [
                &head,
                common,
                vertex,
                read,
                include_str!("shaders/water.wgsl"),
            ]
            .concat(),
        ),
        (
            "post",
            [&head, common, include_str!("shaders/post.wgsl")].concat(),
        ),
    ]
}

/// Çoklu örnekleme yoksa kenarları son geçiş yumuşatır.
fn softens(detail: &Detail) -> bool {
    detail.samples == 1 || detail.scale < 1.0
}

struct Kind<'a> {
    module: &'a wgpu::ShaderModule,
    vertex: &'a str,
    fragment: &'a str,
    groups: &'a [Option<&'a wgpu::BindGroupLayout>],
    mesh: bool,
    target: Option<wgpu::TextureFormat>,
    blend: Option<wgpu::BlendState>,
    depth: Option<wgpu::DepthStencilState>,
    samples: u32,
}

fn pipeline(device: &wgpu::Device, kind: Kind) -> wgpu::RenderPipeline {
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(kind.fragment),
        bind_group_layouts: kind.groups,
        immediate_size: 0,
    });
    let word = [wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Uint32x4,
        offset: 0,
        shader_location: 0,
    }];
    let piece = [0, 1].map(|i| wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x4,
        offset: i * size_of::<Vec4>() as u64,
        shader_location: 1 + i as u32,
    });
    let buffers = [
        Some(wgpu::VertexBufferLayout {
            array_stride: size_of::<Packed>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &word,
        }),
        Some(wgpu::VertexBufferLayout {
            array_stride: size_of::<Row>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &piece,
        }),
    ];
    let target = kind.target.map(|format| wgpu::ColorTargetState {
        format,
        blend: kind.blend,
        write_mask: wgpu::ColorWrites::ALL,
    });
    let targets = [target];
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(kind.fragment),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: kind.module,
            entry_point: Some(kind.vertex),
            compilation_options: Default::default(),
            buffers: if kind.mesh { &buffers } else { &[] },
        },
        primitive: Default::default(),
        depth_stencil: kind.depth,
        multisample: wgpu::MultisampleState {
            count: kind.samples,
            ..Default::default()
        },
        fragment: Some(wgpu::FragmentState {
            module: kind.module,
            entry_point: Some(kind.fragment),
            compilation_options: Default::default(),
            targets: if kind.target.is_some() { &targets } else { &[] },
        }),
        multiview_mask: None,
        cache: None,
    })
}

impl Pipelines {
    fn new(device: &wgpu::Device, layouts: &Layouts, detail: &Detail) -> Self {
        let modules = sources(detail).map(|(label, source)| {
            device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(source.into()),
            })
        });
        let [shadow, world, water, post] = &modules;
        let depth = |write: bool, compare, bias| {
            Some(wgpu::DepthStencilState {
                format: DEPTH,
                depth_write_enabled: Some(write),
                depth_compare: Some(compare),
                stencil: Default::default(),
                bias,
            })
        };
        let samples = detail.samples;
        let main = [
            Some(&layouts.globals),
            Some(&layouts.atlas),
            Some(&layouts.shadow),
        ];
        let with_behind = [main[0], main[1], main[2], Some(&layouts.behind)];
        let post_groups = [Some(&layouts.globals), Some(&layouts.post)];
        let full = |fragment, target, blend| {
            pipeline(
                device,
                Kind {
                    module: post,
                    vertex: "vs_full",
                    fragment,
                    groups: &post_groups,
                    mesh: false,
                    target: Some(target),
                    blend,
                    depth: None,
                    samples: 1,
                },
            )
        };
        let add = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };
        Self {
            solid: pipeline(
                device,
                Kind {
                    module: world,
                    vertex: "vs_solid",
                    fragment: "fs_solid",
                    groups: &main,
                    mesh: true,
                    target: Some(LIGHT),
                    blend: None,
                    depth: depth(true, wgpu::CompareFunction::Greater, Default::default()),
                    samples,
                },
            ),
            sky: pipeline(
                device,
                Kind {
                    module: world,
                    vertex: "vs_sky",
                    fragment: "fs_sky",
                    groups: &main[..1],
                    mesh: false,
                    target: Some(LIGHT),
                    blend: None,
                    depth: depth(false, wgpu::CompareFunction::Equal, Default::default()),
                    samples,
                },
            ),
            clear: pipeline(
                device,
                Kind {
                    module: water,
                    vertex: "vs_clear",
                    fragment: "fs_clear",
                    groups: &with_behind,
                    mesh: true,
                    target: Some(LIGHT),
                    blend: None,
                    depth: depth(false, wgpu::CompareFunction::Greater, Default::default()),
                    samples,
                },
            ),
            shadow: pipeline(
                device,
                Kind {
                    module: shadow,
                    vertex: "vs_shadow",
                    fragment: "fs_shadow",
                    groups: &[None, Some(&layouts.atlas), Some(&layouts.matrix)],
                    mesh: true,
                    target: None,
                    blend: None,
                    depth: depth(
                        true,
                        wgpu::CompareFunction::Less,
                        wgpu::DepthBiasState {
                            constant: 2,
                            slope_scale: 1.5,
                            clamp: 0.0,
                        },
                    ),
                    samples: 1,
                },
            ),
            bright: full("fs_bright", LIGHT, None),
            shrink: full("fs_shrink", LIGHT, None),
            grow: full(
                "fs_grow",
                LIGHT,
                Some(wgpu::BlendState {
                    color: add,
                    alpha: add,
                }),
            ),
            tone: full("fs_tone", FINAL, None),
            smooth: softens(detail).then(|| full("fs_smooth", FINAL, None)),
        }
    }
}

struct Paint<'a> {
    label: &'a str,
    size: (u32, u32),
    layers: u32,
    levels: u32,
    samples: u32,
    format: wgpu::TextureFormat,
    usage: wgpu::TextureUsages,
}

fn texture(device: &wgpu::Device, paint: Paint) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(paint.label),
        size: wgpu::Extent3d {
            width: paint.size.0.max(1),
            height: paint.size.1.max(1),
            depth_or_array_layers: paint.layers,
        },
        mip_level_count: paint.levels,
        sample_count: paint.samples,
        dimension: wgpu::TextureDimension::D2,
        format: paint.format,
        usage: paint.usage,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
}

fn group(
    device: &wgpu::Device,
    label: &str,
    layout: &wgpu::BindGroupLayout,
    resources: &[wgpu::BindingResource],
) -> wgpu::BindGroup {
    let entries: Vec<_> = resources
        .iter()
        .enumerate()
        .map(|(i, resource)| wgpu::BindGroupEntry {
            binding: i as u32,
            resource: resource.clone(),
        })
        .collect();
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some(label),
        layout,
        entries: &entries,
    })
}

fn plain(texture: &wgpu::Texture) -> wgpu::TextureView {
    texture.create_view(&Default::default())
}

impl Shadows {
    fn new(device: &wgpu::Device, layouts: &Layouts, detail: &Detail, crowded: bool) -> Self {
        let map = texture(
            device,
            Paint {
                label: "gölge",
                size: (detail.shadow_size, detail.shadow_size),
                // Tek katman olunca bazı sürücüler diziyi düz doku sayıyor.
                layers: detail.cascades.max(2) as u32,
                levels: 1,
                samples: 1,
                format: DEPTH,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
            },
        );
        let each = |map: &wgpu::Texture| {
            (0..detail.cascades as u32)
                .map(|layer| {
                    map.create_view(&wgpu::TextureViewDescriptor {
                        dimension: Some(wgpu::TextureViewDimension::D2),
                        base_array_layer: layer,
                        array_layer_count: Some(1),
                        ..Default::default()
                    })
                })
                .collect()
        };
        let side = if crowded { crowd::SHADOW } else { 1 };
        let people = texture(
            device,
            Paint {
                label: "kişilerin gölgesi",
                size: (side, side),
                layers: detail.cascades.max(2) as u32,
                levels: 1,
                samples: 1,
                format: DEPTH,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
            },
        );
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("gölge"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });
        let whole = |map: &wgpu::Texture| {
            map.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2Array),
                ..Default::default()
            })
        };
        let matrices = (0..detail.cascades)
            .map(|_| {
                let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("ışık"),
                    size: size_of::<Mat4>() as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                let bound = group(
                    device,
                    "ışık",
                    &layouts.matrix,
                    &[buffer.as_entire_binding()],
                );
                (buffer, bound)
            })
            .collect();
        Self {
            layers: each(&map),
            people: if crowded { each(&people) } else { Vec::new() },
            group: group(
                device,
                "gölge",
                &layouts.shadow,
                &[
                    wgpu::BindingResource::TextureView(&whole(&map)),
                    wgpu::BindingResource::Sampler(&sampler),
                    wgpu::BindingResource::TextureView(&whole(&people)),
                ],
            ),
            cascades: Vec::new(),
            matrices,
        }
    }
}

impl Targets {
    fn new(
        device: &wgpu::Device,
        layouts: &Layouts,
        linear: &wgpu::Sampler,
        detail: &Detail,
        full: (u32, u32),
    ) -> Self {
        let part = |n: u32| ((n as f32 * detail.scale).round() as u32).max(1);
        let size = (part(full.0), part(full.1));
        use wgpu::TextureUsages as Usage;
        let paint = |label, size, samples, format, usage| {
            texture(
                device,
                Paint {
                    label,
                    size,
                    layers: 1,
                    levels: 1,
                    samples,
                    format,
                    usage,
                },
            )
        };
        let read = Usage::RENDER_ATTACHMENT | Usage::TEXTURE_BINDING;
        let samples = detail.samples;
        let many = (samples > 1).then(|| {
            plain(&paint(
                "örnekler",
                size,
                samples,
                LIGHT,
                Usage::RENDER_ATTACHMENT,
            ))
        });
        let depth = plain(&paint("derinlik", size, samples, DEPTH, read));
        let base = paint("katı", size, 1, LIGHT, read | Usage::COPY_SRC);
        let lit = paint("ışık", size, 1, LIGHT, read | Usage::COPY_DST);
        let last = paint(
            "son",
            full,
            1,
            FINAL,
            Usage::RENDER_ATTACHMENT | Usage::COPY_SRC,
        );
        let tone_size = if softens(detail) { size } else { (1, 1) };
        let tone = plain(&paint("ton", tone_size, 1, FINAL, read));
        let glows: Vec<_> = (1..=GLOWS)
            .map(|i| (size.0 >> i, size.1 >> i))
            .map(|size| plain(&paint("ışıma", size, 1, LIGHT, read)))
            .collect();
        let sampled = wgpu::BindingResource::Sampler(linear);
        let post = |first: &wgpu::TextureView, second: &wgpu::TextureView| {
            group(
                device,
                "son",
                &layouts.post,
                &[
                    wgpu::BindingResource::TextureView(first),
                    wgpu::BindingResource::TextureView(second),
                    sampled.clone(),
                ],
            )
        };
        let views = [plain(&base), plain(&lit)];
        Self {
            clear_group: group(
                device,
                "arka",
                &layouts.behind,
                &[
                    wgpu::BindingResource::TextureView(&views[0]),
                    wgpu::BindingResource::TextureView(&depth),
                    sampled.clone(),
                ],
            ),
            bright_groups: [0, 1].map(|i| post(&views[i], &views[i])),
            shrink_groups: glows.iter().map(|v| post(v, v)).collect(),
            grow_groups: glows.iter().map(|v| post(v, v)).collect(),
            tone_groups: [0, 1].map(|i| post(&views[i], &glows[0])),
            smooth_group: post(&tone, &tone),
            size,
            full,
            samples,
            many,
            depth,
            base,
            lit,
            tone,
            last,
            glows,
        }
    }
}

fn atlas_view(device: &wgpu::Device, queue: &wgpu::Queue, atlas: &RgbaImage) -> wgpu::TextureView {
    let levels = atlas::levels(atlas);
    let map = texture(
        device,
        Paint {
            label: "atlas",
            size: atlas.dimensions(),
            layers: 1,
            levels: levels.len() as u32,
            samples: 1,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        },
    );
    for (i, level) in levels.iter().enumerate() {
        let (width, height) = level.size;
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &map,
                mip_level: i as u32,
                origin: wgpu::Origin3d::ZERO,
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
    plain(&map)
}

/// Atlasın ve giydirilen karoların bağı.
fn atlas_group(
    device: &wgpu::Device,
    layouts: &Layouts,
    atlas: &wgpu::TextureView,
    drapes: &Drapes,
) -> wgpu::BindGroup {
    // Yakında pikseller keskin, kopyalar arasında geçiş yumuşak.
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("atlas"),
        mipmap_filter: wgpu::MipmapFilterMode::Linear,
        ..Default::default()
    });
    // Zemine yatık bakılır; yönlü süzme olmadan uzak karolar bulanırdı. Kenarda kendi pikselinde
    // kalır, komşu karo aynı yerden sürer.
    let sheet_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("giydirme"),
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        mipmap_filter: wgpu::MipmapFilterMode::Linear,
        anisotropy_clamp: 8,
        ..Default::default()
    });
    let sheets = drapes.views().unwrap_or_else(|| {
        // Karo yokken yer tutan boş dizi.
        let blank = texture(
            device,
            Paint {
                label: "karo yok",
                size: (1, 1),
                layers: 2,
                levels: 1,
                samples: 1,
                format: wgpu::TextureFormat::Rgba8UnormSrgb,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
            },
        );
        [plain(&blank), plain(&blank)]
    });
    group(
        device,
        "atlas",
        &layouts.atlas,
        &[
            wgpu::BindingResource::TextureView(atlas),
            wgpu::BindingResource::Sampler(&sampler),
            wgpu::BindingResource::TextureView(&sheets[0]),
            wgpu::BindingResource::TextureView(&sheets[1]),
            wgpu::BindingResource::Sampler(&sheet_sampler),
        ],
    )
}

/// Dörtgenlerin sırası: 0-1-2, 0-2-3.
fn quad_indices(order: impl Iterator<Item = u32>) -> Vec<u32> {
    order
        .flat_map(|q| [0, 1, 2, 0, 2, 3].map(|i| q * 4 + i))
        .collect()
}

fn filled(
    device: &wgpu::Device,
    label: &str,
    bytes: &[u8],
    usage: wgpu::BufferUsages,
) -> wgpu::Buffer {
    use wgpu::util::DeviceExt as _;
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some(label),
        contents: bytes,
        usage,
    })
}

impl Renderer {
    /// `trouble`: aygıt sonradan bozulursa çağrılır.
    pub fn open(
        detail: impl FnOnce(bool) -> Detail,
        trouble: impl Fn(String) + Send + Sync + Clone + 'static,
    ) -> Result<Self, String> {
        let (adapter, (device, queue)) = block_on(async {
            let adapter = adapter().await?;
            let limits = adapter.limits();
            let mut wanted = wgpu::Limits::downlevel_defaults().using_resolution(limits.clone());
            wanted.max_buffer_size = limits.max_buffer_size;
            let open = adapter
                .request_device(&wgpu::DeviceDescriptor {
                    label: Some("slice-3d"),
                    required_limits: wanted,
                    ..Default::default()
                })
                .await
                .map_err(|e| format!("Ekran kartı 3B görünüm için açılamadı: {e}"))?;
            Ok::<_, String>((adapter, open))
        })?;
        let lost = trouble.clone();
        device.set_device_lost_callback(move |reason, message| {
            if reason != wgpu::DeviceLostReason::Destroyed {
                lost(format!("Ekran kartıyla bağlantı koptu: {message}"));
            }
        });
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            trouble(format!("Ekran kartı hatası: {e}"));
        }));

        let info = adapter.get_info();
        let detail = detail(info.device_type == wgpu::DeviceType::Cpu);
        let layouts = Layouts::new(&device, detail.samples);
        let globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("kare"),
            size: size_of::<Globals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let white = RgbaImage::from_pixel(16, 16, image::Rgba([255; 4]));
        let atlas = atlas_view(&device, &queue, &white);
        let drapes = Drapes::default();
        let index_quads = 1 << 15;
        Ok(Self {
            globals_group: group(
                &device,
                "kare",
                &layouts.globals,
                &[globals.as_entire_binding()],
            ),
            atlas_group: atlas_group(&device, &layouts, &atlas, &drapes),
            atlas,
            stage: None,
            lines: None,
            people_seen: false,
            drapes,
            pipelines: Pipelines::new(&device, &layouts, &detail),
            shadows: Shadows::new(&device, &layouts, &detail, false),
            linear: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("yumuşak"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            indices: filled(
                &device,
                "sıra",
                cast_slice(&quad_indices(0..index_quads)),
                wgpu::BufferUsages::INDEX,
            ),
            index_quads,
            pieces: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("parçalar"),
                size: 4096 * size_of::<Row>() as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            adapter: info,
            targets: None,
            meshes: HashMap::new(),
            far: HashMap::new(),
            spare: Vec::new(),
            stale: Vec::new(),
            drawn: 0,
            water_seen: false,
            globals,
            layouts,
            detail,
            device,
            queue,
        })
    }

    pub fn set_detail(&mut self, detail: Detail) {
        if detail == self.detail {
            return;
        }
        self.layouts.behind = Layouts::new(&self.device, detail.samples).behind;
        self.pipelines = Pipelines::new(&self.device, &self.layouts, &detail);
        self.shadows = Shadows::new(&self.device, &self.layouts, &detail, self.stage.is_some());
        self.targets = None;
        self.detail = detail;
        self.lines = None;
    }

    fn bind_atlas(&mut self) {
        self.atlas_group = atlas_group(&self.device, &self.layouts, &self.atlas, &self.drapes);
    }

    /// Karoyu serer. Tam boyu tutulduysa `true`.
    pub fn put_drape(&mut self, place: Place, sheet: &Sheet, eye: DVec3) -> bool {
        if self.drapes.ready(&self.device) {
            self.bind_atlas();
        }
        self.drapes.put(&self.queue, place, sheet, eye)
    }

    pub fn drapes(&mut self) -> &mut Drapes {
        &mut self.drapes
    }

    pub fn set_atlas(&mut self, atlas: &RgbaImage) {
        let most = self.device.limits().max_texture_dimension_2d;
        if atlas.width() == 0 || atlas.height() == 0 || atlas.width().max(atlas.height()) > most {
            return;
        }
        self.atlas = atlas_view(&self.device, &self.queue, atlas);
        self.bind_atlas();
        self.shadows.cascades.clear();
    }

    fn fit_indices(&mut self, quads: u32) {
        if quads > self.index_quads {
            self.index_quads = quads.next_power_of_two();
            self.indices = filled(
                &self.device,
                "sıra",
                cast_slice(&quad_indices(0..self.index_quads)),
                wgpu::BufferUsages::INDEX,
            );
        }
    }

    fn upload(&self, vertices: Vec<Packed>) -> Option<wgpu::Buffer> {
        let usage = wgpu::BufferUsages::VERTEX;
        (!vertices.is_empty()).then(|| filled(&self.device, "parça", cast_slice(&vertices), usage))
    }

    pub fn put_far(&mut self, place: Place, mut ready: Distant) {
        self.fit_indices((ready.vertices.len() / 4) as u32);
        let vertices = self.upload(std::mem::take(&mut ready.vertices));
        let mesh = FarMesh {
            ready,
            vertices,
            age: self.far.get(&place).map_or(0.0, |m| m.age),
        };
        self.stale.push(mesh.bounds(place));
        self.far.insert(place, mesh);
    }

    pub fn drop_far(&mut self, place: Place) {
        let gone = self.far.remove(&place);
        self.stale.extend(gone.map(|m| m.bounds(place)));
    }

    pub fn far_places(&self) -> impl Iterator<Item = Place> {
        self.far.keys().copied()
    }

    /// Yakın parçanın görünürlüğü ve altında kaba parça olup olmadığı. Görüş yarıçapının
    /// kenarında ağır ağır kaba parçaya bırakır.
    fn presence(&self, place: Place, mesh: &Mesh, focus: DVec3) -> (f32, bool) {
        let count = FAR_SIDE / slice_proto::solid::SIDE;
        let tile = (place.0.div_euclid(count), place.1.div_euclid(count));
        let far = self.far.get(&tile);
        if far.is_none_or(|far| far.vertices.is_none() || far.age < 1.0) {
            return (mesh.age, false);
        }
        let to = corner_of(place) + DVec3::new(0.5, 0.0, 0.5) * SIDE - focus;
        let away = to.x.hypot(to.z) / SIDE;
        let edge = ((f64::from(self.detail.radius) + 0.5 - away) / 1.5).clamp(0.0, 1.0);
        let age = mesh.age * mesh.age * (3.0 - 2.0 * mesh.age);
        (age.min(edge as f32), true)
    }

    /// Yakın parçanın altında kaldığı karo; parçanın karodaki yeri katman numarasına eklenir.
    fn near_sheets(&self, place: Place, draped: bool) -> Vec4 {
        if !draped {
            return Vec4::NEG_ONE;
        }
        let count = FAR_SIDE / slice_proto::solid::SIDE;
        let mut row = self
            .drapes
            .row((place.0.div_euclid(count), place.1.div_euclid(count)));
        if row[0] < 0.0 {
            return Vec4::new(-1.0, 0.0, -1.0, 0.0);
        }
        let zone = place.1.rem_euclid(count) * count + place.0.rem_euclid(count);
        row[0] += (zone * 256) as f32;
        row.into()
    }

    /// Kaba parçaların çizilecek kareleri. Satırları `rows`a ekler.
    fn far_draws(
        &self,
        shot: &Shot,
        anchor: DVec3,
        planes: &[Vec4],
        rows: &mut Vec<Row>,
    ) -> Vec<FarDraw> {
        let count = FAR_SIDE / slice_proto::solid::SIDE;
        let mut tiles: Vec<_> = self
            .far
            .iter()
            .filter(|(_, mesh)| mesh.vertices.is_some())
            .collect();
        let middle = DVec3::new(0.5, 0.0, 0.5) * f64::from(FAR_SIDE);
        let away = |place: Place| (far_corner(place) + middle).distance_squared(shot.view.eye);
        tiles.sort_unstable_by(|a, b| away(*a.0).total_cmp(&away(*b.0)));
        let mut draws: Vec<FarDraw> = Vec::new();
        for (place, mesh) in tiles {
            let shown = in_sight(planes, shot.view.eye, mesh.bounds(*place));
            let at = (far_corner(*place) - anchor).as_vec3();
            let first = draws.len();
            // Giydirilmeyen dünyada (Minecraft) satır bütünüyle -1'dir; su da buna bakar.
            let sheets = if mesh.ready.heights.draped {
                Vec4::from(self.drapes.row(*place))
            } else {
                Vec4::NEG_ONE
            };
            for (i, quads) in mesh.ready.zones.iter().enumerate() {
                let i = i as i32;
                let near = (place.0 * count + i % count, place.1 * count + i / count);
                let over = self.meshes.get(&near).filter(|m| m.vertices.is_some());
                let over = over.map_or(0.0, |m| self.presence(near, m, shot.focus).0);
                let state = if mesh.age < 1.0 || over <= 0.0 {
                    4.0 + mesh.age * mesh.age * (3.0 - 2.0 * mesh.age)
                } else {
                    6.0 + over
                };
                let mut at = at;
                let mut state = state;
                if over >= 1.0 {
                    // Yakın parçaların kenarındaki kare biraz aşağıda kalır: iki yüzeyin
                    // yüksekliği tam tutmaz, aralıktan gök görünmesin.
                    let edge = [(-1, 0), (1, 0), (0, -1), (0, 1)].iter().any(|(x, z)| {
                        let beside = self.meshes.get(&(near.0 + x, near.1 + z));
                        // Boş parça dünyanın kenarıdır; orada arkadan sızacak bir şey yoktur.
                        beside.is_none_or(|m| m.vertices.is_some() && m.age < 1.0)
                    });
                    if !edge {
                        continue;
                    }
                    at.y -= EDGE_DROP;
                    state = 5.0;
                }
                let row = Row {
                    at: at.extend(state),
                    sheets,
                };
                if let Some(last) = draws[first..].last_mut()
                    && rows.last() == Some(&row)
                    && (0..2).all(|k| last.quads[k].end == quads[k].start)
                {
                    (0..2).for_each(|k| last.quads[k].end = quads[k].end);
                    continue;
                }
                draws.push(FarDraw {
                    place: *place,
                    quads: quads.clone(),
                    slot: rows.len() as u32,
                    shown,
                });
                rows.push(row);
            }
        }
        draws
    }

    pub fn put(&mut self, place: Place, mut ready: Prepared) {
        self.fit_indices(ready.solid_quads.max(ready.clear.len() as u32));
        let vertices = self.upload(std::mem::take(&mut ready.vertices));
        // Yenilenen parça yeniden belirmez, yerinde değişir.
        let old = self.meshes.get(&place);
        let mesh = Mesh {
            ready,
            vertices,
            order: None,
            age: old.map_or(0.0, |m| m.age),
        };
        self.stale.extend(old.map(|m| m.bounds(place)));
        self.stale.push(mesh.bounds(place));
        self.meshes.insert(place, mesh);
    }

    pub fn drop(&mut self, place: Place) -> bool {
        let gone = self.meshes.remove(&place);
        self.stale.extend(gone.as_ref().map(|m| m.bounds(place)));
        gone.is_some()
    }

    pub fn clear(&mut self) {
        self.meshes.clear();
        self.far.clear();
        self.drapes.clear();
        self.shadows.cascades.clear();
    }

    pub fn has(&self, place: Place) -> bool {
        self.meshes.contains_key(&place)
    }

    pub fn places(&self) -> impl Iterator<Item = Place> {
        self.meshes.keys().copied()
    }

    /// Parçaların belirişini ilerletir; sürüyorsa `true`.
    pub fn grow(&mut self, dt: f32) -> bool {
        let mut busy = self.drapes.grow(dt / APPEAR);
        for (place, mesh) in self.meshes.iter_mut().filter(|(_, m)| m.age < 1.0) {
            self.stale.push(mesh.bounds(*place));
            mesh.age = (mesh.age + dt / APPEAR).min(1.0);
            busy = true;
        }
        for (place, mesh) in self.far.iter_mut().filter(|(_, m)| m.age < 1.0) {
            self.stale.push(mesh.bounds(*place));
            mesh.age = (mesh.age + dt / APPEAR).min(1.0);
            busy = true;
        }
        busy
    }

    fn globals(&self, shot: &Shot, anchor: DVec3, size: (u32, u32)) -> Globals {
        let (view, sky) = (&shot.view, shot.sky);
        let view_proj = view.matrix(anchor);
        let mut matrices = [Mat4::IDENTITY; 4];
        let mut texels = [1.0; 4];
        for (i, cascade) in self.shadows.cascades.iter().enumerate() {
            matrices[i] = cascade.matrix(anchor);
            texels[i] = cascade.texel as f32;
        }
        let focus = (shot.focus - anchor).as_vec3();
        let reach = shot.reach;
        // Uzağı görürken hava daha berrak sayılır; ufuk yine sistedir.
        let haze = sky.haze * (384.0 / reach).min(1.0).powf(0.45) as f32;
        let light = if self.shadows.cascades.is_empty() {
            0.0
        } else {
            sky.shadow
        };
        let extend = |v: Vec3, w: f32| v.extend(w);
        Globals {
            view_proj,
            inv_view_proj: view_proj.inverse(),
            shadow: matrices,
            shadow_texel: texels.into(),
            eye: extend((view.eye - anchor).as_vec3(), shot.time),
            forward: extend(view.forward.as_vec3(), view.near as f32),
            light: extend(sky.light, light),
            light_color: extend(sky.light_color, sky.lamp),
            sun: extend(sky.sun, sky.stars),
            zenith: extend(sky.zenith, sky.clouds),
            horizon: extend(sky.horizon, haze),
            glow: extend(sky.glow, sky.exposure),
            ambient: extend(sky.ambient, sky.night),
            base: extend(
                sky.base,
                ((view.fov * 0.5).tan() / (FOV * 0.5).tan()) as f32,
            ),
            edge: Vec4::new(
                focus.x,
                focus.z,
                (reach * 0.72) as f32,
                (reach * 0.98) as f32,
            ),
            offset: extend(
                (anchor.rem_euclid(DVec3::splat(256.0))).as_vec3(),
                shot.ceiling.map_or(1.0e9, |top| (top - anchor.y) as f32),
            ),
            screen: Vec4::new(
                size.0 as f32,
                size.1 as f32,
                1.0 / size.0 as f32,
                1.0 / size.1 as f32,
            ),
        }
    }

    /// Kareyi çizer ve okunmak üzere yollar.
    pub fn draw(&mut self, shot: &Shot) -> Pending {
        let full = (shot.size.0.max(1), shot.size.1.max(1));
        if self
            .targets
            .as_ref()
            .is_none_or(|t| t.full != full || t.samples != self.detail.samples)
        {
            self.targets = Some(Targets::new(
                &self.device,
                &self.layouts,
                &self.linear,
                &self.detail,
                full,
            ));
            self.spare.clear();
        }
        if self.stage.is_none() && !shot.crowd.is_empty() {
            self.stage = Some(Stage::new(&self.device, &self.queue));
            self.shadows = Shadows::new(&self.device, &self.layouts, &self.detail, true);
        }
        let view = shot.view;
        let anchor = (view.eye / SIDE).floor() * SIDE;

        // Görünen parçalar, yakından uzağa: yakındaki uzaktakini örtsün, boşuna boyanmasın.
        let planes = view.planes();
        let mut top = f64::NEG_INFINITY;
        let mut shown: Vec<(f64, Place)> = Vec::new();
        for (place, mesh) in &self.meshes {
            if mesh.vertices.is_none() {
                continue;
            }
            top = top.max(f64::from(mesh.ready.high));
            let bounds = mesh.bounds(*place);
            let hidden = self.presence(*place, mesh, shot.focus).0 <= 0.0;
            if !hidden && in_sight(&planes, view.eye, bounds) {
                let to = (bounds.0 + bounds.1) * 0.5 - view.eye;
                shown.push((to.x.hypot(to.z), *place));
            }
        }
        for mesh in self.far.values().filter(|m| m.vertices.is_some()) {
            top = top.max(f64::from(mesh.ready.high));
        }
        shown.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));

        let mut redraw = 0;
        if shot.sky.shadow > 0.0 && top.is_finite() {
            redraw = shadow::fit(
                &mut self.shadows.cascades,
                &view,
                shot.sky.light,
                &self.detail,
                top,
            );
            for (i, cascade) in self.shadows.cascades.iter().enumerate() {
                if self.stale.iter().any(|b| cascade.touches(b.0, b.1)) {
                    redraw |= 1 << i;
                }
            }
        } else {
            self.shadows.cascades.clear();
        }
        self.stale.clear();

        let targets = self.targets.as_ref().expect("az önce kuruldu");
        let globals = self.globals(shot, anchor, targets.size);
        self.queue
            .write_buffer(&self.globals, 0, bytes_of(&globals));

        // Her parçanın köşesi ve belirişi; çizimler buradan sıra numarasıyla okur.
        let slots: HashMap<Place, u32> = self
            .meshes
            .keys()
            .enumerate()
            .map(|(i, place)| (*place, i as u32))
            .collect();
        let mut rows: Vec<Row> = Vec::with_capacity(self.meshes.len() + self.far.len());
        for (place, mesh) in &self.meshes {
            let at = (corner_of(*place) - anchor).as_vec3();
            let (part, over_far) = self.presence(*place, mesh, shot.focus);
            let at = if over_far {
                // Kaba parçanın üstüne serpilerek gelir; yükselirse iki kat zemin görünürdü.
                at.extend(if part >= 1.0 { 1.0 } else { -part.max(0.001) })
            } else {
                let left = (1.0 - part).powi(3);
                (at - Vec3::Y * left * 12.0).extend(part * part * (3.0 - 2.0 * part))
            };
            rows.push(Row {
                at,
                sheets: self.near_sheets(*place, mesh.ready.draped),
            });
        }
        let far = self.far_draws(shot, anchor, &planes, &mut rows);
        let bytes: &[u8] = cast_slice(&rows);
        if bytes.len() as u64 > self.pieces.size() {
            self.pieces = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("parçalar"),
                size: (bytes.len() as u64).next_power_of_two(),
                usage: self.pieces.usage(),
                mapped_at_creation: false,
            });
        }
        self.queue.write_buffer(&self.pieces, 0, bytes);
        self.sort_clear(&shown, view.eye);
        let people = self.seat_people(shot, anchor, &planes);

        let mut encoder = self.device.create_command_encoder(&Default::default());
        for i in (0..self.shadows.cascades.len()).filter(|i| redraw >> i & 1 == 1) {
            self.draw_shadow(&mut encoder, i, anchor, &slots, &far);
        }
        self.people_shadows(&mut encoder, anchor, &people);
        let mut drawn = 0;
        let targets = self.targets.as_ref().expect("az önce kuruldu");
        let base = plain(&targets.base);
        let clear_seen = shown
            .iter()
            .any(|(_, place)| !self.meshes[place].ready.clear.is_empty())
            || far.iter().any(|d| d.shown && !d.quads[1].is_empty());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("katı"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: targets.many.as_ref().unwrap_or(&base),
                    depth_slice: None,
                    resolve_target: targets.many.is_some().then_some(&base),
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &targets.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_bind_group(0, &self.globals_group, &[]);
            pass.set_bind_group(1, &self.atlas_group, &[]);
            pass.set_bind_group(2, &self.shadows.group, &[]);
            pass.set_pipeline(&self.pipelines.solid);
            pass.set_vertex_buffer(1, self.pieces.slice(..));
            pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
            for (away, place) in &shown {
                let mesh = &self.meshes[place];
                let Some(vertices) = &mesh.vertices else {
                    continue;
                };
                pass.set_vertex_buffer(0, vertices.slice(..));
                let slot = slots[place];
                let eye = view.eye - corner_of(*place);
                for quads in visible(mesh, eye, *away, shot) {
                    drawn += quads.end - quads.start;
                    pass.draw_indexed(quads.start * 6..quads.end * 6, 0, slot..slot + 1);
                }
            }
            for draw in far.iter().filter(|d| d.shown) {
                let Some(vertices) = &self.far[&draw.place].vertices else {
                    continue;
                };
                let quads = &draw.quads[0];
                drawn += quads.end - quads.start;
                pass.set_vertex_buffer(0, vertices.slice(..));
                pass.draw_indexed(quads.start * 6..quads.end * 6, 0, draw.slot..draw.slot + 1);
            }
            if let (Some(stage), Some(lines)) = (&self.stage, &self.lines)
                && !people.is_empty()
            {
                stage.draw(&mut pass, lines, &people);
            }
            pass.set_pipeline(&self.pipelines.sky);
            pass.draw(0..3, 0..1);
        }
        if clear_seen {
            let lit = plain(&targets.lit);
            if targets.many.is_none() {
                encoder.copy_texture_to_texture(
                    targets.base.as_image_copy(),
                    targets.lit.as_image_copy(),
                    targets.base.size(),
                );
            }
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("saydam"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: targets.many.as_ref().unwrap_or(&lit),
                    depth_slice: None,
                    resolve_target: targets.many.is_some().then_some(&lit),
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: if targets.many.is_some() {
                            wgpu::StoreOp::Discard
                        } else {
                            wgpu::StoreOp::Store
                        },
                    },
                })],
                // Salt okunur: aynı derinlik gölgelendiricide de okunuyor.
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &targets.depth,
                    depth_ops: None,
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_pipeline(&self.pipelines.clear);
            pass.set_bind_group(0, &self.globals_group, &[]);
            pass.set_bind_group(1, &self.atlas_group, &[]);
            pass.set_bind_group(2, &self.shadows.group, &[]);
            pass.set_bind_group(3, &targets.clear_group, &[]);
            pass.set_vertex_buffer(1, self.pieces.slice(..));
            pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
            for draw in far.iter().rev().filter(|d| d.shown) {
                let mesh = &self.far[&draw.place];
                let (Some(vertices), quads) = (&mesh.vertices, &draw.quads[1]) else {
                    continue;
                };
                drawn += quads.end - quads.start;
                pass.set_vertex_buffer(0, vertices.slice(..));
                let from = mesh.ready.solid_quads as i32 * 4;
                pass.draw_indexed(
                    quads.start * 6..quads.end * 6,
                    from,
                    draw.slot..draw.slot + 1,
                );
            }
            for (_, place) in shown.iter().rev() {
                let mesh = &self.meshes[place];
                let (Some(vertices), quads @ 1..) = (&mesh.vertices, mesh.ready.clear.len() as u32)
                else {
                    continue;
                };
                let order = mesh
                    .order
                    .as_ref()
                    .map_or(&self.indices, |(order, _)| order);
                pass.set_index_buffer(order.slice(..), wgpu::IndexFormat::Uint32);
                pass.set_vertex_buffer(0, vertices.slice(..));
                let slot = slots[place];
                let from = mesh.ready.solid_quads as i32 * 4;
                pass.draw_indexed(0..quads * 6, from, slot..slot + 1);
                drawn += quads;
            }
        }
        self.finish(&mut encoder, targets, usize::from(clear_seen));

        let (buffer, row) = {
            let row = (full.0 * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
            let size = u64::from(row) * u64::from(full.1);
            let buffer = self.spare.pop().unwrap_or_else(|| {
                self.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("okuma"),
                    size,
                    usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                    mapped_at_creation: false,
                })
            });
            (buffer, row)
        };
        encoder.copy_texture_to_buffer(
            targets.last.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: None,
                },
            },
            targets.last.size(),
        );
        let index = self.queue.submit([encoder.finish()]);
        let (send, done) = channel();
        buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                let _ = send.send(result);
            });
        self.drawn = drawn;
        self.water_seen = clear_seen;
        Pending {
            buffer,
            size: full,
            index,
            done,
        }
    }

    /// Kişilerin satırlarını yazar.
    fn seat_people(&mut self, shot: &Shot, anchor: DVec3, planes: &[Vec4]) -> Rows {
        self.people_seen = false;
        let Some(stage) = &mut self.stage else {
            return Rows::default();
        };
        if self.lines.is_none() {
            let layouts = [
                &self.layouts.globals,
                &self.layouts.shadow,
                &self.layouts.matrix,
            ];
            let head = head(&self.detail);
            self.lines =
                Some(stage.lines(&self.device, &head, &self.detail, layouts, [LIGHT, DEPTH]));
        }
        let eye = shot.view.eye;
        let rows = stage.prepare(
            &self.device,
            &self.queue,
            (shot.crowd, shot.time),
            anchor,
            eye,
            |low, high| in_sight(planes, eye, (low, high)),
        );
        self.people_seen = shot.crowd.iter().any(|w| w.near);
        rows
    }

    /// Kişilerin gölgesi her karede baştan çizilir; birkaç yüz dörtgendir.
    fn people_shadows(&self, encoder: &mut wgpu::CommandEncoder, anchor: DVec3, people: &Rows) {
        let (Some(stage), Some(lines)) = (&self.stage, &self.lines) else {
            return;
        };
        for (i, cascade) in self.shadows.cascades.iter().enumerate() {
            let Some(view) = self.shadows.people.get(i) else {
                return;
            };
            let (buffer, bound) = &self.shadows.matrices[i];
            let matrix = cascade.matrix(anchor);
            self.queue.write_buffer(buffer, 0, bytes_of(&matrix));
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("kişilerin gölgesi"),
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_bind_group(2, bound, &[]);
            stage.draw_shadow(&mut pass, lines, people);
        }
    }

    fn draw_shadow(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        i: usize,
        anchor: DVec3,
        slots: &HashMap<Place, u32>,
        far: &[FarDraw],
    ) {
        let cascade = &self.shadows.cascades[i];
        let (buffer, bound) = &self.shadows.matrices[i];
        let matrix = cascade.matrix(anchor);
        self.queue.write_buffer(buffer, 0, bytes_of(&matrix));
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("gölge"),
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &self.shadows.layers[i],
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        pass.set_pipeline(&self.pipelines.shadow);
        pass.set_bind_group(1, &self.atlas_group, &[]);
        pass.set_bind_group(2, bound, &[]);
        pass.set_vertex_buffer(1, self.pieces.slice(..));
        pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
        for (place, mesh) in &self.meshes {
            let Some(vertices) = &mesh.vertices else {
                continue;
            };
            let (low, high) = mesh.bounds(*place);
            if mesh.ready.lit_quads == 0 || !cascade.touches(low, high) {
                continue;
            }
            pass.set_vertex_buffer(0, vertices.slice(..));
            let slot = slots[place];
            pass.draw_indexed(0..mesh.ready.lit_quads * 6, 0, slot..slot + 1);
        }
        for draw in far {
            let mesh = &self.far[&draw.place];
            let (low, high) = mesh.bounds(draw.place);
            if let Some(vertices) = mesh
                .vertices
                .as_ref()
                .filter(|_| cascade.touches(low, high))
            {
                let quads = &draw.quads[0];
                pass.set_vertex_buffer(0, vertices.slice(..));
                pass.draw_indexed(quads.start * 6..quads.end * 6, 0, draw.slot..draw.slot + 1);
            }
        }
    }

    /// Yakındaki saydam yüzleri uzaktan yakına dizer; kamera az kıpırdadıysa eskisi yeter.
    fn sort_clear(&mut self, shown: &[(f64, Place)], eye: DVec3) {
        for (away, place) in shown {
            if *away > SIDE * 3.5 {
                break;
            }
            let Some(mesh) = self.meshes.get_mut(place) else {
                continue;
            };
            let count = mesh.ready.clear.len();
            let near = mesh
                .order
                .as_ref()
                .is_some_and(|(_, from)| (*from - eye).length() < 1.5);
            if count < 2 || near {
                continue;
            }
            let from = (eye - corner_of(*place)).as_vec3();
            let mut order: Vec<(f32, u32)> = mesh
                .ready
                .clear
                .iter()
                .enumerate()
                .map(|(i, at)| (at.distance_squared(from), i as u32))
                .collect();
            order.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
            let indices = quad_indices(order.into_iter().map(|(_, i)| i));
            if let Some((buffer, sorted)) = &mut mesh.order {
                self.queue.write_buffer(buffer, 0, cast_slice(&indices));
                *sorted = eye;
            } else {
                let usage = wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST;
                let buffer = filled(&self.device, "saydam sıra", cast_slice(&indices), usage);
                mesh.order = Some((buffer, eye));
            }
        }
    }

    /// Işıma, ton eşleme ve kenar yumuşatma. `source`: 0 `base`, 1 `lit`.
    fn finish(&self, encoder: &mut wgpu::CommandEncoder, targets: &Targets, source: usize) {
        let mut full = |pipeline, target, bound, keep| {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("son"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: if keep {
                            wgpu::LoadOp::Load
                        } else {
                            wgpu::LoadOp::Clear(wgpu::Color::BLACK)
                        },
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &self.globals_group, &[]);
            pass.set_bind_group(1, bound, &[]);
            pass.draw(0..3, 0..1);
        };
        let lines = &self.pipelines;
        if self.detail.bloom {
            let glows = &targets.glows;
            full(
                &lines.bright,
                &glows[0],
                &targets.bright_groups[source],
                false,
            );
            for i in 1..glows.len() {
                full(
                    &lines.shrink,
                    &glows[i],
                    &targets.shrink_groups[i - 1],
                    false,
                );
            }
            for i in (1..glows.len()).rev() {
                full(&lines.grow, &glows[i - 1], &targets.grow_groups[i], true);
            }
        }
        let last = plain(&targets.last);
        if let Some(smooth) = &lines.smooth {
            full(
                &lines.tone,
                &targets.tone,
                &targets.tone_groups[source],
                false,
            );
            full(smooth, &last, &targets.smooth_group, false);
        } else {
            full(&lines.tone, &last, &targets.tone_groups[source], false);
        }
    }

    /// Kare hazırsa pikselleri verir. `wait`: en çok bu kadar bekler.
    pub fn collect(
        &mut self,
        pending: &Pending,
        wait: Option<Duration>,
    ) -> Result<Option<RgbaImage>, String> {
        let poll = match wait {
            Some(timeout) => wgpu::PollType::Wait {
                submission_index: pending.index.clone(),
                timeout: Some(timeout),
            },
            None => wgpu::PollType::Poll,
        };
        match self.device.poll(poll) {
            Ok(_) | Err(wgpu::PollError::Timeout) => {}
            Err(e) => return Err(format!("Ekran kartı yanıt vermedi: {e}")),
        }
        match pending.done.try_recv() {
            Ok(Ok(())) => {}
            Ok(Err(e)) => return Err(format!("Görüntü okunamadı: {e}")),
            Err(_) => return Ok(None),
        }
        let (width, height) = pending.size;
        let row = width as usize * 4;
        let mut pixels = Vec::with_capacity(row * height as usize);
        {
            let mapped = pending
                .buffer
                .slice(..)
                .get_mapped_range()
                .map_err(|e| format!("Görüntü okunamadı: {e}"))?;
            let padded = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as usize);
            for line in mapped.chunks_exact(padded) {
                pixels.extend_from_slice(&line[..row]);
            }
        }
        pending.buffer.unmap();
        if self
            .targets
            .as_ref()
            .is_some_and(|t| t.full == pending.size)
        {
            self.spare.push(pending.buffer.clone());
        }
        Ok(RgbaImage::from_raw(width, height, pixels))
    }
}

/// Parçanın bu bakıştan görülebilen yüz aralıkları, bitişikler birleşik. `eye` parçaya göre.
fn visible(mesh: &Mesh, eye: DVec3, away: f64, shot: &Shot) -> Vec<std::ops::Range<u32>> {
    let cut = shot.ceiling;
    let mut out: Vec<std::ops::Range<u32>> = Vec::new();
    for group in &mesh.ready.groups {
        let (low, high) = (f64::from(group.low), f64::from(group.high));
        // Kesitte arka yüzler de görünür; karanlık yüzler yalnızca kesitsiz havada atlanır.
        let facing = cut.is_some()
            || match group.face {
                0 => eye.x < SIDE + 1.0,
                1 => eye.x > -1.0,
                2 => eye.y < high,
                3 => eye.y > low,
                4 => eye.z < SIDE + 1.0,
                5 => eye.z > -1.0,
                _ => true,
            };
        let near = !group.dark || cut.is_some() || shot.glowing || away < DARK_REACH;
        if !facing || !near || cut.is_some_and(|top| low > top) {
            continue;
        }
        match out.last_mut() {
            Some(last) if last.end == group.quads.start => last.end = group.quads.end,
            _ => out.push(group.quads.clone()),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use naga::{back, front, valid};

    use super::*;
    use crate::detail::LEVELS;

    /// Her kalite basamağının gölgelendiricisi geçerli ve DX12 ile Metal diline çevriliyor.
    #[test]
    fn shaders_translate_for_windows_and_mac() {
        for detail in &LEVELS {
            for (name, source) in sources(detail)
                .into_iter()
                .chain(crowd::sources(&head(detail)).into_iter().flatten())
            {
                let module = front::wgsl::parse_str(&source)
                    .unwrap_or_else(|e| panic!("{name}: {}", e.emit_to_string(&source)));
                let info = valid::Validator::new(
                    valid::ValidationFlags::all(),
                    valid::Capabilities::MULTISAMPLED_SHADING,
                )
                .validate(&module)
                .unwrap_or_else(|e| panic!("{name}: {}", e.emit_to_string(&source)));
                let mut hlsl = String::new();
                back::hlsl::Writer::new(&mut hlsl, &Default::default(), &Default::default())
                    .write(&module, &info, None)
                    .unwrap_or_else(|e| panic!("{name} HLSL: {e}"));
                back::msl::write_string(&module, &info, &Default::default(), &Default::default())
                    .unwrap_or_else(|e| panic!("{name} MSL: {e}"));
                if let Some(folder) = std::env::var_os("SLICE_3D_HLSL") {
                    let file = format!("{name}-{:?}.hlsl", detail.level);
                    std::fs::write(std::path::Path::new(&folder).join(file), hlsl).unwrap();
                }
            }
        }
    }
}
