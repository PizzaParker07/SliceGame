#!/usr/bin/env python3
"""Uygulamanın içindeki eklenti sitesi gerçek pencerede çalışıyor mu?

Önce bu bilgisayardaki deneme sayfasıyla: açılma, arama, `.exe`'nin geri çevrilmesi, yeni pencere
isteyen bağlantı, bizim sorumuz çıkınca gizlenme, pencere boyu, `.cs` indirip onay kartı. Sonra
gerçek siteler, yalnız birer arama: "admin". Hesap açılmaz, siteden dosya indirilmez.

Eklentiler ekranı açılsın diye elle yazılmış bir Rust sunucusu kaydı kullanılır; oyun kurulmaz.

Kullanım: python3 tarayici.py [--yerel] <slicegame programı> <görüntü klasörü>
`--yerel`: gerçek siteler açılmaz. Windows'ta bir de WebView2 yokmuş gibi açılır: eski yol
(kullanıcının kendi tarayıcısı) kalmalıdır.
"""

import json
import os
import shutil
import subprocess
import sys
import tempfile
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from socketserver import TCPServer

import duman
from duman import WINDOWS, alive, shoot, stop_service, wait_for

PLUGIN = """using System;
namespace Oxide.Plugins
{
    [Info("Deneme Eklentisi", "SliceGame", "1.0.0")]
    [Description("Siteden indi")]
    public class DenemeEklentisi : RustPlugin { }
}
"""
# Bağlantılar sayfanın bilinen yerlerinde durur ki fareyle basılabilsin.
PAGE = """<!doctype html><meta charset=utf-8><title>Deneme</title>
<style>body{margin:0;background:#f4d35e;font:26px sans-serif}
a,p{position:absolute;left:40px;width:420px;height:60px;line-height:60px;margin:0;background:#0d3b66;color:#fff;text-align:center}
#son{left:auto;right:0;top:0;width:120px;background:#c1121f}#alt{top:auto;bottom:0;right:0;left:auto;width:120px;background:#2a9d8f}</style>
<p style="top:40px;background:#444">%s</p>
<a style="top:120px" href="/kurulum.exe">exe</a><a style="top:200px" href="/yeni" target=_blank>yeni pencere</a>
<a style="top:280px" href="/DenemeEklentisi.cs">eklenti</a><p id=son>sağ üst</p><p id=alt>sağ alt</p>"""

asked: list[str] = []
# İstekle gelen çerez; oturumun silindiği bundan görülür.
cookies: list[str] = []


class Site(BaseHTTPRequestHandler):
    def do_GET(self) -> None:
        cookies.append(self.headers.get("Cookie", ""))
        asked.append(self.path)
        name = self.path.rsplit("/", 1)[-1].split("?")[0]
        if name.endswith((".cs", ".exe")):
            body = PLUGIN.encode() if name.endswith(".cs") else b"MZ" * 500
            self.send_response(200)
            self.send_header("Content-Type", "application/octet-stream")
            self.send_header("Content-Disposition", f'attachment; filename="{name}"')
        else:
            body = (PAGE % self.path.replace("<", "")).encode()
            self.send_response(200 if name != "favicon.ico" else 404)
            self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Set-Cookie", "oturum=acik; Max-Age=86400; Path=/")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *_) -> None:
        pass


class Server(ThreadingHTTPServer):
    def server_bind(self) -> None:
        """`HTTPServer` burada makinenin adını ağdan sorar; gerek yok."""
        TCPServer.server_bind(self)
        self.server_name, self.server_port = "127.0.0.1", self.server_address[1]


