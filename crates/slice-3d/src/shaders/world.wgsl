// Katı bloklar ve gök.

@group(1) @binding(0) var atlas: texture_2d<f32>;
@group(1) @binding(1) var atlas_sampler: sampler;

const STONE: u32 = 4u;
const LEAVES: u32 = 5u;

struct SolidOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) at: vec3<f32>,
    // Kenarda komşu dokuya taşmasın diye örtülen alanın ortası.
    @location(1) @interpolate(perspective, centroid) uv: vec2<f32>,
    @location(2) tint: vec3<f32>,
    @location(3) @interpolate(perspective, centroid) light: vec3<f32>, // gök, meşale, köşe
    @location(4) @interpolate(flat, either) face: u32,
    @location(5) @interpolate(flat, either) fade: f32,
    @location(6) @interpolate(flat, either) kind: u32,
    @location(7) @interpolate(flat, either) sheets: vec4<f32>,
};

@vertex
fn vs_solid(@location(0) word: vec4<u32>, @location(1) piece: vec4<f32>, @location(2) sheets: vec4<f32>) -> SolidOut {
    let c = unpack(word);
    var out: SolidOut;
    out.at = c.at + piece.xyz;
    // Pikselin onda biri kadar: ekler kapanır, gözle görülmez.
    out.at += c.outward * length(out.at - g.eye.xyz) * g.base.w * 0.00012;
    out.clip = g.view_proj * vec4(out.at, 1.0);
    // Giydirilen yüzde dokunun yeri köşenin parçadaki yeridir.
    // Yakın parça karonun on altıda biridir; hangisi olduğu katman numarasının üstünde gelir.
    let zone = floor(max(sheets.x, 0.0) / 256.0);
    let corner = vec2(zone - 4.0 * floor(zone / 4.0), floor(zone / 4.0)) * 32.0;
    out.uv = select(c.uv, (c.at.xz + corner) * SHEET / 128.0, c.kind == 3u);
    out.sheets = vec4(sheets.x - zone * 256.0, sheets.yzw);
    out.tint = pow(c.tint, vec3(2.2));
    out.light = vec3(c.sky, c.lamp, c.ao);
    out.face = c.face;
    out.fade = piece.w;
    out.kind = c.kind;
    // Giydirilen dünyada düz renkli yüzün malzemesi `uv`dedir: 2 kaya, 4 yaprak.
    if c.kind == 0u && sheets.y >= 0.0 {
        out.kind = select(select(0u, LEAVES, c.uv.x == 4.0), STONE, c.uv.x == 2.0);
    }
    return out;
}

fn torch(level: f32) -> f32 {
    // Kaynağa yakın hızla parlayan, uzakta yumuşakça sönen eğri.
    let l = clamp(level, 0.0, 1.0);
    return l * l * (0.35 + 0.65 * l * l) * 1.15;
}

fn cut_open() -> bool {
    return g.offset.w < 1.0e6 && g.eye.y > g.offset.w;
}

// Kesilen blokların düz, koyu yüzü; ince blok çizgileriyle.
fn cut_color(dir: vec3<f32>) -> vec3<f32> {
    let at = g.eye.xyz + dir * (g.offset.w - g.eye.y) / min(dir.y, -0.001);
    let away = length(at - g.eye.xyz);
    let cell = abs(fract(at.xz) - 0.5);
    let line = smoothstep(0.44, 0.49, max(cell.x, cell.y)) * (1.0 - smoothstep(50.0, 130.0, away));
    let color = (g.base.rgb + g.ambient.rgb) * vec3(0.030, 0.026, 0.028) * (1.0 - 0.35 * line);
    return hazed(color, at, 0.0);
}

