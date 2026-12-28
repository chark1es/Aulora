"""Compares printed pages of a file before and after an edit. It runs inside the
container `run.sh` starts. `pages.json` says which page each must look like."""

import json
import os
import pathlib
import sys

# `python3 -I` leaves the script's own folder off the path.
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import pdfium as reader  # noqa: E402


def drawn(path):
    data = path.read_bytes()
    count = len(reader.load(data))
    return [reader.rendered(data, page)[0] for page in range(count)]


def check(folder):
    case = json.loads((folder / "pages.json").read_text())
    before, after = drawn(folder / "before.pdf"), drawn(folder / "after.pdf")
    problems = []
    if len(after) != len(case["like"]):
        return [f"{len(before)} pages became {len(after)}, not {len(case['like'])}"]
    for page, like in enumerate(case["like"]):
        if like is not None and after[page] != before[like]:
            problems.append(f"page {page} no longer looks as page {like} did")
    for page in case["changed"]:
        if after[page] == before[page]:
            problems.append(f"page {page} looks as it did")
    return problems


def main(root):
    failed, cases = 0, sorted(pathlib.Path(root).glob("*/pages.json"))
    for path in cases:
        problems = check(path.parent)
        failed += bool(problems)
        print(f"{path.parent.name}: {'; '.join(problems) or 'as it should'}", flush=True)
    print(f"pages: {len(cases)} cases, {failed} failures")
    return 1 if failed or not cases else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1]))
