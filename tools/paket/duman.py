#!/usr/bin/env python3
"""Paketin duman denemesi. Pencereyi açar, onun başlattığı servise bağlanıp sürüm listesini
ister, ekran görüntüsü alır, pencereyi kapatır ve servisin yaşadığını görür.
Minecraft sunucusu kurmaz.

Kullanım: python3 duman.py <slicegame programı> <görüntü.png>
"""

import base64
import json
import os
import signal
import socket
import struct
import subprocess
import sys
import tempfile
import time
from pathlib import Path

WINDOWS = sys.platform == "win32"


class Line:
    """Yalnızca bu denemeye yetecek kadar WebSocket."""

    def __init__(self, port: int):
        self.pipe = socket.create_connection(("127.0.0.1", port), timeout=60)
        key = base64.b64encode(os.urandom(16)).decode()
        self.pipe.sendall(
            f"GET /v1 HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\n"
            f"Connection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n".encode()
        )
        self.file = self.pipe.makefile("rb")
        status = self.file.readline()
        assert b" 101 " in status, status
        while self.file.readline().strip():
            pass

    def send(self, kind: int, data: bytes) -> None:
        mask = os.urandom(4)
        head = bytes([0x80 | kind])
        if len(data) < 126:
            head += bytes([0x80 | len(data)])
        else:
            head += bytes([0x80 | 126]) + struct.pack(">H", len(data))
        self.pipe.sendall(head + mask + bytes(b ^ mask[i % 4] for i, b in enumerate(data)))

    def read(self) -> dict:
        text = b""
        while True:
            first, size = self.file.read(2)
            if size == 126:
                size = struct.unpack(">H", self.file.read(2))[0]
            elif size == 127:
                size = struct.unpack(">Q", self.file.read(8))[0]
            data = self.file.read(size)
            kind = first & 15
            if kind == 9:
                self.send(10, data)
            elif kind == 8:
                raise RuntimeError(f"servis bağlantıyı kapattı: {data!r}")
            elif kind in (0, 1):
                text += data
                if first & 0x80:
                    return json.loads(text)

    def ask(self, number: int, **what) -> dict:
        self.send(1, json.dumps({"id": number, **what}).encode())
        while True:
            message = self.read()
            if message.get("id") == number:
                assert "reply" in message, message
                return message


def wait_for(what: str, test, seconds: float = 40):
    end = time.time() + seconds
    while time.time() < end:
        if found := test():
            return found
        time.sleep(0.2)
    raise SystemExit(f"HATA: {what} beklendi, olmadı")


def shoot(target: Path) -> None:
    if WINDOWS:
        script = (
            "Add-Type -AssemblyName System.Windows.Forms,System.Drawing;"
            "$b=[Windows.Forms.SystemInformation]::VirtualScreen;"
            "$i=New-Object Drawing.Bitmap $b.Width,$b.Height;"
            "[Drawing.Graphics]::FromImage($i).CopyFromScreen($b.Location,[Drawing.Point]::Empty,$b.Size);"
            f"$i.Save('{target}')"
        )
        command = ["powershell", "-NoProfile", "-Command", script]
    elif sys.platform == "darwin":
        command = ["screencapture", "-x", str(target)]
    else:
        command = ["import", "-window", "root", str(target)]
    done = subprocess.run(command)
    print("ekran görüntüsü:", "alındı" if done.returncode == 0 and target.is_file() else "ALINAMADI")


def alive(pid: int) -> bool:
    if WINDOWS:
        listed = subprocess.run(["tasklist", "/FI", f"PID eq {pid}", "/NH"], capture_output=True, text=True)
        return str(pid) in listed.stdout
    try:
        os.kill(pid, 0)
        return True
    except ProcessLookupError:
        return False


def stop_service(pid: int) -> None:
    if WINDOWS:
        subprocess.run(["taskkill", "/F", "/PID", str(pid)], check=True)
    else:
        os.kill(pid, signal.SIGTERM)
    wait_for("servisin kapanması", lambda: not alive(pid), 20)


def type_on_mac(window: subprocess.Popen, target: Path) -> None:
    """Ad alanına tıklar; harf, ölü tuş (ˆ + a = â), silme ve Cmd+V dener, Cmd+Q ile kapatır.
    Yazılan, görüntüde okunur: "abâ-pano". Tıklama yeri 1024x768 ekrana göredir."""
    subprocess.run(["pbcopy"], input=b"-pano\n", check=True)
    script = """
        tell application "System Events"
            set frontmost of (first process whose unix id is %d) to true
            delay 1
            click at {735, 317}
            delay 1
            keystroke "abc"
            key code 51
            key code 34 using option down
            keystroke "a"
            delay 0.5
            keystroke "v" using command down
            delay 1
        end tell
    """ % window.pid
    done = subprocess.run(["osascript", "-e", script], capture_output=True, text=True, timeout=60)
    if done.returncode:
        print("yazı girişi DENENEMEDİ:", done.stderr.strip())
        window.terminate()
        return
    shoot(target)
    quit_key = 'tell application "System Events" to keystroke "q" using command down'
    subprocess.run(["osascript", "-e", quit_key], check=True, timeout=60)
    wait_for("Cmd+Q ile kapanma", lambda: window.poll() is not None, 15)
    print("Cmd+Q çalışıyor, çıkış kodu", window.returncode)


def main() -> None:
    app, picture = Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve()
    picture.parent.mkdir(parents=True, exist_ok=True)
    home = Path(tempfile.mkdtemp(prefix="slice-duman-"))
    environment = {**os.environ, "SLICEGAME_HOME": str(home), "RUST_BACKTRACE": "1"}
    service = None

    window = subprocess.Popen([str(app)], env=environment)
    try:
        about_path = home / "service.json"
        wait_for("service.json", lambda: about_path.is_file() or window.poll() is not None)
        assert window.poll() is None, f"pencere kapandı: {window.returncode}"
        about = json.loads(about_path.read_text())
        service = about["pid"]
        print("servis:", about)

        line = Line(about["port"])
        line.ask(0, ask="hello", protocol=about["protocol"], token=(home / "token").read_text().strip())
        for number, software in enumerate(["paper", "vanilla"], 1):
            versions = line.ask(number, ask="versions", software=software)
            text = json.dumps(versions)
            assert len(text) > 200, text
            print(f"{software} sürümleri:", text[:160], "...")

        time.sleep(8)
        assert window.poll() is None, f"pencere kapandı: {window.returncode}"
        print("pencere yaşıyor")
        shoot(picture)
        if sys.platform == "darwin":
            type_on_mac(window, picture.with_name(picture.stem + "-yazi.png"))
        else:
            window.terminate()
        window.wait(20)

        # Örnek gezinti haritayı ve bütün çizim türlerini kullanır.
        window = subprocess.Popen([str(app), "--ornek"], env=environment)
        time.sleep(8)
        assert window.poll() is None, f"örnek pencere kapandı: {window.returncode}"
        shoot(picture.with_name(picture.stem + "-ornek.png"))
        window.terminate()
        window.wait(20)
        assert alive(service), "arayüz kapanınca servis de kapandı"
        print("arayüz kapandı, servis yaşıyor")
    finally:
        if window.poll() is None:
            window.kill()
        if service and alive(service):
            stop_service(service)
            print("servis kapandı")


if __name__ == "__main__":
    for stream in (sys.stdout, sys.stderr):
        stream.reconfigure(encoding="utf-8", line_buffering=True)
    main()
