#!/usr/bin/env python3
"""GEÇİCİ: Mac'te Oxide'ın derleyicisi hangi ortam değişkeniyle çalışıyor? Servis, veri klasöründeki
deneme-ortam.txt'yi Wine'a geçirecek şekilde yamalanmış olmalı (iş akışına bakın).

Kullanım: python3 oxide_mac.py <slice-service> <günlük klasörü> <yer>
"""

import shutil
import sys
import tempfile
import time
from pathlib import Path

from gecis_rust import PLUGIN, Host
from rust_deneme import PATIENCE

TRIES = [
    ("olduğu gibi", {}),
    ("W^X kapalı", {"DOTNET_EnableWriteXorExecute": "0"}),
    ("AVX gösterilmez", {"ROSETTA_ADVERTISE_AVX": "0"}),
    ("NET AVX'siz", {"DOTNET_EnableAVX": "0"}),
    ("NET donanım komutsuz", {"DOTNET_EnableHWIntrinsic": "0"}),
    ("tek kademe", {"DOTNET_TieredCompilation": "0"}),
    ("hazır kod yok", {"DOTNET_ReadyToRun": "0"}),
    ("tek çöpçü", {"DOTNET_gcServer": "0", "DOTNET_gcConcurrent": "0"}),
    ("hepsi", {
        "DOTNET_EnableWriteXorExecute": "0", "ROSETTA_ADVERTISE_AVX": "0", "DOTNET_EnableAVX": "0",
        "DOTNET_TieredCompilation": "0", "DOTNET_gcServer": "0", "DOTNET_gcConcurrent": "0",
    }),
    ("olduğu gibi, yine", {}),
]


def main() -> None:
    program, logs, root = (Path(arg).resolve() for arg in sys.argv[1:4])
    logs.mkdir(parents=True, exist_ok=True)
    home = Path(tempfile.mkdtemp(prefix="slice-oxide-", dir=root)) / "Köy"
    home.mkdir()
    host = Host(program, home, logs / "servis.txt")
    results = []
    try:
        one = host.get("create", server={
            "name": "Deneme", "game": "rust", "software": "facepunch", "version": None, "port": 28015,
            "slots": 5, "memory_mb": 4096, "invite_only": False, "seed": "12345", "world_size": 1000,
        })["server"]["id"]
        host.until(one, "stopped", 11 * 60 * PATIENCE)
        offer = next(f for f in host.get("framework", server=one)["frameworks"] if f["kind"] == "oxide")
        host.finish(one, "install_framework", "plugin_work", framework="oxide", version=offer["latest"])
        read = host.get("read_plugin", server=one, path=str(PLUGIN))
        host.finish(one, "add_plugin", "plugin_work", path=str(PLUGIN), sha256=read["sha256"])
        for name, extra in TRIES:
            (home / "deneme-ortam.txt").write_text("".join(f"{k}={v}\n" for k, v in extra.items()))
            began = time.time()
            host.get("start", server=one)
            host.until(one, "running", 6 * 60 * PATIENCE)
            end, plugin = time.time() + 45, {}
            while time.time() < end:
                plugin = next(p for p in host.get("plugins", server=one)["plugins"])
                if plugin["trouble"] or plugin["settings"]:
                    break
                time.sleep(2)
            good = plugin["settings"] and not plugin["trouble"]
            results.append((name, good))
            print(f"{'ÇALIŞTI' if good else 'ÇÖKTÜ  '} {name:24} {time.time() - began:5.0f} sn  {extra} {plugin['trouble'] or ''}")
            # Eski ayar dosyası bir sonrakini iyi göstermesin.
            for old in (home / "servers" / one / "oxide/config").glob("Slice*"):
                old.unlink()
            host.get("stop", server=one)
            host.until(one, "stopped", 3 * 60)
    finally:
        for path in (home / "servers").glob("*/oxide/logs/*"):
            shutil.copy(path, logs / f"{path.stem}.txt")
        host.process.terminate()
        host.process.wait(60)
        shutil.rmtree(home.parent, ignore_errors=True)
    print("\nÖZET", *(f"{'+' if good else '-'} {name}" for name, good in results), sep="\n  ")


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8", line_buffering=True)
    main()
