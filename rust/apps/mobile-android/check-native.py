#!/usr/bin/env python3
"""Checks the native libraries in an APK or a bundle, and with calls whether the two halves of
libwebrtc still find each other after linking and shrinking. It needs nothing of the SDK.

Usage: apps/mobile-android/check-native.py [--calls] [--dex <what dexdump said>] <apk or aab> <abi>...
With --calls it has voice calls. One without them must have nothing of libwebrtc.
It names every problem.
"""

import pathlib
import re
import struct
import sys
import zipfile

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[2] / "crates/media"))
sys.dont_write_bytecode = True
from webrtc_build import FORBIDDEN  # noqa: E402

OURS = "libaulora_mobile_android.so"
# Google Play refuses a library that a phone with pages of 16 KB can't load.
PAGE = 0x4000
LOADED, NAMES, LINKED = 1, 2, 11
# libwebrtc's Java half in a class file's spelling, and what its C++ half looks for by name.
JAVA = "livekit.org."
WANTED = re.compile(rb"livekit/org/[\w/$]+(?=[;\0])")
# LiveKit's archive has this class without its C++ half, and nothing uses it: the encoder for AV1
# in software comes from SoftwareVideoEncoderFactory.
WITHOUT = {"livekit.org.webrtc.LibaomAv1Encoder"}
NATIVE = 0x100


class Library:
    """What the checks need of an ELF file."""

    def __init__(self, data):
        if data[:4] != b"\x7fELF":
            raise ValueError("it is no library")
        self.data, self.wide = data, data[4] == 2
        wide = self.wide
        programs, sections = struct.unpack_from("<QQ" if wide else "<II", data, 0x20 if wide else 0x1C)
        size, count, section, self.count = struct.unpack_from("<4H", data, 0x36 if wide else 0x2A)
        parts = [programs + at * size for at in range(count)]
        self.pages = [struct.unpack_from("<Q" if wide else "<I", data, at + (48 if wide else 28))[0]
                      for at in parts if struct.unpack_from("<I", data, at)[0] == LOADED]
        self.sections = [sections + at * section for at in range(self.count)]
        self.kinds = {struct.unpack_from("<I", data, at + 4)[0] for at in self.sections}

    def table(self, at):
        """Where a section's content is, its size, and the section with its texts."""
        if self.wide:
            offset, size, link = struct.unpack_from("<QQI", self.data, at + 24)
        else:
            offset, size, link = struct.unpack_from("<III", self.data, at + 16)
        return offset, size, link

    def exports(self):
        """The names that others can call, such as Java."""
        found = set()
        for at in self.sections:
            if struct.unpack_from("<I", self.data, at + 4)[0] != LINKED:
                continue
            offset, size, link = self.table(at)
            texts, _, _ = self.table(self.sections[link])
            step = 24 if self.wide else 16
            for entry in range(offset, offset + size, step):
                name, = struct.unpack_from("<I", self.data, entry)
                section, = struct.unpack_from("<H", self.data, entry + (6 if self.wide else 14))
                if section:
                    start = texts + name
                    found.add(self.data[start:self.data.index(0, start)].decode())
        return found


def java_name(owner, method):
    """How Java calls a function of C++, by the rules of JNI."""
    def spell(text):
        for one, other in (("_", "_1"), (".", "_"), ("$", "_00024")):
            text = text.replace(one, other)
        return text

    return f"Java_{spell(owner)}_{spell(method)}"


def read_dex(text):
    """The classes in what dexdump says, and the methods that only C++ has."""
    classes, natives, owner, name = set(), set(), None, None
    for line in text.splitlines():
        if match := re.match(r"  Class descriptor  : 'L(.*);'", line):
            owner = match[1].replace("/", ".")
            classes.add(owner)
        elif match := re.match(r"      name          : '(.*)'", line):
            name = match[1]
        elif match := re.match(r"      access        : 0x([0-9A-Fa-f]+) \((.*)\)", line):
            # The same bit means something else on a field, which has no such word.
            if int(match[1], 16) & NATIVE and "NATIVE" in match[2]:
                natives.add((owner, name))
    return classes, natives


def check_library(where, data, calls, dex):
    try:
        library = Library(data)
    except (ValueError, struct.error, IndexError) as problem:
        yield f"{where} can't be read: {problem}"
        return
    if not library.pages or min(library.pages) < PAGE:
        yield f"{where} isn't made for pages of 16 KB: {library.pages}"
    if left := [name.decode() for name in FORBIDDEN if name in data]:
        yield f"{where} has H.264 in it: {', '.join(left)}"
    if not where.endswith(f"/{OURS}"):
        return
    # A symbol table shows how the app is built, and is a good part of its size.
    if LINKED not in library.kinds:
        yield f"{where} has no table for the linker, so it is read wrongly"
        return
    if NAMES in library.kinds:
        yield f"{where} still has its symbols"
    exports = {name for name in library.exports() if name.startswith("Java_livekit_")}
    wanted = {name.decode().replace("/", ".") for name in WANTED.findall(data)}
    if not calls:
        if exports or wanted:
            yield f"{where} has libwebrtc in it, and no calls"
        return
    if not exports or not wanted:
        yield f"{where} has no libwebrtc in it"
        return
    if dex is None:
        return
    classes, natives = dex
    natives = {(owner, name) for owner, name in natives if owner.startswith(JAVA)}
    if not natives:
        yield "Java has nothing of libwebrtc"
    lost = sorted(f"{owner}.{name}" for owner, name in natives
                  if owner not in WITHOUT and java_name(owner, name) not in exports)
    if lost:
        yield f"{where} lacks what Java calls: {', '.join(lost)}"
    if gone := sorted(wanted - classes):
        yield f"{where} looks for classes that aren't there: {', '.join(gone)}"
    print(f"{where}: Java calls {len(natives)} functions of libwebrtc, and it looks for {len(wanted)} classes")


def check(package, abis, calls, dex):
    """Every problem with the libraries of a package."""
    with zipfile.ZipFile(package) as files:
        root = "base/lib/" if "BundleConfig.pb" in files.namelist() else "lib/"
        names = [name for name in files.namelist() if name.startswith(root) and name.endswith(".so")]
        for abi in abis:
            if f"{root}{abi}/{OURS}" not in names:
                yield f"there is no {OURS} for {abi}"
        for name in names:
            yield from check_library(name, files.read(name), calls, dex)
        # Codecs of another library could come as Java too.
        for name in files.namelist():
            if name.endswith(".dex"):
                classes = files.read(name)
                if any(one in classes for one in FORBIDDEN):
                    yield f"{name} has H.264 in it"


def main():
    calls, dex, rest = False, None, sys.argv[1:]
    while rest and rest[0].startswith("--"):
        option = rest.pop(0)
        if option == "--calls":
            calls = True
        elif option == "--dex":
            dex = read_dex(pathlib.Path(rest.pop(0)).read_text(errors="replace"))
        else:
            sys.exit(f"check-native: unknown argument {option}")
    if len(rest) < 2:
        sys.exit("check-native: say which package, and which ABIs it is for")
    problems = list(check(rest[0], rest[1:], calls, dex))
    if problems:
        sys.exit("\n".join(f"check-native: {problem}" for problem in problems))


if __name__ == "__main__":
    main()
