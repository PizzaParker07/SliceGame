#!/usr/bin/env python3
"""Pakete derlenen her şeyin lisans metinlerini tek dosyada toplar (LISANSLAR.txt).

Listeyi `cargo tree` verir: yalnız bu hedefte iki programa derlenen crate'ler. İzin verilen
lisanslardan biriyle kullanılamayan (GPL, AGPL, bilinmeyen) crate varsa hata verir.

Kullanım: python3 lisanslar.py <hedef, ör. aarch64-apple-darwin> <çıktı.txt> [<başlık>=<lisans dosyası>...]
Sondakiler, derleyicinin programa giren kitaplıkları içindir.
"""

import json
import re
import subprocess
import sys
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ALLOWED = {
    "MIT", "MIT-0", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause", "0BSD", "ISC", "Zlib",
    "BSL-1.0", "Unicode-3.0", "CC0-1.0", "Unlicense", "Apache-2.0 WITH LLVM-exception",
    # Yalnız kendi dosyalarını bağlar; kaynağının yeri yazılınca program içinde dağıtılabilir.
    "MPL-2.0",
}
# Depodaki, crate olmayan parçalar.
OURS = [
    ("cubiomes (tohum haritası, slice-seed)", "crates/slice-seed/LICENSE-cubiomes"),
    ("Phosphor simgeleri", "crates/slice-app/assets/icons/LICENSE"),
    ("Geist ve Geist Mono yazı tipleri", "crates/slice-app/assets/fonts/Geist-OFL.txt"),
]
NAMES = re.compile(r"^(licen[sc]e|copying|copyright|notice|unlicense)", re.I)
MIT = """MIT License

{who}

Permission is hereby granted, free of charge, to any person obtaining a copy of this software and
associated documentation files (the "Software"), to deal in the Software without restriction,
including without limitation the rights to use, copy, modify, merge, publish, distribute,
sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or
substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT
NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND
NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM,
DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT
OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
"""


def usable(expression: str) -> bool:
    """SPDX ifadesi izin verilenlerle karşılanıyor mu? `OR` seçim, `AND` hepsi demektir."""
    words = re.findall(r"\(|\)|[^\s()]+", expression.replace("/", " OR "))
    at = 0

    def either() -> bool:
        nonlocal at
        good = both()
        while at < len(words) and words[at] == "OR":
            at += 1
            good |= both()
        return good

    def both() -> bool:
        nonlocal at
        good = one()
        while at < len(words) and words[at] == "AND":
            at += 1
            good &= one()
        return good

    def one() -> bool:
        nonlocal at
        word = words[at]
        at += 1
        if word == "(":
            good = either()
            at += 1
            return good
        if at < len(words) and words[at] == "WITH":
            word = f"{word} WITH {words[at + 1]}"
            at += 2
        return word in ALLOWED

    return either() and at == len(words)


def cargo(*args: str) -> str:
    done = subprocess.run(["cargo", *args], cwd=ROOT, stdout=subprocess.PIPE, encoding="utf-8")
    if done.returncode:
        sys.exit(f"HATA: cargo {args[0]} çalışmadı")
    return done.stdout


def texts(folder: Path, license_file: str | None) -> list[str]:
    files = {path for path in folder.iterdir() if path.is_file() and NAMES.match(path.name)}
    for name in ("LICENSES", "licenses", "LICENSE"):
        if (folder / name).is_dir():
            files |= {path for path in (folder / name).iterdir() if path.is_file()}
    if license_file and (folder / license_file).is_file():
        files.add(folder / license_file)
    read = (path.read_text(encoding="utf-8", errors="replace") for path in sorted(files))
    return [text.replace("\r\n", "\n").strip("\n") for text in read if len(text.strip()) > 40]


