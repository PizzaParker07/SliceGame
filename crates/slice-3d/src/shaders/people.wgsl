// Oyuncular: ışığı (rengi `painted` verir: `people_paint` ya da `human_paint`), bloğun arkasında kalan yarı saydam hâlleri ve seçili çizgisi.

@group(1) @binding(0) var skins: texture_2d_array<f32>;
@group(1) @binding(1) var skin_sampler: sampler;

struct PersonOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) at: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) @interpolate(perspective, centroid) detail: vec4<f32>,
    @location(3) @interpolate(flat, either) look: vec4<f32>,
    @location(4) @interpolate(flat, either) shown: f32,
    @location(5) @interpolate(flat, either) wear: vec4<u32>,
    @location(6) @interpolate(flat, either) kit: vec4<u32>,
};

fn placed(j: Joint, grow: f32) -> PersonOut {
    let p = posed(j, grow);
    var out: PersonOut;
    out.at = p.at;
    out.clip = g.view_proj * vec4(p.at, 1.0);
    out.normal = p.normal;
    out.detail = detail_of(j);
    out.wear = wear_of(j);
    out.kit = kit_of(j);
    out.look = j.look;
    out.shown = j.pose.z;
    return out;
}

@vertex
fn vs_person(j: Joint) -> PersonOut {
    return placed(j, 0.0);
}

@vertex
fn vs_halo(j: Joint) -> PersonOut {
    // Çizgi uzakta da birkaç ekran pikseli kalınlığında kalsın.
    let away = length(j.place.xyz - g.eye.xyz) * g.base.w;
    return placed(j, 0.30 + away * 1.042 * g.screen.w * 1.4 / PIXEL);
}

fn scattered(pixel: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(floor(pixel), vec2(0.06711056, 0.00583715))));
}

@fragment
fn fs_person(v: PersonOut) -> @location(0) vec4<f32> {
    let texel = painted(v);
    if texel.a < 0.5 || v.at.y > g.offset.w || scattered(v.clip.xy) >= v.shown {
        discard;
    }
    let n = normalize(v.normal);
    let sky = v.look.y * v.look.y * (0.4 + 0.6 * v.look.y);
    let open = smoothstep(0.35, 0.8, v.look.y);
    let facing = max(dot(n, g.light.xyz), 0.0);
    var direct = 0.0;
    if facing * open > 0.0 {
        direct = facing * open * still_shadow(v.at, n);
    }
    // Kişi bulunsun diye gölgede bloklardan bir parça açık durur.
    let dome = g.ambient.rgb * (0.74 + 0.26 * n.y);
    let bounce = g.light_color.rgb * vec3(0.060, 0.052, 0.040) * (0.75 - 0.45 * n.y) * max(g.light.y, 0.0);
    let flame = torch(v.look.z);
    let warm = mix(vec3(1.0, 0.36, 0.10), vec3(1.0, 0.66, 0.36), flame);
    let light = g.light_color.rgb * direct + (dome + bounce) * sky + g.base.rgb + vec3(0.030)
        + warm * flame * 2.1 * g.light_color.w;
    let color = texel.rgb * light * (1.0 + 0.25 * v.look.w);
    return vec4(hazed(color, v.at, 0.0), 1.0);
}

// Bloğun arkasında kalan kişi: düz, açık bir siluet. Uzuvlar üst üste binince koyulaşmaz, çünkü
// hepsi aynı örnekleri (ya da pikselleri) boyar.
@fragment
fn fs_ghost(v: PersonOut) -> @location(0) vec4<f32> {
    let away = length(v.at - g.eye.xyz) * g.base.w;
    let near = 1.0 - smoothstep(260.0, 420.0, away);
    let share = v.shown * near;
    if share < 0.5 || v.at.y > g.offset.w || in_ground(v) {
        discard;
    }
    if !COVERAGE && (u32(v.clip.x) + u32(v.clip.y)) % 2u == 0u {
        discard;
    }
    let view = normalize(g.eye.xyz - v.at);
    let form = 0.72 + 0.28 * abs(dot(normalize(v.normal), view));
    let bright = 0.55 + 1.6 * luma(g.ambient.rgb);
    let tone = mix(vec3(0.62, 0.86, 1.10), vec3(1.15, 1.05, 0.62), v.look.w);
    return vec4(tone * bright * form, 0.5);
}

@fragment
fn fs_halo(v: PersonOut) -> @location(0) vec4<f32> {
    if v.at.y > g.offset.w || scattered(v.clip.xy) >= v.shown {
        discard;
    }
    return vec4(vec3(2.1, 2.0, 1.55) / g.glow.w, 1.0);
}
