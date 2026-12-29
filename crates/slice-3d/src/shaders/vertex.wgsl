// Dört sözcüklük köşeyi açar.

struct Corner {
    at: vec3<f32>,
    uv: vec2<f32>,
    tint: vec3<f32>,
    face: u32,
    sky: f32,
    lamp: f32,
    ao: f32,
    kind: u32,
    outward: vec3<f32>, // dörtgenin ortasından dışarı
};

fn low_half(w: u32) -> f32 {
    return f32(bitcast<i32>(w << 16u) >> 16u);
}

fn high_half(w: u32) -> f32 {
    return f32(bitcast<i32>(w) >> 16u);
}

fn way(bits: u32) -> f32 {
    return f32(bits & 1u) - f32((bits >> 1u) & 1u);
}

fn unpack(w: vec4<u32>) -> Corner {
    var c: Corner;
    c.at = vec3(low_half(w.x), high_half(w.x), low_half(w.y)) / 16.0;
    c.uv = vec2(f32(w.y >> 16u), f32(w.z & 0xffffu));
    c.tint = vec3(f32((w.z >> 16u) & 255u), f32(w.z >> 24u), f32(w.w & 255u)) / 255.0;
    let face = (w.w >> 8u) & 255u;
    c.face = face & 7u;
    c.ao = f32((face >> 3u) & 3u) / 3.0;
    let light = (w.w >> 16u) & 255u;
    c.sky = f32(light >> 4u) / 15.0;
    c.lamp = f32(light & 15u) / 15.0;
    c.kind = (w.w >> 24u) & 3u;
    c.outward = vec3(way(w.w >> 26u), way(w.w >> 28u), way(w.w >> 30u));
    return c;
}

// Parçanın dördüncü değeri: belirişi ve yakın ile uzak parça arasındaki geçiş.
//   0..1 belirme (sisten çıkar) · -1..0 yakın parça uzağın üstüne serpilerek gelir
//   4..5 uzak parça, belirme    · 6..7 uzak parça, üstüne yakını gelirken serpilerek gider
fn shown(w: f32) -> f32 {
    if w >= 6.0 || w < 0.0 {
        return 1.0;
    }
    return select(w, w - 4.0, w >= 4.0);
}

fn dissolved(w: f32, pixel: vec2<f32>) -> bool {
    let grain = fract(52.9829189 * fract(dot(floor(pixel), vec2(0.06711056, 0.00583715))));
    return (w < 0.0 && grain >= -w) || (w >= 6.0 && grain < w - 6.0);
}

fn normal_of(face: u32) -> vec3<f32> {
    switch face {
        case 0u: { return vec3(-1.0, 0.0, 0.0); }
        case 1u: { return vec3(1.0, 0.0, 0.0); }
        case 2u: { return vec3(0.0, -1.0, 0.0); }
        case 4u: { return vec3(0.0, 0.0, -1.0); }
        case 5u: { return vec3(0.0, 0.0, 1.0); }
        default: { return vec3(0.0, 1.0, 0.0); }
    }
}
