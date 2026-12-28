"""What PDFium makes of a file before and after an edit, sharing no code with
the editor. `python3 -I pdfium.py CASE` prints one JSON object."""

import ctypes
import json
import os
import pathlib
import pickle
import sys

import pypdfium2 as pdfium
import pypdfium2.raw as raw

# Pixels of the longer side a page is rendered at.
SIDE = 900


class Unreadable(Exception):
    """PDFium's own failure on a file, as opposed to a fault of this script."""


def load(data):
    try:
        return pdfium.PdfDocument(data)
    except pdfium.PdfiumError as error:
        raise Unreadable(str(error)) from error


def open_page(document, index):
    try:
        return document[index]
    except pdfium.PdfiumError as error:
        raise Unreadable(f"page {index}: {error}") from error


def described(document):
    """Each page's box, rotation, text and number of annotations."""
    pages = []
    for index in range(len(document)):
        page = open_page(document, index)
        text = page.get_textpage()
        pages.append(
            {
                "box": [round(v, 3) for v in page.get_bbox()],
                "rotate": page.get_rotation(),
                "text": text.get_text_bounded(),
                "annotations": raw.FPDFPage_GetAnnotCount(page),
            }
        )
        text.close()
        page.close()
    return pages


def string(annotation, key):
    length = raw.FPDFAnnot_GetStringValue(annotation, key, None, 0)
    buffer = ctypes.create_string_buffer(length)
    wide = ctypes.cast(buffer, ctypes.POINTER(raw.FPDF_WCHAR))
    raw.FPDFAnnot_GetStringValue(annotation, key, wide, length)
    return buffer.raw[: max(length - 2, 0)].decode("utf-16-le")


def annotation(page, index):
    found = raw.FPDFPage_GetAnnot(page, index)
    rect = raw.FS_RECTF()
    raw.FPDFAnnot_GetRect(found, rect)
    quads = []
    for i in range(raw.FPDFAnnot_CountAttachmentPoints(found)):
        points = raw.FS_QUADPOINTSF()
        raw.FPDFAnnot_GetAttachmentPoints(found, i, points)
        quads += [getattr(points, f"{a}{n}") for n in range(1, 5) for a in "xy"]
    made = {
        "subtype": raw.FPDFAnnot_GetSubtype(found),
        "rect": [rect.left, rect.bottom, rect.right, rect.top],
        "quads": quads,
        "NM": string(found, b"NM"),
        "T": string(found, b"T"),
        "Contents": string(found, b"Contents"),
    }
    raw.FPDFPage_CloseAnnot(found)
    return made


SUBTYPES = {
    "highlight": raw.FPDF_ANNOT_HIGHLIGHT,
    "ink": raw.FPDF_ANNOT_INK,
    "comment": raw.FPDF_ANNOT_TEXT,
}


def kind_of(asked):
    """Cases of highlights alone don't say so."""
    return asked.get("kind", "highlight")


def around(asked):
    xs, ys = asked["quads"][0::2], asked["quads"][1::2]
    return [min(xs), min(ys), max(xs), max(ys)]


def close(a, b, within=0.01):
    return len(a) == len(b) and all(abs(x - y) <= within for x, y in zip(a, b))


def stated_pages(before, stated, problems):
    """The library's own account of the pages against PDFium's."""
    if len(before) != len(stated):
        problems.append(f"the editor counts {len(stated)} pages, PDFium {len(before)}")
        return
    for index, (page, said) in enumerate(zip(before, stated)):
        if page["rotate"] != said["rotate"]:
            problems.append(f"page {index}: rotation {said['rotate']} stated")
        if not close(page["box"], said["crop"], 0.01):
            problems.append(f"page {index}: box {said['crop']} stated, {page['box']}")


def same_pages(before, after, added, problems):
    if len(before) != len(after):
        problems.append(f"{len(before)} pages became {len(after)}")
        return
    for index, (was, now) in enumerate(zip(before, after)):
        for key in ("box", "rotate", "text"):
            if was[key] != now[key]:
                problems.append(f"page {index}: {key} differs")
        if now["annotations"] != was["annotations"] + added.get(index, 0):
            problems.append(f"page {index}: {now['annotations']} annotations")


