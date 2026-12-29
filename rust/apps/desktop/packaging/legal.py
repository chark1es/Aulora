#!/usr/bin/env python3
"""Writes the legal files that stand beside the app in every package.

Usage: legal.py linux|macos|windows <folder>
       legal.py runtime <folder> <the runtime of the AppImage>

The second is about the program in front of an AppImage, which isn't ours and has others in it.
runtime/runtime.json lists them. It is refused if it is another one than the list is about.

The app shows the same texts itself. Here they are for people who look into the package.
licenses/notices.py keeps the data current, and CI checks that.
"""

import hashlib
import json
import shutil
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[3]
DATA = ROOT / "rust/licenses/notices/data"
LINE = "=" * 78


def notices(data):
    """Every part with its licence, and then each text once."""
    lines = ["What is in Aulora beside its own code, and under which licence.", ""]
    for part in data["parts"]:
        texts = ", ".join(f"{name} ({place + 1})" for name, place in part["texts"])
        lines.append(f"{part['name']} {part['version']}".strip() + f": {part['license']}. {texts}")
        if "note" in part:
            lines.append(f"    {part['note']}")
    lines += ["", "The numbers in brackets are those of the texts below."]
    for place, text in enumerate(data["texts"]):
        lines += ["", LINE, f"({place + 1})", LINE, "", text.rstrip()]
    return "\n".join(lines) + "\n"


def runtime(folder, program):
    listed = json.loads((HERE / "runtime/runtime.json").read_text(encoding="utf-8"))
    data = Path(program).read_bytes()
    if hashlib.sha256(data).hexdigest() != listed["runtime_sha256"]:
        sys.exit("legal.py: runtime/runtime.json is about another runtime. Look what is in this one")
    parts, texts = [], []
    for one in listed["parts"]:
        # Most of them say in the program which version they are.
        if "mark" in one and one["mark"].encode() not in data:
            sys.exit(f"legal.py: the runtime doesn't contain {one['name']} {one['version']}")
        note = f"{one.get('note', '')} Source: {one['source']}".strip()
        parts.append({"name": one["name"], "version": one["version"], "license": one["licence"],
                      "texts": [[Path(one["text"]).name, len(texts)]], "note": note})
        texts.append((ROOT / "rust" / one["text"]).read_text(encoding="utf-8"))
    said = notices({"parts": parts, "texts": texts}).replace(
        "What is in Aulora beside its own code", "What is in the program that starts this AppImage", 1)
    folder = Path(folder)
    (folder / "APPIMAGE_RUNTIME_NOTICES.txt").write_text(said, encoding="utf-8", newline="\n")
    shutil.copyfile(ROOT / "rust/deploy/licenses/source-offer.txt", folder / "SOURCE_OFFER.txt")


def main(system, folder):
    folder = Path(folder)
    folder.mkdir(parents=True, exist_ok=True)
    for name in ("LICENSE", "NOTICE", "COMMERCIAL.md"):
        shutil.copyfile(ROOT / name, folder / name)
    data = json.loads((DATA / f"{system}.json").read_text(encoding="utf-8"))
    (folder / "THIRD_PARTY_NOTICES.txt").write_text(notices(data), encoding="utf-8", newline="\n")


if __name__ == "__main__":
    if len(sys.argv) == 4 and sys.argv[1] == "runtime":
        runtime(*sys.argv[2:])
        sys.exit()
    if len(sys.argv) != 3 or sys.argv[1] not in ("linux", "macos", "windows"):
        sys.exit(__doc__)
    main(*sys.argv[1:])
