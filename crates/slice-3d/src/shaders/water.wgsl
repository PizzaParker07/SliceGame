// Su ve saydam bloklar. Arkadaki görüntüyü ve derinliği okuyup kırar, yansıtır.

@group(1) @binding(0) var atlas: texture_2d<f32>;
@group(1) @binding(1) var atlas_sampler: sampler;
@group(3) @binding(0) var behind: texture_2d<f32>;
@group(3) @binding(1) var depth_map: DepthMap;
@group(3) @binding(2) var smooth_sampler: sampler;

struct ClearOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) at: vec3<f32>,
    @location(1) @interpolate(perspective, centroid) uv: vec2<f32>,
    @location(2) tint: vec3<f32>,
    @location(3) @interpolate(perspective, centroid) light: vec3<f32>,
    @location(4) @interpolate(flat, either) face: u32,
    @location(5) @interpolate(flat, either) water: u32,
    @location(6) @interpolate(flat, either) fade: f32,
    @location(7) @interpolate(flat, either) sea: f32,
};

@vertex
fn vs_clear(@location(0) word: vec4<u32>, @location(1) piece: vec4<f32>, @location(2) sheets: vec4<f32>) -> ClearOut {
    let c = unpack(word);
    var out: ClearOut;
    out.at = c.at + piece.xyz;
    // Pikselin onda biri kadar: ekler kapanır, gözle görülmez.
    out.at += c.outward * length(out.at - g.eye.xyz) * g.base.w * 0.00012;
    out.clip = g.view_proj * vec4(out.at, 1.0);
    out.uv = c.uv;
    out.tint = pow(c.tint, vec3(2.2));
    out.light = vec3(c.sky, c.lamp, c.ao);
    out.face = c.face;
    // Örücü türü yazmadıysa biyom renginden anlaşılır: buz ve cam boyanmaz.
    out.water = select(0u, 1u, c.kind == 1u || (c.kind == 0u && any(c.tint < vec3(0.99))));
    out.fade = piece.w;
    out.sea = select(0.0, 1.0, sheets.y >= 0.0);
    return out;
}

// Bakış yönündeki uzaklık. Derinlik terstir: yakın / uzaklık.
fn deep_at(uv: vec2<f32>) -> f32 {
    let size = vec2<i32>(textureDimensions(depth_map));
    let p = clamp(vec2<i32>(uv * vec2<f32>(size)), vec2(0), size - 1);
    return g.forward.w / max(textureLoad(depth_map, p, 0), 1.0e-6);
}

fn screen_uv(clip: vec4<f32>) -> vec2<f32> {
    return vec2(clip.x / clip.w * 0.5 + 0.5, 0.5 - clip.y / clip.w * 0.5);
}

// 256 blokta bir yinelenen dalgalar: çapa değişince sıçramaz.
// `blur`: bir pikselin su üstündeki boyu. Dalga birkaç pikselden darsa söner, yoksa uzakta
// çizgi deseni (moire) olur.
fn ripple(p: vec2<f32>, k: vec2<f32>, speed: f32, height: f32, blur: f32) -> vec2<f32> {
    let w = k * 0.0245436926;
    let kept = 1.0 - smoothstep(0.10, 0.34, blur * length(k) / 256.0);
    return w * cos(dot(p, w) + g.eye.w * speed) * height * kept;
}

fn slope(p: vec2<f32>, blur: f32) -> vec2<f32> {
    var s = ripple(p, vec2(19.0, 8.0), 0.9, 0.050, blur);
    s += ripple(p, vec2(-13.0, 27.0), 1.2, 0.036, blur);
    s += ripple(p, vec2(47.0, -31.0), 1.7, 0.017, blur);
    s += ripple(p, vec2(-39.0, -66.0), 2.1, 0.0125, blur);
    s += ripple(p, vec2(108.0, 61.0), 2.9, 0.0060, blur);
    s += ripple(p, vec2(-91.0, 117.0), 3.3, 0.0050, blur);
    return s;
}

// Açık deniz (Rust arazisi): küçük dalgaların altında ağır, uzun dalgalar.
fn swell(p: vec2<f32>, blur: f32) -> vec2<f32> {
    var s = ripple(p, vec2(5.0, 3.0), 0.55, 0.42, blur);
    s += ripple(p, vec2(-4.0, 7.0), 0.70, 0.26, blur);
    s += ripple(p, vec2(11.0, -5.0), 0.85, 0.13, blur);
    s += ripple(p, vec2(-9.0, -17.0), 1.05, 0.075, blur);
    return s;
}

