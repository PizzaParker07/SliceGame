fn painted(v: PersonOut) -> vec4<f32> {
    return textureSample(skins, skin_sampler, v.detail.xy, i32(v.look.x));
}

fn in_ground(v: PersonOut) -> bool { return false; }
