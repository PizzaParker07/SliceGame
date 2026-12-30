//! Oyunun dosyası repoya konmaz: testler kendi küçük haritasını yazar.
#![allow(dead_code)]

/// Hücre kenarı 4 metre olan ada; `side` topoloji ve zemin türü hücresi, 2'nin kuvveti.
pub struct Synth {
    pub size: u32,
    pub side: usize,
    pub biomes: usize,
    pub monument: u32,
}

impl Default for Synth {
    fn default() -> Self {
        Self {
            size: 1024,
            side: 256,
            biomes: 5,
            monument: 779_654_519,
        }
    }
}

pub fn varint(mut value: u64, out: &mut Vec<u8>) {
    while value >= 0x80 {
        out.push(value as u8 | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

pub fn number(field: u64, value: u64, out: &mut Vec<u8>) {
    varint(field << 3, out);
    varint(value, out);
}

pub fn bytes(field: u64, value: &[u8], out: &mut Vec<u8>) {
    varint(field << 3 | 2, out);
    varint(value.len() as u64, out);
    out.extend(value);
}

pub fn float(field: u64, value: f32, out: &mut Vec<u8>) {
    varint(field << 3 | 5, out);
    out.extend(value.to_le_bytes());
}

pub fn vector(at: [f32; 3]) -> Vec<u8> {
    let mut out = Vec::new();
    for (i, v) in at.iter().enumerate().filter(|(_, v)| **v != 0.0) {
        float(i as u64 + 1, *v, &mut out);
    }
    out
}

fn layer(name: &str, data: &[u8], out: &mut Vec<u8>) {
    let mut one = Vec::new();
    bytes(1, name.as_bytes(), &mut one);
    bytes(2, data, &mut one);
    bytes(2, &one, out);
}

fn path(name: &str, width: f32, rank: u64, nodes: &[[f32; 3]], out: &mut Vec<u8>) {
    let mut one = Vec::new();
    bytes(1, name.as_bytes(), &mut one);
    float(5, width, &mut one);
    nodes.iter().for_each(|n| bytes(15, &vector(*n), &mut one));
    number(16, rank, &mut one);
    bytes(4, &one, out);
}

/// Oyunun adımı.
pub fn step(metres: f32) -> i16 {
    ((metres + 500.0) / 1000.0 * 32766.0).round() as i16
}

/// Ortası 60 metre, denize inen, doğusu batısından alçak ada; batısında denizden alçak kuru çukur.
pub fn island(x: f32, z: f32) -> f32 {
    if (x + 200.0).hypot(z - 100.0) < 20.0 {
        return -15.0;
    }
    60.0 - (x * x + z * z).sqrt() * 0.2 - x * 0.02
}

impl Synth {
    pub fn protobuf(&self) -> Vec<u8> {
        let mut out = Vec::new();
        let size = self.size as f32;
        number(1, self.size.into(), &mut out);
        let corners = self.side + 1;
        let place = |i: usize, n: usize| ((i as f32) / n as f32 - 0.5) * size;
        let mut ground = Vec::new();
        for z in 0..corners {
            for x in 0..corners {
                let y = island(place(x, self.side), place(z, self.side));
                ground.extend(step(y).to_le_bytes());
            }
        }
        layer("terrain", &ground, &mut out);
        layer("height", &ground, &mut out);
        layer("water", &vec![0; corners * corners * 2], &mut out);
        let area = self.side * self.side;
        // Kuzey kar, güney çim.
        let mut splat = vec![0; area * 8];
        let mut biome = vec![0; area * self.biomes];
        let mut bits = Vec::new();
        for i in 0..area {
            let north = i / self.side >= self.side * 5 / 8;
            splat[area * if north { 1 } else { 4 } + i] = 255;
            biome[area * if north { 3 } else { 1 } + i] = 255;
            let (x, z) = (
                place(i % self.side, self.side),
                place(i / self.side, self.side),
            );
            let sea = island(x, z) < 0.0 && x.hypot(z) > 250.0;
            let road = (z + 60.0).abs() < 5.0 && x.abs() < 150.0;
            let road = if road { 1_u32 << 11 } else { 0 };
            bits.extend((road | if sea { 1 << 7 } else { 1 }).to_le_bytes());
        }
        layer("splat", &splat, &mut out);
        layer("biome", &biome, &mut out);
        layer("topology", &bits, &mut out);
        layer("alpha", &vec![255; area], &mut out);
        let mut one = Vec::new();
        bytes(1, b"Monument", &mut one);
        // Feribot iskelesi: engeli 200 metre yarıçaplı küre.
        number(2, self.monument.into(), &mut one);
        bytes(3, &vector([100.0, 12.5, -40.0]), &mut one);
        bytes(4, &vector([0.0, 90.0, 0.0]), &mut one);
        bytes(5, &vector([1.0, 1.0, 1.0]), &mut one);
        bytes(3, &one, &mut out);
        let road = [
            // Zeminden alçak: yüksek olsa köprü sayılırdı.
            [-150.0, 10.0, -60.0],
            [0.0, 10.0, -60.0],
            [150.0, 10.0, -60.0],
        ];
        path("Road 0", 10.0, 1, &road, &mut out);
        path("Rail 0", 4.0, 0, &road, &mut out);
        // Sonraki sürümün ekleyebileceği alan.
        number(99, 7, &mut out);
        out
    }

    pub fn file(&self) -> Vec<u8> {
        wrap(&self.protobuf())
    }
}

/// Başlık ve sıkıştırılmamış LZ4 parçaları.
pub fn wrap(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend(10_u32.to_le_bytes());
    out.extend(1_798_618_521_778_u64.to_le_bytes());
    for chunk in data.chunks(1 << 20) {
        varint(0, &mut out);
        varint(chunk.len() as u64, &mut out);
        out.extend(chunk);
    }
    out
}
