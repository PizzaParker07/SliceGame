//! Oyunun rastgele sayı üreteçleri ve tohum karıştırma yolları.

/// Dünya üretiminde kullanılan üreteçlerin ortak yüzü.
pub trait Random {
    fn next_long(&mut self) -> i64;
    fn next_int(&mut self, bound: i32) -> i32;
    fn next_double(&mut self) -> f64;
}

/// Java'nın `java.util.Random` sınıfı (48 bitlik doğrusal üreteç).
#[derive(Clone)]
pub struct Legacy(i64);

const MULTIPLIER: i64 = 0x5_DEEC_E66D;
const MASK: i64 = (1 << 48) - 1;

impl Legacy {
    pub fn new(seed: i64) -> Self {
        Self((seed ^ MULTIPLIER) & MASK)
    }

    pub fn next(&mut self, bits: u32) -> i32 {
        self.0 = self.0.wrapping_mul(MULTIPLIER).wrapping_add(11) & MASK;
        (self.0 >> (48 - bits)) as i32
    }

    pub fn skip(&mut self, count: usize) {
        for _ in 0..count {
            self.next(32);
        }
    }
}

impl Random for Legacy {
    fn next_long(&mut self) -> i64 {
        let high = i64::from(self.next(32)) << 32;
        high.wrapping_add(i64::from(self.next(32)))
    }

    fn next_int(&mut self, bound: i32) -> i32 {
        if bound & (bound - 1) == 0 {
            return ((i64::from(bound) * i64::from(self.next(31))) >> 31) as i32;
        }
        loop {
            let bits = self.next(31);
            let value = bits % bound;
            if bits.wrapping_sub(value).wrapping_add(bound - 1) >= 0 {
                return value;
            }
        }
    }

    fn next_double(&mut self) -> f64 {
        let high = i64::from(self.next(26)) << 27;
        (high + i64::from(self.next(27))) as f64 / (1_i64 << 53) as f64
    }
}

/// 1.18 ile gelen xoroshiro128++.
#[derive(Clone)]
pub struct Xoroshiro {
    low: u64,
    high: u64,
}

const GOLDEN: u64 = 0x9E37_79B9_7F4A_7C15;
const SILVER: u64 = 0x6A09_E667_F3BC_C909;

