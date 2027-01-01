#!/usr/bin/env python3
"""Writes THIRD-PARTY.md and desktop/THIRD-PARTY.md: what each program is built from, and the licence texts that come with it.

Run it after a change of Cargo.lock or of web/package-lock.json (CI compares): scripts/licences.py
It needs web/node_modules (`npm ci`)."""
import json
import re
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
NAMES = re.compile(r"^(un)?licen[cs]e|^copying|^notice|^copyright", re.I)
HEAD = """# Third-party code

The page contains Preact, and a map of the world made from world-atlas, whose data is from Natural Earth and in the public
domain. The program is built from the crates below (some are for the tests or for other systems
only), under the terms named here; then come the licence texts and notices of their sources, equal ones once. Written
by `scripts/licences.py`.

Where a choice of licences includes Apache-2.0, its text is the file LICENSE.

"""


def plain(text):
    return re.sub(r"\W+", " ", text).strip().lower()


def crates_of(meta, program):
    """The packages a program is built from, for all systems."""
    names = {p["id"]: p for p in meta["packages"]}
    needs = {n["id"]: n["dependencies"] for n in meta["resolve"]["nodes"]}
    found, todo = set(), [i for i, p in names.items() if p["name"] == program and not p["source"]]
    while todo:
        i = todo.pop()
        if i not in found:
            found.add(i)
            todo += needs[i]
    return [names[i] for i in found]


def main():
    out = subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--locked"], cwd=ROOT, capture_output=True, check=True
    ).stdout
    meta = json.loads(out)
    every = {f"{p['name']} {p['version']}" for p in meta["packages"]}
    write(crates_of(meta, "ryvista"), every, ROOT / "THIRD-PARTY.md")
    write(crates_of(meta, "ryvista-desktop"), every, ROOT / "desktop/THIRD-PARTY.md")


def write(packages, every, path):
    crates, texts = [], {}
    for p in sorted(packages, key=lambda p: (p["name"], p["version"])):
        folder = Path(p["manifest_path"]).parent
        if not p["source"]:
            continue
        name = f"{p['name']} {p['version']}"
        crates.append((name, p["license"] or "see the text below", p["repository"] or ""))
        for f in sorted(folder.rglob("*")):
            if not NAMES.match(f.name) or not f.is_file() or f.suffix in (".rs", ".html", ".py"):
                continue
            text = f.read_text(errors="replace").strip()
            apache = "apache license version 2 0 january 2004" in plain(text)[:200] and "llvm" not in text.lower()
            if text and not apache:
                texts.setdefault(plain(text), (text, []))[1].append(name)
    for package, terms, source in (("preact", "MIT", "https://github.com/preactjs/preact"), ("world-atlas", "ISC", "https://github.com/topojson/world-atlas")):
        page = ROOT / "web/node_modules" / package
        name = f"{package} {json.loads((page / 'package.json').read_text())['version']}"
        crates.append((name, terms, source))
        text = next(f for f in page.iterdir() if NAMES.match(f.name)).read_text().strip()
        texts.setdefault(plain(text), (text, []))[1].append(name)
    lines = [HEAD, "| Name | Terms | Source |\n|---|---|---|\n"]
    lines += [f"| {n} | {t} | {r} |\n" for n, t, r in sorted(set(crates))]
    # (features nobody turns on have their crates in Cargo.lock too, and nowhere else)
    lock = re.findall(r'name = "(.*)"\nversion = "(.*)"\nsource', (ROOT / "Cargo.lock").read_text())
    unused = sorted({f"{n} {v}" for n, v in lock} - every)
    if unused:
        lines.append(f"\nIn `Cargo.lock` only, part of no program: {', '.join(f'`{n}`' for n in unused)}.\n")
    for text, names in sorted(texts.values(), key=lambda t: t[1][0]):
        lines.append(f"\n## {', '.join(sorted(set(names)))}\n\n```\n{text.replace('```', chr(39) * 3)}\n```\n")
    path.write_text("".join(line.replace("\r", "").replace("\f", "") for line in lines))


main()
