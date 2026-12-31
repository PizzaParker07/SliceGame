#!/usr/bin/env python3
"""Paketin içinde oyunların dosyası (doku, ses, jar, Rust'ın haritası ve paketleri, SteamCMD)
olmadığını denetler: pakette yalnız beklenen
dosyalar vardır ve programlara gömülü her resim ile ses depodakilerden biridir.

Kullanım: python3 icerik.py <paket.zip>
"""

import struct
import sys
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
# Servise gömülü iki yardımcı da bizimdir: Minecraft'ınki (kaynaktan çıktığını `araci.py kaynak`
# denetler) ve Rust'ınki.
OWN = [
    ROOT / "crates/slice-service/agent/slice-live.jar",
    ROOT / "crates/slice-service/rustagent/slice-canli.dll",
]
WINDOWS = {"slicegame.exe", "slice-service.exe", "OKU.txt", "LISANSLAR.txt"}
MAC = {
    "Contents/Info.plist",
    "Contents/MacOS/slicegame",
    "Contents/MacOS/slice-service",
    "Contents/Resources/LISANSLAR.txt",
    "Contents/Resources/slicegame.icns",
    "Contents/_CodeSignature/CodeResources",
}


def pictures(data: bytes) -> list[bytes]:
    """Veride bütün hâlde duran PNG'ler."""
    found, at = [], data.find(b"\x89PNG\r\n\x1a\n")
    while at >= 0:
        end = at + 8
        while data[end + 4 : end + 8].isalpha():
            size, kind = struct.unpack(">I4s", data[end : end + 8])
            end += 12 + size
            if kind == b"IEND":
                found.append(data[at:end])
                break
        at = data.find(b"\x89PNG\r\n\x1a\n", at + 8)
    return found


def sounds(data: bytes) -> list[bytes]:
    found, at = [], data.find(b"RIFF")
    while at >= 0:
        if data[at + 8 : at + 12] == b"WAVE":
            found.append(data[at : at + 8 + int.from_bytes(data[at + 4 : at + 8], "little")])
        at = data.find(b"RIFF", at + 4)
    return found


def main() -> None:
    ours = b"".join(
        path.read_bytes()
        for place in ("crates/slice-app/assets", "tools/paket/simge")
        for path in sorted((ROOT / place).rglob("*"))
        if path.is_file()
    )
    bad = []
    with zipfile.ZipFile(sys.argv[1]) as package:
        files = [name.replace("\\", "/") for name in package.namelist()]
        files = {name.split("/", 1)[1] for name in files if not name.endswith("/")}
        wanted = MAC if "Contents/Info.plist" in files else WINDOWS
        print("dosyalar:", *sorted(files))
        whole = sum(one.file_size for one in package.infolist())
        print(f"boy: {Path(sys.argv[1]).stat().st_size / 1e6:.1f} MB, açılınca {whole / 1e6:.1f} MB")
        # Beklenen liste bunları zaten dışarıda bırakır; liste değişirse de girmesinler.
        for name in files:
            low = name.lower()
            if low.endswith((".map", ".bundle", ".sav", ".jar")) or "steam" in low or "rustdedicated" in low:
                bad.append(f"oyunun dosyası: {name}")
        if files != wanted:
            bad.append(f"beklenmeyen ya da eksik dosya: {sorted(files ^ wanted)}")
        for name in package.namelist():
            data = package.read(name)
            if name.endswith(("slice-service", "slice-service.exe")):
                for own in OWN:
                    if own.read_bytes() not in data:
                        bad.append(f"{name}: {own.name} yok ya da depodakinden farklı")
                    data = data.replace(own.read_bytes(), b"")
            embedded = pictures(data) + sounds(data)
            alien = [part for part in embedded if part not in ours]
            print(f"{name}: {len(embedded)} gömülü resim ve ses, {len(alien)} yabancı")
            if alien:
                bad.append(f"{name}: depoda olmayan resim ya da ses, {[len(a) for a in alien]} bayt")
            # Ogg ses, jar/zip ya da Unity paketi (`.bundle`) başı.
            for mark in (b"OggS\0\2", b"PK\3\4\x14\0", b"UnityFS\0"):
                if mark in data:
                    bad.append(f"{name}: içinde {mark!r} var")
    sys.exit("HATA: " + "; ".join(bad) if bad else None)


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    sys.stderr.reconfigure(encoding="utf-8")
    main()