fn stafford(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

impl Xoroshiro {
    pub fn new(seed: i64) -> Self {
        let low = seed as u64 ^ SILVER;
        Self::from_state(stafford(low), stafford(low.wrapping_add(GOLDEN)))
    }

    fn from_state(low: u64, high: u64) -> Self {
        if low | high == 0 {
            // Sıfır durumunda üreteç takılır; oyun da bu iki sabiti koyar.
            return Self {
                low: GOLDEN,
                high: SILVER,
            };
        }
        Self { low, high }
    }

    fn next(&mut self) -> u64 {
        let (low, mut high) = (self.low, self.high);
        let out = low.wrapping_add(high).rotate_left(17).wrapping_add(low);
        high ^= low;
        self.low = low.rotate_left(49) ^ high ^ (high << 21);
        self.high = high.rotate_left(28);
        out
    }
}

impl Random for Xoroshiro {
    fn next_long(&mut self) -> i64 {
        self.next() as i64
    }

    fn next_int(&mut self, bound: i32) -> i32 {
        let bound = bound as u32;
        let mut product = u64::from(self.next() as u32) * u64::from(bound);
        if (product as u32) < bound {
            let limit = bound.wrapping_neg() % bound;
            while (product as u32) < limit {
                product = u64::from(self.next() as u32) * u64::from(bound);
            }
        }
        (product >> 32) as i32
    }

    fn next_double(&mut self) -> f64 {
        (self.next() >> 11) as f64 * (1.0 / (1_i64 << 53) as f64)
    }
}

/// Ada göre üreteç veren kaynak: her gürültü kendi adından tohumlanır.
#[derive(Clone)]
pub enum Named {
    Legacy(i64),
    Xoroshiro(u64, u64),
}

impl Named {
    pub fn new(seed: i64, legacy: bool) -> Self {
        if legacy {
            Self::Legacy(Legacy::new(seed).next_long())
        } else {
            Self::fork(&mut Xoroshiro::new(seed))
        }
    }

    fn fork(random: &mut Xoroshiro) -> Self {
        Self::Xoroshiro(random.next(), random.next())
    }

    /// Bu addan türeyen iki alt kaynak; çift gürültünün iki yarısı içindir.
    pub fn pair(&self, name: &str) -> [Self; 2] {
        match self {
            Self::Legacy(seed) => {
                let mut random = Legacy::new(i64::from(string_hash(name)) ^ seed);
                [(); 2].map(|()| Self::Legacy(random.next_long()))
            }
            Self::Xoroshiro(..) => {
                let mut random = self.xoroshiro(name);
                [(); 2].map(|()| Self::fork(&mut random))
            }
        }
    }

    fn xoroshiro(&self, name: &str) -> Xoroshiro {
        let Self::Xoroshiro(low, high) = self else {
            unreachable!("yalnız xoroshiro kaynağında çağrılır")
        };
        let [a, b] = md5(name.as_bytes());
        Xoroshiro::from_state(a ^ low, b ^ high)
    }

    /// Bu adın üretecini verir.
    pub fn with<T>(&self, name: &str, run: impl FnOnce(&mut dyn Random) -> T) -> T {
        match self {
            Self::Legacy(seed) => run(&mut Legacy::new(i64::from(string_hash(name)) ^ seed)),
            Self::Xoroshiro(..) => run(&mut self.xoroshiro(name)),
        }
    }
}

/// Java'nın `String.hashCode` kuralı.
pub fn string_hash(text: &str) -> i32 {
    text.encode_utf16().fold(0, |hash: i32, unit| {
        hash.wrapping_mul(31).wrapping_add(i32::from(unit))
    })
}

/// Oyunun kabul ettiği gibi: sayıysa sayı, değilse yazının özeti. Boş yazı burada 0'dır; oyun
/// boşta kendisi rastgele tohum seçer ve gerçek tohum dünya dosyasında yazar.
pub fn parse_seed(text: &str) -> i64 {
    let text = text.trim();
    // `Long.parseLong` baştaki `+` işaretini de kabul eder; Rust da eder.
    text.parse()
        .unwrap_or_else(|_| i64::from(string_hash(text)))
}

/// MD5; güvenlik için değil, oyun gürültü adlarını bununla tohuma çevirdiği için.
fn md5(input: &[u8]) -> [u64; 2] {
    const SHIFTS: [[u32; 4]; 4] = [
        [7, 12, 17, 22],
        [5, 9, 14, 20],
        [4, 11, 16, 23],
        [6, 10, 15, 21],
    ];
    let mut state: [u32; 4] = [0x6745_2301, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476];
    let mut data = input.to_vec();
    data.push(0x80);
    data.resize(data.len().next_multiple_of(64), 0);
    if data.len() - input.len() < 9 {
        data.resize(data.len() + 64, 0);
    }
    let end = data.len() - 8;
    data[end..].copy_from_slice(&(input.len() as u64 * 8).to_le_bytes());
    for block in data.as_chunks::<64>().0 {
        let word = |i: usize| u32::from_le_bytes([0, 1, 2, 3].map(|b| block[i * 4 + b]));
        let [mut a, mut b, mut c, mut d] = state;
        for i in 0..64 {
            let (mix, index) = match i / 16 {
                0 => ((b & c) | (!b & d), i),
                1 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                2 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), (7 * i) % 16),
            };
            let constant = (((i + 1) as f64).sin().abs() * 4_294_967_296.0) as u32;
            let sum = a
                .wrapping_add(mix)
                .wrapping_add(constant)
                .wrapping_add(word(index));
            (a, d, c) = (d, c, b);
            b = b.wrapping_add(sum.rotate_left(SHIFTS[i / 16][i % 4]));
        }
        for (slot, value) in state.iter_mut().zip([a, b, c, d]) {
            *slot = slot.wrapping_add(value);
        }
    }
    let half = |a: u32, b: u32| (u64::from(a.swap_bytes()) << 32) | u64::from(b.swap_bytes());
    [half(state[0], state[1]), half(state[2], state[3])]
}

