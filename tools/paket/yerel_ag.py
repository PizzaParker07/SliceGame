#!/usr/bin/env python3
"""GEÇİCİ: macOS'un "yerel ağdaki aygıtları bulsun mu?" sorusunu kim çıkarıyor? Her durum temiz
bir makinede: `betik` yalnız deneme sunucusu, `site` uygulama ve gerçek site, `kullanici` aynısı
Finder'dan açılmış gibi, `bos` site hiç açılmadan.

Kullanım: python3 yerel_ag.py <durum> <SliceGame.app> <görüntü klasörü>
"""

import os
import subprocess
import sys
import time
from http.server import ThreadingHTTPServer
from pathlib import Path

import tarayici
from duman import shoot


def main() -> None:
    kind, app, shots = sys.argv[1], Path(sys.argv[2]).resolve(), Path(sys.argv[3]).resolve()
    if kind == "betik":
        ThreadingHTTPServer(("127.0.0.1", 0), tarayici.Site)
        time.sleep(40)
        shoot(shots / "betik.png")
    else:
        home = tarayici.home_with_server()
        if kind == "kullanici":
            subprocess.run(["open", "-n", "--env", f"SLICEGAME_HOME={home}", str(app)], check=True)
            time.sleep(12)
            found = subprocess.run(["pgrep", "-x", "slicegame"], capture_output=True, text=True).stdout.split()
            hand = tarayici.Hand(int(found[0]))
        else:
            _, hand = tarayici.start(app / "Contents/MacOS/slicegame", home)
        time.sleep(15)
        shoot(shots / f"{kind}-1-once.png")
        if kind != "bos":
            tarayici.open_store(hand)
        time.sleep(30)
        shoot(shots / f"{kind}-2-sonra.png")
    said = subprocess.run(
        ["log", "show", "--last", "4m", "--style", "compact", "--predicate",
         'eventMessage CONTAINS[c] "local network" OR eventMessage CONTAINS[c] "LocalNetwork"'],
        capture_output=True, text=True,
    ).stdout
    (shots / f"{kind}-gunluk.txt").write_text(said, encoding="utf-8")
    print("\n".join(line[:300] for line in said.splitlines()[:60]))
    # Açık kalanlar makineyle birlikte gider.
    sys.stdout.flush()
    os._exit(0)


if __name__ == "__main__":
    main()
