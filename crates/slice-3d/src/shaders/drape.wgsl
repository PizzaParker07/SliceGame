// Giydirme: 2B harita karosu ve yakında, karonun rengine göre üretilen ince zemin dokusu.

@group(1) @binding(2) var half_sheets: texture_2d_array<f32>;
@group(1) @binding(3) var sharp_sheets: texture_2d_array<f32>;
@group(1) @binding(4) var sheet_sampler: sampler;

const SHEET: f32 = 512.0;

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


// `pixel`: bir ekran pikselinin zemindeki boyu, blok.
fn close_up(color: vec3<f32>, p: vec2<f32>, pixel: f32) -> vec3<f32> {
    if pixel > 0.3 {
        return color;
    }
    let l = luma(color);
    let high = max(color.r, max(color.g, color.b));
    let low = min(color.r, min(color.g, color.b));
    let vivid = (high - low) / max(high, 0.001);
    let snow = smoothstep(0.38, 0.60, l) * (1.0 - smoothstep(0.18, 0.40, vivid));
    let green = smoothstep(-0.02, 0.12, (color.g - 0.88 * color.r) / max(high, 0.001))
        * smoothstep(0.30, 0.60, vivid) * (1.0 - snow);
    let sand = smoothstep(0.16, 0.32, l) * smoothstep(0.20, 0.40, vivid) * (1.0 - green) * (1.0 - snow);
    let stone = max(1.0 - snow - green - sand, 0.0);

    let clump = (ground_noise(p, 1.0) - 0.5) * kept(1.0, pixel);
    let middle = (ground_noise(p, 4.0) - 0.5) * kept(4.0, pixel);
    let small = (ground_noise(p, 13.0) - 0.5) * kept(13.0, pixel);
    let grain = (ground_noise(p, 41.0) - 0.5) * kept(41.0, pixel);

    var shade = stone * (clump * 0.18 + middle * 0.45 + small * 0.55 + grain * 0.45);
    if green > 0.0 {
        // Ot: yönü yerden yere dönen ince uzun lekeler.
        let lean = select(vec2(p.x, p.y * 0.25), vec2(p.x * 0.25, p.y), ground_noise(p, 0.5) > 0.5);
        let blades = (ground_noise(lean, 24.0) - 0.5) * kept(24.0, pixel);
        shade += green * (clump * 0.34 + middle * 0.42 + small * 0.35 + blades * 1.05);
    }
    // Rüzgârın çizdiği kum dalgası.
    let wave = sin((p.x * 5.0 + p.y * 3.0) * 1.5707963 + clump * 5.0 + middle * 1.6);
    shade += sand * (wave * 0.055 * kept(2.0, pixel) + clump * 0.10 + small * 0.12 + grain * 0.34);
    shade += snow * (clump * 0.12 + middle * 0.13 + small * 0.10 + grain * 0.12);
    var out = color * max(1.0 + shade, 0.25);
    // Ottaki açık uçlar biraz sarıya, dipler yeşile çalar.
    out *= mix(vec3(1.0), vec3(1.0 + 0.30 * shade, 1.0 + 0.06 * shade, 1.0 - 0.20 * shade), green);
    return out;
}

// `at`: karonun köşesinden yer, karo pikseli. `slots`: yarı ve tam boyun katmanı ile belirişi.
fn draped(tint: vec3<f32>, at: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>, slots: vec4<f32>, p: vec2<f32>) -> vec3<f32> {
    let pixel = max(length(dx), length(dy)) * 128.0 / SHEET;
    var uv = at / SHEET;
    // Yakında karonun yumuşak sınırları hafifçe dalgalanır, bulanıklık yerine kenar görünür.
    let bend = 1.0 - smoothstep(0.04, 0.22, pixel);
    if bend > 0.0 {
        let warp = vec2(ground_noise(p, 3.0), ground_noise(p + 71.0, 3.0)) - 0.5;
        let fine = vec2(ground_noise(p, 11.0), ground_noise(p + 37.0, 11.0)) - 0.5;
        uv += (warp * 0.55 + fine * 0.22) * bend / 128.0;
    }
    var color = tint;
    if slots.x >= 0.0 && slots.w < 1.0 {
        color = mix(color, textureSampleGrad(half_sheets, sheet_sampler, uv, i32(slots.x), dx / SHEET, dy / SHEET).rgb, slots.y);
    }
    if slots.z >= 0.0 {
        color = mix(color, textureSampleGrad(sharp_sheets, sheet_sampler, uv, i32(slots.z), dx / SHEET, dy / SHEET).rgb, slots.w);
    }
    // Karonun kendi gölgesi 2B haritaya göredir; üstüne gök ışığı da gelince fazla kararır.
    let l = luma(color);
    color = mix(vec3(l), color, 0.85 + 0.15 * smoothstep(0.02, 0.10, l)) * (1.0 + 0.75 * (1.0 - smoothstep(0.0, 0.14, l)));
    // Kar tam beyazdır; güneşte patlayıp yamacı silmesin.
    color *= 1.0 - 0.42 * smoothstep(0.30, 0.85, l);
    return close_up(color, p, pixel);
}