// Kıyıya vuran köpük: kıyıda dolu bir çizgi, açığında kıyıya yürüyen ince şeritler.
// `depth`: suyun dik derinliği, `pixel`: bir pikselin su üstündeki boyu.
fn foam(p: vec2<f32>, depth: f32, pixel: f32) -> f32 {
    if depth > 3.2 {
        return 0.0;
    }
    let t = g.eye.w;
    let drift = p + vec2(0.35 * t, -0.22 * t);
    let broad = ground_noise(p + vec2(-0.10 * t, 0.07 * t), 0.125);
    let lace = ground_noise(drift, 1.0) * 0.5 + ground_noise(drift + 31.0, 3.0) * 0.32
        + ground_noise(drift - 17.0, 9.0) * 0.18;
    let holes = mix(0.5, lace, kept(1.0, pixel));
    let edge = 1.0 - smoothstep(0.05, 0.40 + 0.45 * broad, depth);
    let phase = depth * 0.62 + t * 0.055 + broad * 0.9;
    let band = smoothstep(0.80, 0.97, fract(phase)) * (1.0 - smoothstep(1.1, 3.1, depth));
    return clamp(edge * smoothstep(0.36, 0.60, holes + edge * 0.16)
        + band * smoothstep(0.42, 0.66, holes) * 0.75, 0.0, 1.0);
}

fn mirror(at: vec3<f32>, dir: vec3<f32>, jitter: f32) -> vec3<f32> {
    let open = air(vec3(dir.x, max(dir.y, 0.02), dir.z));
    if STEPS == 0 {
        return open;
    }
    let ahead = dot(at - g.eye.xyz, g.forward.xyz);
    let reach = clamp(ahead * 1.3, 12.0, 220.0);
    var low = 0.0;
    var high = -1.0;
    for (var i = 1; i <= STEPS; i++) {
        let t = (f32(i) - jitter * 0.5) / f32(STEPS);
        let far = reach * t * t;
        let p = at + dir * far;
        let clip = g.view_proj * vec4(p, 1.0);
        let uv = screen_uv(clip);
        if clip.w <= g.forward.w || any(uv < vec2(0.0)) || any(uv > vec2(1.0)) {
            break;
        }
        let gap = clip.w - deep_at(uv);
        if gap > 0.0 {
            if gap < 2.5 + (far - low) * 1.5 {
                high = far;
            }
            break;
        }
        low = far;
    }
    if high < 0.0 {
        return open;
    }
    for (var i = 0; i < 5; i++) {
        let mid = 0.5 * (low + high);
        let clip = g.view_proj * vec4(at + dir * mid, 1.0);
        if clip.w > deep_at(screen_uv(clip)) {
            high = mid;
        } else {
            low = mid;
        }
    }
    let uv = screen_uv(g.view_proj * vec4(at + dir * high, 1.0));
    let rim = min(min(uv.x, 1.0 - uv.x) * 8.0, min(uv.y, 1.0 - uv.y) * 8.0);
    let color = textureSampleLevel(behind, smooth_sampler, uv, 0.0).rgb;
    return mix(open, color, clamp(rim, 0.0, 1.0) * smoothstep(1.0, 0.75, high / reach));
}

