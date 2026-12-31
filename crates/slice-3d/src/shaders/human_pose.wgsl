// Rust oyuncusunun duruşu: yumuşak gövde, köşe başına iki kemik. Eklemler `human.rs`'tekilerdir.

struct Joint {
    @location(0) at: vec4<f32>,    // metre; w: kemik + 16 * ikinci kemik + 256 * parça
    @location(1) skin: vec4<f32>,  // yüzeyin yönü, ikinci kemiğin payı
    @location(2) place: vec4<f32>, // ayakların yeri, w yön
    @location(3) pose: vec4<f32>,  // yürüyüş evresi, salınım, beliriş, bekleme saati
    @location(4) look: vec4<f32>,  // görünümün katmanı, gök, meşale, seçili
    @location(5) wear: vec4<u32>,  // ten, saç, üst, alt
    @location(6) kit: vec4<u32>,   // başlık, ayakkabı, çanta, neler var
};

struct Posed {
    at: vec3<f32>,
    normal: vec3<f32>,
};

const PIXEL: f32 = 0.05625;
const SHOULDER: vec3<f32> = vec3(0.176, 1.412, -0.008);
const ELBOW: vec3<f32> = vec3(0.301, 1.157, -0.008);
const HIP: vec3<f32> = vec3(0.090, 0.930, 0.0);
const KNEE: vec3<f32> = vec3(0.112, 0.500, 0.012);
const WAIST: vec3<f32> = vec3(0.0, 1.020, 0.0);
const NAPE: vec3<f32> = vec3(0.0, 1.530, -0.010);

const HAIR: u32 = 1u;
const HELMET: u32 = 2u;
const MASK: u32 = 4u;
const PACK: u32 = 8u;
const PLATE: u32 = 16u;
const HOOD: u32 = 32u;
const BEARD: u32 = 64u;
const GLOVES: u32 = 128u;
const SHORT_SLEEVES: u32 = 256u;
const BARE_TOP: u32 = 512u;
const BARE_LEGS: u32 = 1024u;
const BAREFOOT: u32 = 2048u;
const KILT: u32 = 4096u;

fn around_x(p: vec3<f32>, turn: f32) -> vec3<f32> {
    let s = sin(turn);
    let c = cos(turn);
    return vec3(p.x, p.y * c - p.z * s, p.y * s + p.z * c);
}

fn around_y(p: vec3<f32>, turn: f32) -> vec3<f32> {
    let s = sin(turn);
    let c = cos(turn);
    return vec3(p.x * c + p.z * s, p.y, p.z * c - p.x * s);
}

fn around_z(p: vec3<f32>, turn: f32) -> vec3<f32> {
    let s = sin(turn);
    let c = cos(turn);
    return vec3(p.x * c - p.y * s, p.x * s + p.y * c, p.z);
}

// Bir kemiğin taşıdığı nokta. `spot` 1 nokta, 0 yön içindir: yönün dönme noktası olmaz.
fn carried(bone: u32, start: vec3<f32>, spot: f32, pose: vec4<f32>) -> vec3<f32> {
    let walk = pose.x;
    let rest = pose.w;
    // Yürürken bacak koşudakinden az açılmaz, yavaşta da belli olsun.
    let force = pow(pose.y, 0.75);
    let run = smoothstep(0.6, 1.0, pose.y);
    let stride = 0.66 * force;
    let breath = sin(rest * 1.34);
    var p = start;
    if bone >= 7u {
        let side = select(-1.0, 1.0, bone >= 9u);
        let turn = walk + select(3.14159265, 0.0, side > 0.0);
        let hip = HIP * vec3(side, 1.0, 1.0) * spot;
        let knee = KNEE * vec3(side, 1.0, 1.0) * spot;
        let lift = max(-sin(turn), 0.0);
        let flex = 0.05 + stride * (0.16 + (1.15 + 0.75 * run) * lift);
        if (bone - 7u) % 2u == 1u {
            p = around_x(p - knee, flex) + knee;
        }
        p = around_x(p - hip, -(stride * cos(turn) + 0.03 + 0.22 * run * lift)) + hip;
        // Dururken ayaklar omuz hizasında.
        p = around_z(p - hip, 0.022 * side * (1.0 - force)) + hip;
    } else if bone > 0u {
        if bone >= 3u {
            let side = select(-1.0, 1.0, bone >= 5u);
            let turn = walk + select(0.0, 3.14159265, side > 0.0);
            let shoulder = SHOULDER * vec3(side, 1.0, 1.0) * spot;
            let elbow = ELBOW * vec3(side, 1.0, 1.0) * spot;
            if (bone - 3u) % 2u == 1u {
                let flex = 0.24 + force * (0.30 + 0.75 * run) + 0.20 * stride * cos(turn) + 0.015 * breath;
                p = around_x(p - elbow, -flex) + elbow;
            }
            p = around_z(p - shoulder, -side * (0.325 - 0.06 * run - 0.010 * breath)) + shoulder;
            p = around_x(p - shoulder, -(0.92 * stride * cos(turn) - 0.05)) + shoulder;
        }
        if bone == 2u {
            let nape = NAPE * spot;
            p = around_y(p - nape, 0.10 * sin(rest * 0.43) * (1.0 - force) - 0.10 * stride * cos(walk)) + nape;
            p = around_x(p - nape, -0.10 * run + 0.02 * sin(rest * 0.7)) + nape;
        }
        let waist = WAIST * spot;
        p = around_y(p - waist, 0.15 * stride * cos(walk)) + waist;
        p = around_x(p - waist, 0.02 + 0.05 * force + 0.12 * run + 0.006 * breath) + waist;
    }
    // Basan bacak yana açıldıkça kalça alçalır.
    let drop = 0.88 * (1.0 - cos(stride * cos(walk))) + 0.006 * force;
    return p - vec3(0.0, drop, 0.0) * spot;
}

fn part_of(j: Joint) -> u32 {
    return u32(j.at.w) / 256u;
}

// Üstünde olmayan parça tek noktaya çöker.
fn has_part(j: Joint) -> bool {
    let part = part_of(j);
    return part == 0u || (j.kit.w & (1u << (part - 1u))) != 0u;
}

// `grow`: gövdeyi her yöne bu kadar piksel şişirir (seçili çizgisi).
fn posed(j: Joint, grow: f32) -> Posed {
    var out: Posed;
    if !has_part(j) {
        out.at = j.place.xyz;
        out.normal = vec3(0.0, 1.0, 0.0);
        return out;
    }
    let code = u32(j.at.w) % 256u;
    let share = j.skin.w;
    let at = j.at.xyz + j.skin.xyz * grow * PIXEL;
    var p = carried(code % 16u, at, 1.0, j.pose);
    var n = carried(code % 16u, j.skin.xyz, 0.0, j.pose);
    if share > 0.0 {
        p = mix(p, carried(code / 16u, at, 1.0, j.pose), share);
        n = mix(n, carried(code / 16u, j.skin.xyz, 0.0, j.pose), share);
    }
    let s = sin(j.place.w);
    let c = cos(j.place.w);
    out.at = vec3(p.x * c - p.z * s, p.y, p.x * s + p.z * c) + j.place.xyz;
    out.normal = normalize(vec3(n.x * c - n.z * s, n.y, n.x * s + n.z * c));
    return out;
}

fn detail_of(j: Joint) -> vec4<f32> {
    return vec4(j.at.xyz, f32(part_of(j)));
}

fn wear_of(j: Joint) -> vec4<u32> { return j.wear; }
fn kit_of(j: Joint) -> vec4<u32> { return j.kit; }
