// Rust oyuncusunun rengi: doku yok, duruş verilmeden önceki yerine bakılarak boyanır.

fn hue(hex: u32) -> vec3<f32> {
    let c = vec3(f32((hex >> 16u) & 255u), f32((hex >> 8u) & 255u), f32(hex & 255u)) / 255.0;
    // Dünya ışığı renkleri canlandırıyor; kumaş ve ten biraz solgun durur.
    let line = pow(c, vec3(2.2));
    return mix(vec3(dot(line, vec3(0.2126, 0.7152, 0.0722))), line, 0.80);
}

// Göğüs zırhı ve dizlik.
fn plate_hue(kit: vec4<u32>) -> vec3<f32> {
    return hue(((kit.x >> 24u) << 16u) | ((kit.y >> 24u) << 8u) | (kit.z >> 24u));
}

fn speck(p: vec3<f32>) -> f32 {
    var q = fract(p * vec3(0.1031, 0.1130, 0.1370));
    q += dot(q, q.yzx + 33.33);
    return fract((q.x + q.y) * q.z);
}

// Yumuşak benek, -1..1.
fn mottle(p: vec3<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = mix(mix(speck(i), speck(i + vec3(1.0, 0.0, 0.0)), u.x),
        mix(speck(i + vec3(0.0, 1.0, 0.0)), speck(i + vec3(1.0, 1.0, 0.0)), u.x), u.y);
    let b = mix(mix(speck(i + vec3(0.0, 0.0, 1.0)), speck(i + vec3(1.0, 0.0, 1.0)), u.x),
        mix(speck(i + vec3(0.0, 1.0, 1.0)), speck(i + vec3(1.0, 1.0, 1.0)), u.x), u.y);
    return mix(a, b, u.z) * 2.0 - 1.0;
}

// `d` eksiyken 1; kenarı bir pikselde yumuşar.
fn within(d: f32, soft: f32) -> f32 {
    return 1.0 - smoothstep(-soft, soft, d);
}

fn oval(p: vec2<f32>, radii: vec2<f32>) -> f32 {
    return (length(p / radii) - 1.0) * min(radii.x, radii.y);
}

