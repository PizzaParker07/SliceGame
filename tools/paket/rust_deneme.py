#!/usr/bin/env python3
"""Gerçek Rust sunucusuyla deneme: paketteki servis oyunu Steam'den indirir, küçük bir dünya açar,
haritayı ve sohbeti dener, kaydederek kapatır, yedekleyip geri döner ve yeniden açar. Veri klasörünün yolu boşluklu ve Türkçedir.
Dünya yalnız geçici klasörde durur; EULA adımı yoktur. ~7 GB disk ister.

`--kisa`: yedek, geri dönüş ve ikinci açılış yapılmaz. Unix'te bellek de ölçülür; sığmazsa
nedeni açıkça yazılır.

Uzun denemenin sonunda birine Carbon kurulu iki sunucu birlikte açılır: dünyaları kendi
klasörlerine yazılmalı, "yalnız bu bilgisayar" seçilenin oyun portu 127.0.0.1'de durmalıdır.
`--carbonsuz`: Carbon kurulmaz (GitHub'ın API'sine çıkılamayan yerde).

Kullanım: python3 rust_deneme.py [--kisa] [--carbonsuz] <slice-service programı> <günlük klasörü> [<çalışma yeri>]
"""

import hashlib
import json
import os
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import urllib.request
from pathlib import Path

from duman import WINDOWS, Line

MAC = sys.platform == "darwin"
GAME = "RustDedicated.exe" if WINDOWS else "RustDedicated"
# Mac'te Windows sürümü Wine ve Rosetta içinde çalışır; her şey daha yavaştır.
PATIENCE = 3 if MAC else 1
# Oyun ve inerken tutulan geçici yer; Mac'te bir de Wine ve öneki.
DISK_GB = 11 if MAC else 8
# Denemeyi düşürmeyen ama bilmek istediğimiz satırlar (docs/rust.md, "Mac").
STEAM = "SteamServer Connected"
ROOT = Path(__file__).resolve().parents[2]
PLUGIN = ROOT / "crates/slice-service/tests/carbon-ornek/SliceDeneme.cs"
ROSETTA = "x86-codegen.h:410"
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
    if WINDOWS:
        command = ["tasklist", "/FI", f"IMAGENAME eq {GAME}", "/NH"]
    else:
        # Wine'da sürecin adı değil, komut satırı oyunu söyler.
        command = ["pgrep", "-f", "RustDedicated.exe"] if MAC else ["pgrep", "-x", GAME]
    lines = subprocess.run(command, capture_output=True, text=True, errors="replace").stdout.splitlines()
    return [line for line in lines if line.strip() and (not WINDOWS or GAME in line)]


def listening(port: int) -> set[str]:
    """Bu UDP portunun açık olduğu adresler."""
    found = set()
    if not WINDOWS and not MAC:
        # "sıra: 0100007F:6DD3 ...": adres ters sıralı onaltılık.
        for line in Path("/proc/net/udp").read_text().splitlines()[1:]:
            address, number = line.split()[1].split(":")
            if int(number, 16) == port:
                found.add(".".join(str(b) for b in reversed(bytes.fromhex(address))))
        return found
    lines = say_command("netstat", "-an", "-p", "UDP" if WINDOWS else "udp").splitlines()
    for word in (word for line in lines for word in line.split()):
        # Mac adresle portu noktayla ayırır.
        address, mark, last = word.rpartition("." if MAC else ":")
        if mark and last == str(port):
            found.add(address)
    return found


def say_command(*command: str) -> str:
    return subprocess.run(command, capture_output=True, text=True, errors="replace").stdout.strip()


