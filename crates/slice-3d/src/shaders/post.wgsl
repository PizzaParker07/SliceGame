// Son işlemler: ışıma, ton eşleme, kenar yumuşatma.

@group(1) @binding(0) var first: texture_2d<f32>;
@group(1) @binding(1) var second: texture_2d<f32>;
@group(1) @binding(2) var smooth_sampler: sampler;

struct FullOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_full(@builtin(vertex_index) i: u32) -> FullOut {
    let uv = vec2(f32((i << 1u) & 2u), f32(i & 2u));
    var out: FullOut;
    out.clip = vec4(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    out.uv = uv;
    return out;
}

fn tap(uv: vec2<f32>) -> vec3<f32> {
    return textureSampleLevel(first, smooth_sampler, uv, 0.0).rgb;
}

fn shrink(uv: vec2<f32>) -> vec3<f32> {
    let t = 1.0 / vec2<f32>(textureDimensions(first));
    var sum = tap(uv) * 4.0;
    sum += tap(uv + vec2(-t.x, -t.y)) + tap(uv + vec2(t.x, -t.y));
    sum += tap(uv + vec2(-t.x, t.y)) + tap(uv + vec2(t.x, t.y));
    return sum / 8.0;
}

// Yalnızca gerçekten parlak yerler ışır; tek parlak piksel titremesin diye tavanı var.
@fragment
fn fs_bright(v: FullOut) -> @location(0) vec4<f32> {
    let c = min(shrink(v.uv), vec3(24.0));
    let l = max(max(c.r, c.g), c.b) * g.glow.w;
    let knee = clamp(l - 1.2, 0.0, 1.0);
    return vec4(c * max(knee * knee * 0.5, l - 1.7) / max(l, 0.001), 1.0);
}

@fragment
fn fs_shrink(v: FullOut) -> @location(0) vec4<f32> {
    return vec4(shrink(v.uv), 1.0);
}

@fragment
fn fs_grow(v: FullOut) -> @location(0) vec4<f32> {
    let t = 0.75 / vec2<f32>(textureDimensions(first));
    var sum = tap(v.uv + vec2(-2.0 * t.x, 0.0)) + tap(v.uv + vec2(2.0 * t.x, 0.0));
    sum += tap(v.uv + vec2(0.0, -2.0 * t.y)) + tap(v.uv + vec2(0.0, 2.0 * t.y));
    sum += 2.0 * (tap(v.uv + vec2(-t.x, -t.y)) + tap(v.uv + vec2(t.x, -t.y)));
    sum += 2.0 * (tap(v.uv + vec2(-t.x, t.y)) + tap(v.uv + vec2(t.x, t.y)));
    return vec4(sum / 12.0, 1.0);
}

// ACES'in Stephen Hill uyarlaması: parlak yerler yumuşakça beyaza açılır.
fn film(c: vec3<f32>) -> vec3<f32> {
    let into = mat3x3(vec3(0.59719, 0.07600, 0.02840), vec3(0.35458, 0.90834, 0.13383), vec3(0.04823, 0.01566, 0.83777));
    let back = mat3x3(vec3(1.60475, -0.10208, -0.00327), vec3(-0.53108, 1.10813, -0.07276), vec3(-0.07367, -0.00605, 1.07602));
    let v = into * c;
    let a = v * (v + 0.0245786) - 0.000090537;
    let b = v * (0.983729 * v + 0.4329510) + 0.238081;
    return clamp(back * (a / b), vec3(0.0), vec3(1.0));
}

// Khronos'un "PBR Neutral" eğrisi: olağan ışıkta dokunun kendi rengini verir, yalnızca
// parlak yerleri sıkıştırıp beyaza açar.
fn neutral(c_in: vec3<f32>) -> vec3<f32> {
    let low = min(c_in.r, min(c_in.g, c_in.b));
    let toe = select(0.04, low - 6.25 * low * low, low < 0.08);
    let c = c_in - toe;
    let peak = max(c.r, max(c.g, c.b));
    let start = 0.76;
    if peak < start {
        return c;
    }
    let d = 1.0 - start;
    let squeezed = 1.0 - d * d / (peak + d - start);
    let pale = 1.0 - 1.0 / (0.15 * (peak - squeezed) + 1.0);
    return mix(c * squeezed / peak, vec3(squeezed), pale);
}

fn encode(c: vec3<f32>) -> vec3<f32> {
    return select(1.055 * pow(max(c, vec3(1.0e-5)), vec3(1.0 / 2.4)) - 0.055, c * 12.92, c <= vec3(0.0031308));
}

@fragment
fn fs_tone(v: FullOut) -> @location(0) vec4<f32> {
    var color = tap(v.uv);
    color += textureSampleLevel(second, smooth_sampler, v.uv, 0.0).rgb * BLOOM;
    let off = v.uv - 0.5;
    color *= g.glow.w * (1.0 - dot(off, off) * 0.28);
    // Karanlıkta göz rengi az görür: ışığın ulaşmadığı yerler maviye solar.
    let l = luma(color);
    let dim = g.ambient.w * (1.0 - smoothstep(0.04, 0.40, l)) * 0.72;
    color = mix(color, l * vec3(0.62, 0.90, 1.75), dim);
    // Lav ve güneş gibi gerçekten parlak yerlerde film eğrisi: turuncu pembeye değil sarıya açılır.
    let bright = max(color.r, max(color.g, color.b)) * 0.45;
    color = mix(neutral(color * 0.45), film(color * 0.85), mix(0.15, 0.9, smoothstep(0.9, 2.6, bright)));
    color = max(mix(vec3(luma(color)), color, 0.97), vec3(0.0));
    let grain = (hash2(v.clip.xy) - 0.5) / 255.0;
    let out = encode(color) + grain;
    // Saydamlık kanalı kenar yumuşatma için parlaklığı taşır.
    return vec4(out, select(1.0, luma(out), SMOOTH == 1));
}

fn edge_tap(uv: vec2<f32>) -> vec4<f32> {
    return textureSampleLevel(first, smooth_sampler, uv, 0.0);
}

// Kenar yumuşatma (FXAA'nın kısa biçimi) ve gerekiyorsa büyütme.
@fragment
fn fs_smooth(v: FullOut) -> @location(0) vec4<f32> {
    let t = 1.0 / vec2<f32>(textureDimensions(first));
    let nw = edge_tap(v.uv + vec2(-0.5, -0.5) * t).a;
    let ne = edge_tap(v.uv + vec2(0.5, -0.5) * t).a;
    let sw = edge_tap(v.uv + vec2(-0.5, 0.5) * t).a;
    let se = edge_tap(v.uv + vec2(0.5, 0.5) * t).a;
    let mid = edge_tap(v.uv);
    let low = min(mid.a, min(min(nw, ne), min(sw, se)));
    let high = max(mid.a, max(max(nw, ne), max(sw, se)));
    if high - low < max(0.035, high * 0.125) {
        return vec4(mid.rgb, 1.0);
    }
    var dir = vec2((sw + se) - (nw + ne), (nw + sw) - (ne + se));
    let soft = max((nw + ne + sw + se) * 0.03, 0.0078);
    dir = clamp(dir / (min(abs(dir.x), abs(dir.y)) + soft), vec2(-8.0), vec2(8.0)) * t;
    let a = 0.5 * (edge_tap(v.uv - dir / 6.0) + edge_tap(v.uv + dir / 6.0));
    let b = a * 0.5 + 0.25 * (edge_tap(v.uv - dir * 0.5) + edge_tap(v.uv + dir * 0.5));
    if b.a < low || b.a > high {
        return vec4(a.rgb, 1.0);
    }
    return vec4(b.rgb, 1.0);
}
