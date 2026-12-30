#!/usr/bin/env python3
"""Linux'ta yapılan Windows programlarını, gerçek Windows'ta çalıştığı görülen 0.1.2 ile
karşılaştırır (`cagrilar.txt`, `cizim-kodlari.txt`).

  denetle.py kodlar                      hazır çizim kodları 0.1.2'dekiler mi, GPUI aynı mı
  denetle.py programlar <klasör> <sürüm> çağrılar, DLL'ler, simge, manifest, çizim kodları
  denetle.py cikar <0.1.2 klasörü>       çağrı listesini baştan yazar

Araçlar Rust'ın `llvm-tools` bileşenindendir.
"""

import hashlib
import re
import subprocess
import sys
from collections import defaultdict
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
LIST, CODES = HERE / "cagrilar.txt", HERE / "cizim-kodlari.txt"
SHADERS = ROOT / "tools/windows/shaders"
PROGRAMS = ("slicegame.exe", "slice-service.exe")
# C kitaplığının Windows 10'la gelen parçaları; MSVC onu programın içine koyuyordu.
RUNTIME = "api-ms-win-crt-"


def ask(*command: str) -> str:
    return subprocess.run(command, cwd=ROOT, capture_output=True, text=True, check=True, errors="replace").stdout


def readobj(*args: str) -> str:
    host = re.search(r"host: (\S+)", ask("rustc", "-vV"))[1]
    return ask(f"{ask('rustc', '--print', 'sysroot').strip()}/lib/rustlib/{host}/bin/llvm-readobj", *args)


def imports(program: Path) -> dict[str, set[str]]:
    found: dict[str, set[str]] = defaultdict(set)
    library = ""
    for line in readobj("--coff-imports", str(program.resolve())).splitlines():
        if name := re.match(r"\s+Name: (\S+)", line):
            library = name[1].lower()
            found[library]
        elif symbol := re.match(r"\s+Symbol: (\S*) \((\d+)\)", line):
            found[library].add(symbol[1] or f"#{symbol[2]}")
    return found


def known() -> dict[str, set[str]]:
    found: dict[str, set[str]] = {}
    names: set[str] = set()
    for line in LIST.read_text(encoding="utf-8").splitlines():
        if not line.strip() or line.startswith("#"):
            continue
        if line.startswith(" "):
            names.add(line.split()[0])
        else:
            names = found.setdefault(line.strip(), set())
    return found


def codes() -> dict[str, str]:
    lines = [line.split() for line in CODES.read_text(encoding="utf-8").splitlines() if line and line[0] != "#"]
    return {name: digest for digest, name in lines}


def check_codes() -> None:
    wanted = codes()
    source = wanted.pop("shaders.hlsl")
    bad = []
    for name, digest in wanted.items():
        if hashlib.sha256((SHADERS / name).read_bytes()).hexdigest() != digest:
            bad.append(f"{name} 0.1.2'dekiyle aynı değil")
    if len(wanted) != 16 or {path.name for path in SHADERS.glob("*.cso")} != set(wanted):
        bad.append("16 çizim kodu yok ya da fazlası var")
    # Kaynağı değişen GPUI'ye eski kod gömülürse derleme değil, açılış düşer.
    import json

    about = json.loads(ask("cargo", "metadata", "--locked", "--format-version", "1"))
    renderer = next(p for p in about["packages"] if p["name"] == "gpui_renderer_d3d11")
    found = hashlib.sha256((Path(renderer["manifest_path"]).parent / "src/shaders.hlsl").read_bytes()).hexdigest()
    if found != source:
        bad.append(f"GPUI'nin çizim kaynağı değişmiş ({renderer['version']}); kodlar yeniden derlenmeli")
    if bad:
        sys.exit("HATA: çizim kodları:\n  " + "\n  ".join(bad))
    print("çizim kodları: 16'sı da 0.1.2'dekiyle bayt bayt aynı, kaynakları değişmemiş")


