"""What check-native.py has to notice, with made-up libraries.

From this folder: python3 -B -m unittest test_check_native
"""

import contextlib
import importlib.util
import io
import struct
import tempfile
import unittest
import zipfile
from pathlib import Path

SPEC = importlib.util.spec_from_file_location("native", Path(__file__).with_name("check-native.py"))
native = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(native)

CLASS = "livekit.org.webrtc.Room$Door"
CALLED = "Java_livekit_org_webrtc_Room_00024Door_native_1open"
DEX = f"""
Class #0            -
  Class descriptor  : 'L{CLASS.replace(".", "/")};'
  Static fields     -
    #0              : (in Llivekit/org/webrtc/Room$Door;)
      name          : 'key'
      type          : 'I'
      access        : 0x0109 (PUBLIC STATIC)
  Direct methods    -
    #0              : (in Llivekit/org/webrtc/Room$Door;)
      name          : 'native_open'
      type          : '(J)V'
      access        : 0x010a (PRIVATE STATIC NATIVE)
"""


def library(wide, exports=(CALLED,), text=b"", page=0x4000, kinds=()):
    """An ELF file with one part to load, and a table of names for the linker."""
    head, part, section, entry = (64, 56, 64, 24) if wide else (52, 32, 40, 16)
    names, symbols = b"\0", bytes(entry)
    # The first one is only wanted from others, so it isn't there.
    for name, place in [("Java_livekit_org_webrtc_Missing_x", 0), *((one, 1) for one in exports)]:
        at = len(names)
        names += name.encode() + b"\0"
        symbols += (struct.pack("<IBBHQQ", at, 0x12, 0, place, 0, 0) if wide
                    else struct.pack("<IIIBBH", at, 0, 0, 0x12, 0, place))
    first = head + part
    second = first + len(symbols)
    third = second + len(names)
    table = third + len(text)
    sections = [(0, 0, 0, 0), (11, first, len(symbols), 2), (3, second, len(names), 0)]
    sections += [(kind, third, 0, 0) for kind in kinds]
    data = b"\x7fELF" + bytes([2 if wide else 1, 1, 1]) + bytes(9)
    data += struct.pack("<HHIQQQIHHHHHH" if wide else "<HHIIIIIHHHHHH", 3, 183, 1, 0, head, table, 0,
                        head, part, 1, section, len(sections), 0)
    data += (struct.pack("<IIQQQQQQ", 1, 5, 0, 0, 0, table, table, page) if wide
             else struct.pack("<IIIIIIII", 1, 0, 0, 0, table, table, 5, page))
    data += symbols + names + text
    for kind, offset, size, link in sections:
        data += (struct.pack("<IIQQQQIIQQ", 0, kind, 0, 0, offset, size, link, 0, 0, 0) if wide
                 else struct.pack("<IIIIIIIIII", 0, kind, 0, 0, offset, size, link, 0, 0, 0))
    return data


LOOKS = b"\0(Llivekit/org/webrtc/Room$Door;)V\0"


class Checks(unittest.TestCase):
    def problems(self, data, calls=True, dex=DEX, root="lib/", others=(), abis=("arm64-v8a",)):
        with tempfile.TemporaryDirectory() as folder:
            package = Path(folder, "app")
            with zipfile.ZipFile(package, "w") as files:
                files.writestr(f"{root}arm64-v8a/{native.OURS}", data)
                for name, content in others:
                    files.writestr(name, content)
            with contextlib.redirect_stdout(io.StringIO()):
                return list(native.check(package, abis, calls, dex and native.read_dex(dex)))

    def refuses(self, words, *args, **more):
        found = self.problems(*args, **more)
        self.assertEqual(len(found), 1, found)
        self.assertIn(words, found[0])

    def test_a_whole_one_passes(self):
        for wide in (True, False):
            with self.subTest(wide=wide):
                self.assertEqual(self.problems(library(wide, text=LOOKS)), [])
                self.assertEqual(self.problems(library(wide, exports=()), calls=False), [])
        bundle = {"root": "base/lib/", "others": [("BundleConfig.pb", b"")], "dex": None}
        self.assertEqual(self.problems(library(True, text=LOOKS), **bundle), [])

    def test_each_kind_of_package_is_refused_as_the_other_one(self):
        self.refuses("and no calls", library(True, text=LOOKS), calls=False)
        self.refuses("no libwebrtc", library(True, exports=()))

    def test_both_halves_have_to_find_each_other(self):
        self.refuses("Door.native_open", library(True, exports=("Java_livekit_org_webrtc_Other_x",), text=LOOKS))
        # What the shrinker takes away or gives another name.
        gone = DEX.replace("'Llivekit/org/webrtc/Room$Door;'", "'La/a;'")
        found = self.problems(library(True, text=LOOKS), dex=gone)
        self.assertEqual(len(found), 2, found)
        self.assertIn("nothing of libwebrtc", found[0])
        self.assertIn(CLASS, found[1])

    def test_what_a_store_or_the_owner_refuses(self):
        for wide in (True, False):
            self.refuses("16 KB", library(wide, text=LOOKS, page=0x1000))
            self.refuses("its symbols", library(wide, text=LOOKS, kinds=(2,)))
        for name in native.FORBIDDEN:
            self.refuses(name.decode(), library(True, text=LOOKS + name))
        self.refuses("classes.dex", library(True, text=LOOKS), others=[("classes.dex", b"x openh264 x")])
        other = ("lib/arm64-v8a/libother.so", library(True, exports=(), page=0x1000))
        self.refuses("libother.so", library(True, text=LOOKS), others=[other])

    def test_what_is_missing_or_broken_is_said(self):
        self.refuses("for x86_64", library(True, text=LOOKS), abis=("arm64-v8a", "x86_64"))
        self.refuses("can't be read", b"no library")
        self.refuses("can't be read", library(True, text=LOOKS)[:-100])


if __name__ == "__main__":
    unittest.main()
