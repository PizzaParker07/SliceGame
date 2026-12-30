#!/usr/bin/env python3
"""Eski sürümden geçiş denemesi: eski servis çalışırken yeni uygulama açılır; yeni servis
eskisinin yerine geçmeli, eski süreç bitmelidir. Minecraft sunucusu kurmaz.

Kullanım: python3 gecis.py <eski slice-service> <yeni slicegame>
"""

import json
import os
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from duman import Line, alive, stop_service, wait_for


def main() -> None:
    old_path, app = (Path(arg).resolve() for arg in sys.argv[1:3])
    home = Path(tempfile.mkdtemp(prefix="slice-gecis-"))
    environment = {**os.environ, "SLICEGAME_HOME": str(home)}
    about_path = home / "service.json"

    def about() -> dict | None:
        try:
            return json.loads(about_path.read_text())
        except (OSError, ValueError):  # Değişim anında dosya yoktur.
            return None

    # Eski sürüm de servisini ayrı bir süreç grubunda, penceresiz açardı.
    flags = 0x0800_0000 | 0x0000_0200 if sys.platform == "win32" else 0
    old = subprocess.Popen([str(old_path)], env=environment, creationflags=flags)
    window, service = None, None
    try:
        before = wait_for("eski service.json", about)
        print("eski servis:", before)
        assert before["pid"] == old.pid

        window = subprocess.Popen([str(app)], env=environment)
        start = time.time()

        def replaced() -> dict | None:
            now = about()
            return now if now and now["pid"] != before["pid"] else None

        after = wait_for("yeni servisin geçmesi", replaced)
        service = after["pid"]
        print(f"yeni servis ({time.time() - start:.1f} sn):", after)
        # Protokol aynı kalabilir; yalnız sürümü yeni olan da yerine geçmelidir.
        assert after["version"] != before["version"], "sürüm yenilenmedi"
        assert after["protocol"] >= before["protocol"], "protokol geriledi"
        wait_for("eski sürecin bitmesi", lambda: old.poll() is not None, 10)
        line = Line(after["port"])
        line.ask(0, ask="hello", protocol=after["protocol"], token=(home / "token").read_text().strip())
        line.ask(1, ask="servers")
        time.sleep(3)
        assert window.poll() is None, f"pencere kapandı: {window.returncode}"
        assert about() == after, "servis yeniden değişti"
        print("geçiş tamam: eski süreç bitti, yeni servis yanıt veriyor, pencere yaşıyor")
    finally:
        for process in (window, old):
            if process and process.poll() is None:
                process.kill()
                process.wait(10)
        if service and alive(service):
            stop_service(service)


if __name__ == "__main__":
    for stream in (sys.stdout, sys.stderr):
        stream.reconfigure(encoding="utf-8", line_buffering=True)
    main()