def check(folder: Path, version: str) -> None:
    before = known()
    bad = []
    for name in PROGRAMS:
        program = folder / name
        data, used = program.read_bytes(), imports(program)
        for library, names in sorted(used.items()):
            if library.startswith(RUNTIME):
                continue
            if library not in before:
                bad.append(f"{name}: 0.1.2'nin istemediği DLL: {library}")
            elif new := names - before[library]:
                bad.append(f"{name}: listede olmayan çağrı: {library}: {', '.join(sorted(new))}")
        print(f"{name}: {sum(map(len, used.values()))} çağrı, {len(used)} DLL")
        head = readobj("--file-headers", str(program.resolve()))
        for flag in ("IMAGE_FILE_MACHINE_AMD64", "DYNAMIC_BASE", "NX_COMPAT", "HIGH_ENTROPY_VA"):
            if flag not in head:
                bad.append(f"{name}: {flag} yok")
        window = "IMAGE_SUBSYSTEM_WINDOWS_GUI" if name == "slicegame.exe" else "IMAGE_SUBSYSTEM_WINDOWS_CUI"
        if window not in head:
            bad.append(f"{name}: {window} değil")

    program = folder / "slicegame.exe"
    data = program.read_bytes()
    for name in (one for one in codes() if one.endswith(".cso")):
        if (SHADERS / name).read_bytes() not in data:
            bad.append(f"slicegame.exe: çizim kodu içinde değil: {name}")
    resources = readobj("--coff-resources", str(program.resolve()))
    kinds = {kind: len(re.findall(r"Name: \(ID", part)) for kind, part in re.findall(
        r"Type: (\w+) \(ID \d+\) \[(.*?)\n  \]", resources, re.S)}
    icon = (ROOT / "tools/paket/simge/slicegame.ico").read_bytes()
    if kinds.get("GROUP_ICON") != 1 or kinds.get("ICON") != int.from_bytes(icon[4:6], "little"):
        bad.append(f"slicegame.exe: simge eksik: {kinds}")
    # `TaskDialogIndirect` ancak bu manifestle bulunur; olmazsa program Windows'ta hiç açılmaz.
    if kinds.get("MANIFEST") != 1 or b"Microsoft.Windows.Common-Controls" not in data or b"PerMonitorV2" not in data:
        bad.append(f"slicegame.exe: manifest yok ya da eksik: {kinds}")
    if "FileVersion".encode("utf-16-le") + bytes(4) not in data or version.encode("utf-16-le") not in data:
        bad.append(f"slicegame.exe: sürüm bilgisi {version} yok")
    if bad:
        sys.exit("HATA: Windows programı denetimden geçmedi:\n  " + "\n  ".join(bad))
    print("kaynaklar:", kinds)
    print("denetim temiz")


def extract(folder: Path) -> None:
    rows: dict[str, set[str]] = defaultdict(set)
    for name in PROGRAMS:
        for library, names in imports(folder / name).items():
            rows[library] |= names
    # Elle eklenenler yanlarındaki nedenle kalır.
    kept: dict[str, list[str]] = defaultdict(list)
    comment, library = [], ""
    for line in LIST.read_text(encoding="utf-8").splitlines() if LIST.is_file() else []:
        if line.startswith("#"):
            comment.append(line)
        elif line and not line.startswith(" "):
            library = line
        elif len(line.split()) > 1:
            kept[library].append(line)
    out = [*comment, ""]
    for library in sorted(set(rows) | set(kept)):
        out.append(library)
        out += sorted([f"  {name}" for name in rows.get(library, ())] + kept[library])
    LIST.write_text("\n".join(out) + "\n", encoding="utf-8")


if __name__ == "__main__":
    match sys.argv[1:]:
        case ["kodlar"]:
            check_codes()
        case ["programlar", folder, version]:
            check(Path(folder), version)
        case ["cikar", folder]:
            extract(Path(folder))
        case _:
            sys.exit(__doc__)
