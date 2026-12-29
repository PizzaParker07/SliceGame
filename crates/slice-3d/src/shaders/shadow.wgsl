// Güneşten bakış: yalnızca derinlik.

struct Light { matrix: mat4x4<f32> };
@group(2) @binding(0) var<uniform> from_light: Light;
@group(1) @binding(0) var atlas: texture_2d<f32>;
@group(1) @binding(1) var atlas_sampler: sampler;

struct ShadowOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_shadow(@location(0) word: vec4<u32>, @location(1) piece: vec4<f32>) -> ShadowOut {
    let c = unpack(word);
    var out: ShadowOut;
    out.clip = from_light.matrix * vec4(c.at + piece.xyz, 1.0);
    out.uv = c.uv / vec2<f32>(textureDimensions(atlas));
    return out;
}

@fragment
fn fs_shadow(v: ShadowOut) {
    if textureSampleLevel(atlas, atlas_sampler, v.uv, 1.0).a < 0.4 {
        discard;
    }
}
