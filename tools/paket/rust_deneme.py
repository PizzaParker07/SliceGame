#!/usr/bin/env python3
"""Gerçek Rust sunucusuyla deneme: paketteki servis oyunu Steam'den indirir, küçük bir dünya açar,
haritayı ve sohbeti dener, kaydederek kapatır, yedekleyip geri döner ve yeniden açar. Veri klasörünün yolu boşluklu ve Türkçedir.
Dünya yalnız geçici klasörde durur; EULA adımı yoktur. ~7 GB disk ister.

Kullanım: python3 rust_deneme.py <slice-service programı> <günlük klasörü> [<çalışma yeri>]
"""

import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
import urllib.request
from pathlib import Path

from duman import WINDOWS, Line

GAME = "RustDedicated.exe" if WINDOWS else "RustDedicated"
SAID = "Merhaba Şans Köyü"


class Talk(Line):
    """Yanıt beklerken gelen haberleri de saklar."""

    def __init__(self, port: int):
        super().__init__(port)
        self.events: list[dict] = []
        self.number = 0

    def read(self) -> dict:
        message = super().read()
        if message.get("kind") == "event":
            self.events.append(message["event"])
        return message

    def get(self, what: str, **more) -> dict:
        self.number += 1
        return self.ask(self.number, ask=what, **more)["reply"]