@fragment
fn fs_solid(in: SolidOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    var v = in;
    v.light = clamp(v.light, vec3(0.0), vec3(1.0));
    let size = vec2<f32>(textureDimensions(atlas));
    let sheet = v.kind == 3u;
    let dx = dpdx(v.uv);
    let dy = dpdy(v.uv);
    let ax = dpdx(v.at);
    let ay = dpdy(v.at);
    let texel = select(textureSampleBias(atlas, atlas_sampler, v.uv / size, -0.6), vec4(1.0), sheet);
    if texel.a < 0.5 || v.at.y > g.offset.w || dissolved(v.fade, v.clip.xy) {
        discard;
    }
    var albedo = texel.rgb * v.tint;
    // Gölge payının verildiği yön: eğik kaya ve yaprakta yüzün gerçek yönü.
    var outward = normal_of(v.face);
    if sheet {
        albedo = draped(albedo, v.uv, dx, dy, v.sheets, v.at.xz + g.offset.xz);
    } else if v.kind >= STONE {
        let place = v.at + g.offset.xyz;
        let pixel = max(length(ax), length(ay));
        // Bu yüzler eğiktir; gerçek yönü ekrandaki eğiminden bulunur, hep kameraya bakar.
        var way = normalize(cross(ay, ax) + vec3(0.0, 1.0e-9, 0.0));
        way *= select(-1.0, 1.0, dot(way, g.eye.xyz - v.at) >= 0.0);
        outward = way;
        if v.kind == STONE {
            albedo = stone(albedo, place, way, pixel);
        } else {
            albedo = leaves(albedo, place, way, pixel);
        }
    }
    let n = normal_of(v.face);
    let sky = v.light.x * v.light.x * (0.4 + 0.6 * v.light.x);
    let ao = mix(0.42, 1.0, v.light.z * (0.55 + 0.45 * v.light.z));

    var facing = max(dot(n, g.light.xyz), 0.0);
    if v.face == 6u {
        facing = 0.62;
    }
    // Göğü hiç görmeyen yere güneş giremez; mağara duvarları sızıntısız kalır.
    let open = smoothstep(0.35, 0.8, v.light.x);
    var direct = 0.0;
    if facing * open > 0.0 {
        direct = facing * open * shadow(v.at, outward);
        if sheet {
            // Karoda yamacın gölgesi zaten var; üstüne düşen gölge yarı güçte kalır.
            direct = mix(facing * open, direct, 0.62);
        }
    }
    let sun = g.light_color.rgb * direct * mix(1.0, ao, 0.35);

    // Gök yukarıdan mavi, yerden seken ışık sıcak gelir; yan yüzler biçimi belli eder.
    let side = 1.0 - 0.10 * abs(n.x) - 0.02 * abs(n.z);
    let dome = g.ambient.rgb * (0.66 + 0.34 * n.y) * side;
    let bounce = g.light_color.rgb * vec3(0.060, 0.052, 0.040) * (0.75 - 0.45 * n.y) * max(g.light.y, 0.0);
    let base = g.base.rgb * (0.80 + 0.20 * n.y) * side;
    let ambient = ((dome + bounce) * sky + base) * ao;

    let flame = torch(v.light.y);
    let warm = mix(vec3(1.0, 0.36, 0.10), vec3(1.0, 0.66, 0.36), flame);
    let lamp = warm * flame * 2.1 * g.light_color.w * mix(1.0, ao, 0.75);
    // Işığın kaynağı (lav, parlayan taş, meşale) kendisi parlar; deseni kaybolmasın diye ölçülü.
    let source = select(smoothstep(0.955, 1.0, v.light.y), 1.0, v.kind == 2u);
    var color = albedo * (sun + ambient + lamp * (1.0 - 0.58 * source));
    color += albedo * albedo * vec3(1.0, 0.82, 0.62) * source * smoothstep(0.06, 0.45, luma(albedo)) * 2.4 * g.light_color.w;

    if !front && v.face != 6u && cut_open() {
        // Arka yüz görünüyorsa bakış bir bloğun içinden geçmiştir: orada kesit düzlemi vardır.
        return vec4(cut_color(normalize(v.at - g.eye.xyz)), 1.0);
    }
    return vec4(hazed(color, v.at, 1.0 - shown(v.fade)), 1.0);
}

struct SkyOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) far: vec4<f32>,
};

@vertex
fn vs_sky(@builtin(vertex_index) i: u32) -> SkyOut {
    let uv = vec2(f32((i << 1u) & 2u), f32(i & 2u));
    var out: SkyOut;
    out.clip = vec4(uv * 2.0 - 1.0, 0.0, 1.0);
    out.far = g.inv_view_proj * vec4(uv * 2.0 - 1.0, 0.5, 1.0);
    return out;
}

