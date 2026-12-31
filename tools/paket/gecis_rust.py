#!/usr/bin/env python3
"""Gerçek kayıtlarla sürüm geçişi: önceki sürümün servisi gerçek bir Rust sunucusunu kurar, oynanmış
gibi doldurur (dünya, yetkili, ayarlar, wipe takvimi, yeniden başlatma planı, Carbon ve eklenti,
yedek), yanına bir Minecraft sunucusu kurar. Sonra yeni sürüm, sunucu açıkken onun yerine geçer.
Hiçbir dosya, plan ya da ayar kaybolmamalı, dünya aynı dünya olmalıdır.

Minecraft'ın EULA'sı onaylanmaz, sunucusu açılmaz.

Kullanım: python3 gecis_rust.py [--carbonsuz] <eski slice-service> <yeni slice-service> <günlük klasörü> [yer]
"""

import hashlib
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from rust_deneme import GAME, MAC, PATIENCE, WINDOWS, Talk, roomiest, running

PLUGIN = Path(__file__).resolve().parents[2] / "crates/slice-service/tests/carbon-ornek/SliceDeneme.cs"
OWNER = "76561198000000001"
ABOUT = "Şahane bir köy.\nKural: kavga yok."
WIPE = {
    "every": "weekly", "day": 4, "hour": 20, "minute": 15,
    "seed": {"seed": "random"}, "blueprints_every": 2,
}
RESTARTS = {"days": [1, 3, 5], "times": [[6, 30]], "warn": [10, 5, 1], "message": ""}
ALARMS = {"speed_below": 12.0, "memory_above_mb": 9000, "after_seconds": 45}
BACKUPS = {"every_hours": 6, "keep": 4}
# Her açılışta ya da kayıtta yenilenen, taşınması beklenmeyen dosyalar.
FLEETING = {"slice-rcon.json", "slice-calisan.json", "slice-canli"}


def tree(home: Path) -> dict[str, str]:
    """Sunucuların ve yedeklerin bütün dosyaları; bağların içine girilmez."""
    found = {}
    for top in ("servers", "backups"):
        for place, folders, files in os.walk(home / top):
            folders[:] = [f for f in folders if not is_link(Path(place) / f)]
            for name in files:
                path = Path(place) / name
                if name not in FLEETING and not is_link(path):
                    found[path.relative_to(home).as_posix()] = hashlib.sha256(path.read_bytes()).hexdigest()
    return found


def is_link(path: Path) -> bool:
    return path.is_symlink() or WINDOWS and os.path.isjunction(path)


class Host:
    """Çalışan bir servis ve onunla konuşma."""

    def __init__(self, program: Path, home: Path, log: Path, *args: str):
        self.home, self.began = home, time.time()
        before = self.about()
        self.out = log.open("wb")
        self.process = subprocess.Popen(
            [str(program), *args],
            env={**os.environ, "SLICEGAME_HOME": str(home)}, stdout=self.out, stderr=subprocess.STDOUT,
        )
        end = time.time() + 180
        while (now := self.about()) is None or before and now["pid"] == before["pid"]:
            assert self.process.poll() is None, f"servis açılmadı: {log.read_text(errors='replace')[-600:]}"
            assert time.time() < end, "servis üç dakikada açılmadı"
            time.sleep(0.2)
        self.version = now["version"]
        self.talk = Talk(now["port"])
        self.talk.get("hello", protocol=now["protocol"], token=(home / "token").read_text().strip())
        self.get = self.talk.get
        print(f"servis {now['version']} (protokol {now['protocol']}), {time.time() - self.began:.1f} sn")

    def about(self) -> dict | None:
        try:
            return json.loads((self.home / "service.json").read_text(encoding="utf-8"))
        except (OSError, ValueError):  # Değişim anında dosya yoktur.
            return None

    def server(self, one: str) -> dict:
        return next(s for s in self.get("servers")["servers"] if s["id"] == one)

    def until(self, one: str, wanted: str, seconds: float) -> dict:
        end = time.time() + seconds
        while (found := self.server(one))["state"] != wanted:
            assert found["state"] not in ("failed", "crashed"), found
            assert time.time() < end, f"{wanted} beklendi: {found}"
            time.sleep(1)
        return found

    def finish(self, one: str, ask: str, event: str, **more) -> None:
        """Arkada süren işi başlatır, bitmesini bekler."""
        self.talk.events.clear()
        self.get(ask, server=one, **more)
        end = time.time() + 400
        while True:
            works = [e for e in self.talk.events if e["event"] == event and e["server"] == one]
            if done := [e for e in works if e["work"] is None]:
                assert not done[0]["error"], done[0]["error"]
                return
            assert time.time() < end, f"{ask} bitmedi"
            self.get("servers")
            time.sleep(0.3)

    def lines(self, one: str) -> list[str]:
        return [line["text"] for line in self.get("history", server=one, limit=5000)["lines"]]

    def run(self, one: str, command: str) -> list[str]:
        """Komuttan sonra konsola gelenler."""
        self.get("console", server=one, line=command)
        time.sleep(3)
        lines = self.lines(one)
        last = max(i for i, line in enumerate(lines) if line == command)
        return lines[last + 1:]


