#!/usr/bin/env bash
# Mac paketini Linux'ta, Apple'ın SDK'sı olmadan yapar. Ne yaptığı BENIOKU.md'dedir.
#
# Kullanım: tools/paket/mac-linux/yap.sh apple-silicon|intel
# Çıktı: target/paket/SliceGame-<sürüm>-mac-<ad>.zip
# Gerekenler: x86_64 Linux, rustup, C derleyicisi (cc), curl, tar, xz, patch, python3
set -euo pipefail

case "${1:-}" in
apple-silicon) arch=arm64 rust=aarch64-apple-darwin zig_target=aarch64-macos.12.0 ;;
intel) arch=x86_64 rust=x86_64-apple-darwin zig_target=x86_64-macos.12.0 ;;
*) echo "Kullanım: $0 apple-silicon|intel" >&2; exit 2 ;;
esac
name=$1
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../.." && pwd)
cd "$root"
[ "$(uname -sm)" = "Linux x86_64" ] || { echo "HATA: x86_64 Linux ister" >&2; exit 1; }
for need in rustup cargo cc curl tar xz patch python3 sha256sum; do
    command -v "$need" >/dev/null || { echo "HATA: $need kurulu değil" >&2; exit 1; }
done

work=$root/target/mac-linux
tools=$work/arac sdk=$work/sdk-$arch source=$work/kaynak apple=$work/yama/gpui_platform_apple
bin=$work/bin
mkdir -p "$tools" "$bin"

# --- Araçlar: sürüm ve özet sabit ---
fetch() { # ad, adres, sha256
    local to=$tools/$1
    if [ ! -d "$to" ]; then
        echo "iniyor: $1"
        curl -fsSL --retry 3 -o "$to.indi" "$2"
        echo "$3  $to.indi" | sha256sum -c --quiet || { rm -f "$to.indi"; echo "HATA: $1 özeti tutmadı" >&2; exit 1; }
        rm -rf "$to.yeni" && mkdir "$to.yeni"
        tar -xf "$to.indi" -C "$to.yeni" --strip-components 1
        rm "$to.indi" && mv "$to.yeni" "$to"
    fi
}
fetch zig-0.13.0 https://ziglang.org/download/0.13.0/zig-linux-x86_64-0.13.0.tar.xz \
    d45312e61ebcc48032b77bc4cf7fd6915c11fa16e4aad116b66c9468211230ea
fetch rcodesign-0.29.0 "https://github.com/indygreg/apple-platform-rs/releases/download/apple-codesign%2F0.29.0/apple-codesign-0.29.0-x86_64-unknown-linux-musl.tar.gz" \
    dbe85cedd8ee4217b64e9a0e4c2aef92ab8bcaaa41f20bde99781ff02e600002
# Bağlayıcı (rust-lld) ve denetim araçları Rust'ın kendi sürümüyle gelir.
rustup target add "$rust" >/dev/null 2>&1
rustup component add llvm-tools >/dev/null 2>&1
linker=$(rustc --print sysroot)/lib/rustlib/x86_64-unknown-linux-gnu/bin/rust-lld
[ -x "$linker" ] || { echo "HATA: Rust'ın bağlayıcısı yok: $linker" >&2; exit 1; }

# --- Tanımlar: bizim listemiz + Zig'in libSystem'ı ---
rm -rf "$sdk"
python3 "$here/cagrilar.py" tanim "$sdk" "$arch"
cp "$tools/zig-0.13.0/lib/libc/darwin/libSystem.tbd" "$sdk/usr/lib/"
for alias in libSystem.B libc libm; do ln -sf libSystem.tbd "$sdk/usr/lib/$alias.tbd"; done