fn painted(v: PersonOut) -> vec4<f32> {
    let p = v.detail.xyz;
    let soft = clamp(length(fwidth(p)) * 0.6, 0.0006, 0.05);
    let part = u32(v.detail.w + 0.5);
    let gear = v.kit.w;
    let m = vec3(abs(p.x), p.yz);
    let skin = hue(v.wear.x);
    let hair = hue(v.wear.y);
    // Uzakta ince desen titremesin.
    let fine = 1.0 - smoothstep(0.004, 0.014, soft);
    let grime = mottle(p * 11.0) * 0.5 + mottle(p * 31.0) * 0.5 * fine;
    let weave = (sin(p.y * 1500.0) * sin((p.x + p.z) * 1500.0)) * (1.0 - smoothstep(0.0008, 0.0020, soft));

    if part == 1u {
        let strand = sin(atan2(p.x, p.z + 0.02) * 70.0 + p.y * 40.0) * 0.16 * fine;
        return vec4(hair * (1.0 + strand + 0.16 * grime), 1.0);
    }
    if part == 2u {
        var metal = hue(v.kit.x) * (0.95 + 0.24 * grime);
        metal *= 1.0 - 0.45 * within(abs(p.y - 1.716) - 0.0025, soft);
        metal *= 1.0 - 0.30 * within(p.y - 1.706, soft);
        return vec4(metal, 1.0);
    }
    if part == 3u {
        var metal = hue(v.kit.x) * (0.95 + 0.26 * grime);
        let slit = within(max(abs(m.x - 0.034) - 0.020, abs(p.y - 1.686) - 0.0075), soft);
        let holes = within(oval(fract(vec2(m.x, p.y) / 0.013) - 0.5, vec2(0.24)) * 0.013, soft)
            * within(max(m.x - 0.034, abs(p.y - 1.618) - 0.022), soft) * fine;
        metal *= 1.0 - 0.94 * max(slit, holes) * step(0.03, p.z);
        metal *= 1.0 - 0.35 * within(abs(p.z - 0.004) - 0.004, soft);
        return vec4(metal, 1.0);
    }
    if part == 4u {
        let cloth = hue(v.kit.z);
        var color = cloth * (1.0 + 0.24 * grime + 0.05 * weave);
        // Rulo battaniye başka kumaş, kayışları koyu.
        let roll = within(1.424 - p.y, soft);
        color = mix(color, cloth.brg * 0.6 + cloth * 0.5, roll);
        let belts = within(abs(m.x - 0.085) - 0.012, soft);
        color = mix(color, vec3(0.030, 0.020, 0.013), belts * 0.9);
        color *= 1.0 - 0.4 * within(abs(p.y - 1.262) - 0.003, soft);
        let buckle = belts * within(abs(p.y - 1.235) - 0.013, soft) * step(p.z, -0.27);
        color = mix(color, vec3(0.32, 0.27, 0.18), buckle);
        return vec4(color, 1.0);
    }
    if part == 5u {
        var metal = plate_hue(v.kit) * (0.90 + 0.30 * grime);
        metal *= 1.0 - 0.5 * within(abs(p.y - 1.235) - 0.0025, soft);
        let bolts = within(oval(vec2(m.x - 0.105, abs(p.y - 1.245) - 0.150), vec2(0.008)), soft);
        metal = mix(metal, vec3(0.42, 0.40, 0.36), bolts);
        return vec4(metal, 1.0);
    }
    if part == 6u {
        var suit = hue(v.wear.z) * (1.0 + 0.14 * grime);
        let glass = within(oval(vec2(p.x, p.y - 1.692), vec2(0.064, 0.046)), soft) * step(0.055, p.z);
        let frame = within(oval(vec2(p.x, p.y - 1.688), vec2(0.079, 0.066)), soft) * step(0.050, p.z);
        suit = mix(suit, vec3(0.028, 0.030, 0.033), frame);
        let shine = smoothstep(0.012, 0.0, abs(p.x + 0.5 * (p.y - 1.70) + 0.012)) * 0.5;
        suit = mix(suit, vec3(0.035, 0.060, 0.070) + shine * 0.22, glass);
        let filter_ = within(oval(vec2(p.x, p.y - 1.582), vec2(0.036)), soft) * step(0.070, p.z);
        suit = mix(suit, vec3(0.045), filter_);
        return vec4(suit, 1.0);
    }

    // Gövdenin kendisi.
    let flesh = skin * (1.0 + 0.07 * grime) * (1.0 + vec3(0.05, -0.02, -0.03) * mottle(p * 19.0));
    let shoulder = vec3(0.176, 1.412, -0.008);
    let elbow = vec3(0.301, 1.157, -0.008);
    let upper = normalize(elbow - shoulder);
    let fore = normalize(vec3(0.399, 0.927, 0.015) - elbow);
    let along = select(dot(m - shoulder, upper), 0.284 + dot(m - elbow, fore), dot(m - elbow, upper + fore) > 0.0);
    let on_arm = m.x > 0.186 && along > 0.02 && p.y < 1.45;

    if p.y > 1.505 && !on_arm {
        var color = flesh;
        let front = step(0.02, p.z);
        // Yanak ve burun kızıl, göz çukuru koyu.
        color *= mix(vec3(1.0), vec3(1.10, 0.90, 0.86), front * within(oval(vec2(m.x - 0.030, p.y - 1.655), vec2(0.024, 0.020)), 0.012));
        color *= 1.0 - 0.28 * front * within(oval(vec2(m.x - 0.031, p.y - 1.686), vec2(0.022, 0.014)), 0.007);
        let eye = front * within(oval(vec2(m.x - 0.031, p.y - 1.683), vec2(0.0125, 0.0058)), soft);
        color = mix(color, vec3(0.62, 0.60, 0.56), eye);
        color = mix(color, vec3(0.040, 0.035, 0.028), eye * within(oval(vec2(m.x - 0.031, p.y - 1.6835), vec2(0.0055)), soft));
        let brow = front * within(max(abs(m.x - 0.032) - 0.019, abs(p.y - 1.7045 - (m.x - 0.030) * 0.10) - 0.0042), soft + 0.0012);
        color = mix(color, hair * 0.8, brow * 0.85);
        let mouth = within(max(m.x - 0.022, abs(p.y - 1.6235) - 0.0016), soft) * step(0.05, p.z);
        let lips = within(oval(vec2(p.x, p.y - 1.6235), vec2(0.024, 0.0075)), 0.003) * step(0.05, p.z);
        color = mix(color, color * vec3(0.90, 0.62, 0.58), lips * 0.8);
        color = mix(color, vec3(0.05, 0.02, 0.018), mouth * 0.8);
        if (gear & BEARD) != 0u {
            let jaw = within(p.y - 1.648 - 0.34 * max(m.x - 0.040, 0.0), 0.006)
                * within(1.572 - p.y, 0.008) * step(-0.005, p.z) * (1.0 - lips);
            let moustache = within(max(m.x - 0.030, abs(p.y - 1.637) - 0.005), 0.003) * front;
            color = mix(color, hair * (0.85 + 0.35 * mottle(p * 160.0) * fine), max(jaw, moustache) * 0.90);
        } else {
            color *= 1.0 - 0.10 * within(p.y - 1.638, 0.01) * step(0.0, p.z);
        }
        // Yaka boynu sarar.
        if (gear & BARE_TOP) == 0u {
            let collar = within(p.y - 1.522, soft);
            color = mix(color, hue(v.wear.z) * 0.8, collar);
        }
        return vec4(color, 1.0);
    }

    if on_arm {
        let hand = within(0.525 - along, soft);
        if hand > 0.5 {
            var color = flesh * vec3(1.03, 0.94, 0.92);
            if (gear & GLOVES) != 0u {
                color = vec3(0.045, 0.036, 0.028) * (1.0 + 0.3 * grime);
            }
            return vec4(color, 1.0);
        }
        let bare = (gear & BARE_TOP) != 0u || ((gear & SHORT_SLEEVES) != 0u && along > 0.165);
        if bare {
            var color = flesh;
            // Bileğinde bez sargı.
            let wrap = within(abs(along - 0.475) - 0.032, soft);
            color = mix(color, vec3(0.34, 0.29, 0.21) * (0.9 + 0.2 * sin(along * 700.0) * fine), wrap * step(p.x, 0.0));
            return vec4(color, 1.0);
        }
        var cloth = hue(v.wear.z) * (1.0 + 0.20 * grime + 0.06 * weave);
        // Dirsekte ve kolda kırışık.
        cloth *= 1.0 + 0.10 * sin(along * 120.0 + p.z * 60.0) * within(abs(along - 0.285) - 0.050, 0.03) * fine;
        cloth *= 1.0 - 0.32 * within(abs(along - 0.488) - 0.002, soft);
        cloth *= 1.0 - 0.18 * within(0.488 - along, soft);
        return vec4(cloth, 1.0);
    }

    let hem = 0.915;
    if p.y > hem {
        var color: vec3<f32>;
        if (gear & BARE_TOP) != 0u {
            color = flesh;
            let chest = smoothstep(0.012, 0.0, abs(length(vec2(m.x - 0.075, p.y - 1.345)) - 0.085)) * step(p.y, 1.335) * step(0.0, p.z);
            color *= 1.0 - 0.13 * chest;
            color *= 1.0 - 0.10 * smoothstep(0.010, 0.0, m.x) * step(p.y, 1.34);
            let shorts = within(p.y - 0.985, soft);
            color = mix(color, vec3(0.30, 0.25, 0.17) * (1.0 + 0.2 * grime), shorts);
        } else {
            color = hue(v.wear.z) * (1.0 + 0.20 * grime + 0.06 * weave);
            if (gear & SHORT_SLEEVES) == 0u {
                // Ceket: fermuar, göğüs ve yan cepler.
                let zip = within(m.x - 0.0045, soft) * step(0.0, p.z) * within(p.y - 1.50, soft);
                color = mix(color, vec3(0.05, 0.045, 0.04), zip);
                let chest_pocket = abs(max(abs(m.x - 0.085) - 0.036, abs(p.y - 1.325) - 0.034));
                let side_pocket = abs(max(abs(m.x - 0.090) - 0.045, abs(p.y - 1.030) - 0.038));
                color *= 1.0 - 0.36 * within(min(chest_pocket, side_pocket) - 0.0016, soft) * step(0.0, p.z);
            }
            color *= 1.0 - 0.30 * within(abs(p.y - hem - 0.028) - 0.0018, soft);
            color *= 1.0 + 0.09 * sin(p.y * 95.0 + p.x * 40.0) * within(abs(p.y - 1.08) - 0.06, 0.05) * fine;
        }
        if (gear & PACK) != 0u {
            let strap = within(abs(m.x - 0.108 - (1.40 - p.y) * 0.10) - 0.017, soft) * step(1.10, p.y);
            color = mix(color, vec3(0.040, 0.029, 0.019) * (1.0 + 0.3 * grime), strap);
        }
        return vec4(color, 1.0);
    }

    if p.y < 0.255 && (gear & BAREFOOT) == 0u {
        var color = hue(v.kit.y) * (1.0 + 0.26 * grime);
        let lace = within(abs(fract(p.y / 0.026) - 0.5) * 0.026 - 0.004, soft) * within(abs(m.x - 0.124) - 0.020, soft)
            * step(0.018, p.z) * step(0.070, p.y) * fine;
        color = mix(color, vec3(0.30, 0.26, 0.19), lace * 0.8);
        color *= 1.0 - 0.45 * within(abs(p.y - 0.243) - 0.005, soft);
        color = mix(color, vec3(0.022, 0.020, 0.018), within(p.y - 0.030, soft));
        return vec4(color, 1.0);
    }
    if (gear & BARE_LEGS) != 0u {
        let shorts = within(0.765 - p.y, soft);
        let color = mix(flesh, vec3(0.30, 0.25, 0.17) * (1.0 + 0.2 * grime), shorts);
        return vec4(color, 1.0);
    }
    if p.y < 0.115 && (gear & BAREFOOT) != 0u {
        return vec4(flesh, 1.0);
    }
    var cloth = hue(v.wear.w) * (1.0 + 0.22 * grime + 0.06 * weave);
    let patch_ = max(abs(m.x - 0.112) - 0.042, abs(p.y - 0.500) - 0.060);
    let knee = within(patch_, soft) * step(0.0, p.z);
    cloth *= 1.0 - 0.18 * knee;
    cloth *= 1.0 - 0.30 * within(abs(patch_) - 0.0016, soft) * step(0.0, p.z);
    let pocket = abs(max(abs(p.z) - 0.045, abs(p.y - 0.700) - 0.055));
    cloth *= 1.0 - 0.32 * within(pocket - 0.0016, soft) * step(0.150, m.x);
    cloth *= 1.0 + 0.10 * sin(p.y * 110.0 + p.z * 50.0) * within(abs(p.y - 0.42) - 0.05, 0.05) * fine;
    if (gear & KILT) != 0u {
        let guard = within(max(0.560 - p.y, p.y - 0.900), soft) * step(-0.02, p.z);
        cloth = mix(cloth, plate_hue(v.kit) * (0.8 + 0.3 * grime), guard);
        cloth *= 1.0 - 0.4 * within(abs(p.y - 0.73) - 0.002, soft) * guard;
    }
    return vec4(cloth, 1.0);
}

// Basan ayak zemine biraz girer; tabanı "arkada kalan" sayılmasın.
fn in_ground(v: PersonOut) -> bool { return v.detail.y < 0.13; }
