// Ortak: karenin değerleri, gök ve sis. Konumlar kameraya yakın bir çapaya göredir.

struct Globals {
    view_proj: mat4x4<f32>,
    inv_view_proj: mat4x4<f32>,
    shadow: array<mat4x4<f32>, 4>,
    shadow_texel: vec4<f32>,  // her basamakta bir gölge pikselinin blok boyu
    eye: vec4<f32>,           // w zaman (sn)
    forward: vec4<f32>,       // w yakın düzlem
    light: vec4<f32>,         // güneşe ya da aya doğru, w gölge gücü
    light_color: vec4<f32>,   // w meşale gücü
    sun: vec4<f32>,           // gökteki güneş, w yıldızlar
    zenith: vec4<f32>,        // w bulutlar
    horizon: vec4<f32>,       // w sis yoğunluğu
    glow: vec4<f32>,          // w pozlama
    ambient: vec4<f32>,       // w gece
    base: vec4<f32>,          // w görünen alanın büyüklük çarpanı
    edge: vec4<f32>,          // xz odak, z erime başı, w erime sonu
    offset: vec4<f32>,        // xyz çapanın dünyadaki yeri (256'ya göre kalan), w tavan
    screen: vec4<f32>,        // çizim boyutu ve tersi
};

@group(0) @binding(0) var<uniform> g: Globals;

fn luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3(0.2126, 0.7152, 0.0722));
}

fn hash2(p: vec2<f32>) -> f32 {
    var q = fract(vec3(p.x, p.y, p.x) * 0.1031);
    q += dot(q, q.yzx + 33.33);
    return fract((q.x + q.y) * q.z);
}

fn noise2(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    return mix(mix(hash2(i), hash2(i + vec2(1.0, 0.0)), u.x),
               mix(hash2(i + vec2(0.0, 1.0)), hash2(i + vec2(1.0, 1.0)), u.x), u.y);
}

// Çapa 256 blokta bir yinelenen yere göre olduğundan gürültü de orada başa sarar.
fn ground_noise(p: vec2<f32>, per_block: f32) -> f32 {
    let period = 256.0 * per_block;
    let q = p * per_block;
    let i = floor(q);
    let f = q - i;
    let u = f * f * (3.0 - 2.0 * f);
    let a = i - period * floor(i / period);
    let b = (i + 1.0) - period * floor((i + 1.0) / period);
    return mix(mix(hash2(a), hash2(vec2(b.x, a.y)), u.x),
               mix(hash2(vec2(a.x, b.y)), hash2(b), u.x), u.y);
}

// Pikselden küçük desen söner: uzakta karıncalanmaz.
fn kept(per_block: f32, pixel: f32) -> f32 {
    return 1.0 - smoothstep(0.35, 1.0, pixel * per_block);
}


fn torch(level: f32) -> f32 {
    // Kaynağa yakın hızla parlayan, uzakta yumuşakça sönen eğri.
    let l = clamp(level, 0.0, 1.0);
    return l * l * (0.35 + 0.65 * l * l) * 1.15;
}

// Güneşsiz, bulutsuz gök. Sis de buna erir, böylece ufukta çizgi olmaz.
fn air(dir: vec3<f32>) -> vec3<f32> {
    let h = max(dir.y, 0.0);
    let low = pow(1.0 - h, 5.0);
    var color = mix(g.zenith.rgb, g.horizon.rgb, mix(pow(1.0 - h, 2.6), low, 0.35));
    let to_sun = max(dot(dir, g.sun.xyz), 0.0);
    let near = pow(to_sun, 5.0) * 0.34 + pow(to_sun, 40.0) * 0.36;
    color += g.glow.rgb * near * (0.25 + 0.75 * low);
    return color;
}

fn haze_amount(at: vec3<f32>) -> f32 {
    let to = at - g.eye.xyz;
    let away = length(to);
    // Pus yere yakındır: aşağı bakarken daha az havanın içinden geçilir.
    let down = abs(to.y) / max(away, 0.001);
    let thick = away * g.base.w * g.horizon.w * (1.0 - 0.62 * down);
    let far = 1.0 - exp(-thick * sqrt(thick) * 2.2);
    let edge = smoothstep(g.edge.z, g.edge.w, length(at.xz - g.edge.xy));
    return max(far, edge);
}

fn hazed(color: vec3<f32>, at: vec3<f32>, extra: f32) -> vec3<f32> {
    let dir = normalize(at - g.eye.xyz);
    return mix(color, air(dir), max(haze_amount(at), extra));
}
