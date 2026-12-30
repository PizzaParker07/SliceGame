#!/usr/bin/env python3
"""Programımızın macOS'tan istedikleri (`cagrilar.txt`): bağlayıcıya tanım üretir, bitmiş
programı denetler, Mac'te derlenmiş programlardan listeyi yeniler.

  cagrilar.py tanim <sdk klasörü> <mimari>           bağlamak için .tbd dosyaları
  cagrilar.py denetle <SliceGame.app> <mimari>       hata varsa düşer
  cagrilar.py cikar <arm64 .app> <x86_64 .app>       listeyi baştan yazar

Araçlar Rust'ın `llvm-tools` bileşenindendir.
"""

import os
import re
import subprocess
import sys
from collections import defaultdict
from pathlib import Path

LIST = Path(__file__).with_name("cagrilar.txt")
PROGRAMS = ("slicegame", "slice-service")
OLDEST = "12.0"
SYSTEM = "/usr/lib/libSystem.B.dylib"


def tool(name: str, *args: object) -> str:
    # Depo klasöründe sorulur: araçlar `rust-toolchain.toml`daki sürümden gelsin.
    def ask(*command: str) -> str:
        return subprocess.run(command, cwd=LIST.parent, capture_output=True, text=True, check=True).stdout

    host = re.search(r"host: (\S+)", ask("rustc", "-vV"))[1]
    path = f"{ask('rustc', '--print', 'sysroot').strip()}/lib/rustlib/{host}/bin/{name}"
    return ask(path, *(str(Path(arg).resolve()) if isinstance(arg, Path) else str(arg) for arg in args))


def short(library: str) -> str:
    """Araçların ad tablosunda kütüphaneye verdiği kısa ad."""
    return os.path.basename(library).split(".")[0]


def read(arch: str) -> dict[str, tuple[str, str, set[str]]]:
    """Kütüphanenin yeri: (uyumluluk, sürüm, adlar)."""
    found: dict[str, tuple[str, str, set[str]]] = {}
    names: set[str] = set()
    for line in LIST.read_text(encoding="utf-8").splitlines():
        if not line.strip() or line.startswith("#"):
            continue
        words = line.split()
        if line.startswith("/"):
            names = set()
            found[words[0]] = (words[1], words[2], names)
        elif len(words) == 1 or words[1] in (arch, "bağ"):
            names.add(words[0])
    return found


def libraries(program: Path) -> dict[str, tuple[str, str]]:
    text = tool("llvm-objdump", "--macho", "--dylibs-used", program)
    lines = re.findall(r"\t(\S+) \(compatibility version ([\d.]+), current version ([\d.]+)", text)
    return {path: (oldest, now) for path, oldest, now in lines}


def calls(program: Path) -> dict[str, str]:
    """Dışarıdan istenen ad: geldiği kütüphanenin kısa adı; yeri yazmıyorsa boş."""
    found = {}
    for line in tool("llvm-nm", "-m", "-u", program).splitlines():
        name = re.search(r"external (\S+)", line)
        place = re.search(r"\(from ([^)]+)\)", line)
        if name:
            found[name[1]] = place[1].split(".")[0] if place else ""
    return found


def define(sdk: Path, arch: str) -> None:
    for path, (oldest, now, names) in read(arch).items():
        if path == SYSTEM:
            continue  # Zig'inki kullanılır.
        name = short(path)
        framework = "/Frameworks/" in path
        out = sdk / (f"System/Library/Frameworks/{name}.framework/{name}.tbd" if framework else f"usr/lib/{name}.tbd")
        out.parent.mkdir(parents=True, exist_ok=True)
        text = [
            "--- !tapi-tbd",
            "tbd-version: 4",
            f"targets: [ {arch}-macos ]",
            f"install-name: '{path}'",
            f"current-version: {now}",
            f"compatibility-version: {oldest}",
        ]
        if names:
            listed = ", ".join(f"'{one}'" for one in sorted(names))
            text += ["exports:", f"  - targets: [ {arch}-macos ]", f"    symbols: [ {listed} ]"]
        out.write_text("\n".join([*text, "...", ""]))


