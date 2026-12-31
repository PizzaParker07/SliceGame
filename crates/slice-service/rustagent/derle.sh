#!/usr/bin/env bash
# DLL'i derler: crates/slice-service/rustagent/slice-canli.dll. `mcs` ister (Debian: mono-mcs).
# Oyunun hiçbir dosyası gerekmez: oyuna adlarla (yansımayla) ulaşılır, tek arayüzün imzası taslak/'ta.
set -euo pipefail
cd "$(dirname "$0")"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mcs -nologo -target:library -out:"$work/Rust.Harmony.dll" taslak/Harmony.cs
mcs -nologo -target:library -optimize+ -warnaserror -out:slice-canli.dll -r:"$work/Rust.Harmony.dll" src/*.cs
ls -l slice-canli.dll
