// Gölge haritasını okuma: basamak seçimi, yumuşak kenar, basamaklar arası geçiş.

@group(2) @binding(0) var shadow_map: texture_depth_2d_array;
@group(2) @binding(1) var shadow_sampler: sampler_comparison;
// Kıpırdayan oyuncuların gölgesi ayrı ve küçüktür; dünyanınki her karede yeniden çizilmez.
@group(2) @binding(2) var people_map: texture_depth_2d_array;

fn shadow_tap(uv: vec2<f32>, layer: i32, depth: f32) -> f32 {
    // Haritanın arkasında kalan yer aydınlıktır; bazı kartlar 1'i aşan derinliği kırpmıyor.
    return textureSampleCompareLevel(shadow_map, shadow_sampler, uv, layer, min(depth, 1.0));
}

// Dokuz donanım süzgeçli örnekle 5x5 çadır süzgeci.
fn shadow_soft(uv_in: vec2<f32>, layer: i32, depth: f32) -> f32 {
    let size = f32(textureDimensions(shadow_map).x);
    let at = uv_in * size;
    let base = floor(at + 0.5);
    let s = at + 0.5 - base;
    let origin = (base - 0.5) / size;
    let wx = vec3(4.0 - 3.0 * s.x, 7.0, 1.0 + 3.0 * s.x);
    let wy = vec3(4.0 - 3.0 * s.y, 7.0, 1.0 + 3.0 * s.y);
    let ox = vec3((3.0 - 2.0 * s.x) / wx.x - 2.0, (3.0 + s.x) / 7.0, s.x / wx.z + 2.0) / size;
    let oy = vec3((3.0 - 2.0 * s.y) / wy.x - 2.0, (3.0 + s.y) / 7.0, s.y / wy.z + 2.0) / size;
    var sum = 0.0;
    sum += wx.x * wy.x * shadow_tap(origin + vec2(ox.x, oy.x), layer, depth);
    sum += wx.y * wy.x * shadow_tap(origin + vec2(ox.y, oy.x), layer, depth);
    sum += wx.z * wy.x * shadow_tap(origin + vec2(ox.z, oy.x), layer, depth);
    sum += wx.x * wy.y * shadow_tap(origin + vec2(ox.x, oy.y), layer, depth);
    sum += wx.y * wy.y * shadow_tap(origin + vec2(ox.y, oy.y), layer, depth);
    sum += wx.z * wy.y * shadow_tap(origin + vec2(ox.z, oy.y), layer, depth);
    sum += wx.x * wy.z * shadow_tap(origin + vec2(ox.x, oy.z), layer, depth);
    sum += wx.y * wy.z * shadow_tap(origin + vec2(ox.y, oy.z), layer, depth);
    sum += wx.z * wy.z * shadow_tap(origin + vec2(ox.z, oy.z), layer, depth);
    return sum / 144.0;
}

fn shadow_at(at: vec3<f32>, n: vec3<f32>, layer: i32) -> vec4<f32> {
    let slope = 1.0 - max(dot(n, g.light.xyz), 0.0);
    let p = g.shadow[layer] * vec4(at + n * g.shadow_texel[layer] * (0.7 + 2.0 * slope), 1.0);
    return vec4(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5, p.z, max(abs(p.x), abs(p.y)));
}

// Yalnızca dünyanın gölgesi.
fn still_shadow(at: vec3<f32>, n: vec3<f32>) -> f32 {
    if g.light.w <= 0.0 {
        return 1.0;
    }
    for (var i = 0; i < CASCADES; i++) {
        let p = shadow_at(at, n, i);
        if p.w < 0.985 {
            var lit = shadow_soft(p.xy, i, p.z);
            let blend = smoothstep(0.86, 0.985, p.w);
            if blend > 0.0 {
                var next = 1.0;
                if i + 1 < CASCADES {
                    let q = shadow_at(at, n, i + 1);
                    if q.w < 1.0 {
                        next = shadow_soft(q.xy, i + 1, q.z);
                    }
                }
                lit = mix(lit, next, blend);
            }
            return lit;
        }
    }
    return 1.0;
}

fn people_shadow(at: vec3<f32>, n: vec3<f32>) -> f32 {
    let size = f32(textureDimensions(people_map).x);
    // Kimse yokken tek piksellik boş harita durur.
    if size < 2.0 || g.light.w <= 0.0 {
        return 1.0;
    }
    for (var i = 0; i < CASCADES; i++) {
        let p = shadow_at(at, n, i);
        if p.w < 0.99 {
            let d = 0.75 / size;
            let depth = min(p.z, 1.0);
            return 0.25 * (textureSampleCompareLevel(people_map, shadow_sampler, p.xy + vec2(-d, -d), i, depth)
                + textureSampleCompareLevel(people_map, shadow_sampler, p.xy + vec2(d, -d), i, depth)
                + textureSampleCompareLevel(people_map, shadow_sampler, p.xy + vec2(-d, d), i, depth)
                + textureSampleCompareLevel(people_map, shadow_sampler, p.xy + vec2(d, d), i, depth));
        }
    }
    return 1.0;
}

fn shadow(at: vec3<f32>, n: vec3<f32>) -> f32 {
    return still_shadow(at, n) * people_shadow(at, n);
}
