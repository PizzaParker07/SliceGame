//! Windows'ta .exe'ye simgeyi ve sürüm bilgisini gömer. Öteki sistemlerde bir şey yapmaz.
//!
//! Derlenmiş kaynak dosyası (`.res`) basit bir biçimdir; Windows SDK'sı ya da ek bağımlılık
//! istemeden burada yazılır. MSVC'nin ve LLVM'in bağlayıcısı onu doğrudan alır.

use std::{env, fs, path::Path};

const ICON: &str = "../../tools/paket/simge/slicegame.ico";

fn main() {
    // Tarayıcı görünümü (`webview.rs`) nerede var? Cargo.toml'daki koşulun aynısı.
    println!("cargo:rustc-check-cfg=cfg(webview)");
    let is = |name: &str| std::env::var(name).unwrap_or_default();
    let windows = is("CARGO_CFG_TARGET_OS") == "windows" && is("CARGO_CFG_TARGET_ABI") != "llvm";
    if windows || is("CARGO_CFG_TARGET_OS") == "macos" {
        println!("cargo:rustc-cfg=webview");
    }
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={ICON}");
    let target = |name: &str| env::var(name).unwrap_or_default();
    if target("CARGO_CFG_TARGET_OS") != "windows" {
        return;
    }
    let takes_res =
        target("CARGO_CFG_TARGET_ENV") == "msvc" || target("CARGO_CFG_TARGET_ABI") == "llvm";
    if !takes_res {
        println!("cargo:warning=Simge yalnızca msvc ve gnullvm hedefinde gömülür.");
        return;
    }
    let path = Path::new(&target("OUT_DIR")).join("slicegame.res");
    let icon = fs::read(ICON).expect("simge okunamadı");
    fs::write(&path, resources(&icon)).expect("kaynak dosyası yazılamadı");
    println!("cargo:rustc-link-arg-bins={}", path.display());
}

fn resources(ico: &[u8]) -> Vec<u8> {
    let short = |at: usize| u16::from_le_bytes([ico[at], ico[at + 1]]);
    let long = |at: usize| u32::from_le_bytes(ico[at..at + 4].try_into().unwrap()) as usize;
    let mut out = Vec::new();
    // Dosya boş bir kayıtla başlar.
    record(&mut out, 0, 0, 0, &[]);
    let count = short(4);
    // Grup, .ico'nun başlığıyla aynıdır; yalnız dosyadaki yer, resmin numarasıyla değişir.
    let mut group = ico[..6].to_vec();
    for i in 0..count {
        let entry = 6 + 16 * usize::from(i);
        let (size, at) = (long(entry + 8), long(entry + 12));
        record(&mut out, 3, i + 1, 0x1010, &ico[at..at + size]);
        group.extend(&ico[entry..entry + 12]);
        group.extend((i + 1).to_le_bytes());
    }
    // GPUI pencere simgesini 1 numaralı gruptan alır.
    record(&mut out, 14, 1, 0x1030, &group);
    record(&mut out, 16, 1, 0x0030, &version());
    out
}

fn record(out: &mut Vec<u8>, kind: u16, name: u16, flags: u16, data: &[u8]) {
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(32u32.to_le_bytes());
    for number in [0xFFFF, kind, 0xFFFF, name] {
        out.extend(number.to_le_bytes());
    }
    out.extend(0u32.to_le_bytes());
    out.extend(flags.to_le_bytes());
    // Dil: sürüm bilgisi ve simge için İngilizce (ABD), Windows'un varsayılanı.
    out.extend(if kind == 0 { 0u16 } else { 0x0409 }.to_le_bytes());
    out.extend([0; 8]);
    out.extend(data);
    pad(out);
}

fn pad(out: &mut Vec<u8>) {
    out.resize(out.len().next_multiple_of(4), 0);
}

/// Dosya özelliklerinde ve Görev Yöneticisi'nde görünen ad ve sürüm.
fn version() -> Vec<u8> {
    let text = env::var("CARGO_PKG_VERSION").unwrap_or_default();
    let mut parts = text.split('.').map(|p| p.parse::<u16>().unwrap_or(0));
    let mut next = || u32::from(parts.next().unwrap_or(0));
    let (high, low) = (next() << 16 | next(), next() << 16);
    let mut fixed = Vec::new();
    for number in [
        0xFEEF_04BD,
        0x0001_0000,
        high,
        low,
        high,
        low,
        0x3F,
        0,
        0x0004_0004,
        1,
        0,
        0,
        0,
    ] {
        fixed.extend(u32::to_le_bytes(number));
    }
    let strings: Vec<_> = [
        ("FileDescription", "SliceGame"),
        ("ProductName", "SliceGame"),
        ("FileVersion", &text),
        ("ProductVersion", &text),
    ]
    .iter()
    .map(|(key, value)| {
        let value = wide(value);
        block(key, 1, (value.len() / 2) as u16, &value, &[])
    })
    .collect();
    let table = block("040904B0", 1, 0, &[], &strings);
    let names = block("StringFileInfo", 1, 0, &[], &[table]);
    let language = [0x0409u16.to_le_bytes(), 0x04B0u16.to_le_bytes()].concat();
    let translation = block("Translation", 0, 4, &language, &[]);
    let languages = block("VarFileInfo", 1, 0, &[], &[translation]);
    block(
        "VS_VERSION_INFO",
        0,
        fixed.len() as u16,
        &fixed,
        &[names, languages],
    )
}

fn wide(text: &str) -> Vec<u8> {
    let units = text.encode_utf16().chain([0]);
    units.flat_map(u16::to_le_bytes).collect()
}

fn block(key: &str, text: u16, length: u16, value: &[u8], children: &[Vec<u8>]) -> Vec<u8> {
    let mut out = [0u16, length, text]
        .into_iter()
        .flat_map(u16::to_le_bytes)
        .collect::<Vec<u8>>();
    out.extend(wide(key));
    pad(&mut out);
    out.extend(value);
    for child in children {
        pad(&mut out);
        out.extend(child);
    }
    let size = (out.len() as u16).to_le_bytes();
    out[..2].copy_from_slice(&size);
    out
}
