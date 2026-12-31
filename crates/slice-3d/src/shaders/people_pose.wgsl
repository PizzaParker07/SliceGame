// Oyuncunun duruşu: tek gövde, her kişi için bir satır. Uzuvlar burada döner.

struct Joint {
    @location(0) at: vec4<f32>,    // model pikseli, w uzuv
    @location(1) skin: vec4<f32>,  // dokudaki piksel, yüz, dış katman
    @location(2) place: vec4<f32>, // ayakların yeri, w yön
    @location(3) pose: vec4<f32>,  // yürüyüş evresi, salınım, beliriş, bekleme saati
    @location(4) look: vec4<f32>,  // görünümün katmanı, gök, meşale, seçili
};

struct Posed {
    at: vec3<f32>,
    normal: vec3<f32>,
};

// 32 piksel 1,8 bloktur.
const PIXEL: f32 = 0.05625;

fn face_way(face: f32) -> vec3<f32> {
    let axis = u32(face) / 2u;
    let sign = select(-1.0, 1.0, u32(face) % 2u == 1u);
    return vec3(select(0.0, sign, axis == 0u), select(0.0, sign, axis == 1u), select(0.0, sign, axis == 2u));
}

fn around_x(p: vec3<f32>, turn: f32) -> vec3<f32> {
    let s = sin(turn);
    let c = cos(turn);
    return vec3(p.x, p.y * c - p.z * s, p.y * s + p.z * c);
}

fn around_z(p: vec3<f32>, turn: f32) -> vec3<f32> {
    let s = sin(turn);
    let c = cos(turn);
    return vec3(p.x * c - p.y * s, p.x * s + p.y * c, p.z);
}

// `grow`: gövdeyi her yöne bu kadar piksel şişirir (seçili çizgisi).
fn posed(j: Joint, grow: f32) -> Posed {
    let limb = u32(j.at.w);
    var p = j.at.xyz;
    var n = face_way(j.skin.z);
    var joint = vec3(0.0, 24.0, 0.0);
    var middle = vec3(0.0, 28.0, 0.0);
    var swing = 0.0;
    var open = 0.0;
    let walk = j.pose.x;
    let force = j.pose.y;
    let rest = j.pose.w;
    if limb == 0u {
        middle = vec3(0.0, 18.0, 0.0);
    } else if limb == 2u || limb == 3u {
        let side = select(1.0, -1.0, limb == 2u);
        joint = vec3(5.0 * side, 22.0, 0.0);
        middle = vec3(6.0 * side, 18.0, 0.0);
        // Kollar karşı bacakla birlikte sallanır; dururken nefes gibi kıpırdar.
        swing = cos(walk) * side * force + sin(rest * 1.34) * 0.045 * side;
        open = side * (0.055 + 0.045 * cos(rest * 1.8));
    } else if limb >= 4u {
        let side = select(1.0, -1.0, limb == 4u);
        joint = vec3(2.0 * side, 12.0, 0.0);
        middle = vec3(2.0 * side, 6.0, 0.0);
        swing = -cos(walk) * side * force * 1.2;
    } else {
        swing = sin(rest * 0.7) * 0.03;
    }
    p += sign(p - middle) * grow;
    p = around_z(around_x(p - joint, swing), open) + joint;
    n = around_z(around_x(n, swing), open);
    let s = sin(j.place.w);
    let c = cos(j.place.w);
    var out: Posed;
    out.at = vec3(p.x * c - p.z * s, p.y, p.x * s + p.z * c) * PIXEL + j.place.xyz;
    out.normal = vec3(n.x * c - n.z * s, n.y, n.x * s + n.z * c);
    return out;
}

fn detail_of(j: Joint) -> vec4<f32> {
    return vec4(j.skin.xy / 64.0, 0.0, 0.0);
}

fn wear_of(j: Joint) -> vec4<u32> { return vec4(0u); }
fn kit_of(j: Joint) -> vec4<u32> { return vec4(0u); }
