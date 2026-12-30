#!/usr/bin/env python3
"""Eski sürümden geçiş denemesi: eski servis çalışırken yeni uygulama açılır; yeni servis
eskisinin yerine geçmeli, eski süreç bitmelidir. Minecraft sunucusu kurmaz.

`fake_paper` verilirse eski serviste bizim sahte sunucumuz açıktır (içinde Minecraft yoktur):
kullanıcı istemeden dokunulmamalı, isteyince düzgün kapanıp geçilmelidir.

Kullanım: python3 gecis.py <eski slice-service> <yeni slicegame> [<fake_paper> <görüntü.png>]
"""

import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from duman import Line, alive, shoot, stop_service, wait_for

SERVER = "sahte"


def plant(home: Path, fake: Path) -> Path:
    """Sahte sunucuyu kurulmuş gibi yerleştirir; "java" aslında `fake_paper`dır."""
    java = home / "java/25/bin" / ("java.exe" if sys.platform == "win32" else "java")
    java.parent.mkdir(parents=True)
    shutil.copy(fake, java)
    folder = home / "servers" / SERVER
    folder.mkdir(parents=True)
    record = {
        "name": "Açık sunucu",
        "game": "minecraft",
        "software": "paper",
        "wanted": None,
        "port": 25598,
        "slots": 5,
        "memory_mb": 1024,
        "installed": {"version": "26.3", "build": 1, "java": 25},
    }
    (folder / "slice.json").write_text(json.dumps(record, ensure_ascii=False, indent=2), encoding="utf-8")
    (folder / "server.jar").write_bytes(b"sahte")
    # Yalnız kendi sahte programımız için. Gerçek Minecraft'ın EULA'sını kullanıcı onaylar.
    (folder / "eula.txt").write_text("eula=true\n")
    return folder


def talk(about: dict, home: Path) -> Line:
    line = Line(about["port"])
    line.ask(0, ask="hello", protocol=about["protocol"], token=(home / "token").read_text().strip())
    return line


def state(line: Line, number: int) -> str:
    servers = line.ask(number, ask="servers")["reply"]["servers"]
    return next(server["state"] for server in servers if server["id"] == SERVER)


def main() -> None:
    old_path, app = (Path(arg).resolve() for arg in sys.argv[1:3])
    fake = Path(sys.argv[3]).resolve() if len(sys.argv) > 3 else None
    home = Path(tempfile.mkdtemp(prefix="slice-gecis-"))
    environment = {**os.environ, "SLICEGAME_HOME": str(home)}
    about_path = home / "service.json"

    def about() -> dict | None:
        try:
            return json.loads(about_path.read_text())
        except (OSError, ValueError):  # Değişim anında dosya yoktur.
            return None

    folder = plant(home, fake) if fake else None
    # Eski sürüm de servisini ayrı bir süreç grubunda, penceresiz açardı.
    flags = 0x0800_0000 | 0x0000_0200 if sys.platform == "win32" else 0
    old = subprocess.Popen([str(old_path)], env=environment, creationflags=flags)
    window, service, new = None, None, None
    try:
        before = wait_for("eski service.json", about)
        print("eski servis:", before)
        assert before["pid"] == old.pid

        if fake:
            line = talk(before, home)
            line.ask(1, ask="start", server=SERVER)
            wait_for("sahte sunucunun açılması", lambda: state(line, 2) == "running")
            print("eski serviste sunucu açık")

        window = subprocess.Popen([str(app)], env=environment)
        if fake:
            time.sleep(8)
            assert about() == before and old.poll() is None, "kullanıcı istemeden eski servise dokunuldu"
            assert state(line, 3) == "running", "kullanıcı istemeden sunucu kapandı"
            assert "stop" not in (folder / "komutlar.txt").read_text().split("\n"), "stop yazıldı"
            assert window.poll() is None, f"pencere kapandı: {window.returncode}"
            print("istenmeden dokunulmadı: sunucu hâlâ açık")
            shoot(Path(sys.argv[4]).resolve())
            # "Sunucuyu kapat ve geç" düğmesinin çalıştırdığı komut.
            name = "slice-service.exe" if sys.platform == "win32" else "slice-service"
            command = [str(app.with_name(name)), "--replace", "--stop-servers"]
            new = subprocess.Popen(command, env=environment, creationflags=flags)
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
        line = talk(after, home)
        line.ask(1, ask="servers")
        if fake:
            assert (folder / "komutlar.txt").read_text().split("\n").count("stop") == 1, "düzgün kapatılmadı"
            assert state(line, 2) == "stopped", state(line, 3)
            print("sunucu `stop` ile kapandı, yeni serviste kapalı görünüyor")
        time.sleep(3)
        assert window.poll() is None, f"pencere kapandı: {window.returncode}"
        assert about() == after, "servis yeniden değişti"
        print("geçiş tamam: eski süreç bitti, yeni servis yanıt veriyor, pencere yaşıyor")
    finally:
        # Bizim başlattığımız yeni servis: beklenmezse Unix'te ölü hâlde kalır, yaşıyor sanılır.
        for process in (window, new, old):
            if process and process.poll() is None:
                if process is new:
                    process.terminate()
                else:
                    process.kill()
                process.wait(10)
        now = about()
        service = service or (now["pid"] if now and now["pid"] != old.pid else None)
        if service and alive(service):
            stop_service(service)


if __name__ == "__main__":
    for stream in (sys.stdout, sys.stderr):
        stream.reconfigure(encoding="utf-8", line_buffering=True)
    main()