# --- Kaynak: ayrı kopya, çünkü yamalı crate Cargo.lock'u değiştirir ---
rm -rf "$source" && mkdir -p "$source"
git ls-files -z --cached --others --exclude-standard | tar -c --null -T - --ignore-failed-read 2>/dev/null | tar -x -C "$source"
cargo fetch --locked --target "$rust"
where() { # crate adı: indiği klasör
    cargo metadata --locked --format-version 1 --filter-platform "$rust" | python3 -c '
import json, os, sys
print(*[os.path.dirname(p["manifest_path"]) for p in json.load(sys.stdin)["packages"] if p["name"] == sys.argv[1]])' "$1"
}
rm -rf "$work/yama" && mkdir -p "$work/yama"
cp -r "$(where gpui_platform_apple)" "$apple"
# Derleme betiği GPUI'nin kaynağını önce yanında arar.
ln -s "$(where gpui)" "$work/yama/gpui"
# Yama bu sürüme göredir; GPUI değişince uymazsa burada durur.
patch -s -p1 -d "$apple" <"$here/gpui_platform_apple.patch"

# --- Derleme ---
ln -sf "$here/zig.sh" "$bin/cc" && ln -sf "$here/zig.sh" "$bin/ar"
export SLICE_ZIG=$tools/zig-0.13.0/zig SLICE_ZIG_TARGET=$zig_target
export ZIG_GLOBAL_CACHE_DIR=$work/zig-onbellek ZIG_LOCAL_CACHE_DIR=$work/zig-onbellek
under=${rust//-/_} upper=$(echo "${rust//-/_}" | tr a-z A-Z)
export "CC_$under=$bin/cc" "AR_$under=$bin/ar"
export "CARGO_TARGET_${upper}_LINKER=$linker"
export SDKROOT=$sdk MACOSX_DEPLOYMENT_TARGET=12.0 CARGO_TARGET_DIR=$work/derleme
build() { # crate, program, ek seçenekler
    local crate=$1 program=$2
    shift 2
    echo "derleniyor: $program ($rust)"
    (cd "$source" && cargo rustc --release --target "$rust" -p "$crate" --bin "$program" \
        --config "patch.crates-io.gpui_platform_apple.path='$apple'" "$@")
}
flags=(-C linker-flavor=ld64.lld -C link-arg=-platform_version -C link-arg=macos -C link-arg=12.0 -C link-arg=15.5)
# Apple'ın bağlayıcısı Apple Silicon'da adres tablosunu yeni biçimde yazar; aynısı olsun.
if [ "$arch" = arm64 ]; then flags+=(-C link-arg=-fixup_chains); fi
for framework in ColorSync CoreServices; do
    extra+=(-C link-arg=-framework -C "link-arg=$framework")
done
build slice-service slice-service -- "${flags[@]}"
build slice-app slicegame --features gpui_platform/runtime_shaders -- "${flags[@]}" "${extra[@]}"
# Yama dışında hiçbir bağımlılık değişmemiş olmalı.
python3 - Cargo.lock "$source/Cargo.lock" <<'PY'
import sys, tomllib
old, new = (
    {(p["name"], p["version"]) for p in tomllib.load(open(path, "rb"))["package"]} for path in sys.argv[1:]
)
if old != new:
    sys.exit(f"HATA: derlemede bağımlılıklar değişti: {sorted(old ^ new)}")
PY

# --- Paket ---
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
app=$root/target/paket/SliceGame.app
zip=$root/target/paket/SliceGame-$version-mac-$name.zip
rm -rf "$app" "$zip"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
sed "s/@SURUM@/$version/" tools/paket/Info.plist >"$app/Contents/Info.plist"
cp tools/paket/simge/slicegame.icns "$app/Contents/Resources/"
python3 tools/paket/lisanslar.py "$rust" "$app/Contents/Resources/LISANSLAR.txt"
cp "$work/derleme/$rust/release/"{slicegame,slice-service} "$app/Contents/MacOS/"
sign=$tools/rcodesign-0.29.0/rcodesign
"$sign" sign --binary-identifier io.github.pizzaparker07.slicegame.service "$app/Contents/MacOS/slice-service" 2>"$work/imza.log"
"$sign" sign "$app" 2>>"$work/imza.log"
python3 "$here/cagrilar.py" denetle "$app" "$arch"
python3 "$here/zip.py" "$app" "$zip"
python3 tools/paket/icerik.py "$zip"
rm -rf "$app"
ls -l "$zip"