class Memory:
    """Beş saniyede bir oyunun belleğini ve takas alanını ölçer (Unix)."""

    def __init__(self, path: Path):
        self.path, self.game_mb, self.swap_mb = path, 0, 0
        self.total_mb = os.sysconf("SC_PAGE_SIZE") * os.sysconf("SC_PHYS_PAGES") // 2**20
        self.over = threading.Event()
        self.thread = threading.Thread(target=self.watch, daemon=True)
        self.thread.start()

    def swap(self) -> int:
        if MAC:  # total = 1024.00M  used = 210.50M  free = ...
            return int(float(say_command("sysctl", "-n", "vm.swapusage").split("used = ")[1].split("M")[0]))
        about = dict(line.split(":") for line in Path("/proc/meminfo").read_text().splitlines())
        size = {name: int(about[name].split()[0]) // 1024 for name in ("SwapTotal", "SwapFree")}
        return size["SwapTotal"] - size["SwapFree"]

    def watch(self) -> None:
        start = time.time()
        with self.path.open("w", encoding="utf-8") as file:
            file.write("saniye,oyun_mb,takas_mb\n")
            while not self.over.wait(5):
                lines = [line.split(None, 1) for line in say_command("ps", "-axo", "rss=,command=").splitlines()]
                game = sum(int(size) for size, command in (l for l in lines if len(l) == 2) if "RustDedicated" in command)
                game, swap = game // 1024, self.swap()
                self.game_mb, self.swap_mb = max(self.game_mb, game), max(self.swap_mb, swap)
                file.write(f"{time.time() - start:.0f},{game},{swap}\n")
                file.flush()

    def end(self) -> None:
        self.over.set()
        self.thread.join(10)
        print(f"bellek: oyun en çok {self.game_mb} MB, takas en çok {self.swap_mb} MB, makinede {self.total_mb} MB")

    def tight(self) -> bool:
        return self.game_mb + 1500 > self.total_mb or self.swap_mb > 2000


def blocked(home: Path) -> str:
    """macOS Wine'ı engelledi mi? Yalnız bakar: karantina işaretine ve güvenlik ayarına dokunmaz."""
    program = home / "wine/program/Contents/Resources/wine/bin/wine"
    if not program.is_file():
        return "Wine programı yerinde değil"
    app = home / "wine/program"
    looks = [
        ("xattr", "-l", str(program)),
        ("codesign", "-dv", str(program)),
        ("spctl", "-a", "-vv", "-t", "execute", str(app)),
        ("log", "show", "--last", "15m", "--style", "compact", "--predicate",
         'process IN {"syspolicyd", "amfid", "kernel"} AND eventMessage CONTAINS[c] "wine"'),
    ]
    text = []
    for look in looks:
        done = subprocess.run(look, capture_output=True, text=True, errors="replace")
        lines = (done.stdout + done.stderr).strip().splitlines()[-40:]
        text.append(f"$ {look[0]} (çıkış {done.returncode})\n" + "\n".join(lines))
    return "\n\n".join(text)


def main() -> None:
    args = [arg for arg in sys.argv[1:] if not arg.startswith("--")]
    short, bare = "--kisa" in sys.argv, "--carbonsuz" in sys.argv
    body = next((Path(arg.split("=", 1)[1]).resolve() for arg in sys.argv if arg.startswith("--canli=")), None)
    program, logs = Path(args[0]).resolve(), Path(args[1]).resolve()
    logs.mkdir(parents=True, exist_ok=True)
    root = Path(args[2]).resolve() if len(args) > 2 else roomiest()
    free = shutil.disk_usage(root).free // 10**9
    if free < DISK_GB:
        sys.exit(f"HATA: DİSKE SIĞMAZ: {root} içinde {free} GB boş, {DISK_GB} GB gerekir")
    home = Path(tempfile.mkdtemp(prefix="slice-rust-", dir=root)) / "Şans Köyü" / "SliceGame"
    home.mkdir(parents=True)
    print("veri klasörü:", home)
    if WINDOWS:
        fire = subprocess.run(
            ["netsh", "advfirewall", "show", "allprofiles", "state"], capture_output=True, text=True, errors="replace"
        )
        print("güvenlik duvarı:", " ".join(fire.stdout.split()))

    begun = time.time()
    results: list[tuple[str, float]] = []
    clock = time.time()

    def passed(step: str) -> None:
        nonlocal clock
        results.append((step, time.time() - clock))
        print(f"TAMAM {step}: {results[-1][1]:.1f} sn", flush=True)
        clock = time.time()

    talk, server, now = None, None, "servisin açılması"
    skipped: list[str] = []

    def keep_consoles() -> None:
        for number, one in enumerate(talk.get("servers")["servers"] if talk else [], 1):
            lines = talk.get("history", server=one["id"], limit=5000)["lines"]
            text = "\n".join(f"{line['kind']:8} {line['text']}" for line in lines)
            (logs / f"konsol-{number}.txt").write_text(text, encoding="utf-8")

    steam: dict[str, bool] = {}
    memory = None if WINDOWS else Memory(logs / "bellek.csv")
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
        until("stopped", 11 * 60 * PATIENCE)
        folder = home / "servers" / server
        shared = folder / "Bundles"
        same = os.path.samefile(shared, home / "rust" / "Bundles")
        assert same and shared.lstat().st_ino != (home / "rust" / "Bundles").lstat().st_ino, "Bundles bağ değil"
        assert any(shared.iterdir()), "Bundles bağı boş"
        print("  Bundles bağı:", os.readlink(shared))
        passed(now)

        now = "açılış"
        talk.get("start", server=server)
        until("running", 6 * 60 * PATIENCE)
        passed(now)

        now = "canlı bağlantı"
        # Oyunun içindeki uç (HarmonyMods/slice-canli.dll) servise kendisi bağlanır.
        end = time.time() + 60 * PATIENCE
        said = lambda: (logs / "servis.txt").read_text(encoding="utf-8", errors="replace")
        while f"{server}: canlı bağlantı kuruldu" not in said():
            assert time.time() < end, f"oyunun içindeki uç bağlanmadı; servis: {said()[-600:]}"
            talk.get("servers")
            time.sleep(0.5)
        assert "canlı bağlantı sustu" not in said(), said()[-600:]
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

        def meets_steam(label: str) -> None:
            """Oyuncu girebilmesi için sunucu Steam'e bağlanmalı; bağlanamaması denemeyi düşürmez."""
            nonlocal clock
            began = time.time()
            end, steam[label] = began + 60, False
            while time.time() < end and not steam[label]:
                lines = talk.get("history", server=server, limit=5000)["lines"]
                steam[label] = any(STEAM in line["text"] for line in lines)
                time.sleep(1)
            print(f"  Steam ({label}): {'bağlandı' if steam[label] else 'BAĞLANAMADI'}")
            clock += time.time() - began  # Bekleme, adımın süresine sayılmasın.

        meets_steam("ilk sunucu")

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

        def finish(ask: str, event: str = "backup_work", **more) -> None:
            """Arkada süren işi başlatır, bitmesini bekler."""
            talk.events.clear()
            talk.get(ask, server=server, **more)
            end = time.time() + 300
            while True:
                works = [e for e in talk.events if e["event"] == event and e["server"] == server]
                if done := [e for e in works if e["work"] is None]:
                    assert not done[0]["error"], done[0]["error"]
                    return
                assert time.time() < end, f"{ask} bitmedi"
                talk.get("servers")
                time.sleep(0.3)

        def ready_map() -> None:
            nonlocal now
            now = "hazır harita"
            # Oyunun az önce ürettiği harita, Türkçe adlı bir dosya olarak geri verilir.
            made = next(saves.glob("proceduralmap.*.map"))
            chosen = home.parent / "Köyün Haritası.map"
            shutil.copy(made, chosen)
            ready = {"map": "file", "path": str(chosen)}
            print("  denetim:", talk.get("check_map", map=ready)["check"])
            finish("set_map", map=ready, blueprints=False)
            view = next(s for s in talk.get("servers")["servers"] if s["id"] == server)
            assert view["map"] == {"map": "file", "path": chosen.name}, view["map"]
            talk.get("start", server=server)
            until("running", 6 * 60 * PATIENCE)
            found = sorted(path.name for path in saves.glob("*.map"))
            assert found and not found[0].startswith("proceduralmap"), found
            lines = [line["text"] for line in talk.get("history", server=server, limit=5000)["lines"]]
            print("  harita:", found, [line for line in lines if line.startswith("Loading custom map")][-1:])
            assert talk.get("map", server=server, world="overworld")["map"]["area"], "hazır harita çizilemedi"
            # Rust+ kapalıyken oyun onun için uyarmamalı.
            assert not any("connectivity test failed" in line for line in lines), "Rust+ uyarısı sürüyor"
            talk.get("stop", server=server)
            until("stopped", 2 * 60)
            finish("set_map", map={"map": "made", "seed": 12345, "size": 1000}, blueprints=False)
            assert not running(), running()
            passed(now)

        def oxide() -> None:
            """Oyunun kopyasıyla açılan Oxide: eklenti, hazır harita, sonra iz bırakmadan kaldırma."""
            nonlocal now
            now = "Oxide"
            shared = home / "rust/RustDedicated_Data/Managed/Assembly-CSharp.dll"
            folder = home / "servers" / server
            before = hashlib.sha256(shared.read_bytes()).hexdigest()
            offer = next(f for f in talk.get("framework", server=server)["frameworks"] if f["kind"] == "oxide")
            print("  Oxide:", {key: offer.get(key) for key in ("latest", "installed", "misfit", "waits")})
            assert offer["latest"], "Oxide'ın sürümü öğrenilemedi (ağ ya da GitHub sınırı)"
            try:
                finish("install_framework", "plugin_work", framework="oxide", version=offer["latest"])
            except AssertionError as error:
                if "uymuyor" not in str(error):
                    raise
                print(f"  ATLANDI: Oxide bugünkü oyuna henüz çıkmamış: {error}")
                skipped.append("Oxide (bugünkü oyuna uymuyor)")
                return
            own = folder / "oxide-oyun"
            for part in ("Bundles", "UnityPlayer.dll" if WINDOWS or MAC else "UnityPlayer.so"):
                assert (own / part).exists() and os.path.samefile(own / part, home / "rust" / part), f"{part} bağı yok"
            if not any(p["file"].startswith("SliceDeneme") for p in talk.get("plugins", server=server)["plugins"]):
                read = talk.get("read_plugin", server=server, path=str(PLUGIN))
                finish("add_plugin", "plugin_work", path=str(PLUGIN), sha256=read["sha256"])
            chosen = home.parent / "Köyün Haritası.map"
            finish("set_map", map={"map": "file", "path": str(chosen)}, blueprints=False)
            live = said().count(f"{server}: canlı bağlantı kuruldu")
            talk.get("start", server=server)
            until("running", 8 * 60 * PATIENCE)
            # İlk açılışta derleyicisi de iner.
            end, answer, state = time.time() + 240, "", None
            while time.time() < end:
                talk.get("console", server=server, line="oxide.version")
                time.sleep(5)
                lines = [line["text"] for line in talk.get("history", server=server, limit=5000)["lines"]]
                answer = next((line for line in reversed(lines) if "Oxide.Rust Version" in line), "")
                found = talk.get("plugins", server=server)["plugins"]
                state = next((p for p in found if p["file"].startswith("SliceDeneme")), None)
                if answer and state and state["settings"] and not state["trouble"]:
                    break
            print("  ", answer, "| eklenti:", state)
            assert answer, "oxide.version yanıt vermedi"
            assert state and state["settings"] and not state["trouble"], state
            assert said().count(f"{server}: canlı bağlantı kuruldu") > live, "canlı bağlantı Oxide'da kurulmadı"
            worlds = [path.name for path in (folder / "server/dunya").glob("*.map")]
            assert worlds and not worlds[0].startswith("proceduralmap"), worlds
            talk.get("stop", server=server)
            until("stopped", 2 * 60)
            # Derleyici Mac'te Wine ve Rosetta içinde çöküyordu; bir kez çalışması yetmez.
            wrote = folder / "oxide/config/SliceDeneme.json"
            for turn in range(1, 6 if MAC else 1):
                wrote.unlink()
                began = time.time()
                talk.get("start", server=server)
                until("running", 8 * 60 * PATIENCE)
                end = time.time() + 120
                while not wrote.is_file():
                    found = [p["trouble"] for p in talk.get("plugins", server=server)["plugins"]]
                    assert not any(found) and time.time() < end, f"{turn}. açılışta eklenti çalışmadı: {found}"
                    time.sleep(2)
                print(f"  {turn}. yeniden açılış: eklenti çalıştı, {time.time() - began:.0f} sn")
                talk.get("stop", server=server)
                until("stopped", 2 * 60)
            assert hashlib.sha256(shared.read_bytes()).hexdigest() == before, "ortak oyun dosyası değişti"
            finish("remove_framework", "plugin_work")
            assert not own.exists() and (home / "rust/Bundles").is_dir(), "Oxide'ın kopyası temizlenmedi"
            assert list((folder / "server/dunya").glob("*.map")), "kopyayla birlikte dünya da gitti"
            talk.get("start", server=server)
            until("running", 6 * 60 * PATIENCE)
            talk.get("stop", server=server)
            until("stopped", 2 * 60)
            passed(now)

        def carbon_plugin() -> None:
            """Carbon eklentiyi gerçekten derleyip çalıştırıyor mu? Ayar dosyasını yalnız çalışan
            eklenti yazar; burada önceden yoktur."""
            nonlocal now
            now = "Carbon eklentisi"
            offer = next(f for f in talk.get("framework", server=server)["frameworks"] if f["kind"] == "carbon")
            assert offer["latest"], "Carbon'un sürümü öğrenilemedi (ağ ya da GitHub sınırı)"
            finish("install_framework", "plugin_work", framework="carbon", version=offer["latest"])
            read = talk.get("read_plugin", server=server, path=str(PLUGIN))
            finish("add_plugin", "plugin_work", path=str(PLUGIN), sha256=read["sha256"])
            wrote = home / "servers" / server / "carbon/configs/SliceDeneme.json"
            assert not wrote.exists(), "ayar dosyası eklenti çalışmadan vardı"
            talk.get("start", server=server)
            until("running", 8 * 60 * PATIENCE)
            end, listed, state = time.time() + 120, "", None
            while time.time() < end:
                talk.get("console", server=server, line="c.plugins")
                time.sleep(5)
                lines = [line["text"] for line in talk.get("history", server=server, limit=5000)["lines"]]
                listed = next((line for line in reversed(lines) if "Slice Deneme" in line or "SliceDeneme" in line), "")
                found = talk.get("plugins", server=server)["plugins"]
                state = next((p for p in found if p["file"].startswith("SliceDeneme")), None)
                if listed and wrote.is_file():
                    break
            print("  c.plugins:", listed.strip()[:200], "| ayar dosyası:", wrote.is_file(), "| eklenti:", state)
            assert wrote.is_file(), "eklenti çalışmadı: ayar dosyasını yazmadı"
            assert listed, "c.plugins eklentiyi saymadı"
            assert state and not state["trouble"], state
            talk.get("stop", server=server)
            until("stopped", 2 * 60)
            passed(now)

        if short:
            ready_map()
            carbon_plugin()
            oxide()
        if not short:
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
            ready_map()
            if not bare:
                now = "Carbon kurulumu"
                framework = talk.get("framework", server=server)["frameworks"][0]
                print("  Carbon:", framework["latest"], framework["bytes"], "bayt")
                assert framework["latest"], "Carbon'un sürümü öğrenilemedi (ağ ya da GitHub sınırı)"
                finish("install_framework", "plugin_work", framework="carbon", version=framework["latest"])
                assert (folder / "carbon/managed").is_dir(), "Carbon'un dosyaları yok"
                if WINDOWS:
                    assert (home / "rust/winhttp.dll").is_file(), "winhttp.dll oyunun yanında değil"
                passed(now)

            now = "iki sunucu birlikte"
            first = server
            other = {**new, "name": "Yalnız ben", "port": 28115, "seed": "54321", "only_here": True}
            server = second = talk.get("create", server=other)["server"]["id"]
            until("stopped", 5 * 60)
            for server in (first, second):
                talk.get("start", server=server)
                until("running", 8 * 60)
            meets_steam("yalnız bu bilgisayar")
            for one, port, seed, foreign in ((first, 28015, "12345", "54321"), (second, 28115, "54321", "12345")):
                place = home / "servers" / one / "server/dunya"
                worlds = [path.name for path in place.glob("proceduralmap.*.map")]
                print(f"  {port}: {worlds}, açık olduğu yer {sorted(listening(port))}")
                assert any(f".{seed}." in name for name in worlds), f"{one} dünyasını kendi klasörüne yazmadı"
                assert not any(f".{foreign}." in name for name in worlds), f"{one} öbürünün dünyasını da içeriyor"
            # Carbon'un Windows kancası çalışma dizinini buraya çeviriyor; dünya buraya düşmemeli.
            stray = [str(p) for kind in ("*.map", "*.sav") for p in (home / "rust/server").rglob(kind)]
            assert not stray, f"ortak klasöre yazılan dünya: {stray}"
            assert listening(28115) == {"127.0.0.1"}, f"yalnız bu bilgisayar değil: {listening(28115)}"
            assert listening(28015) - {"127.0.0.1"}, f"dışarıya açık değil: {listening(28015)}"
            if not bare:
                # Carbon açılışta adını yazmayabilir: sürümü sorulur, günlük klasörüne de bakılır.
                talk.get("console", server=first, line="c.version")
                time.sleep(3)
                lines = talk.get("history", server=first, limit=5000)["lines"]
                loaded = [
                    line["text"] for line in lines
                    if "carbon" in line["text"].lower() and "not found" not in line["text"].lower()
                ]
                after = [line["text"] for line in lines][-3:]
                own = home / "servers" / first / "carbon"
                print("  Carbon satırı:", loaded[:3], "| c.version sonrası:", after)
                print("  carbon klasörü:", sorted(path.name for path in own.iterdir()))
                print("  oyunun yanı:", sorted(path.name for path in (home / "rust").iterdir() if path.is_file()))
                assert loaded, "Carbon yüklenmedi"
            asked = time.time()
            for server in (first, second):
                talk.get("stop", server=server)
                until("stopped", 2 * 60)
                place = home / "servers" / server / "server/dunya"
                assert any(p.stat().st_mtime >= asked - 2 for p in place.glob("*.sav")), f"{server} kaydedilmedi"
            assert not running(), running()
            passed(now)
            if not bare:
                # Carbon'lu sunucu Oxide'a geçer: eklentisi ve ayarları taşınmalı.
                server = first
                oxide()
        if body:
            now = "canlı bağlantı, oyuncu gövdesiyle"
            keep_consoles()
            process.terminate()
            process.wait(90)
            note = home / "slice-yol.txt"
            place = Path(note.read_text(encoding="utf-8")) if note.is_file() else home
            shutil.copy(body, home / "rust/HarmonyMods/govde.dll")
            done = subprocess.run(
                ["cargo", "test", "--locked", "-p", "slice-service", "--test", "gercek_canli", "--", "--ignored", "--nocapture"],
                cwd=ROOT, env={**os.environ, "SLICE_RUST_EV": str(place)},
                stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=15 * 60,
            )
            text = done.stdout.decode("utf-8", "replace")
            (logs / "canli.txt").write_text(text, encoding="utf-8")
            print("\n".join("  " + line for line in text.splitlines()[-25:]))
            assert done.returncode == 0, "oyuncu gövdesiyle deneme düştü (canli.txt)"
            passed(now)
    except Exception as error:  # Hangi adımda olduğu yazılsın, günlükler yine toplansın.
        print(f"HATA {now} ({time.time() - clock:.1f} sn): {type(error).__name__}: {error}")
        print("çalışan sunucu süreci:", running())
        if MAC:
            (logs / "macos-engel.txt").write_text(blocked(home), encoding="utf-8")
        if memory and memory.tight():
            print("NEDENİ BÜYÜK OLASILIKLA BELLEK: oyun bu makineye sığmıyor (ölçüm aşağıda ve bellek.csv'de)")
        sys.exit(1)
    finally:
        try:
            if process.poll() is None:
                keep_consoles()
        except Exception as error:
            print("konsol alınamadı:", error)
        for path in (home / "steam").rglob("*.txt") if (home / "steam").is_dir() else []:
            if "logs" in path.parts and path.stat().st_size < 2_000_000:
                shutil.copy(path, logs / f"steam-{path.name}")
        for kind in ("carbon", "oxide"):
            for path in (home / "servers").glob(f"*/{kind}/logs/*"):
                if path.is_file() and path.stat().st_size < 2_000_000:
                    shutil.copy(path, logs / f"{kind}-{path.stem}.txt")
        if memory:
            memory.end()
        if MAC:
            # Rosetta'nın kendi çökme bildirimleri burada durur.
            for path in (Path.home() / "Library/Logs/DiagnosticReports").glob("*"):
                if path.is_file() and path.stat().st_mtime > begun and path.stat().st_size < 2_000_000:
                    shutil.copy(path, logs / f"cokme-{path.stem}.txt")
        # Servis SIGTERM'de sunucuyu da kapatır; Windows'ta öldürülür, sunucuyu ayrıca kapatırız.
        process.terminate()
        try:
            process.wait(60)
        except subprocess.TimeoutExpired:
            process.kill()
        if WINDOWS and running():
            subprocess.run(["taskkill", "/F", "/IM", GAME])
        elif MAC:
            for pid in running():
                subprocess.run(["kill", "-9", pid.split()[0]])
        out.close()
        said = "".join(p.read_text(encoding="utf-8", errors="replace") for p in logs.glob("*.txt"))
        summary = [f"{step}: {seconds:.1f} sn" for step, seconds in results]
        if not any(step == "kaydederek kapanış" for step, _ in results) or sys.exc_info()[0]:
            summary.append(f"DÜŞTÜ: {now}")
        summary += [f"ATLANDI: {step}" for step in skipped]
        for label, met in steam.items():
            summary.append(f"`{STEAM}` ({label}): {'geldi' if met else 'GELMEDİ'}")
        if MAC:
            summary.append(f"`{ROSETTA}` hatası: {'VAR' if ROSETTA in said else 'yok'}")
        if memory:
            summary.append(f"oyun en çok {memory.game_mb} MB, takas en çok {memory.swap_mb} MB, makinede {memory.total_mb} MB")
        print("\nÖZET", *summary, sep="\n  ")
        (logs / "ozet.txt").write_text("\n".join(summary) + "\n", encoding="utf-8")
        if page := os.environ.get("GITHUB_STEP_SUMMARY"):
            with open(page, "a", encoding="utf-8") as file:
                file.write("### Gerçek Rust sunucusu\n\n" + "\n".join(f"- {line}" for line in summary) + "\n")
        shutil.rmtree(home.parent.parent, ignore_errors=True)


if __name__ == "__main__":
    for stream in (sys.stdout, sys.stderr):
        stream.reconfigure(encoding="utf-8", line_buffering=True)
    main()
