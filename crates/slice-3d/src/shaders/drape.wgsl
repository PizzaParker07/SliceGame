// Giydirme: 2B harita karosu ve yakında, karonun rengine göre üretilen ince zemin dokusu.

@group(1) @binding(2) var half_sheets: texture_2d_array<f32>;
@group(1) @binding(3) var sharp_sheets: texture_2d_array<f32>;
@group(1) @binding(4) var sheet_sampler: sampler;

const SHEET: f32 = 512.0;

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

fn balanced(c: vec3<f32>) -> vec3<f32> {
    // Karonun kendi gölgesi 2B haritaya göredir; üstüne gök ışığı da gelince fazla kararır.
    let l = luma(c);
    var color = mix(vec3(l), c, 0.85 + 0.15 * smoothstep(0.02, 0.10, l)) * (1.0 + 0.75 * (1.0 - smoothstep(0.0, 0.14, l)));
    // Kar tam beyazdır; güneşte patlayıp yamacı silmesin.
    color *= 1.0 - 0.42 * smoothstep(0.30, 0.85, l);
    return color;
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
    // Parçadan taşan yol şeridinin karo dışındaki yeri kendi renginde kalır.
    let inside = all(at >= vec2(0.0)) && all(at <= vec2(SHEET));
    if inside && slots.x >= 0.0 && slots.w < 1.0 {
        color = mix(color, textureSampleGrad(half_sheets, sheet_sampler, uv, i32(slots.x), dx / SHEET, dy / SHEET).rgb, slots.y);
    }
    if inside && slots.z >= 0.0 {
        color = mix(color, textureSampleGrad(sharp_sheets, sheet_sampler, uv, i32(slots.z), dx / SHEET, dy / SHEET).rgb, slots.w);
    }
    return close_up(balanced(color), p, pixel);
}

// Üç eksenli izdüşüm: yüz hangi eksene bakıyorsa desen o düzlemden gelir, dik yüzde uzamaz.
fn around(p: vec3<f32>, side: vec3<f32>, per_block: f32) -> f32 {
    var sum = 0.0;
    if side.x > 0.02 {
        sum += side.x * ground_noise(p.zy, per_block);
    }
    if side.y > 0.02 {
        sum += side.y * ground_noise(p.xz + 19.0, per_block);
    }
    if side.z > 0.02 {
        sum += side.z * ground_noise(p.xy + 43.0, per_block);
    }
    return sum;
}

fn sides(n: vec3<f32>) -> vec3<f32> {
    let w = pow(abs(n), vec3(4.0));
    return w / max(w.x + w.y + w.z, 0.0001);
}

// Kaya: iri kırıklar, damarlar, kum gibi pürüz; tepede yosun ya da kar.
fn stone(tint: vec3<f32>, p: vec3<f32>, n: vec3<f32>, pixel: f32) -> vec3<f32> {
    let side = sides(n);
    let big = around(p, side, 0.5);
    let middle = mix(0.5, around(p + 7.0, side, 2.0), kept(2.0, pixel));
    let small = mix(0.5, around(p, side, 7.0), kept(7.0, pixel));
    let grain = mix(0.5, around(p, side, 26.0), kept(26.0, pixel));
    let mixed = big * 0.35 + middle * 0.35 + small * 0.30;
    // Damar: iki gürültünün orta değerinin izi.
    let vein = 1.0 - smoothstep(0.0, 0.055 + pixel * 0.5, abs(around(p + 90.0, side, 1.0) * 0.6 + middle * 0.4 - 0.5));

    let l = luma(tint);
    let white = smoothstep(0.30, 0.62, l) * (1.0 - smoothstep(0.12, 0.35, (max(tint.r, max(tint.g, tint.b)) - min(tint.r, min(tint.g, tint.b))) / max(l, 0.01)));
    // Köşe renginin yumuşak kar geçişi pürüzü izleyen bir sınıra döner.
    let frost = smoothstep(0.38, 0.62, white + (mixed - 0.5) * 1.1);
    let bare = mix(tint, tint * 0.42 / max(l, 0.42), white);
    var color = bare * (0.62 + 0.42 * big + 0.34 * middle);
    color *= 1.0 + (small - 0.5) * 0.55 + (grain - 0.5) * 0.45 - vein * 0.20 * kept(1.5, pixel);
    // Yosun düz ve üste bakan yerlerde, öbek öbek.
    let up = smoothstep(0.45, 0.9, n.y + (mixed - 0.5) * 0.9);
    let moss = up * smoothstep(0.46, 0.64, around(p + 55.0, side, 0.75) * 0.6 + small * 0.4) * (1.0 - white);
    color = mix(color, vec3(0.085, 0.105, 0.032) * (0.7 + 0.6 * grain) * (0.5 + l * 3.0), moss * 0.48);
    let snow = tint * (0.94 + 0.08 * small + 0.06 * grain) / max(l, 0.75) * 0.75;
    return balanced(mix(color, max(snow, tint), frost));
}

// Yaprak: öbekler ve aralarındaki koyuluk; çok hafif.
fn leaves(tint: vec3<f32>, p: vec3<f32>, n: vec3<f32>, pixel: f32) -> vec3<f32> {
    let side = sides(n);
    let clump = (around(p, side, 1.5) - 0.5) * kept(1.5, pixel);
    let leaf = (around(p + 5.0, side, 6.0) - 0.5) * kept(6.0, pixel);
    let tip = (around(p, side, 17.0) - 0.5) * kept(17.0, pixel);
    let shade = clump * 0.45 + leaf * 0.55 + tip * 0.40;
    return tint * max(1.0 + shade, 0.3) * vec3(1.0 + 0.22 * shade, 1.0, 1.0 - 0.25 * shade);
}
