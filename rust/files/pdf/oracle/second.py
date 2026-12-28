"""The second reader: qpdf, which shares no ancestry with PDFium. It must take
the cross-reference as written, and its own account of every object must show
that only the pages were rewritten. `python3 -I second.py CASE`."""

import json
import pathlib
import re
import subprocess
import sys

QPDF = "/opt/qpdf/bin/qpdf"
# What qpdf says when it has had to make something up.
REPAIRS = re.compile(
    "reconstruct|recover|damaged|xref|cross-reference|startxref|expected n n obj", re.I
)


def run(*arguments):
    return subprocess.run(
        [QPDF, *arguments], capture_output=True, text=True, errors="replace", timeout=90
    )


def warnings(path):
    """What `--check` complains of, without the file's name and positions."""
    found = run("--check", "--suppress-recovery", str(path))
    lines = (found.stdout + found.stderr).splitlines()
    said = [l for l in lines if l.startswith(("WARNING", "qpdf:")) or "error" in l.lower()]
    said = [l.replace(str(path), "FILE") for l in said if "succeeded with warnings" not in l]
    footer = ("No syntax or stream encoding errors", "errors that qpdf cannot detect")
    said = [l for l in said if not l.startswith(footer)]
    return found.returncode, sorted({re.sub(r"\d+", "N", l) for l in said})


def objects(path):
    """Every object qpdf reads, and the pages in order."""
    found = run("--json=2", "--json-key=qpdf", "--json-key=pages", str(path))
    if found.returncode not in (0, 3) or not found.stdout.startswith("{"):
        return None
    report = json.loads(found.stdout)
    table = report["qpdf"][1]
    return table, [page["object"] for page in report["pages"]]


def places(path):
    """Where qpdf takes each object from. JSON leaves a stream's data out, so
    only this shows that one was written anew."""
    found = run("--show-xref", str(path))
    lines = (line.split(":", 1) for line in found.stdout.splitlines() if ":" in line)
    return {key: where.strip() for key, where in lines if re.fullmatch(r"\d+/\d+", key)}


def moved(folder, pages, problems):
    """Every object there was stays where it was, but the highlighted pages."""
    was, now = places(folder / "before.pdf"), places(folder / "after.pdf")
    declared = {page.split()[0] + "/" + page.split()[1] for page in pages}
    changed = {key for key, where in was.items() if now.get(key) != where}
    if not was or changed - declared:
        problems.append(f"objects written anew that shouldn't be: {sorted(changed - declared)[:5]}")


def value(table, found):
    """The object a reference names, or the value itself."""
    while isinstance(found, str) and re.fullmatch(r"\d+ \d+ R", found):
        held = table.get("obj:" + found, {})
        found = held.get("value", held.get("stream", {}).get("dict"))
    return found


def inherited(table, page, key):
    seen = 0
    while isinstance(page, dict) and seen < 300:
        if key in page:
            return value(table, page[key])
        page, seen = value(table, page.get("/Parent")), seen + 1
    return None


def ordered(corners):
    a, b, c, d = corners
    return [min(a, c), min(b, d), max(a, c), max(b, d)]


def shown(table, page):
    """The crop box cut to the media box, and the rotation."""
    media = ordered([value(table, v) for v in inherited(table, page, "/MediaBox")])
    crop = inherited(table, page, "/CropBox")
    crop = media if crop is None else ordered([value(table, v) for v in crop])
    box = [max(media[0], crop[0]), max(media[1], crop[1])]
    box += [min(media[2], crop[2]), min(media[3], crop[3])]
    return box, int(inherited(table, page, "/Rotate") or 0) % 360


def stated(table, pages, case, problems):
    if len(pages) != len(case["pages"]):
        problems.append(f"{len(pages)} pages, {len(case['pages'])} stated")
        return
    for index, (reference, said) in enumerate(zip(pages, case["pages"])):
        box, rotate = shown(table, value(table, reference))
        near = all(abs(a - b) < 0.01 for a, b in zip(box, said["crop"]))
        if not near or rotate != said["rotate"]:
            problems.append(f"page {index}: {box} {rotate}, stated otherwise")


def text(found):
    """A string as qpdf writes it to JSON."""
    return found[2:] if isinstance(found, str) and found.startswith("u:") else None


