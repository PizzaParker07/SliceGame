struct Globals {
    view_proj: mat4x4<f32>,
    inv_view_proj: mat4x4<f32>,
    light_proj: mat4x4<f32>,
    eye: vec4<f32>,        // xyz kamera, w zaman (sn)
    sun_dir: vec4<f32>,    // güneşe doğru, w güç
    sun_color: vec4<f32>,
    sky_color: vec4<f32>,  // ortam ışığı
    void_color: vec4<f32>, // haritanın dışındaki zemin (arayüzle aynı renk)
    fade: vec4<f32>,       // x: solma başlangıcı, y: solma sonu
};

@group(0) @binding(0) var<uniform> g: Globals;
@group(1) @binding(0) var shadow_map: texture_depth_2d;
@group(1) @binding(1) var shadow_sampler: sampler_comparison;

struct VertexIn {
    @location(0) pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec3<f32>,
    @location(3) i_pos_yaw: vec4<f32>,
    @location(4) i_scale_glow: vec4<f32>,
    @location(5) i_color: vec4<f32>,
};

struct VertexOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec3<f32>,
    @location(3) glow: f32,
};

fn place(v: VertexIn) -> vec3<f32> {
    let s = sin(v.i_pos_yaw.w);
    let c = cos(v.i_pos_yaw.w);
    let p = v.pos * v.i_scale_glow.xyz;
    return vec3(c * p.x + s * p.z, p.y, -s * p.x + c * p.z) + v.i_pos_yaw.xyz;
}

@vertex
fn vs_mesh(v: VertexIn) -> VertexOut {
    let s = sin(v.i_pos_yaw.w);
    let c = cos(v.i_pos_yaw.w);
    let n = normalize(v.normal / v.i_scale_glow.xyz);
    var out: VertexOut;
    out.world = place(v);
    out.clip = g.view_proj * vec4(out.world, 1.0);
    out.normal = vec3(c * n.x + s * n.z, n.y, -s * n.x + c * n.z);
    out.color = v.color * v.i_color.rgb;
    out.glow = v.i_scale_glow.w;
    return out;
}

@vertex
fn vs_shadow(v: VertexIn) -> @builtin(position) vec4<f32> {
    return g.light_proj * vec4(place(v), 1.0);
}

fn shadow(world: vec3<f32>, normal: vec3<f32>) -> f32 {
    let p = g.light_proj * vec4(world + normal * 0.25, 1.0);
    let uv = vec2(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    let texel = 1.0 / 2048.0;
    var lit = 0.0;
    for (var x = -1; x <= 1; x++) {
        for (var y = -1; y <= 1; y++) {
            lit += textureSampleCompareLevel(
                shadow_map, shadow_sampler, uv + vec2(f32(x), f32(y)) * texel, p.z - 0.0012);
        }
    }
    let inside = all(uv > vec2(0.0)) && all(uv < vec2(1.0)) && p.z < 1.0;
    return select(1.0, lit / 9.0, inside);
}

fn fade_to_void(color: vec3<f32>, world: vec3<f32>) -> vec3<f32> {
    let t = smoothstep(g.fade.x, g.fade.y, length(world.xz));
    return mix(color, g.void_color.rgb, t);
}

// Doğrusal ışıktan ekrana: hafif bir ACES eğrisi ve sRGB. GPUI dokuyu sRGB olmayan
// Rgba8Unorm olarak bekliyor, bu yüzden dönüşümü burada yapıyoruz.
fn to_screen(c: vec3<f32>) -> vec3<f32> {
    let m = clamp((c * (2.51 * c + 0.03)) / (c * (2.43 * c + 0.59) + 0.14), vec3(0.0), vec3(1.0));
    return pow(m, vec3(1.0 / 2.2));
}

@fragment
fn fs_mesh(v: VertexOut) -> @location(0) vec4<f32> {
    let n = normalize(v.normal);
    let ndl = max(dot(n, g.sun_dir.xyz), 0.0);
    let sun = g.sun_color.rgb * g.sun_dir.w * ndl * shadow(v.world, n);
    let sky = g.sky_color.rgb * (0.62 + 0.38 * n.y);
    let bounce = vec3(0.10, 0.08, 0.06) * max(-n.y * 0.5 + 0.5, 0.0) * g.sun_dir.w;
    var color = v.color * (sun + sky + bounce) + v.color * v.glow;
    return vec4(to_screen(fade_to_void(color, v.world)), 1.0);
}

struct WaterOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
};

@vertex
fn vs_water(@builtin(vertex_index) i: u32) -> WaterOut {
    var corner = array(vec2(-1.0, -1.0), vec2(1.0, -1.0), vec2(1.0, 1.0),
                       vec2(-1.0, -1.0), vec2(1.0, 1.0), vec2(-1.0, 1.0));
    var out: WaterOut;
    let p = corner[i] * g.fade.y * 1.05;
    out.world = vec3(p.x, 0.0, p.y);
    out.clip = g.view_proj * vec4(out.world, 1.0);
    return out;
}

fn wave(p: vec2<f32>, t: f32) -> vec2<f32> {
    let a = cos(p.x * 0.55 + p.y * 0.21 + t * 0.9) * vec2(0.55, 0.21);
    let b = cos(p.x * -0.33 + p.y * 0.71 + t * 1.3) * vec2(-0.33, 0.71);
    let c = cos(p.x * 1.31 + p.y * 1.13 - t * 1.7) * vec2(0.80, 0.70);
    return (a + b + c) * 0.055;
}

@fragment
fn fs_water(v: WaterOut) -> @location(0) vec4<f32> {
    let to_eye = g.eye.xyz - v.world;
    let calm = clamp(140.0 / length(to_eye), 0.15, 1.0);
    let slope = wave(v.world.xz, g.eye.w) * calm;
    let n = normalize(vec3(-slope.x, 1.0, -slope.y));
    let view = normalize(to_eye);
    let fresnel = pow(1.0 - max(dot(n, view), 0.0), 4.0);
    let half_dir = normalize(view + g.sun_dir.xyz);
    let glint = pow(max(dot(n, half_dir), 0.0), 220.0) * g.sun_dir.w;
    let lit = shadow(v.world, vec3(0.0, 1.0, 0.0));
    let deep = vec3(0.010, 0.085, 0.115) * (0.35 + 0.65 * g.sun_dir.w);
    var color = deep + g.sky_color.rgb * fresnel * 0.55 + g.sun_color.rgb * glint * 0.9 * lit;
    let fade = smoothstep(g.fade.x, g.fade.y, length(v.world.xz));
    color = mix(color, g.void_color.rgb, fade);
    return vec4(to_screen(color), mix(0.72, 1.0, max(fade, fresnel * 0.6)));
}

struct SkyOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_sky(@builtin(vertex_index) i: u32) -> SkyOut {
    let uv = vec2(f32((i << 1u) & 2u), f32(i & 2u));
    var out: SkyOut;
    out.clip = vec4(uv * 2.0 - 1.0, 1.0, 1.0);
    out.uv = uv;
    return out;
}

@fragment
fn fs_sky(v: SkyOut) -> @location(0) vec4<f32> {
    return vec4(to_screen(g.void_color.rgb), 1.0);
}
