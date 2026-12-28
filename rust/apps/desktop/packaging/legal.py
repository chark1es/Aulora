#!/usr/bin/env python3
"""Writes the legal files that stand beside the app in every package.

Usage: legal.py linux|macos|windows <folder>

The app shows the same texts itself. Here they are for people who look into the package.
licenses/notices.py keeps the data current, and CI checks that.
"""

import json
import shutil
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[4]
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


def main(system, folder):
    folder = Path(folder)
    folder.mkdir(parents=True, exist_ok=True)
    for name in ("LICENSE", "NOTICE", "COMMERCIAL.md"):
        shutil.copyfile(ROOT / name, folder / name)
    data = json.loads((DATA / f"{system}.json").read_text(encoding="utf-8"))
    (folder / "THIRD_PARTY_NOTICES.txt").write_text(notices(data), encoding="utf-8", newline="\n")


if __name__ == "__main__":
    if len(sys.argv) != 3 or sys.argv[1] not in ("linux", "macos", "windows"):
        sys.exit(__doc__)
    main(*sys.argv[1:])