def roomiest() -> Path:
    """Sistemde boş yeri en çok olan yer; Actions'ın Windows'unda C: ya da D: dolu olabilir."""
    places = [Path(tempfile.gettempdir())]
    if WINDOWS:
        places += [Path(f"{letter}:\\") for letter in "CD" if Path(f"{letter}:\\").is_dir()]
    for place in places:
        print("boş yer:", place, shutil.disk_usage(place).free // 10**9, "GB")
    return max(places, key=lambda place: shutil.disk_usage(place).free)


def running() -> list[str]:
    """Çalışan Rust sunucuları."""
    command = ["tasklist", "/FI", f"IMAGENAME eq {GAME}", "/NH"] if WINDOWS else ["pgrep", "-x", GAME]
    lines = subprocess.run(command, capture_output=True, text=True, errors="replace").stdout.splitlines()
    return [line for line in lines if line.strip() and (not WINDOWS or GAME in line)]


def main() -> None:
    program, logs = Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve()
    logs.mkdir(parents=True, exist_ok=True)
    root = Path(sys.argv[3]).resolve() if len(sys.argv) > 3 else roomiest()
    home = Path(tempfile.mkdtemp(prefix="slice-rust-", dir=root)) / "Şans Köyü" / "SliceGame"
    home.mkdir(parents=True)
    print("veri klasörü:", home)
    if WINDOWS:
        fire = subprocess.run(
            ["netsh", "advfirewall", "show", "allprofiles", "state"], capture_output=True, text=True, errors="replace"
        )
        print("güvenlik duvarı:", " ".join(fire.stdout.split()))

    results: list[tuple[str, float]] = []
    clock = time.time()

    def passed(step: str) -> None:
        nonlocal clock
        results.append((step, time.time() - clock))
        print(f"TAMAM {step}: {results[-1][1]:.1f} sn", flush=True)
        clock = time.time()

    talk, server, now = None, None, "servisin açılması"
    out = (logs / "servis.txt").open("wb")
    process = subprocess.Popen(
        [str(program)], env={**os.environ, "SLICEGAME_HOME": str(home)}, stdout=out, stderr=subprocess.STDOUT
    )
    try:
        about_path = home / "service.json"
        end = time.time() + 40
        while not about_path.is_file():
            assert time.time() < end and process.poll() is None, "servis açılmadı"
            time.sleep(0.2)
        about = json.loads(about_path.read_text(encoding="utf-8"))
        token = (home / "token").read_text().strip()
        talk = Talk(about["port"])
        talk.get("hello", protocol=about["protocol"], token=token)

        def until(wanted: str, seconds: float) -> dict:
            """Sunucu bu duruma gelene kadar bekler, değişen aşamaları yazar."""
            end, last = time.time() + seconds, None
            while True:
                found = next(s for s in talk.get("servers")["servers"] if s["id"] == server)
                step = (found["state"], found.get("step"))
                if step != last:
                    print(f"  {time.time() - clock:6.1f} sn  {step[0]}: {step[1] or ''}")
                    last = step
                if found["state"] == wanted:
                    return found
                assert found["state"] not in ("failed", "crashed"), found
                assert time.time() < end, f"{wanted} beklendi, {seconds} sn'de gelmedi: {found}"
                time.sleep(1)

        now = "kurulum"
        new = {
            "name": "Şans Köyü",
            "game": "rust",
            "software": "facepunch",
            "version": None,
            "port": 28015,
            "slots": 5,
            "memory_mb": 4096,
            "invite_only": False,
            "seed": "12345",
            "world_size": 1000,
        }
        clock = time.time()
        server = talk.get("create", server=new)["server"]["id"]
        until("stopped", 11 * 60)
        folder = home / "servers" / server
        shared = folder / "Bundles"
        same = os.path.samefile(shared, home / "rust" / "Bundles")
        assert same and shared.lstat().st_ino != (home / "rust" / "Bundles").lstat().st_ino, "Bundles bağ değil"
        assert any(shared.iterdir()), "Bundles bağı boş"
        print("  Bundles bağı:", os.readlink(shared))
        passed(now)

        now = "açılış"
        talk.get("start", server=server)
        until("running", 6 * 60)
        passed(now)

        now = "harita"
        end = time.time() + 60
        while not (info := talk.get("map", server=server, world="overworld")["map"])["area"]:
            assert time.time() < end, info
            time.sleep(1)
        print("  harita:", info)
        opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
        address = f"http://127.0.0.1:{about['port']}/v1/servers/{server}/worlds/overworld/tiles/0/0/0.png"
        request = urllib.request.Request(address, headers={"Authorization": f"Bearer {token}"})
        with opener.open(request, timeout=60) as answer:
            tile = answer.read()
            assert answer.status == 200 and tile.startswith(b"\x89PNG"), answer.status
        (logs / "karo.png").write_bytes(tile)
        print("  karo:", len(tile), "bayt")
        passed(now)

        now = "sohbet"
        talk.events.clear()
        talk.get("console", server=server, line=f"say {SAID}")
        end = time.time() + 20

        def heard() -> bool:
            lines = [e["line"] for e in talk.events if e["event"] == "line" and e["server"] == server]
            return any(line["kind"] == "chat" and line["text"] == SAID for line in lines)

        while not heard():
            assert time.time() < end, "sohbet olayı gelmedi"
            talk.get("servers")
            time.sleep(0.3)
        passed(now)

        now = "kaydederek kapanış"
        saves = folder / "server" / "dunya"
        asked = time.time()
        talk.get("stop", server=server)
        until("stopped", 2 * 60)
        saved = [path for path in saves.glob("*.sav") if path.stat().st_mtime >= asked - 2]
        assert saved, f"kapanırken .sav yazılmadı: {[p.name for p in saves.glob('*')]}"
        print("  kayıt:", saved[0].name, saved[0].stat().st_size, "bayt")
        assert not running(), running()
        passed(now)

        def finish(ask: str, **more) -> None:
            """Yedek işini başlatır, bitmesini bekler."""
            talk.events.clear()
            talk.get(ask, server=server, **more)
            end = time.time() + 120
            while True:
                works = [e for e in talk.events if e["event"] == "backup_work" and e["server"] == server]
                if done := [e for e in works if e["work"] is None]:
                    assert not done[0]["error"], done[0]["error"]
                    return
                assert time.time() < end, f"{ask} bitmedi"
                talk.get("servers")
                time.sleep(0.3)

        now = "kapalıyken yedek"
        world = saved[0].read_bytes()
        finish("back_up")
        backup = talk.get("backups", server=server)["backups"][-1]
        print("  yedek:", backup)
        passed(now)

        now = "geri dönüş"
        saved[0].write_bytes(b"bozuldu")
        extra = saves / "sonradan.txt"
        extra.write_text("yedekte yok")
        finish("restore", backup=backup["id"])
        assert saved[0].read_bytes() == world, "dünya yedektekiyle aynı değil"
        assert not extra.exists(), "yedekte olmayan dosya kaldı"
        assert os.path.samefile(shared, home / "rust" / "Bundles"), "Bundles bağı kayboldu"
        reasons = [b["reason"] for b in talk.get("backups", server=server)["backups"]]
        assert "before_restore" in reasons, reasons
        passed(now)

        now = "geri dönülen dünyanın açılışı"
        talk.get("start", server=server)
        until("running", 5 * 60)
        talk.get("stop", server=server)
        until("stopped", 2 * 60)
        assert not running(), running()
        passed(now)
    except Exception as error:  # Hangi adımda olduğu yazılsın, günlükler yine toplansın.
        print(f"HATA {now} ({time.time() - clock:.1f} sn): {type(error).__name__}: {error}")
        print("çalışan sunucu süreci:", running())
        sys.exit(1)
    finally:
        try:
            if talk and server:
                lines = talk.get("history", server=server, limit=5000)["lines"]
                text = "\n".join(f"{line['kind']:8} {line['text']}" for line in lines)
                (logs / "konsol.txt").write_text(text, encoding="utf-8")
        except Exception as error:
            print("konsol alınamadı:", error)
        for path in (home / "steam").rglob("*.txt") if (home / "steam").is_dir() else []:
            if "logs" in path.parts and path.stat().st_size < 2_000_000:
                shutil.copy(path, logs / f"steam-{path.name}")
        # Servis SIGTERM'de sunucuyu da kapatır; Windows'ta öldürülür, sunucuyu ayrıca kapatırız.
        process.terminate()
        try:
            process.wait(60)
        except subprocess.TimeoutExpired:
            process.kill()
        if WINDOWS and running():
            subprocess.run(["taskkill", "/F", "/IM", GAME])
        out.close()
        summary = "\n".join(f"{step}: {seconds:.1f} sn" for step, seconds in results)
        (logs / "ozet.txt").write_text(summary + "\n", encoding="utf-8")
        shutil.rmtree(home.parent.parent, ignore_errors=True)


if __name__ == "__main__":
    for stream in (sys.stdout, sys.stderr):
        stream.reconfigure(encoding="utf-8", line_buffering=True)
    main()