def new_annotation(table, reference, asked, page, problems):
    found = value(table, reference)
    kind = {"ink": "/Ink", "comment": "/Text"}.get(asked.get("kind"), "/Highlight")
    if not isinstance(found, dict) or found.get("/Subtype") != kind:
        problems.append(f"a new annotation isn't {kind}")
        return
    if kind != "/Highlight":
        xs, ys = asked["quads"][0::2], asked["quads"][1::2]
        wanted = [min(xs), min(ys), max(xs), max(ys)]
        if any(abs(a - b) > 0.01 for a, b in zip(found["/Rect"], wanted)):
            problems.append(f"the rectangle reads as {found['/Rect']}")
        if text(found.get("/Contents")) != asked["note"]:
            problems.append(f"the note reads as {found.get('/Contents')}")
    quads = [value(table, v) for v in found.get("/QuadPoints", asked["quads"])]
    if len(quads) != len(asked["quads"]) or any(
        abs(a - b) > 0.01 for a, b in zip(quads, asked["quads"])
    ):
        problems.append(f"quadrilaterals read as {quads}")
    said = [text(found.get(key)) for key in ("/NM", "/T")]
    if said != [asked["name"], asked["author"]] or found.get("/P") != page:
        problems.append(f"name, author or page read as {said}")
    normal = found.get("/AP", {}).get("/N")
    form = table.get("obj:" + str(normal), {}).get("stream", {}).get("dict", {})
    if form.get("/Subtype") != "/Form":
        problems.append("the appearance isn't a form")


def rewritten(before, after, page, highlights, problems):
    """A highlighted page as it was but for `/Annots`."""
    was, now = value(before, page), value(after, page)
    rest = lambda found: {k: v for k, v in found.items() if k != "/Annots"}
    if rest(was) != rest(now):
        problems.append(f"{page}: more than /Annots differs")
    old = value(before, was.get("/Annots")) or []
    new = value(after, now.get("/Annots")) or []
    if new[: len(old)] != old or len(new) != len(old) + len(highlights):
        problems.append(f"{page}: the annotations aren't the old and the new")
        return
    for reference, asked in zip(new[len(old) :], highlights):
        new_annotation(after, reference, asked, page, problems)


def changes(before, after, pages, case, problems):
    """Only the highlighted pages differ; everything new belongs to them."""
    by_page = {}
    for highlight in case["highlights"]:
        by_page.setdefault(pages[highlight["page"]], []).append(highlight)
    declared = {"obj:" + page for page in by_page}
    differing = {k for k in before if k != "trailer" and before[k] != after.get(k)}
    if differing - declared:
        problems.append(f"objects differ that shouldn't: {sorted(differing - declared)[:5]}")
    added = [k for k in after if k not in before and k != "trailer"]
    kinds = [after[k].get("stream", {}).get("dict", {}).get("/Type") for k in added]
    expected = 2 * len(case["highlights"]) + kinds.count("/XRef")
    if len(added) != expected:
        problems.append(f"{len(added)} objects added, not {expected}")
    for page, highlights in by_page.items():
        rewritten(before, after, page, highlights, problems)


def flattened(folder, case, problems):
    """Only the pages drawn on are written anew, each with the annotations that
    are left, and each form that was an appearance is among its resources."""
    (before, pages), (after, after_pages) = (
        objects(folder / "before.pdf"),
        objects(folder / "after.pdf"),
    )
    if pages != after_pages:
        problems.append("the pages are other objects, or in another order")
        return
    moved(folder, {pages[i] for i in case["drawn_on"]}, problems)
    left = [len(value(after, value(after, p).get("/Annots")) or []) for p in pages]
    if sum(left) != case["kept"]:
        problems.append(f"{sum(left)} annotations left, not {case['kept']}")
    for index in case["drawn_on"]:
        was, now = value(before, pages[index]), value(after, pages[index])
        written = ("/Annots", "/Contents", "/Resources")
        rest = lambda found: {k: v for k, v in found.items() if k not in written}
        if rest(was) != rest(now):
            problems.append(f"page {index}: more than was to be differs")


def check(folder):
    case = json.loads((folder / "case.json").read_text())
    problems = []
    (was_code, was), (now_code, now) = (
        warnings(folder / "before.pdf"),
        warnings(folder / "after.pdf"),
    )
    repairs = [l for l in now if REPAIRS.search(l)]
    if repairs and repairs != [l for l in was if REPAIRS.search(l)]:
        problems.append(f"qpdf had to repair the result: {repairs[:3]}")
    fresh = [l for l in now if l not in was]
    if fresh or (now_code != was_code and now_code != 0):
        problems.append(f"new complaints ({was_code} to {now_code}): {fresh[:3]}")
    if case.get("kind") == "flat":
        flattened(folder, case, problems)
        return {"problems": problems}
    old, new = objects(folder / "before.pdf"), objects(folder / "after.pdf")
    if old is None or new is None:
        if old is None and new is None:
            return {"problems": problems, "unjudged": f"qpdf can't describe it: {was[:2]}"}
        return {"problems": problems + ["qpdf describes only one of the two"]}
    (before, pages), (after, after_pages) = old, new
    if pages != after_pages:
        problems.append("the pages are other objects, or in another order")
        return {"problems": problems}
    moved(folder, {pages[h["page"]] for h in case["highlights"]}, problems)
    stated(before, pages, case, problems)
    changes(before, after, pages, case, problems)
    warned = [l for l in was if REPAIRS.search(l)]
    return {"problems": problems, "warned_before": warned}


if __name__ == "__main__":
    print(json.dumps(check(pathlib.Path(sys.argv[1]))))
