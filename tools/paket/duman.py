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
    target.parent.mkdir(parents=True, exist_ok=True)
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


# Sağ üstteki düğme grubunun pencerenin sağ üst köşesine uzaklıkları (bkz. `Shell::corner`).
# Düğmeler 42 genişliktedir; macOS'ta yalnız arama ve ses vardır.
TOP, EDGE, STEP = 54, 28 + 6 + 21, 42


def click_mac(x: float, y: float) -> None:
    """System Events'in `click` komutu GPUI'ye ulaşmaz; gerçek fare olayı gerekir."""
    import ctypes

    class Point(ctypes.Structure):
        _fields_ = [("x", ctypes.c_double), ("y", ctypes.c_double)]

    core = ctypes.CDLL("/System/Library/Frameworks/ApplicationServices.framework/ApplicationServices")
    core.CGEventCreateMouseEvent.restype = ctypes.c_void_p
    core.CGEventCreateMouseEvent.argtypes = [ctypes.c_void_p, ctypes.c_uint32, Point, ctypes.c_uint32]
    core.CGEventSetIntegerValueField.argtypes = [ctypes.c_void_p, ctypes.c_uint32, ctypes.c_int64]
    core.CGEventPost.argtypes = [ctypes.c_uint32, ctypes.c_void_p]
    for kind in (5, 1, 2):  # taşı, bas, bırak
        event = core.CGEventCreateMouseEvent(None, kind, Point(x, y), 0)
        if kind != 5:
            core.CGEventSetIntegerValueField(event, 1, 1)  # tek tıklama
        core.CGEventPost(0, event)
        time.sleep(0.2)
    time.sleep(0.8)


def events(*lines: str) -> str:
    script = "\n".join(['tell application "System Events"', *lines, "end tell"])
    done = subprocess.run(["osascript", "-e", script], capture_output=True, text=True, timeout=60)
    assert done.returncode == 0, done.stderr
    return done.stdout


def use_mac(window: subprocess.Popen, home: Path, target: Path) -> None:
    """Sesi kapatıp açar (ses çalar), arama alanına harf, ölü tuş (ˆ + a = â) ve Cmd+V yazar,
    Cmd+Q ile kapatır. Görüntüde "abâ-pano" okunmalıdır."""
    subprocess.run(["pbcopy"], input=b"-pano\n", check=True)
    place = events(
        f"set app_ to first process whose unix id is {window.pid}",
        "set frontmost of app_ to true",
        "delay 1",
        "return (position of window 1 of app_) & (size of window 1 of app_)",
    )
    x, y, width, _ = (int(n) for n in place.split(","))
    print("pencere:", place.strip())
    right, top = x + width - EDGE, y + TOP
    click_mac(right, top)
    click_mac(right, top)
    click_mac(right - STEP, top)
    events(
        'keystroke "abc"',
        "key code 51",
        "key code 34 using option down",
        'keystroke "a"',
        "delay 0.5",
        'keystroke "v" using command down',
        "delay 1",
    )
    shoot(target)
    after_sound(window, home)
    events('keystroke "q" using command down')
    wait_for("Cmd+Q ile kapanma", lambda: window.poll() is not None, 15)
    print("Cmd+Q çalışıyor, çıkış kodu", window.returncode)


def after_sound(window: subprocess.Popen, home: Path) -> None:
    assert window.poll() is None, f"ses ya da yazıdan sonra kapandı: {window.returncode}"
    kept = home / "arayuz.json"
    assert kept.is_file(), "ses düğmesine tıklama tutmadı"
    print("ses ayarı:", kept.read_text())


def use_windows(window: subprocess.Popen, home: Path, target: Path) -> None:
    """Sesi kapatıp açar, arama alanına "ab-pano" yazar, kendi kapat düğmemizle kapatır."""
    import ctypes
    from ctypes import wintypes

    user = ctypes.windll.user32
    user.SetProcessDPIAware()
    handles = []

    @ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)
    def look(handle, _):
        owner = wintypes.DWORD()
        user.GetWindowThreadProcessId(wintypes.HWND(handle), ctypes.byref(owner))
        if owner.value == window.pid and user.IsWindowVisible(wintypes.HWND(handle)):
            handles.append(handle)
        return True

    user.EnumWindows(look, 0)
    assert handles, "görünen pencere yok"
    handle = wintypes.HWND(handles[0])
    user.SetForegroundWindow(handle)
    area, corner = wintypes.RECT(), wintypes.POINT(0, 0)
    user.GetClientRect(handle, ctypes.byref(area))
    user.ClientToScreen(handle, ctypes.byref(corner))
    scale = user.GetDpiForWindow(handle) / 96
    print("pencere:", corner.x, corner.y, area.right, area.bottom, "ölçek", scale)

    def click(back: int) -> None:
        """`back`: grubun sağından kaçıncı düğme."""
        x = corner.x + area.right - (EDGE + back * STEP) * scale
        user.SetCursorPos(int(x), int(corner.y + TOP * scale))
        time.sleep(0.3)
        user.mouse_event(2, 0, 0, 0, 0)
        time.sleep(0.1)
        user.mouse_event(4, 0, 0, 0, 0)
        time.sleep(0.8)

    def press(*keys: int) -> None:
        for key in keys:
            user.keybd_event(key, 0, 0, 0)
        for key in reversed(keys):
            user.keybd_event(key, 0, 2, 0)
        time.sleep(0.2)

    subprocess.run(["clip"], input=b"-pano", check=True)
    click(3)
    click(3)
    click(4)
    for key in b"ABC":
        press(key)
    press(0x08)
    press(0x11, ord("V"))
    time.sleep(0.5)
    shoot(target)
    after_sound(window, home)
    click(0)
    wait_for("kapat düğmesiyle kapanma", lambda: window.poll() is not None, 15)
    print("kapat düğmesi çalışıyor, çıkış kodu", window.returncode)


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
        typed = picture.with_name(picture.stem + "-yazi.png")
        if sys.platform == "darwin":
            use_mac(window, home, typed)
        elif WINDOWS:
            use_windows(window, home, typed)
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
