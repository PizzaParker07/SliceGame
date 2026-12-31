#!/usr/bin/env bash
# Aracıyı derler: crates/slice-service/agent/slice-live.jar. JDK 9 ya da sonrası ister; çıktı Java 8'de
# de çalışır. Oyunun hiçbir dosyası gerekmez. Dosya zamanları sabittir: aynı JDK aynı jar'ı üretir.
set -euo pipefail
cd "$(dirname "$0")"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
javac --release 8 -Xlint:-options -encoding UTF-8 -d "$work" src/slicegame/live/*.java
cat > "$work/MANIFEST" <<'M'
Premain-Class: slicegame.live.Agent
Boot-Class-Path: slice-live.jar
M
rm -f slice-live.jar
jar --create --file slice-live.jar --manifest "$work/MANIFEST" --date=2026-01-01T00:00:00Z -C "$work" slicegame
ls -l slice-live.jar