fn square(dir: vec3<f32>, to: vec3<f32>, size: f32) -> vec2<f32> {
    let side = normalize(cross(to, vec3(0.0, 0.0, 1.0)));
    let up = cross(side, to);
    let p = vec2(dot(dir, side), dot(dir, up)) / max(dot(dir, to), 0.001) / size;
    let d = max(abs(p.x), abs(p.y));
    let inside = 1.0 - smoothstep(0.94, 1.0, d);
    return vec2(inside * step(0.0, dot(dir, to)), d);
}

fn stars(dir: vec3<f32>) -> vec3<f32> {
    // Küpün yüzüne dağılmış noktalar: kutuplarda sıkışmaz.
    let a = abs(dir);
    var p = dir.xy / a.z;
    var side = 2.0 + sign(dir.z);
    if a.x >= a.y && a.x >= a.z {
        p = dir.yz / a.x;
        side = 6.0 + sign(dir.x);
    } else if a.y >= a.z {
        p = dir.xz / a.y;
        side = 10.0 + sign(dir.y);
    }
    let q = p * 90.0 + side * 117.0;
    let cell = floor(q);
    let luck = hash2(cell);
    if luck < 0.955 {
        return vec3(0.0);
    }
    let spot = vec2(hash2(cell + 17.3), hash2(cell + 41.7)) * 0.6 + 0.2;
    let d = length(fract(q) - spot);
    let bright = pow(hash2(cell + 7.7), 3.0) * 0.9 + 0.12;
    let tone = mix(vec3(0.72, 0.82, 1.0), vec3(1.0, 0.88, 0.74), hash2(cell + 3.1));
    return tone * bright * (1.0 - smoothstep(0.02, 0.15, d));
}

fn clouds(dir: vec3<f32>) -> vec2<f32> {
    let p = dir.xz / (dir.y + 0.06) * 1.6 + vec2(g.eye.w * 0.006, 0.0);
    var sum = 0.0;
    var amp = 0.5;
    var q = p;
    for (var i = 0; i < 5; i++) {
        sum += noise2(q) * amp;
        q = vec2(q.x * 1.62 - q.y * 1.18, q.x * 1.18 + q.y * 1.62) + 7.3;
        amp *= 0.5;
    }
    let cover = smoothstep(0.50, 0.78, sum);
    return vec2(cover * smoothstep(0.03, 0.22, dir.y), smoothstep(0.5, 0.9, sum));
}

fn sky_color(dir: vec3<f32>) -> vec3<f32> {
    var color = air(dir);
    let above = smoothstep(-0.01, 0.05, dir.y);
    if above <= 0.0 {
        return color;
    }
    if g.sun.w > 0.0 {
        color += stars(dir) * g.sun.w * above * smoothstep(0.0, 0.35, dir.y);
    }
    if g.zenith.w > 0.0 {
        let sun = square(dir, g.sun.xyz, 0.045);
        color += vec3(11.0, 8.6, 5.4) * sun.x * above * smoothstep(-0.08, 0.02, g.sun.y);
        let moon_at = normalize(vec3(-g.sun.x, -g.sun.y, g.sun.z));
        let moon = square(dir, moon_at, 0.036);
        let halo = pow(max(dot(dir, moon_at), 0.0), 220.0);
        color += (vec3(1.5, 1.7, 2.1) * moon.x + vec3(0.05, 0.07, 0.12) * halo)
            * above * smoothstep(-0.08, 0.05, moon_at.y) * smoothstep(0.15, -0.1, g.sun.y);
        let c = clouds(dir);
        let to_sun = max(dot(dir, g.light.xyz), 0.0);
        let body = g.light_color.rgb * (0.20 + 0.35 * pow(to_sun, 5.0)) + g.ambient.rgb * 0.55 + g.glow.rgb * 0.12;
        color = mix(color, body * (1.0 - 0.28 * c.y), c.x * 0.78 * g.zenith.w);
    }
    return color;
}

@fragment
fn fs_sky(v: SkyOut) -> @location(0) vec4<f32> {
    let dir = normalize(v.far.xyz / v.far.w - g.eye.xyz);
    if dir.y < 0.0 && cut_open() {
        return vec4(cut_color(dir), 1.0);
    }
    return vec4(sky_color(dir), 1.0);
}