def read_back(old, new, index, highlights, problems):
    """The page's earlier annotations are as they were, and the new ones say
    what was asked."""
    was_page, now_page = open_page(old, index), open_page(new, index)
    was = raw.FPDFPage_GetAnnotCount(was_page)
    for i in range(was):
        if annotation(was_page, i) != annotation(now_page, i):
            problems.append(f"page {index}: annotation {i} differs")
    for i, asked in enumerate(highlights):
        found = annotation(now_page, was + i)
        wanted = around(asked)
        if found["subtype"] != SUBTYPES[kind_of(asked)]:
            problems.append(f"page {index}: not {kind_of(asked)}")
        if kind_of(asked) == "highlight" and not close(found["quads"], asked["quads"]):
            problems.append(f"page {index}: quadrilaterals {found['quads']}")
        if not close(found["rect"], wanted):
            problems.append(f"page {index}: rectangle {found['rect']}")
        said = (asked["name"], asked["author"], asked["note"] or "")
        if (found["NM"], found["T"], found["Contents"]) != said:
            problems.append(f"page {index}: name, author or note differ")


def clean(work):
    """`work()` in a fork of this process, which has drawn nothing. PDFium keeps
    caches across documents, so what was drawn before changes what is drawn
    next; from the same state, the same page gives the same pixels."""
    read, write = os.pipe()
    child = os.fork()
    if child == 0:
        os.close(read)
        try:
            found = (True, work())
        except Unreadable as error:
            found = (False, str(error))
        with os.fdopen(write, "wb") as pipe:
            pickle.dump(found, pipe)
        os._exit(0)
    os.close(write)
    with os.fdopen(read, "rb") as pipe:
        data = pipe.read()
    _, status = os.waitpid(child, 0)
    if os.WIFSIGNALED(status):
        # A crash in the child is this reader's crash.
        os.kill(os.getpid(), os.WTERMSIG(status))
    if status != 0:
        raise RuntimeError("the page couldn't be rendered")
    drawn, value = pickle.loads(data)
    if not drawn:
        raise Unreadable(value)
    return value


def pixels_of(page):
    scale = SIDE / max(page.get_size())
    bitmap = page.render(scale=scale, may_draw_forms=False, draw_annots=True)
    width, height, stride = bitmap.width, bitmap.height, bitmap.stride
    pixels = bytes(bitmap.buffer)
    rows = [pixels[y * stride : y * stride + width * bitmap.n_channels] for y in range(height)]
    return bitmap, rows, bitmap.n_channels


def rendered(data, index, highlights=()):
    """A page's rows of pixels, their size, and where the highlights' corners
    fall among them."""

    def work():
        page = open_page(load(data), index)
        bitmap, rows, channels = pixels_of(page)
        found = polygons(page, bitmap, highlights)
        return rows, (bitmap.width, bitmap.height, channels), found

    return clean(work)


def to_device(page, bitmap, x, y):
    width, height = bitmap.width, bitmap.height
    dx, dy = ctypes.c_int(), ctypes.c_int()
    # Sixteen times finer than the bitmap, so that rounding costs no pixel.
    raw.FPDF_PageToDevice(page, 0, 0, width * 16, height * 16, 0, x, y, dx, dy)
    return dx.value / 16, dy.value / 16


def polygons(page, bitmap, highlights):
    made = []
    for asked in highlights:
        quads = asked["quads"]
        for i in range(0, len(quads), 8):
            points = [quads[i + 2 * n : i + 2 * n + 2] for n in (0, 1, 3, 2)]
            made.append([to_device(page, bitmap, *p) for p in points])
    return made


def spans(polygon, y):
    """Where a horizontal line lies inside a convex polygon."""
    xs = []
    for (ax, ay), (bx, by) in zip(polygon, polygon[1:] + polygon[:1]):
        if (ay <= y < by) or (by <= y < ay):
            xs.append(ax + (y - ay) * (bx - ax) / (by - ay))
    return (min(xs), max(xs)) if len(xs) > 1 else None


def masks(polys, width, height):
    """Pixels the highlight may touch (two beyond its edges) and pixels well
    inside it (two within)."""
    near, inside = set(), set()
    for polygon in polys:
        ys = [p[1] for p in polygon]
        for row in range(max(int(min(ys)) - 3, 0), min(int(max(ys)) + 4, height)):
            found = [spans(polygon, row + 0.5 + d) for d in (-2, 0, 2)]
            wide = [s for s in found if s] + [
                s for s in (spans(polygon, min(max(row + 0.5, min(ys)), max(ys) - 0.01)),) if s
            ]
            if wide:
                low = max(int(min(s[0] for s in wide)) - 2, 0)
                high = min(int(max(s[1] for s in wide)) + 3, width)
                near.update((x, row) for x in range(low, high))
            if all(found):
                low = int(max(s[0] for s in found)) + 2
                high = int(min(s[1] for s in found)) - 2
                inside.update((x, row) for x in range(max(low, 0), min(high, width)))
    return near, inside


