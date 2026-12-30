#!/usr/bin/env bash
# Derlenmiş iki programdan imzasız (ad-hoc) SliceGame.app ve zip yapar.
# Kullanım: tools/paket/mac.sh <programların klasörü> <zip adı>
# Öncesinde: tools/paket/lisanslar.py <hedef> target/LISANSLAR.txt
set -euo pipefail
cd "$(dirname "$0")/../.."
from=$1 name=$2
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
app=target/paket/SliceGame.app
rm -rf target/paket
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
sed "s/@SURUM@/$version/" tools/paket/Info.plist > "$app/Contents/Info.plist"
plutil -lint "$app/Contents/Info.plist"
cp target/LISANSLAR.txt "$app/Contents/Resources/"
cp tools/paket/simge/slicegame.icns "$app/Contents/Resources/"
cp "$from/slicegame" "$from/slice-service" "$app/Contents/MacOS/"
# Önce içteki program, sonra bütün paket imzalanır.
codesign --force -s - -i io.github.pizzaparker07.slicegame.service "$app/Contents/MacOS/slice-service"
codesign --force -s - "$app"
codesign --verify --deep --strict --verbose=2 "$app"
# ditto izinleri ve imzayı korur.
ditto -c -k --keepParent "$app" "target/paket/$name.zip"
ls -l "target/paket/$name.zip"
