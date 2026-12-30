#!/usr/bin/env python3
"""Tohum haritası denemesi: tohumu yazılı bir sunucu yalnız KURULUR, hiç açılmaz. Harita en geç
2 dakikada tohumdan hazır olmalı ve karo gelmelidir. EULA onaylanmaz, sunucu başlatılmaz.

Kullanım: python3 tohum.py <slice-service programı> <karo.png>
"""

import json
import os
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
from pathlib import Path

from duman import Line, wait_for

LIMIT = 120


def main() -> None:
    program, picture = Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve()
    home = Path(tempfile.mkdtemp(prefix="slice-tohum-"))
    about_path = home / "service.json"
    process = subprocess.Popen([str(program)], env={**os.environ, "SLICEGAME_HOME": str(home)})
    try:
        wait_for("service.json", about_path.is_file)
        about = json.loads(about_path.read_text())
        token = (home / "token").read_text().strip()
        line = Line(about["port"])
        number = iter(range(1, 10_000))

        def ask(what: str, **more) -> dict:
            return line.ask(next(number), ask=what, **more)["reply"]

        line.ask(0, ask="hello", protocol=about["protocol"], token=token)
        new = {
            "name": "Tohum denemesi",
            "game": "minecraft",
            "software": "paper",
            "version": None,
            "port": 25599,
            "slots": 5,
            "memory_mb": 1024,
            "invite_only": True,
            "seed": "slicegame",
        }
        server = ask("create", server=new)["server"]["id"]
        start = time.time()

        def installed() -> dict | None:
            found = next(s for s in ask("servers")["servers"] if s["id"] == server)
            assert found["state"] != "failed", found
            time.sleep(0.5)
            return None if found["state"] == "installing" else found

        found = wait_for("kurulum", installed, 300)
        print(f"kuruldu ({time.time() - start:.0f} sn): {found['version']}, durum {found['state']}")

        start = time.time()

        def seeded() -> dict | None:
            info = ask("map", server=server, world="overworld")["map"]
            time.sleep(0.5)
            return info if info["seeded"] else None

        info = wait_for(f"{LIMIT} saniyede tohum haritası", seeded, LIMIT)
        print(f"harita hazır ({time.time() - start:.0f} sn):", info)
        url = f"http://127.0.0.1:{about['port']}/v1/servers/{server}/worlds/overworld/seed/2/0/0.png"
        request = urllib.request.Request(url, headers={"Authorization": f"Bearer {token}"})
        # Yerel servise vekil sunucudan gidilmez.
        opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
        try:
            with opener.open(request, timeout=120) as answer:
                assert answer.status == 200, answer.status
                tile = answer.read()
        except urllib.error.HTTPError as e:
            sys.exit(f"HATA: karo {e.code} döndü")
        assert tile.startswith(b"\x89PNG"), tile[:20]
        picture.parent.mkdir(parents=True, exist_ok=True)
        picture.write_bytes(tile)
        print("karo:", len(tile), "bayt")

        # Bu deneme hiçbir şeyi kullanıcının yerine onaylamamış ve açmamış olmalı.
        folder = home / "servers" / server
        eula = folder / "eula.txt"
        assert not eula.is_file() or "eula=true" not in eula.read_text().lower(), "EULA onaylanmış"
        assert not (folder / "world").exists(), "sunucu açılmış"
        print("EULA onaylanmadı, sunucu açılmadı")
    finally:
        if process.poll() is None:
            process.terminate()
            process.wait(30)


if __name__ == "__main__":
    for stream in (sys.stdout, sys.stderr):
        stream.reconfigure(encoding="utf-8", line_buffering=True)
    main()