class Hand:
    """Pencerenin yeri, faresi ve klavyesi. Ölçüler mantıksal pikseldir."""

    def __init__(self, pid: int):
        self.pid = pid
        self.find()

    def find(self) -> None:
        if WINDOWS:
            import ctypes
            from ctypes import wintypes

            self.user = user = ctypes.windll.user32
            user.SetProcessDPIAware()
            found = []

            @ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)
            def look(handle, _):
                owner = wintypes.DWORD()
                user.GetWindowThreadProcessId(wintypes.HWND(handle), ctypes.byref(owner))
                if owner.value == self.pid and user.IsWindowVisible(wintypes.HWND(handle)):
                    found.append(handle)
                return True

            user.EnumWindows(look, 0)
            assert found, "görünen pencere yok"
            self.handle = wintypes.HWND(found[0])
            user.SetForegroundWindow(self.handle)
            area, corner = wintypes.RECT(), wintypes.POINT(0, 0)
            user.GetClientRect(self.handle, ctypes.byref(area))
            user.ClientToScreen(self.handle, ctypes.byref(corner))
            self.scale = user.GetDpiForWindow(self.handle) / 96
            self.x, self.y = corner.x, corner.y
            self.wide, self.high = area.right / self.scale, area.bottom / self.scale
        else:
            place = duman.events(
                f"set app_ to first process whose unix id is {self.pid}",
                "set frontmost of app_ to true",
                "delay 0.5",
                "return (position of window 1 of app_) & (size of window 1 of app_)",
            )
            self.x, self.y, self.wide, self.high = (int(n) for n in place.split(","))
            self.scale = 1
            desk = subprocess.run(
                ["osascript", "-e", 'tell application "Finder" to get bounds of window of desktop'],
                capture_output=True, text=True, timeout=60,
            )
            self.screen = int(desk.stdout.split(",")[2]) if desk.stdout.strip() else 1024
        print("pencere:", self.x, self.y, self.wide, self.high, "ölçek", self.scale)

    def click(self, x: float, y: float) -> None:
        """Eksi sayı sağdan ya da alttan ölçülür."""
        x, y = x if x >= 0 else self.wide + x, y if y >= 0 else self.high + y
        if WINDOWS:
            place = int(self.x + x * self.scale), int(self.y + y * self.scale)
            assert self.user.SetCursorPos(*place) and place[0] >= 0, f"ekran dışı: {place}"
            time.sleep(0.3)
            self.user.mouse_event(2, 0, 0, 0, 0)
            time.sleep(0.1)
            self.user.mouse_event(4, 0, 0, 0, 0)
            time.sleep(0.8)
        else:
            assert 0 <= self.x + x < self.screen, f"ekran dışı: {self.x + x}"
            duman.click_mac(self.x + x, self.y + y)

    def write(self, text: str, enter: bool = False) -> None:
        if WINDOWS:
            for key in [ord(letter) for letter in text.upper()] + [13] * enter:
                self.user.keybd_event(key, 0, 0, 0)
                self.user.keybd_event(key, 0, 2, 0)
                time.sleep(0.12)
        else:
            duman.events(f'keystroke "{text}"', "delay 0.3", *["key code 36"] * enter)
        time.sleep(0.5)

    def resize(self, wide: int, high: int) -> None:
        if WINDOWS:
            s = self.scale
            # Ekran küçükse sağ kenar görünsün, sol taşsın.
            left = min(10, self.user.GetSystemMetrics(0) - int(wide * s))
            self.user.MoveWindow(self.handle, left, 0, int(wide * s), int(high * s), True)
        else:
            duman.events(
                f"set app_ to first process whose unix id is {self.pid}",
                f"set size of window 1 of app_ to {{{wide}, {high}}}",
            )
        time.sleep(1.5)
        self.find()


# Ekrandaki yerler (bkz. `Shell::web_page`, `Shell::mods_page`).
def open_store(hand: Hand) -> None:
    """Eklentiler sayfası, sonra "Eklenti bul"."""
    hand.click(hand.wide / 2 + 117, -76)
    time.sleep(2)
    left = max(36, (hand.wide - 1300) / 2)
    hand.click(left + 120, -188)


SITE_TOP, SITE_LEFT = 266, 28


def search(hand: Hand, text: str) -> None:
    hand.click(hand.wide / 2, 142)
    hand.write(text, enter=True)


def memory() -> str:
    """Uygulamanın ve tarayıcı görünümünün tuttuğu bellek, MB."""
    if WINDOWS:
        script = (
            "Get-Process slicegame,msedgewebview2 -ErrorAction SilentlyContinue |"
            " Group-Object ProcessName | ForEach-Object {"
            " $_.Name + ' ' + [int](($_.Group | Measure-Object PrivateMemorySize64 -Sum).Sum/1MB) }"
        )
        said = subprocess.run(["powershell", "-NoProfile", "-Command", script], capture_output=True, text=True)
        return " | ".join(said.stdout.split("\n")).strip()
    said = subprocess.run(["ps", "-axo", "rss=,comm="], capture_output=True, text=True).stdout
    total = {"slicegame": 0, "com.apple.WebKit": 0}
    for row in said.splitlines():
        size, _, name = row.strip().partition(" ")
        for key in total:
            if key in name:
                total[key] += int(size) // 1024
    return str(total)


