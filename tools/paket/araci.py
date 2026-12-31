#!/usr/bin/env python3
"""Canlı bağlantı aracısının denemeleri. Minecraft açmaz, indirmez.

Kullanım:
  python3 araci.py kaynak
      depodaki jar, yanındaki kaynaktan mı çıkmış?
  python3 araci.py yol <slice-service programı> [java...]
      veri klasörü Türkçe harfli olunca Java ve aracı açılıyor mu? (JDK klasörleri; verilmezse
      GitHub makinesinin `JAVA_HOME_<sürüm>_…` Java'ları)

`yol`, servisi o veri klasörüyle açar ve servisin çalıştıracağı yolu öğrenir (Windows'ta düz harfli
kavşak, bkz. `straight.rs`). Sonra servisin kurduğu düzeni o yolda kurar: `canli/slice-live.jar`,
`servers/koy/` ve klasörün içinde duran Java. Önce aracısız, sonra aracıyla açar; aracının sırrı
söyleyip bağlandığını görür.
"""

import os
import re
import shutil
import socket
import subprocess
import sys
import tempfile
import time
import zipfile
from pathlib import Path

AGENT = Path(__file__).resolve().parents[2] / "crates/slice-service/agent"
SECRET = "0123456789abcdef"
WINDOWS = sys.platform == "win32"
# Şükrü'nün `ş`si Batı Avrupa kod sayfasında (1252) yoktur, Türkçede (1254) vardır. Gökçe ikisinde
# de vardır: İngilizce makinede Gökçe, Türkçe makinedeki Şükrü'nün yerini tutar.
NAMES = ["Duz", "Gökçe", "Şükrü"]
WAIT = "public class Bekle { public static void main(String[] a) throws Exception { Thread.sleep(3000); } }"


def contents(jar: Path) -> dict[str, bytes]:
    with zipfile.ZipFile(jar) as file:
        return {name: file.read(name) for name in file.namelist() if not name.endswith("/")}


def source() -> None:
    with tempfile.TemporaryDirectory() as work:
        copy = Path(work) / "agent"
        shutil.copytree(AGENT, copy)
        (copy / "slice-live.jar").unlink()
        subprocess.run(["bash", str(copy / "derle.sh")], check=True)
        ours, made = AGENT / "slice-live.jar", copy / "slice-live.jar"
        if ours.read_bytes() == made.read_bytes():
            print("jar kaynaktan bayt bayt aynı çıktı")
            return
        old, new = contents(ours), contents(made)
    # JDK sürümü sıkıştırmayı ve bildirimdeki sürüm satırını değiştirir; sınıflar aynı olmalı.
    manifest = "META-INF/MANIFEST.MF"

    def lines(files: dict[str, bytes]) -> list[bytes]:
        return [line for line in files.pop(manifest).splitlines() if not line.startswith(b"Created-By")]

    assert lines(old) == lines(new), "bildirim farklı"
    odd = sorted(name for name in old.keys() | new.keys() if old.get(name) != new.get(name))
    if odd:
        sys.exit(f"HATA: jar kaynağından farklı: {', '.join(odd)}. agent/derle.sh ile yeniden derleyin")
    print("jar bayt olarak farklı ama sınıfların hepsi aynı")


def served(program: Path, home: Path) -> Path:
    """Servisin veri klasörüne ulaştığı yol."""
    about = home / "service.json"
    process = subprocess.Popen([str(program)], env={**os.environ, "SLICEGAME_HOME": str(home)})
    try:
        end = time.time() + 40
        while not about.is_file():
            assert time.time() < end and process.poll() is None, "servis açılmadı"
            time.sleep(0.1)
    finally:
        process.kill()
        process.wait()
    about.unlink()
    note = home / "slice-yol.txt"
    if not note.is_file():
        return home
    plain = Path(note.read_text(encoding="utf-8"))
    assert str(plain).isascii() and plain.samefile(home), plain
    return plain