def brightness(pixel):
    blue, green, red = pixel[0], pixel[1], pixel[2]
    return (red * 299 + green * 587 + blue * 114) // 1000


def outside_differs(was, now, near, channels):
    for y, (a, b) in enumerate(zip(was, now)):
        if a == b:
            continue
        for x in range(len(a) // channels):
            at = slice(x * channels, (x + 1) * channels)
            if a[at] != b[at] and (x, y) not in near:
                return (x, y)
    return None


def inside_values(was, now, inside, channels):
    for x, y in inside:
        at = slice(x * channels, x * channels + 3)
        yield was[y][at], now[y][at]


def shows(highlight):
    """Whether multiplying the colour onto white paper, at its opacity, darkens
    some channel by a tenth."""
    opacity = highlight["opacity"]
    return max(opacity * (1 - channel) for channel in highlight["color"]) >= 0.099


def luminance(pixel):
    """WCAG's relative luminance, from a pixel's blue, green and red."""
    linear = lambda c: c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4
    blue, green, red = (linear(v / 255) for v in pixel[:3])
    return 0.2126 * red + 0.7152 * green + 0.0722 * blue


def overlaps(polys, highlights, width, height):
    """Pixels near more than one highlight: two multiply to a darker tint than
    either alone, which neither's colour is to blame for."""
    seen, twice, taken = set(), set(), 0
    for asked in highlights:
        count = len(asked["quads"]) // 8
        near, _ = masks(polys[taken : taken + count], width, height)
        twice |= seen & near
        seen |= near
        taken += count
    return twice


def looks(was, now, near, inside, channels, problems, notes, twice=frozenset()):
    stray = outside_differs(was, now, near, channels)
    if stray:
        problems.append(f"pixels outside the highlight differ, such as {stray}")
    pairs = list(inside_values(was, now, inside, channels))
    # Multiplying leaves black black: only what had some light can change.
    lit = [(a, b) for a, b in pairs if min(a) > 40]
    if not lit:
        notes.append("nothing under the highlight could change")
        return
    changed = sum(a != b for a, b in lit)
    if changed < len(lit) * 0.9:
        problems.append(f"only {changed} of {len(lit)} pixels under it changed")
    if any(n > w + 2 for a, b in pairs for w, n in zip(a, b)):
        problems.append("a pixel under the highlight got lighter")
    # Black text on what was white must keep a contrast of 4.5 to 1.
    alone = inside_values(was, now, inside - twice, channels)
    white = [b for a, b in alone if min(a) > 250]
    if white and sum(luminance(b) < 0.16 for b in white) > len(white) * 0.05:
        problems.append("black text would not be readable under it")
    dark = [(a, b) for a, b in pairs if brightness(a) < 90]
    light = [(a, b) for a, b in pairs if brightness(a) > 180]
    if dark and light:
        mean = lambda found: sum(brightness(b) for _, b in found) / len(found)
        if mean(dark) > 0.6 * mean(light):
            problems.append("what was dark under the highlight no longer stands out")


def changed_render(data, index, added, change):
    """The page rendered after PDFium has applied `change` to each of its last
    `added` annotations. In memory: PDFium's writer alone can alter a page."""

    def work():
        document = load(data)
        page = open_page(document, index)
        total = raw.FPDFPage_GetAnnotCount(page)
        # From the last, so that removing one moves none still to be done.
        for i in reversed(range(total - added, total)):
            change(page, i)
        page.close()
        return pixels_of(open_page(document, index))[1]

    return clean(work)


def without_appearance(page, index):
    found = raw.FPDFPage_GetAnnot(page, index)
    if not raw.FPDFAnnot_SetAP(found, raw.FPDF_ANNOT_APPEARANCEMODE_NORMAL, None):
        raise RuntimeError("the appearance couldn't be removed")
    raw.FPDFPage_CloseAnnot(found)


def removed(page, index):
    if not raw.FPDFPage_RemoveAnnot(page, index):
        raise RuntimeError("the annotation couldn't be removed")


def drawn_from_quads(data, index, added, inside_near, channels, problems):
    """With the appearances gone PDFium draws the highlights from `/QuadPoints`
    as it reads them."""
    near, inside = inside_near
    was, now = (
        changed_render(data, index, added, change)
        for change in (removed, without_appearance)
    )
    if outside_differs(was, now, near, channels):
        problems.append(f"page {index}: drawn from QuadPoints, it lands elsewhere")
    lit = [(a, b) for a, b in inside_values(was, now, inside, channels) if min(a) > 40]
    changed = sum(a != b for a, b in lit)
    if lit and changed < len(lit) * 0.6:
        problems.append(f"page {index}: drawn from QuadPoints, {changed} of {len(lit)} change")


def upright(highlight):
    """Whether every quadrilateral is a rectangle the right way up, which is all
    PDFium draws from two of its four points."""
    quads = highlight["quads"]
    return all(
        q[1] == q[3] and q[5] == q[7] and q[0] == q[4] and q[2] == q[6]
        and q[0] < q[2] and q[5] < q[1]
        for q in (quads[i : i + 8] for i in range(0, len(quads), 8))
    )


def drawn(files, index, asked, problems):
    """Ink and comments, whose `quads` are the rectangle they stand in: they
    change something there and nothing elsewhere on the page."""
    before, after = files
    was, _, _ = rendered(before, index)
    now, (width, height, channels), polys = rendered(after, index, asked)
    near, _ = masks(polys, width, height)
    stray = outside_differs(was, now, near, channels)
    if stray:
        problems.append(f"page {index}: pixels outside the marks differ, such as {stray}")
    taken = 0
    for mark in asked:
        count = len(mark["quads"]) // 8
        own, _ = masks(polys[taken : taken + count], width, height)
        taken += count
        if not any(a != b for a, b in inside_values(was, now, own, channels)):
            problems.append(f"page {index}: {kind_of(mark)} {mark['name']} doesn't show")


def compare_page(old, new, files, index, highlights, problems, notes):
    read_back(old, new, index, highlights, problems)
    if any(kind_of(mark) != "highlight" for mark in highlights):
        drawn(files, index, highlights, problems)
        return
    before, after = files
    was, _, _ = rendered(before, index)
    now, (width, height, channels), polys = rendered(after, index, highlights)
    near, inside = masks(polys, width, height)
    found = []
    twice = overlaps(polys, highlights, width, height)
    looks(was, now, near, inside, channels, found, notes, twice)
    # Where nothing under it could change, the colour is still judged.
    if not all(map(shows, highlights)):
        found.append("the colour couldn't show on white paper")
    problems += [f"page {index}: {p}" for p in found]
    if all(map(upright, highlights)):
        drawn_from_quads(after, index, len(highlights), (near, inside), channels, problems)


def unedited(folder):
    """Only what reading and rendering the file as it was takes, to tell a
    crash or a hang that is the file's own from one the edit brought."""
    case = json.loads((folder / "case.json").read_text())
    document = load((folder / "before.pdf").read_bytes())
    described(document)
    for index in sorted({h["page"] for h in case["highlights"]}):
        rendered((folder / "before.pdf").read_bytes(), index)


def check(folder):
    case = json.loads((folder / "case.json").read_text())
    before, after = (folder / "before.pdf").read_bytes(), (folder / "after.pdf").read_bytes()
    problems, notes = [], []
    if not after.startswith(before):
        problems.append("the file as it was isn't the start of the result")
    by_page = {}
    for highlight in case["highlights"]:
        by_page.setdefault(highlight["page"], []).append(highlight)
    try:
        old = load(before)
        was = described(old)
    except Unreadable as error:
        # Excused only if the result fails in the same words.
        try:
            described(load(after))
        except Unreadable as again:
            if str(again) == str(error):
                return {"problems": problems, "unjudged": str(error)}
        return {"problems": problems + [f"only the file as it was fails: {error}"]}
    try:
        new = load(after)
        now = described(new)
    except Unreadable as error:
        return {"problems": problems + [f"the result can't be read: {error}"]}
    stated_pages(was, case["pages"], problems)
    added = {index: len(found) for index, found in by_page.items()}
    same_pages(was, now, added, problems)
    if not problems:
        for index, highlights in by_page.items():
            compare_page(old, new, (before, after), index, highlights, problems, notes)
    return {"problems": problems, "notes": notes}


if __name__ == "__main__":
    if sys.argv[2:] == ["unedited"]:
        try:
            unedited(pathlib.Path(sys.argv[1]))
        except Unreadable:
            sys.exit(3)
    else:
        print(json.dumps(check(pathlib.Path(sys.argv[1]))))
