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
