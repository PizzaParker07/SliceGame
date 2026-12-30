"""Paketi çalıştırma izinlerini koruyarak zip'ler: zip.py <SliceGame.app> <çıktı.zip>"""

import sys
import zipfile
from pathlib import Path

app, out = Path(sys.argv[1]), Path(sys.argv[2])
with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as package:
    for path in [app, *sorted(app.rglob("*"))]:
        package.write(path, path.relative_to(app.parent))