def home_with_server() -> Path:
    home = Path(tempfile.mkdtemp(prefix="slice-tarayici-"))
    server = home / "servers" / "deneme"
    (server / "carbon" / "managed").mkdir(parents=True)
    # Yalnız "Carbon kurulu" görünsün diye; hiçbir şey çalıştırılmaz.
    (server / "carbon" / "managed" / "Carbon.Preloader.dll").write_bytes(b"")
    plugins = server / "carbon" / "plugins"
    plugins.mkdir()
    (plugins / "Kurulu.cs").write_text(PLUGIN.replace("DenemeEklentisi", "Kurulu"), encoding="utf-8")
    record = {
        "name": "Deneme",
        "game": "rust",
        "software": "facepunch",
        "wanted": None,
        "port": 28015,
        "slots": 5,
        "memory_mb": 4096,
        "installed": {"version": "2638", "build": 1, "java": 0, "loader": None},
        "seed": "1",
        "world_size": 1000,
    }
    (server / "slice.json").write_text(json.dumps(record), encoding="utf-8")
    return home


def start(app: Path, home: Path, **more: str) -> tuple[subprocess.Popen, Hand]:
    environment = {**os.environ, "SLICEGAME_HOME": str(home), "RUST_BACKTRACE": "1", **more}
    window = subprocess.Popen([str(app)], env=environment)
    wait_for("service.json", lambda: (home / "service.json").is_file() or window.poll() is not None)
    time.sleep(8)
    assert window.poll() is None, f"pencere kapandı: {window.returncode}"
    return window, Hand(window.pid)


def came(path: str, since: int = 0) -> bool:
    return any(path in one for one in asked[since:])


def question(hand: Hand, shots: Path) -> None:
    """Bizim sorumuz sitenin yerinde çıkar: site gizlenmeli, vazgeçince geri gelmeli. Sonra oturum
    gerçekten silinmeli."""
    middle = (SITE_TOP + hand.high - 24) / 2 + 41
    link = SITE_LEFT + 200, SITE_TOP + 150
    hand.click(-60, 193)
    time.sleep(1)
    shoot(shots / "4-soru-ustte.png")
    since = len(asked)
    hand.click(*link)
    time.sleep(2)
    assert not came("kurulum.exe", since), "soru varken site tıklanabiliyor"
    hand.click(hand.wide / 2 + 73, middle)
    time.sleep(1)
    shoot(shots / "5-geri-geldi.png")
    hand.click(*link)
    wait_for("vazgeçince sitenin geri gelmesi", lambda: came("kurulum.exe", since), 10)
    assert "oturum=acik" in cookies[-1], f"çerez tutulmuyor: {cookies}"

    since = len(asked)
    hand.click(-60, 193)
    time.sleep(1)
    hand.click(hand.wide / 2 - 59, middle)
    wait_for("oturum silinince sayfanın yenilenmesi", lambda: came("/?q=", since), 15)
    assert "oturum" not in cookies[since], f"oturum silinmedi: {cookies[since:]}"
    print("oturum silindi: sonraki istekte çerez yok")
    time.sleep(2)


