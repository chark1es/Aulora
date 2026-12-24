#!/usr/bin/env python3
"""Judges what `run.sh` printed for the cases under a directory, given as the
second argument after the file holding that output."""

import json
import pathlib
import sys

READERS = ("pdfium", "qpdf")


def judge(line):
    """The problems of one case, and the readers that couldn't judge it."""
    if line is None:
        return ["not read"], []
    problems, unjudged = [], []
    for reader in READERS:
        found = line.get(reader)
        if found is None:
            problems.append(f"{reader}: no verdict")
            continue
        problems += [f"{reader}: {p}" for p in found["problems"]]
        if "unjudged" in found:
            unjudged.append(f"{reader}: {found['unjudged']}")
    if len(unjudged) == len(READERS):
        problems.append("neither reader could judge it")
    return problems, unjudged


def source(folder):
    named = folder / "source"
    return f" ({named.read_text()})" if named.exists() else ""


def main(output, root):
    lines = [json.loads(l) for l in open(output) if l.startswith("{")]
    seen = {line["case"]: line for line in lines}
    folders = sorted(p.parent for p in pathlib.Path(root).glob("*/case.json"))
    failed, partly = [], 0
    for folder in folders:
        line = seen.get(folder.name)
        problems, unjudged = judge(line)
        partly += bool(unjudged)
        for said in unjudged:
            print(f"{folder.name}: not judged by {said[:150]}{source(folder)}")
        for said in (line or {}).get("pdfium", {}).get("notes", []):
            print(f"{folder.name}: {said}{source(folder)}")
        for said in (line or {}).get("qpdf", {}).get("warned_before", []):
            print(f"{folder.name}: qpdf, unedited too: {said[:120]}{source(folder)}")
        if problems:
            failed.append(f"{folder.name}{source(folder)}: {'; '.join(problems)[:600]}")
    print(f"oracle: {len(folders)} cases, {len(failed)} failures, {partly} judged by one reader")
    for failure in failed:
        print("  " + failure)
    return 1 if failed or not folders else 0


if __name__ == "__main__":
    sys.exit(main(*sys.argv[1:]))
