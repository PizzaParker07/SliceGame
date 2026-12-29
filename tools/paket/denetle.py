#!/usr/bin/env python3
"""Windows programının içinde bütün çizim kodları (shader) ve simge var mı, bayt bayt bakar;
temiz bir Windows'ta bulunmayan DLL istemediğini denetler.

Kullanım: python denetle.py <target/.../release>
"""

import sys
from pathlib import Path

NAMES = ["quad", "opaque_quad", "shadow", "path_tile", "underline"]
NAMES += [f"{kind}_sprite" for kind in ("monochrome", "subpixel", "polychrome")]

sys.stdout.reconfigure(encoding="utf-8")
folder = Path(sys.argv[1])
program = (folder / "slicegame.exe").read_bytes()
found = [file for file in folder.glob("build/**/quad_vs.cso") if file.name == "quad_vs.cso"]
if not found:
    sys.exit("HATA: derlenmiş çizim kodları bulunamadı")
built = max(found, key=lambda file: file.stat().st_mtime).parent
print("çizim kodları:", built)
bad = 0
for name in NAMES:
    for stage in ("vs", "ps"):
        code = (built / f"{name}_{stage}.cso").read_bytes()
        good = code[:4] == b"DXBC" and code in program
        bad += not good
        print("var " if good else "YOK ", f"{name}_{stage}", len(code), "bayt")
icon = (Path(__file__).parent / "simge/slicegame.ico").read_bytes()
start = int.from_bytes(icon[18:22], "little")
good = icon[start : start + int.from_bytes(icon[14:18], "little")] in program
bad += not good
print("var " if good else "YOK ", "simge")


def imports(program: bytes) -> list[str]:
    """Programın açılırken istediği DLL'ler (PE içe aktarma tablosu)."""

    def number(at: int, size: int = 4) -> int:
        return int.from_bytes(program[at : at + size], "little")

    head = number(0x3C) + 4
    count, optional = number(head + 2, 2), head + 20
    first = optional + number(head + 16, 2)
    sections = [first + 40 * i for i in range(count)]

    def place(address: int) -> int:
        for section in sections:
            start = number(section + 12)
            if start <= address < start + max(number(section + 8), number(section + 16)):
                return address - start + number(section + 20)
        raise ValueError(hex(address))

    names = []
    # 64 bit programda veri klasörleri 112. bayttan başlar; ikincisi içe aktarmadır.
    at = place(number(optional + 112 + 8))
    while number(at + 12):
        name = place(number(at + 12))
        names.append(program[name : program.index(b"\0", name)].decode().lower())
        at += 20
    return names


# Temiz bir Windows'ta bulunmayanlar.
MISSING = ("vcruntime", "msvcp", "concrt", "dxcompiler", "dxil")
for exe in ("slicegame.exe", "slice-service.exe"):
    needs = imports((folder / exe).read_bytes())
    assert "kernel32.dll" in needs, needs
    extra = [name for name in needs if name.startswith(MISSING)]
    bad += len(extra)
    print(exe, "ek dosya ister:" if extra else "yalnız Windows'un kendi dosyalarını ister:", *(extra or needs))
sys.exit(bad and "HATA: programın içinde eksik var")