def tried(java: Path, home: Path, way: str) -> str:
    folder = home / "servers" / "koy"
    door = folder / "slice-canli"
    with socket.create_server(("127.0.0.1", 0)) as listener:
        listener.settimeout(20)
        door.write_text(f"{listener.getsockname()[1]}\n{SECRET}\n", encoding="utf-8")
        jar = home / "canli" / "slice-live.jar"
        option = {
            "aracısız": [],
            "aracıyla": [f"-javaagent:{jar}={door}"],
        }[way]
        clean = {key: value for key, value in os.environ.items() if key not in ("JAVA_TOOL_OPTIONS", "_JAVA_OPTIONS")}
        process = subprocess.Popen(
            [str(java), *option, "-cp", ".", "Bekle"],
            cwd=folder, env=clean, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
        )
        listener.settimeout(0.5)
        heard = ""
        while not heard:
            try:
                line, _ = listener.accept()
                line.settimeout(5)
                heard = line.makefile().readline().strip()
            except TimeoutError:
                if process.poll() is not None:
                    break
        text = process.communicate(timeout=20)[0].decode("utf-8", "replace").strip()
    if process.returncode == 0 and (heard == SECRET or not option):
        return "tamam"
    first = " / ".join(text.splitlines()[:3])
    state = "Java açıldı ama aracı bağlanmadı" if process.returncode == 0 else f"JAVA AÇILMADI ({process.returncode})"
    return f"{state}: {first}"


def about(java: str) -> str:
    text = (Path(java) / "release").read_text(encoding="utf-8", errors="replace")
    return re.search(r'JAVA_VERSION="([^"]+)"', text)[1]


def installed() -> list[str]:
    found = [(re.fullmatch(r"JAVA_HOME_(\d+)_.*", name, re.I), home) for name, home in os.environ.items()]
    return [home for _, home in sorted((int(name[1]), home) for name, home in found if name)]


def path(program: Path, homes: list[str]) -> None:
    end = ".exe" if WINDOWS else ""
    failed = False
    # Kısa süren tek kaynaklı deneme; sınıf her Java'da çalışsın.
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as work:
        work = Path(work)
        (work / "Bekle.java").write_text(WAIT)
        newest = Path(homes[-1]) / "bin" / f"javac{end}"
        subprocess.run([str(newest), "--release", "8", "-Xlint:-options", "Bekle.java"], cwd=work, check=True)
        for name in NAMES:
            real = work / name / "SliceGame"
            real.mkdir(parents=True)
            home = served(program, real)
            print(f"{name}: {home}")
            (home / "canli").mkdir(exist_ok=True)
            (home / "servers" / "koy").mkdir(parents=True)
            shutil.copy(AGENT / "slice-live.jar", home / "canli")
            shutil.copy(work / "Bekle.class", home / "servers" / "koy")
            for number, java in enumerate(homes):
                # Servisin indirdiği Java da ev klasöründedir. Kopyalamamak için bağ yeter.
                place = home / f"java-{number}"
                if WINDOWS:
                    subprocess.run(["cmd", "/d", "/c", "mklink", "/J", str(place), java], check=True, stdout=subprocess.DEVNULL)
                else:
                    place.symlink_to(java)
                for way in ("aracısız", "aracıyla"):
                    result = tried(place / "bin" / f"java{end}", home, way)
                    failed |= result != "tamam"
                    print(f"{name:6} {about(java):12} {way:9} {result}")
                place.rmdir() if WINDOWS else place.unlink()
            if home != real:
                # Kavşak ve boş klasörü; gösterdiği yere dokunulmaz.
                home.rmdir()
                home.parent.rmdir()
    if failed:
        sys.exit("HATA: yukarıda `tamam` demeyen satırlar var")


if __name__ == "__main__":
    for stream in (sys.stdout, sys.stderr):
        stream.reconfigure(encoding="utf-8", line_buffering=True)
    if sys.argv[1:] == ["kaynak"]:
        source()
    elif sys.argv[1:2] == ["yol"] and sys.argv[2:] and (homes := sys.argv[3:] or installed()):
        path(Path(sys.argv[2]).resolve(), homes)
    else:
        sys.exit(__doc__)