def check(app: Path, arch: str) -> None:
    known = read(arch)
    places = {name: short(path) for path, (_, _, names) in known.items() for name in names}
    bad = []
    for name in PROGRAMS:
        program = app / "Contents/MacOS" / name
        wanted, used = calls(program), libraries(program)
        head = tool("llvm-objdump", "--macho", "--private-headers", program)
        lost = sorted(one for one, place in wanted.items() if not place)
        new = sorted(f"{one} ({place})" for one, place in wanted.items() if place and one not in places)
        moved = sorted(
            f"{one}: {place}, listede {places[one]}"
            for one, place in wanted.items()
            if place and one in places and places[one] != place
        )
        strange = sorted(set(used) - set(known))
        for title, found in (
            ("yeri belli değil, açılışta aranacak", lost),
            ("listede olmayan çağrı", new),
            ("yeri farklı", moved),
            ("listede olmayan kütüphane", strange),
        ):
            if found:
                bad.append(f"{name}: {title}: {', '.join(found)}")
        kind = {"arm64": "ARM64", "x86_64": "X86_64"}[arch]
        if not re.search(rf"^MH_MAGIC_64\s+{kind}\b", head, re.M):
            bad.append(f"{name}: mimari {arch} değil")
        if "TWOLEVEL" not in head:
            bad.append(f"{name}: çağrıların kütüphanesi yazılı değil (iki düzeyli değil)")
        oldest = re.search(r"minos (\S+)", head)
        if not oldest or oldest[1] != OLDEST:
            bad.append(f"{name}: en eski macOS {oldest and oldest[1]}, {OLDEST} olmalı")
        # Mac'te derlenmiş 0.1.2'deki gibi.
        table = "LC_DYLD_CHAINED_FIXUPS" if arch == "arm64" else "LC_DYLD_INFO_ONLY"
        if table not in head:
            bad.append(f"{name}: adres tablosu {table} değil")
        if "LC_CODE_SIGNATURE" not in head:
            bad.append(f"{name}: imzasız")
        print(f"{name}: {len(wanted)} çağrı, {len(used)} kütüphane")
    # Linux'ta ekran kartı kodları derlenmez; metinleri programın içinde olmalı, Mac'te derlenir.
    if b"#include <metal_stdlib>" not in (app / "Contents/MacOS/slicegame").read_bytes():
        bad.append("slicegame: ekran kartı kodları içinde değil, pencere açılmaz")
    if bad:
        sys.exit("HATA: Mac programı denetimden geçmedi:\n  " + "\n  ".join(bad))
    print("denetim temiz")


def extract(apps: dict[str, Path]) -> None:
    rows: dict[str, dict[str, set[str]]] = defaultdict(lambda: defaultdict(set))
    versions = {path: (oldest, now) for path, (oldest, now, _) in read("arm64").items()}
    for path in versions:
        rows[path]  # Hiç çağrılmayan ama bağlama satırında adı geçenler de kalsın.
    for arch, app in apps.items():
        for name in PROGRAMS:
            program = app / "Contents/MacOS" / name
            used = libraries(program)
            versions.update(used)
            full = {short(path): path for path in used}
            for one, place in calls(program).items():
                rows[full[place]][one].add(arch)
    # Yalnız bağlarken aranan adlar bitmiş programda görünmez; elle eklenmişlerdir, kalırlar.
    place = ""
    for line in LIST.read_text(encoding="utf-8").splitlines():
        if line.startswith("/"):
            place = line.split()[0]
        elif line.endswith(" bağ") and not line.startswith("#"):
            rows[place].setdefault(line.split()[0], {"bağ"})
    comment = [line for line in LIST.read_text(encoding="utf-8").splitlines() if line.startswith("#")]
    out = [*comment, ""]
    for path in sorted(rows, key=lambda path: (path.startswith("/usr"), path)):
        out.append(" ".join((path, *versions[path])))
        for one in sorted(rows[path]):
            only = "" if set(apps) <= rows[path][one] else f" {min(rows[path][one])}"
            out.append(f"  {one}{only}")
    LIST.write_text("\n".join(out) + "\n", encoding="utf-8")


if __name__ == "__main__":
    match sys.argv[1:]:
        case ["tanim", sdk, arch]:
            define(Path(sdk), arch)
        case ["denetle", app, arch]:
            check(Path(app), arch)
        case ["cikar", arm, intel]:
            extract({"arm64": Path(arm), "x86_64": Path(intel)})
        case _:
            sys.exit(__doc__)