def local(app: Path, home: Path, shots: Path) -> None:
    site = Server(("127.0.0.1", 0), Site)
    threading.Thread(target=site.serve_forever, daemon=True).start()
    window, hand = start(app, home, SLICE_DENEME_SITE=f"http://127.0.0.1:{site.server_port}/")
    try:
        print("bellek, site yokken:", memory())
        open_store(hand)
        shoot(shots / "0-tiklandi.png")
        wait_for("deneme sayfasının açılması", lambda: came("/"))
        time.sleep(3)
        shoot(shots / "1-acildi.png")
        print("bellek, site açıkken:", memory())
        if WINDOWS:
            # Pencere ekrandan geniş; sağdaki düğmelere basılabilsin.
            hand.resize(1180, 720)
            shoot(shots / "1-en-kucuk.png")
        question(hand, shots)

        # Odak önce sayfada; sonra yazı bizim alanımıza gitmeli.
        hand.click(SITE_LEFT + 700, SITE_TOP + 300)
        search(hand, "admin")
        wait_for("aranan söz", lambda: came("q=admin"))
        time.sleep(2)
        shoot(shots / "2-arama.png")

        since = len(asked)
        hand.click(SITE_LEFT + 200, SITE_TOP + 150)
        time.sleep(2)
        assert came("kurulum.exe", since), "exe bağlantısına basılamadı"
        assert not list(home.rglob("kurulum.exe*")), ".exe indi"
        shoot(shots / "3-exe-alinmadi.png")

        hand.click(SITE_LEFT + 200, SITE_TOP + 230)
        wait_for("yeni pencere bağlantısı", lambda: came("/yeni"))
        time.sleep(2)
        shoot(shots / "6-yeni-ayni-gorunumde.png")

        hand.resize(1200, 740)
        shoot(shots / "7-boyu-degisti.png")

        hand.click(SITE_LEFT + 200, SITE_TOP + 310)
        found = lambda: list(home.glob("gelen/site-*/DenemeEklentisi.cs"))
        wait_for(".cs dosyasının inmesi", found)
        time.sleep(3)
        shoot(shots / "8-onay-karti.png")  # Altında "iniyor" kalmamalı.
        assert not (home / "servers/deneme/carbon/plugins/DenemeEklentisi.cs").exists(), "sormadan eklendi"
        assert window.poll() is None, f"pencere kapandı: {window.returncode}"
        print("istekler:", asked)
    finally:
        window.kill()
        window.wait(20)
        site.shutdown()


def real(app: Path, home: Path, shots: Path) -> None:
    window, hand = start(app, home)
    try:
        open_store(hand)
        time.sleep(12)
        search(hand, "admin")
        time.sleep(12)
        shoot(shots / "a-umod-admin.png")
        hand.click(187, 142)
        time.sleep(15)
        shoot(shots / "b-codefling-admin.png")
        print("bellek, gerçek site açıkken:", memory())
        assert window.poll() is None, f"pencere kapandı: {window.returncode}"
    finally:
        window.kill()
        window.wait(20)


def missing(app: Path, home: Path, shots: Path) -> None:
    """WebView2'nin yükleyicisi, bu değişkendeki klasörde bulamazsa "kurulu değil" der."""
    site = Server(("127.0.0.1", 0), Site)
    threading.Thread(target=site.serve_forever, daemon=True).start()
    since = len(asked)
    empty = home / "webview-yok"
    empty.mkdir()
    window, hand = start(
        app, home,
        SLICE_DENEME_SITE=f"http://127.0.0.1:{site.server_port}/", WEBVIEW2_BROWSER_EXECUTABLE_FOLDER=str(empty),
    )
    try:
        open_store(hand)
        time.sleep(5)
        shoot(shots / "9-webview2-yok.png")
        assert len(asked) == since, f"WebView2 yokken site açıldı: {asked[since:]}"
        assert window.poll() is None, f"pencere kapandı: {window.returncode}"
    finally:
        window.kill()
        window.wait(20)
        site.shutdown()


def main() -> None:
    names = [arg for arg in sys.argv[1:] if not arg.startswith("--")]
    app, shots = (Path(arg).resolve() for arg in names)
    parts = [local] + [missing] * WINDOWS + [real] * ("--yerel" not in sys.argv)
    # Önceki koşudan kalan görüntü yenisi sanılmasın.
    shutil.rmtree(shots, ignore_errors=True)
    shots.mkdir(parents=True)
    home = home_with_server()
    failed = None
    try:
        for part in parts:
            try:
                part(app, home, shots)
                print("GEÇTİ:", part.__name__)
            except (Exception, SystemExit) as error:
                shoot(shots / f"hata-{part.__name__}.png")
                print("DÜŞTÜ:", part.__name__, repr(error))
                failed = error
    finally:
        about = home / "service.json"
        if about.is_file() and alive(pid := json.loads(about.read_text())["pid"]):
            stop_service(pid)
    if failed:
        sys.exit(1)


if __name__ == "__main__":
    for stream in (sys.stdout, sys.stderr):
        stream.reconfigure(encoding="utf-8", line_buffering=True)
    main()
