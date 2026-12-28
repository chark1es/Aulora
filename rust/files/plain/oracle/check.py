#!/usr/bin/env python3
"""Reads edited pictures and tables with the standard library alone, sharing no
code with the editor. Run it as `python3 -I check.py CASES`."""

import csv
import io
import json
import pathlib
import struct
import sys
import zlib


def require(condition, message):
    """An `assert` would be left out of an optimised run, and pass everything."""
    if not condition:
        raise ValueError(message)


def png(data):
    """An 8-bit RGB picture as rows of pixels, from the specification."""
    require(data[:8] == b"\x89PNG\r\n\x1a\n", "not a PNG")
    at, packed, header = 8, b"", None
    while at < len(data):
        (length,) = struct.unpack(">I", data[at : at + 4])
        kind, body = data[at + 4 : at + 8], data[at + 8 : at + 8 + length]
        (told,) = struct.unpack(">I", data[at + 8 + length : at + 12 + length])
        require(zlib.crc32(kind + body) == told, "a chunk's checksum is wrong")
        if kind == b"IHDR":
            header = struct.unpack(">IIBBBBB", body)
        if kind == b"IDAT":
            packed += body
        at += 12 + length
    width, height, depth, colour, _, _, interlaced = header
    require((depth, colour, interlaced) == (8, 2, 0), f"not plain RGB: {header}")
    raw, stride, rows = zlib.decompress(packed), width * 3, []
    before = bytes(stride)
    for y in range(height):
        start = y * (stride + 1)
        before = unfilter(raw[start], raw[start + 1 : start + 1 + stride], before)
        rows.append([before[x : x + 3] for x in range(0, stride, 3)])
    require(len(raw) == height * (stride + 1), "too much picture data")
    return rows


def unfilter(kind, line, up):
    out = bytearray()
    for i, byte in enumerate(line):
        left = out[i - 3] if i >= 3 else 0
        corner = up[i - 3] if i >= 3 else 0
        guess = left + up[i] - corner
        near = min((left, up[i], corner), key=lambda v: abs(guess - v))
        out.append((byte + (0, left, up[i], (left + up[i]) // 2, near)[kind]) % 256)
    return bytes(out)


def edited(rows, edit):
    if edit["edit"] == "rotate_right":
        return [list(column) for column in zip(*rows[::-1])]
    if edit["edit"] == "rotate_left":
        return [list(column) for column in zip(*rows)][::-1]
    left, top = edit["left"], edit["top"]
    kept = rows[top : top + edit["height"]]
    return [row[left : left + edit["width"]] for row in kept]


def picture(before, after, said):
    wanted = png(before)
    for edit in said:
        wanted = edited(wanted, edit)
    require(png(after) == wanted, "the pixels aren't those asked for")


def table(before, after, said):
    read = lambda data: list(csv.reader(io.StringIO(data.decode("utf-8-sig"), newline="")))
    wanted, found = read(before), read(after)
    # A blank line is a row of one empty field to the editor and none to Python.
    row, column = said["row"], said["column"]
    require(wanted[row][column] == said["seen"], "the field held something else")
    wanted[row][column] = said["value"].replace("\n", "\r\n")
    require(found == wanted, "another table than was asked for")
    require(before[:3] == after[:3] == b"\xef\xbb\xbf", "the byte-order mark went")
    require(after.count(b"\r\n") == after.count(b"\n"), "a line ending is of another kind")


def main(root):
    failures, cases = [], sorted(pathlib.Path(root).glob("*/case.json"))
    for path in cases:
        case = json.loads(path.read_text())
        before, after = ((path.parent / n).read_bytes() for n in ("before", "after"))
        try:
            {"png": picture, "csv": table}[case["kind"]](before, after, case["said"])
        except Exception as error:
            failures.append(f"{path.parent.name}: {type(error).__name__}: {error}")
    print(f"plain files: {len(cases)} cases, {len(failures)} failures")
    print("\n".join(failures))
    return 1 if failures or not cases else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1]))