/// Tohumun SHA-256 özetinin ilk sekiz baytı. Oyun, hücre kenarlarını bununla oynatır ki oyuncu
/// oradan asıl tohumu bulamasın.
pub fn hashed_seed(seed: i64) -> i64 {
    let primes = (2_u32..).filter(|n| (2..*n).take_while(|d| d * d <= *n).all(|d| n % d != 0));
    let primes: Vec<f64> = primes.take(64).map(f64::from).collect();
    let fraction = |v: f64| (v.fract() * 4_294_967_296.0) as u32;
    let start: [u32; 8] = std::array::from_fn(|i| fraction(primes[i].sqrt()));
    let mut words = [0_u32; 64];
    let bytes = seed.to_le_bytes();
    words[0] = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    words[1] = u32::from_be_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
    (words[2], words[15]) = (0x8000_0000, 64);
    let turn = |v: u32, by: [u32; 3]| by.map(|b| v.rotate_right(b)).iter().fold(0, |a, b| a ^ b);
    for i in 16..64 {
        let (a, b) = (words[i - 15], words[i - 2]);
        let near = a.rotate_right(7) ^ a.rotate_right(18) ^ (a >> 3);
        let far = b.rotate_right(17) ^ b.rotate_right(19) ^ (b >> 10);
        words[i] = words[i - 16]
            .wrapping_add(near)
            .wrapping_add(words[i - 7])
            .wrapping_add(far);
    }
    let mut s = start;
    for i in 0..64 {
        let [a, b, c, d, e, f, g, h] = s;
        let first = h
            .wrapping_add(turn(e, [6, 11, 25]))
            .wrapping_add((e & f) ^ (!e & g))
            .wrapping_add(fraction(primes[i].cbrt()))
            .wrapping_add(words[i]);
        let second = turn(a, [2, 13, 22]).wrapping_add((a & b) ^ (a & c) ^ (b & c));
        s = [
            first.wrapping_add(second),
            a,
            b,
            c,
            d.wrapping_add(first),
            e,
            f,
            g,
        ];
    }
    let half = |i: usize| start[i].wrapping_add(s[i]).to_be_bytes();
    let ([a, b, c, d], [e, f, g, h]) = (half(0), half(1));
    i64::from_le_bytes([a, b, c, d, e, f, g, h])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn md5_known_values() {
        assert_eq!(md5(b""), [0xd41d_8cd9_8f00_b204, 0xe980_0998_ecf8_427e]);
        assert_eq!(md5(b"abc"), [0x9001_5098_3cd2_4fb0, 0xd696_3f7d_28e1_7f72]);
        // 56–63 bayt arası, uzunluk için ikinci blok ister.
        let long = [b'a'; 60];
        assert_eq!(md5(&long)[0], 0xcc7e_d669_cf88_f201);
    }

    #[test]
    fn hash_known_value() {
        // printf '\1\0\0\0\0\0\0\0' | sha256sum
        assert_eq!(
            hashed_seed(1).to_le_bytes(),
            [0x7c, 0x9f, 0xa1, 0x36, 0xd4, 0x41, 0x3f, 0xa6]
        );
    }

    #[test]
    fn seeds_follow_java() {
        assert_eq!(parse_seed("123"), 123);
        assert_eq!(parse_seed(" -5 "), -5);
        assert_eq!(parse_seed("+7"), 7);
        assert_eq!(parse_seed("glacier"), 108_181_935);
        assert_eq!(parse_seed("North Carolina"), -343_522_682);
        assert_eq!(parse_seed("9223372036854775808"), -1_773_151_197);
        assert_eq!(parse_seed(""), 0);
    }

    #[test]
    fn legacy_follows_java() {
        let mut random = Legacy::new(42);
        assert_eq!(random.next_int(100), 30);
        assert_eq!(random.next_int(100), 63);
        assert_eq!(Legacy::new(0).next_long(), -4_962_768_465_676_381_896);
    }
}
