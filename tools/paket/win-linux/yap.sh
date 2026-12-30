#!/usr/bin/env bash
# Windows DENEME paketini Linux'ta, Microsoft'un aracı olmadan yapar. Ne yaptığı BENIOKU.md'dedir.
#
# Kullanım: tools/paket/win-linux/yap.sh
# Çıktı: target/paket/SliceGame-<sürüm>-deneme-windows-x64.zip
# Gerekenler: x86_64 Linux, rustup, C derleyicisi (cc), curl, tar, xz, python3
set -euo pipefail

root=$(cd "$(dirname "$0")/../../.." && pwd)
here=$root/tools/paket/win-linux
cd "$root"
[ "$(uname -sm)" = "Linux x86_64" ] || { echo "HATA: x86_64 Linux ister" >&2; exit 1; }
for need in rustup cargo cc curl tar xz python3 sha256sum; do
    command -v "$need" >/dev/null || { echo "HATA: $need kurulu değil" >&2; exit 1; }
done
rust=x86_64-pc-windows-gnullvm
work=$root/target/win-linux
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)

# --- Araçlar: sürüm ve özet sabit ---
. "$root/tools/paket/arac.sh"
fetch "$work/arac" llvm-mingw-20261215 \
    https://github.com/mstorsjo/llvm-mingw/releases/download/20261215/llvm-mingw-20261215-ucrt-ubuntu-22.04-x86_64.tar.xz \
    7f4e94c4c3a22644d55d161c15c3c0cb4aae2373a83af87e460bb8c0af7058be
rustup target add "$rust" >/dev/null 2>&1
rustup component add llvm-tools >/dev/null 2>&1
cargo fetch --locked --target "$rust"

# Derlemeden önce: hazır çizim kodları bu GPUI'nin mi? Yanlışsa hata ancak açılışta görünürdü.
python3 "$here/denetle.py" kodlar

# --- Derleme ---
# Klasör sona eklenir: içinde adı `clang` olan araçlar da var, Linux'unkilerin önüne geçmesinler.
export PATH=$PATH:$work/arac/llvm-mingw-20261215/bin
export CC_x86_64_pc_windows_gnullvm=x86_64-w64-mingw32-clang AR_x86_64_pc_windows_gnullvm=llvm-ar
export CXX_x86_64_pc_windows_gnullvm=x86_64-w64-mingw32-clang++
export CARGO_TARGET_X86_64_PC_WINDOWS_GNULLVM_LINKER=x86_64-w64-mingw32-clang
# Derleyicinin kendi kitaplığı (libunwind) programın içine girsin, yanında DLL istemesin.
export CARGO_TARGET_X86_64_PC_WINDOWS_GNULLVM_RUSTFLAGS="-C target-feature=+crt-static"
export GPUI_SHADERS_DIR=$root/tools/windows/shaders CARGO_TARGET_DIR=$work/derleme
cargo build --release --locked --target "$rust" -p slice-app -p slice-service

# --- Denetim ve paket ---
built=$work/derleme/$rust/release
python3 "$here/denetle.py" programlar "$built" "$version"
runtime=$work/arac/llvm-mingw-20261215
python3 tools/paket/lisanslar.py "$rust" "$work/LISANSLAR.txt" \
    "MinGW-w64 kitaplığı=$runtime/x86_64-w64-mingw32/share/mingw32/COPYING.MinGW-w64-runtime.txt" \
    "winpthreads (MinGW-w64)=$runtime/x86_64-w64-mingw32/share/mingw32/COPYING.winpthreads.txt" \
    "LLVM libunwind ve compiler-rt=$runtime/LICENSE.TXT"
folder=$root/target/paket/SliceGame
zip=$root/target/paket/SliceGame-$version-deneme-windows-x64.zip
rm -rf "$folder" "$zip"
mkdir -p "$folder"
cp "$built/"{slicegame,slice-service}.exe "$work/LISANSLAR.txt" "$folder/"
{
    cat <<EOF
!!! DENEME PAKETİ - GERÇEK WINDOWS'TA AÇILMADI !!!
Bu paket ($version) Linux'ta yapıldı ve yalnız dosya olarak denetlendi. Açılmazsa
çıkan yazıyı bize gönder. Eski sürümünü silme, sunucularının yedeğini al.

EOF
    cat tools/paket/OKU.txt
} | sed 's/\r$//; s/$/\r/' >"$folder/OKU.txt"
python3 tools/paket/zip.py "$folder" "$zip"
python3 tools/paket/icerik.py "$zip"
rm -rf "$folder"
ls -l "$zip"
