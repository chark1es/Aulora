#!/usr/bin/env python3
"""Judges what `run.sh` printed for the cases under a directory, given as the
second argument after the file holding that output."""

import json
import pathlib
import sys


# Of the results compared, the share that may be left out because the programs
# differ there by a documented rule. More would mean the rules excuse too much.
MOST_APART = 0.05


def control(case):
    """Whether the run means nothing unless this case was judged."""
    probed = "stored" in case.get("probe", {})
    return "reported" in case or probed or case["kind"] in ("grammar", "shared", "values")


def once_gone(line):
    """What to say of a case in which LibreOffice went away and then read the
    same file. It passes, but nobody may overlook it: one that comes again in
    another run is no chance. GitHub shows such a line beside the run."""
    if "went_away" not in line:
        return None
    name = line["case"]
    return (
        f"::warning title=LibreOffice went away in {name}::It ended once while it "
        f"read {name}, and a fresh one read the same file. First: {line['went_away']}"
    )


def judge(case, line):
    if "error" in line:
        excused = line.get("before_too") and not control(case)
        return None if excused else line["error"]
    if case["kind"] == "shared":
        if line["wrong_count"]:
            return f"{line['wrong_count']} cells stated wrongly: {line['wrong']}"
        return f"controls not reported: {line['missed']}" if line["missed"] else None
    if case["kind"] == "values":
        if line["wrong_count"]:
            return f"{line['wrong_count']} results differ: {line['wrong']}"
        if not line["compared"]:
            return "nothing was compared"
        apart = sum(case["apart"].values())
        if apart > MOST_APART * line["compared"]:
            return f"{apart} results left out beside {line['compared']} compared"
        return None
    if case["kind"] == "grammar":
        if line["rejected"]:
            return f"accepted formulas LibreOffice can't read: {line['rejected'][:8]}"
        return f"controls read as valid: {line['missed']}" if line["missed"] else None
    if "reported" in case:
        missed = [c for c in case["reported"] if c not in line.get("stale", [])]
        return f"a stale result went unreported: {missed}" if missed else None
    if line.get("stale"):
        return f"{line['stale_count']} stale results, such as {line['stale']}"
    asked = case.get("expect", {})
    if asked.get("looks") and "looks" not in line:
        return "how it looks wasn't checked"
    if asked.get("text") and "missing" not in line:
        return "its text wasn't checked"
    if line.get("looks"):
        return f"it doesn't look as asked: {line['looks'][:4]}"
    if line.get("missing"):
        return f"its text wasn't found: {line['missing']}"
    probe = case.get("probe")
    if probe and line.get("recalculated") != probe["value"]:
        return f"read {line.get('recalculated')}, not {probe['value']}"
    if probe and "stored" in probe and line.get("as_stored") != probe["stored"]:
        return f"stored {line.get('as_stored')}, not {probe['stored']}"
    return None


def main(output, root):
    lines = [json.loads(l) for l in open(output) if l.startswith("{")]
    cases = [*pathlib.Path(root).glob("*/case.json")]
    cases += pathlib.Path(root).glob("*/parse.json")
    cases.sort()
    seen = {line["case"]: line for line in lines}
    failures, skipped = [], 0
    for path in cases:
        line = seen.get(path.parent.name)
        if line is None:
            failures.append(f"{path.parent.name}: not read")
            continue
        case = json.loads(path.read_text())
        if line.get("before_too") and not control(case):
            skipped += 1
            print(f"{path.parent.name}: not judged: {line['error'][:90]}")
        if problem := judge(case, line):
            failures.append(f"{path.parent.name}: {problem}")
        elif "probe" in case:
            kept = line["as_stored"]
            kept = "nothing" if kept is None else f"{kept:g}"
            print(
                f"{path.parent.name}: stored {kept}, "
                f"recalculated {line['recalculated']:g}"
            )
        elif case["kind"] == "shared":
            print(
                f"{path.parent.name}: {line['compared']} shared cells stated as "
                f"LibreOffice reads them, {case['unread']} left unread"
            )
        elif case["kind"] == "values":
            print(
                f"{path.parent.name}: {line['compared']} results as LibreOffice "
                f"works them out, {case['untold']} not told"
            )
            for rule, count in case["apart"].items():
                print(f"  {count} left out, since in Excel {rule}")
        elif case["kind"] == "grammar":
            print(f"{path.parent.name}: {case['accepted']} accepted formulas read")
    totals = {k: sum(l.get(k, 0) for l in lines) for k in ("kept", "unjudged")}
    gone = [said for said in map(once_gone, lines) if said]
    for said in gone:
        print(said)
    print(f"stored results kept {totals['kept']}, not judged {totals['unjudged']}")
    print(
        f"oracle: {len(cases)} cases, {len(failures)} failures, "
        f"{skipped} that LibreOffice failed on before the edit too, "
        f"{len(gone)} in which it went away once"
    )
    for failure in failures:
        print("  " + failure)
    return 1 if failures or not cases else 0


if __name__ == "__main__":
    sys.exit(main(*sys.argv[1:]))
