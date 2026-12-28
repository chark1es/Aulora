"""Whether a flattened copy looks as the annotated file did. `python3 -I flat.py
CASE` prints one JSON object."""

import json
import os
import pathlib
import sys

# `python3 -I` leaves the script's own folder off the path.
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import pdfium as reader  # noqa: E402


def differs(was, now, channels):
    """How many pixels are clearly another colour. The two ways of drawing round
    a corner's position apart, so an edge may be a shade lighter or darker."""
    count = 0
    for a, b in zip(was, now):
        if a == b:
            continue
        for x in range(0, len(a), channels):
            count += any(abs(p - q) > 48 for p, q in zip(a[x : x + 3], b[x : x + 3]))
    return count


def check(folder):
    case = json.loads((folder / "case.json").read_text())
    before, after = (folder / n for n in ("before.pdf", "after.pdf"))
    before, after = before.read_bytes(), after.read_bytes()
    problems = []
    if not after.startswith(before):
        problems.append("the file as it was isn't the start of the result")
    was, now = (reader.described(reader.load(data)) for data in (before, after))
    if len(was) != len(now):
        return {"problems": problems + [f"{len(was)} pages became {len(now)}"]}
    left = 0
    for index, (a, b) in enumerate(zip(was, now)):
        left += b["annotations"]
        for key in ("box", "rotate", "text"):
            if a[key] != b[key]:
                problems.append(f"page {index}: {key} differs")
        old, size, _ = reader.rendered(before, index)
        new, _, _ = reader.rendered(after, index)
        count, total = differs(old, new, size[2]), size[0] * size[1]
        if count > total / 5000:
            problems.append(f"page {index}: {count} of {total} pixels differ")
    if left != case["kept"]:
        problems.append(f"{left} annotations left, not {case['kept']}")
    return {"problems": problems}


if __name__ == "__main__":
    print(json.dumps(check(pathlib.Path(sys.argv[1]))))
