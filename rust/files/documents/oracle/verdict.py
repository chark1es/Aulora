#!/usr/bin/env python3
"""Judges what `run.sh` printed for the cases under a directory, given as the
second argument after the file holding that output."""

import json
import pathlib
import sys


def judge(case, line):
    if "error" in line:
        return None if line.get("before_too") else line["error"]
    if line.get("stale"):
        return f"stale results at {line['stale']}"
    if line.get("found") is False:
        return "the new text wasn't found"
    probe = case.get("probe")
    if probe and line.get("recalculated") != probe["value"]:
        return f"read {line.get('recalculated')}, not {probe['value']}"
    if probe and "stored" in probe and line.get("as_stored") != probe["stored"]:
        return f"stored {line.get('as_stored')}, not {probe['stored']}"
    return None


def main(output, root):
    lines = [json.loads(l) for l in open(output) if l.startswith("{")]
    cases = sorted(pathlib.Path(root).glob("*/case.json"))
    seen = {line["case"]: line for line in lines}
    failures, skipped = [], 0
    for path in cases:
        line = seen.get(path.parent.name)
        if line is None:
            failures.append(f"{path.parent.name}: not read")
            continue
        skipped += bool(line.get("before_too"))
        case = json.loads(path.read_text())
        if problem := judge(case, line):
            failures.append(f"{path.parent.name}: {problem}")
        elif "probe" in case:
            print(
                f"{path.parent.name}: stored {line['as_stored']:g}, "
                f"recalculated {line['recalculated']:g}"
            )
    print(
        f"oracle: {len(cases)} cases, {len(failures)} failures, "
        f"{skipped} that LibreOffice couldn't open before the edit either"
    )
    for failure in failures:
        print("  " + failure)
    return 1 if failures or not cases else 0


if __name__ == "__main__":
    sys.exit(main(*sys.argv[1:]))
