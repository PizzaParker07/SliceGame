// Oyuncuların güneşten görünüşü: kendi küçük gölge haritalarına, her karede.

struct Light { matrix: mat4x4<f32> };
@group(2) @binding(0) var<uniform> from_light: Light;

@vertex
fn vs_person_shadow(j: Joint) -> @builtin(position) vec4<f32> {
    return from_light.matrix * vec4(posed(j, 0.0).at, 1.0);
}
