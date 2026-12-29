#!/usr/bin/env python3
"""Windows programının içinde bütün çizim kodları (shader) ve simge var mı, bayt bayt bakar.

Kullanım: python denetle.py <target/.../release>
"""

import sys
from pathlib import Path

NAMES = ["quad", "opaque_quad", "shadow", "path_tile", "underline"]
NAMES += [f"{kind}_sprite" for kind in ("monochrome", "subpixel", "polychrome")]

sys.stdout.reconfigure(encoding="utf-8")
folder = Path(sys.argv[1])
program = (folder / "slicegame.exe").read_bytes()
built = max(folder.glob("build/gpui_renderer_d3d11-*/out"), key=lambda p: p.stat().st_mtime)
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
sys.exit(bad and "HATA: programın içinde eksik var")
