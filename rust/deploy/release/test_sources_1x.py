"""Tests of sources_1x.py, without a network and without a real image."""
import base64
import hashlib
import io
import json
import unittest
import zipfile
from unittest import mock

import sources
import sources_1x as old
from sources import Refused


def text(value):
    return bytes([len(value) & 127 | 128, len(value) >> 7]) + value


def program(lines):
    module = b"s" * 16 + "\n".join("\t".join(line) for line in lines).encode() + b"e" * 16
    return b"\x7fELF" + b"\xff Go buildinf:" + b"\x00" * 18 + text(b"go1.27.1") + text(module)


def packed(files):
    out = io.BytesIO()
    with zipfile.ZipFile(out, "w") as archive:
        for name, content in files.items():
            archive.writestr(name, content)
    return out.getvalue()


class Programs(unittest.TestCase):
    def test_a_go_program_says_what_it_is_made_of(self):
        revision, listed = old.modules(program([
            ("path", "github.com/minio/mc"),
            ("mod", "github.com/minio/mc", "v0.0.0", ""),
            ("dep", "example.com/a", "v1.0.0", "h1:a"),
            ("dep", "example.com/b", "v1.0.0"),
            ("=>", "example.com/fork", "v1.2.0", "h1:fork"),
            ("build", "vcs.revision=0123456789abcdef"),
        ]))
        self.assertEqual(revision, "0123456789abcdef")
        self.assertEqual(listed, [
            ("example.com/a", "v1.0.0", "h1:a"), ("example.com/fork", "v1.2.0", "h1:fork"),
        ])
        with self.assertRaises(Refused):
            old.modules(b"\x7fELF")

    def test_a_module_has_to_be_the_one_in_the_program(self):
        content = packed({"example.com/B@v1/b.go": "b", "example.com/B@v1/a.go": "a"})
        lines = "".join(
            f"{hashlib.sha256(one).hexdigest()}  example.com/B@v1/{one.decode()}.go\n" for one in (b"a", b"b")
        )
        right = "h1:" + base64.b64encode(hashlib.sha256(lines.encode()).digest()).decode()
        with mock.patch.object(sources, "get", lambda url: content):
            path, (size, _) = old.module(("example.com/B", "v1", right))
            self.assertEqual((path, size), ("example.com/!b/@v/v1.zip", len(content)))
            with self.assertRaisesRegex(Refused, "isn't what the program"):
                old.module(("example.com/B", "v1", "h1:else"))

    def test_programs_beside_the_packages_are_found_by_what_they_are(self):
        tree = sources.Tree()
        tree.kept[old.BUN] = b"\x7fELF " + old.BUNS["1.4.4"]["webkit"].encode()
        tree.programs = {
            "app/node_modules/.bun/lightningcss-linux-x64-gnu@1.33.0/node_modules/lightningcss-linux-x64-gnu/a.node",
        }
        found = {one["name"]: one for one in old.beside([("setup", tree)])}
        self.assertEqual({name: one["version"] for name, one in found.items()}, {"bun": "1.4.4", "lightningcss": "1.33.0"})
        self.assertEqual(found["bun"]["packages"], {"setup": ["bun"]})
        tree.kept[old.BUN] = b"\x7fELF another"
        with self.assertRaisesRegex(Refused, "another Bun"):
            old.beside([("setup", tree)])


class Lock(unittest.TestCase):
    def test_the_lock_of_1_9_1_has_no_gap(self):
        lock = json.loads(old.path_of("1.9.1").read_text())
        self.assertEqual(old.faults(lock), [])
        names = {(one["from"], one["name"]) for one in lock["sources"]}
        for known in (("github", "mc"), ("github", "bun"), ("github", "lightningcss"), ("almalinux", "gcc")):
            self.assertIn(known, names)
        for image, ref in lock["bases"].items():
            self.assertRegex(ref, rf"^ghcr\.io/chark1es/aulora-{image}:1\.9\.1@sha256:[0-9a-f]{{64}}$")

    def test_only_versions_of_1x_have_one(self):
        for version in ("2.0.0", "1.9", "../1.9.1"):
            with self.assertRaises(Refused):
                old.path_of(version)


if __name__ == "__main__":
    unittest.main()