@fragment
fn fs_clear(in: ClearOut) -> @location(0) vec4<f32> {
    var v = in;
    v.light = clamp(v.light, vec3(0.0), vec3(1.0));
    let texel = textureSampleBias(atlas, atlas_sampler, v.uv / vec2<f32>(textureDimensions(atlas)), -0.6);
    if v.at.y > g.offset.w || dissolved(v.fade, v.clip.xy) {
        discard;
    }
    let to_eye = g.eye.xyz - v.at;
    let away = length(to_eye);
    let view = to_eye / away;
    let flat_n = normal_of(v.face);
    // Uzaktaki saydam yüzler sıralanmaz; arkası dönük olanlar öndekinin üstüne boyanmasın.
    if away > 60.0 && dot(flat_n, view) < 0.0 && v.face != 6u {
        discard;
    }
    let sky = v.light.x * v.light.x;
    let flame = v.light.y * v.light.y * v.light.y;
    let lamp = vec3(1.0, 0.60, 0.30) * flame * 1.8 * g.light_color.w;
    let lit = shadow(v.at, flat_n) * smoothstep(0.35, 0.8, v.light.x);
    let uv = v.clip.xy * g.screen.zw;
    let half_dir = normalize(view + g.light.xyz);

    if v.water == 0u {
        // Cam ve buz: dokusu kadar örter, eğik bakışta parlar.
        let albedo = texel.rgb * v.tint;
        let facing = max(dot(flat_n, g.light.xyz), 0.0);
        let light = g.light_color.rgb * facing * lit + g.ambient.rgb * sky + g.base.rgb + lamp;
        let edge = pow(1.0 - abs(dot(view, flat_n)), 4.0);
        let back = textureSampleLevel(behind, smooth_sampler, uv, 0.0).rgb;
        let shine = air(reflect(-view, flat_n)) * sky * edge * 0.55;
        let color = albedo * light * texel.a + shine;
        let through = (1.0 - texel.a) * (1.0 - edge * 0.5);
        let hazy = hazed(color + back * through * mix(vec3(1.0), albedo, texel.a * 0.6), v.at, 1.0 - shown(v.fade));
        return vec4(hazy, 1.0);
    }

    var n = flat_n;
    if v.face == 3u || v.face == 2u {
        let pixel = away * g.base.w * 1.042 * g.screen.w;
        let blur = pixel / max(abs(view.y), 0.02);
        var s = slope(v.at.xz + g.offset.xz, blur);
        if v.sea > 0.0 {
            s += swell(v.at.xz + g.offset.xz, blur);
        }
        n = normalize(vec3(-s.x, flat_n.y, -s.y));
    }
    // Kırılma: dalga ne kadar eğikse arkası o kadar kayar; öndeki nesneler suya bulaşmaz.
    // Bakış yönündeki uzaklık; `clip.w` parça gölgelendiricisinde bunun tersidir.
    let here = dot(-to_eye, g.forward.xyz);
    let plain = max(deep_at(uv) - here, 0.0);
    let bend = n.xz * vec2(1.0, 1.0) * clamp(plain * 0.25, 0.0, 1.0) * 0.9 / (1.0 + here * 0.03);
    var through_uv = clamp(uv + vec2(bend.x, bend.y) * 0.22, vec2(0.001), vec2(0.999));
    var depth = deep_at(through_uv) - here;
    if depth < 0.0 {
        through_uv = uv;
        depth = plain;
    }
    // Işın boyunca suyun kalınlığı; tepeden bakışta dibin derinliğidir.
    let slant = away / max(here, 0.001);
    // Uzak parçanın tabanı suyun hemen altındadır; derin su gibi görünsün.
    // Rust arazisinin dibi uzakta da gerçektir.
    let distant = v.fade >= 4.0 && v.sea == 0.0;
    var thick = select(min(depth * slant, 60.0), 12.0, distant);
    // Suyun dik derinliği. Deniz dibi 9 metrede kesilir; oraya yaklaşınca dip kaybolsun.
    let sound = plain * slant * abs(view.y);
    thick += v.sea * smoothstep(3.0, 9.0, sound) * 26.0;

    let hue = v.tint / max(max(v.tint.r, v.tint.g), max(v.tint.b, 0.01));
    let absorb = (vec3(1.06, 1.02, 1.03) - hue * vec3(0.80, 0.90, 0.95)) * mix(0.30, 0.21, v.sea) + mix(0.085, 0.012, v.sea);
    let clear = exp(-absorb * thick);
    let day = g.light_color.rgb * max(g.light.y, 0.0) * mix(0.45, 1.0, lit) + g.ambient.rgb;
    let body = (hue * vec3(0.16, 0.30, 0.22) + vec3(0.004, 0.066, 0.050)) * (day * sky * 0.42 + g.base.rgb + lamp * 0.35);
    let seen = textureSampleLevel(behind, smooth_sampler, through_uv, 0.0).rgb;
    let bed = select(seen, day * sky * vec3(0.018, 0.040, 0.085), distant);
    var color = bed * clear + body * (1.0 - clear);

    // Dalgalı deniz ufukta ayna olmaz: seçilemeyen dalgalar bakışı ortalamada dikleştirir.
    let steep = max(dot(n, view), 0.0);
    let grazing = max(1.0 - mix(steep, sqrt(steep * steep + 0.022), v.sea), 0.0);
    let fresnel = 0.02 + 0.98 * pow(grazing, 5.0);
    var bounce = reflect(-view, n);
    bounce.y = abs(bounce.y);
    let jitter = fract(52.9829189 * fract(dot(v.clip.xy, vec2(0.06711056, 0.00583715))));
    let image = mirror(v.at, bounce, jitter) * mix(0.12, 1.0, sky);
    color = mix(color, image, fresnel);
    let glint = pow(max(dot(n, half_dir), 0.0), 420.0) * 5.0 + pow(max(dot(n, half_dir), 0.0), 60.0) * 0.10;
    color += g.light_color.rgb * glint * lit * g.light.w;
    // Kıyıda ince, açık bir çizgi.
    let shore = (1.0 - smoothstep(0.0, 0.55, plain * slant * abs(view.y))) * smoothstep(0.0, 1.0, flat_n.y);
    color += day * sky * 0.075 * select(shore, 0.0, distant || v.sea > 0.0);
    if v.sea > 0.0 && v.face == 3u {
        let pixel = away * g.base.w * 1.042 * g.screen.w;
        let white = foam(v.at.xz + g.offset.xz, sound, pixel);
        color = mix(color, day * sky * vec3(0.44, 0.47, 0.48), white * 0.82);
    }
    return vec4(hazed(color, v.at, 1.0 - shown(v.fade)), 1.0);
}