def plugins(host: Host, one: str) -> list[dict]:
    return host.get("plugins", server=one)["plugins"]


def main() -> None:
    args = [arg for arg in sys.argv[1:] if not arg.startswith("--")]
    carbon = "--carbonsuz" not in sys.argv
    old_path, new_path, logs = (Path(arg).resolve() for arg in args[:3])
    logs.mkdir(parents=True, exist_ok=True)
    root = Path(args[3]).resolve() if len(args) > 3 else roomiest()
    top = Path(tempfile.mkdtemp(prefix="slice-gecis-", dir=root))
    home = top / "Köy" / "SliceGame" if not WINDOWS else top / "SliceGame"
    home.mkdir(parents=True)
    print("veri klasörü:", home)
    old = new = None
    step = "eski servis"
    try:
        old = Host(old_path, home, logs / "eski-servis.txt")
        step = "eski sürümle kurulum"
        rust = old.get("create", server={
            "name": "Bizim Köy", "game": "rust", "software": "facepunch", "version": None, "port": 28015,
            "slots": 7, "memory_mb": 4096, "invite_only": False, "seed": "12345", "world_size": 1000,
            "only_here": True,
        })["server"]["id"]
        old.until(rust, "stopped", 11 * 60 * PATIENCE)
        mine = old.get("create", server={
            "name": "Taş Ocağı", "game": "minecraft", "software": "paper", "version": None, "port": 25577,
            "slots": 11, "memory_mb": 2048, "invite_only": True, "seed": "tarla",
        })["server"]["id"]
        old.until(mine, "needs_eula", 5 * 60 * PATIENCE)
        print("TAMAM", step)

        step = "eski sürümle oynama"
        if carbon:
            latest = old.get("framework", server=rust)["framework"]["latest"]
            assert latest, "Carbon'un sürümü öğrenilemedi (ağ ya da GitHub sınırı)"
            old.finish(rust, "install_framework", "plugin_work", version=latest)
            read = old.get("read_plugin", server=rust, path=str(PLUGIN))
            old.finish(rust, "add_plugin", "plugin_work", path=str(PLUGIN), sha256=read["sha256"])
        old.get("set_staff", server=rust, player=OWNER, name="Ayşe", role="owner")
        old.get("set_rust", server=rust, change={"description": ABOUT, "day_minutes": 45, "max_team": 3})
        old.get("plan_wipe", server=rust, plan=WIPE)
        for one in (rust, mine):
            old.get("plan_restarts", server=one, plan=RESTARTS)
            old.get("plan_backups", server=one, plan=BACKUPS)
        old.get("set_alarms", server=rust, alarms=ALARMS)
        old.get("start", server=rust)
        old.until(rust, "running", 6 * 60 * PATIENCE)
        time.sleep(20)
        if carbon:
            print("  eskisinde eklenti:", [(p["name"], p.get("trouble")) for p in plugins(old, rust)])
        old.get("stop", server=rust)
        old.until(rust, "stopped", 2 * 60)
        old.finish(rust, "back_up", "backup_work")
        data = home / "servers" / rust / "server" / "dunya"
        maps = {p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in data.glob("*.map")}
        assert len(maps) == 1 and list(data.glob("*.sav")), sorted(p.name for p in data.iterdir())
        # Geçişten hemen önceki hâl; takvim ve ayarlar servisin kendi yanıtından.
        files = tree(home)
        before = {one: old.server(one) for one in (rust, mine)}
        settings = old.get("rust_settings", server=rust)["settings"]
        staff = old.get("staff", server=rust)["staff"]
        kept = {one: old.get("backups", server=one) for one in (rust, mine)}
        added = plugins(old, rust) if carbon else []
        print("TAMAM", step, f"({len(files)} dosya)")

        step = "kapalı sunucuyla geçiş: hiçbir dosya değişmez"
        # Kullanıcı uygulamayı açar: eski servis boştaysa yenisi kendiliğinden yerine geçer.
        new = Host(new_path, home, logs / "yeni-servis.txt", "--replace")
        assert new.version != old.version, new.version
        old.process.wait(20)
        after_files = tree(home)
        lost = sorted(files.keys() - after_files.keys())
        changed = sorted(p for p in files.keys() & after_files.keys() if files[p] != after_files[p])
        print("  yeni dosyalar:", sorted(after_files.keys() - files.keys())[:10], "| değişen:", changed)
        assert not lost, f"kaybolan dosyalar: {lost}"
        assert all(p.endswith("/slice.json") for p in changed), f"değişen dosyalar: {changed}"
        print("TAMAM", step)

        step = "kayıtların taşınması"
        for one, was in before.items():
            now = new.server(one)
            for key in ("name", "game", "software", "version", "port", "slots", "memory_mb", "invite_only",
                        "seed", "world_size", "restarts", "alarms", "state"):
                assert now.get(key) == was.get(key), f"{one} {key}: {was.get(key)} -> {now.get(key)}"
            backups = new.get("backups", server=one)
            assert backups["backups"] == kept[one]["backups"], backups
            assert backups["plan"] == kept[one]["plan"], backups["plan"]
        view = new.server(rust)
        assert len(view["wipes"]) == 1, view["wipes"]
        wipe = view["wipes"][0]
        print("  wipe:", json.dumps(wipe, ensure_ascii=False))
        plan = wipe["plan"]
        assert plan["on"] and plan["parts"]["world"] and plan["parts"]["blueprints_every"] == 2, plan
        assert [plan["when"][k] for k in ("every", "day", "hour", "minute")] == ["weekly", 4, 20, 15], plan
        assert plan["maps"]["next"] == "random", plan
        assert wipe["outlook"]["next_ms"][0] == before[rust]["wipe_at_ms"], "sıradaki wipe'ın tarihi kaydı"
        assert view["map"] == {"map": "made", "seed": 12345, "size": 1000}, view["map"]
        now = new.get("rust_settings", server=rust)["settings"]
        odd = {k: (v, now.get(k)) for k, v in settings.items() if now.get(k) != v}
        assert not odd, f"ayarlar değişti: {odd}"
        assert now["description"] == ABOUT and now["only_here"] is True and now["rust_plus"] is False, now
        assert [s["player"] for s in new.get("staff", server=rust)["staff"]] == [s["player"] for s in staff]
        if carbon:
            frame = new.get("framework", server=rust)["frameworks"][0]
            print("  çatı:", {k: frame[k] for k in ("kind", "installed", "latest") if k in frame})
            assert [p["file"] for p in plugins(new, rust)] == [p["file"] for p in added], plugins(new, rust)
        print("TAMAM", step)

        step = "eski dünyanın yeni sürümle açılması"
        new.get("start", server=rust)
        new.until(rust, "running", 6 * 60 * PATIENCE)
        lines = new.lines(rust)
        bad = [line for line in lines if "file doesn't exist" in line or "yeni bir dünya kuruyor" in line]
        assert not bad, f"dünya baştan kuruldu: {bad}"
        assert any("restored" in line for line in lines) or any("Spawning World" in line for line in lines), lines[-20:]
        assert {p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in data.glob("*.map")} == maps, "harita değişti"
        if carbon:
            end = time.time() + 90
            while not (seen := [line for line in new.run(rust, "c.version") if line.startswith("Carbon ")]):
                assert time.time() < end, "Carbon yanıt vermedi"
            print(" ", seen[0])
            state = plugins(new, rust)
            print("  eklenti:", [(p["name"], p.get("trouble"), p.get("settings")) for p in state])
            assert all(not p.get("trouble") for p in state), state
        said = (logs / "yeni-servis.txt").read_text(encoding="utf-8", errors="replace")
        assert f"{rust}: canlı bağlantı kuruldu" in said, said[-600:]
        new.get("stop", server=rust)
        new.until(rust, "stopped", 2 * 60)
        left = tree(home)
        gone = sorted(p for p in files if p not in left and ".sav" not in p and "-wal" not in p and "-shm" not in p
                      and "/logs/" not in p and "/temp/" not in p)
        assert not gone, f"ilk açılışta kaybolan dosyalar: {gone}"
        print("TAMAM", step)

        step = "eski sürümün yedeğine dönmek"
        new.finish(rust, "restore", "backup_work", backup=kept[rust]["backups"][0]["id"])
        view = new.server(rust)
        assert view["wipes"][0]["plan"]["when"]["hour"] == 20 and view["seed"] == "12345", view
        assert {p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in data.glob("*.map")} == maps, "harita değişti"
        new.get("start", server=rust)
        new.until(rust, "running", 6 * 60 * PATIENCE)
        new.get("stop", server=rust)
        new.until(rust, "stopped", 2 * 60)
        print("TAMAM", step)
        print("\nGEÇİŞ TAMAM:", old.version, "->", new.version)
    except Exception as error:
        print(f"HATA {step}: {type(error).__name__}: {str(error)[:3000]}")
        sys.exit(1)
    finally:
        for number, host in enumerate((old, new)):
            if not host:
                continue
            try:
                (logs / f"konsol-{number}.txt").write_text("\n".join(host.lines(rust)), encoding="utf-8")
            except Exception:
                pass  # Yerini yenisine bırakan servis artık yanıtlamaz.
            host.process.terminate()
            try:
                host.process.wait(60)
            except subprocess.TimeoutExpired:
                host.process.kill()
            host.out.close()
        for place in (home / "servers").glob("*/slice.json"):
            shutil.copy(place, logs / f"kayit-{place.parent.name}.json")
        if WINDOWS and running():
            subprocess.run(["taskkill", "/F", "/IM", GAME])
        elif MAC:
            for line in running():
                subprocess.run(["kill", "-9", line.split()[0]])
        shutil.rmtree(top, ignore_errors=True)


if __name__ == "__main__":
    for stream in (sys.stdout, sys.stderr):
        stream.reconfigure(encoding="utf-8", line_buffering=True)
    main()