def main() -> None:
    target, out = sys.argv[1], Path(sys.argv[2])
    tree = cargo(
        "tree", "--locked", "--target", target, "-e", "normal", "--prefix", "none",
        "-p", "slice-app", "-p", "slice-service", "-f", "{p}",
    )
    wanted = {tuple(line.split()[:2]) for line in tree.splitlines() if line.strip()}
    about = json.loads(cargo("metadata", "--locked", "--format-version", "1"))
    packages = [
        package
        for package in about["packages"]
        if package["source"] and (package["name"], "v" + package["version"]) in wanted
    ]
    assert len(packages) > 100, f"liste eksik: {len(packages)}"

    bad, groups, missing = [], defaultdict(list), []
    for package in packages:
        name = f"{package['name']} {package['version']}"
        expression = package["license"] or ""
        if not expression or not usable(expression):
            bad.append(f"{name}: {expression or 'lisansı yazmıyor'}")
        found = texts(Path(package["manifest_path"]).parent, package["license_file"])
        for text in found:
            groups[text].append(name)
        if not found:
            missing.append(package)
    # En yaygın Apache metni, içinde bir projenin adı geçmeyendir.
    common = [text for text in groups if "Apache License" in text[:200] and len(text) > 9000]
    apache = max(common, key=lambda text: len(groups[text]), default=None)
    # Metni paketine koymamış olanlar: seçtiğimiz lisansın bilinen metni.
    for package in missing:
        name = f"{package['name']} {package['version']}"
        who = "Copyright (c) " + (", ".join(package["authors"]) or f"{package['name']} yazarları")
        expression = package["license"] or ""
        if re.search(r"\bMIT\b", expression):
            groups[MIT.format(who=who).strip("\n")].append(name)
        elif "Apache-2.0" in expression and apache:
            groups[apache].append(name)
        else:
            bad.append(f"{name}: lisans metni yok ({expression})")
    if bad:
        sys.exit("HATA: pakete giremeyecek lisanslar:\n  " + "\n  ".join(bad))

    line = "=" * 80
    parts = [
        "SliceGame'in içindeki açık kaynak parçalar ve lisansları.",
        "Minecraft'ın hiçbir dosyası bu pakette yoktur.",
        "Rust standart kitaplığı MIT ya da Apache-2.0 ile, SQLite kamu malı olarak dağıtılır.",
    ]
    sources = [
        f"{p['name']} {p['version']}: https://crates.io/crates/{p['name']}/{p['version']}"
        for p in packages
        if "MPL" in (p["license"] or "")
    ]
    if sources:
        parts.append("MPL-2.0 ile lisanslı, değiştirilmeden kullanılan parçaların kaynağı:\n" + "\n".join(sources))
    extra = [tuple(one.split("=", 1)) for one in sys.argv[3:]]
    # Crate'in kendisi MIT'tir; içindeki yükleyici Microsoft'undur, metni programla gitmelidir.
    if "windows" in target and any(p["name"] == "webview2-com-sys" for p in packages):
        extra.append(("Microsoft WebView2 yükleyicisi", "tools/paket/WEBVIEW2-LISANS.txt"))
    for title, path in [*OURS, *extra]:
        text = (ROOT / path).read_text(encoding="utf-8").replace("\r\n", "\n").strip("\n")
        parts.append(f"{line}\n{title}\n{line}\n\n{text}")
    for text, names in sorted(groups.items(), key=lambda item: (-len(item[1]), item[1])):
        parts.append(f"{line}\n{', '.join(sorted(names))}\n{line}\n\n{text}")
    # Windows'ta Not Defteri de düzgün açsın.
    out.parent.mkdir(parents=True, exist_ok=True)
    with out.open("w", encoding="utf-8", newline="\r\n" if "windows" in target else "\n") as file:
        file.write("\n\n".join(parts) + "\n")
    used = sorted({package["license"] for package in packages})
    print(f"{len(packages)} crate, {len(groups)} ayrı metin, {out.stat().st_size // 1024} KB")
    print("metni paketinde olmayan:", ", ".join(p["name"] for p in missing) or "yok")
    print("lisanslar:", "; ".join(used))


if __name__ == "__main__":
    for stream in (sys.stdout, sys.stderr):
        stream.reconfigure(encoding="utf-8")
    main()
