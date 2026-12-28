"""Tests of collect.py. A dictionary stands for the servers, and no network is used."""
import contextlib
import hashlib
import io
import json
import pathlib
import tarfile
import tempfile
import unittest
from unittest import mock

import collect
from collect import Missing

COMMIT = "a1" * 20


def sha(kind, data):
    return hashlib.new(kind, data).hexdigest()


def description(**files):
    lines = "".join(f" {sha('sha256', data)} {len(data)} {name}\n" for name, data in files.items())
    return f"Format: 3.0\nChecksums-Sha1:\n 00 1 other\nChecksums-Sha256:\n{lines}Files:\n 00 1 other\n".encode()


def row(kind, name, source, number, gpl=True, image="aulora-tools", **more):
    return {"kind": kind, "name": name, "version": number, "source": source, "number": number, "gpl": gpl,
            "licence": "GPL-2.0-only", "place": "https://example.com/", "image": image, **more}


class Collect(unittest.TestCase):
    def setUp(self):
        place = tempfile.TemporaryDirectory()
        self.addCleanup(place.cleanup)
        self.place = pathlib.Path(place.name)
        self.servers = {}
        self.asked = []

        def get(address):
            self.asked.append(address)
            if address not in self.servers:
                raise Missing(f"{address}: 404")
            return self.servers[address]

        for patch in (mock.patch.object(collect, "get", get), mock.patch.object(collect, "recipe", self.recipe)):
            patch.start()
            self.addCleanup(patch.stop)

    def recipe(self, about):
        return b"recipe", [(sha("sha512", b"original"), "tiny-1.tar.gz")]

    def debian(self, name="tiny", version="1:1.0-1"):
        parts = {"tiny.orig.tar.xz": b"original", "tiny.debian.tar.xz": b"changes"}
        parts["tiny.dsc"] = description(**parts)
        known = {sha("sha1", data): [{"name": file}] for file, data in parts.items()}
        at = f"{collect.SNAPSHOT}/mr/package/{name}/{version.replace(':', '%3A')}/srcfiles?fileinfo=1"
        self.servers[at] = json.dumps({"fileinfo": known}).encode()
        self.servers |= {f"{collect.SNAPSHOT}/file/{sha('sha1', data)}": data for data in parts.values()}
        return parts

    def lists(self, **images):
        for name, rows in images.items():
            (self.place / "lists").mkdir(exist_ok=True)
            (self.place / "lists" / f"{name}.json").write_text(json.dumps(rows))
        return self.place / "lists"

    def collect(self, lists, strict=False):
        said = io.StringIO()
        with contextlib.redirect_stdout(said):
            try:
                collect.archive(lists, self.place / "out", strict)
            finally:
                self.said = said.getvalue()
        return (self.place / "out/aulora-sources.txt").read_text()

    def test_a_debian_source_is_whole_and_checked(self):
        parts = self.debian()
        about = row("Debian", "tiny1", "tiny", "1:1.0-1")
        found = collect.debian(about)
        self.assertEqual(found, {f"debian/tiny_1%3a1.0-1/{name}": data for name, data in parts.items()})
        self.servers[f"{collect.SNAPSHOT}/file/{sha('sha1', b'changes')}"] = b"something else"
        with self.assertRaisesRegex(Missing, "another checksum"):
            collect.debian(about)

    def test_those_of_postgres_come_from_postgres(self):
        place = "https://example.com/pool/"
        self.servers = {f"{place}pg_1.pgdg13%2B1.dsc": description(**{"pg.tar.xz": b"all"}), f"{place}pg.tar.xz": b"all"}
        found = collect.debian(row("Debian", "pg", "pg", "1.pgdg13+1", place=place))
        self.assertEqual(sorted(found), ["debian/pg_1.pgdg13+1/pg.tar.xz", "debian/pg_1.pgdg13+1/pg_1.pgdg13+1.dsc"])

    def test_a_recipe_is_read_and_not_run(self):
        text = 'pkgname=tiny\nsource="https://example.com/$pkgname-1.tar.gz\n\tfix.patch"\nsha512sums="\n' \
               'aa  tiny-1.tar.gz\nbb  fix.patch\n"\n'
        self.assertEqual(collect.originals(text), [["aa", "tiny-1.tar.gz"], ["bb", "fix.patch"]])

    def test_everything_under_the_gpl_is_there_once(self):
        self.debian()
        self.servers[f"{collect.ORIGINALS}/v3.23/tiny-1.tar.gz"] = b"original"
        self.servers[f"{collect.ORIGINALS}/v3.24/tiny-1.tar.gz"] = b"original"
        lists = self.lists(
            tools=[row("Debian", "tiny1", "tiny", "1:1.0-1"), row("Debian", "free", "free", "1", gpl=False)],
            speech=[row("Debian", "tiny1", "tiny", "1:1.0-1", image="aulora-speech")],
            proxy=[row("Alpine", "box", "box", "1-r0", image="aulora-proxy", commit=COMMIT, release="v3.23")],
            push=[row("Alpine", "box", "box", "1-r1", image="aulora-push", commit="b2" * 20, release="v3.24")],
        )
        text = self.collect(lists, strict=True)
        self.assertIn("for tiny1 in aulora-speech, aulora-tools", text)
        self.assertNotIn("free", text)
        self.assertFalse(any("free" in address for address in self.asked))
        with tarfile.open(self.place / "out/aulora-sources-1.tar") as tar:
            names = tar.getnames()
            self.assertEqual(tar.extractfile("aulora-sources/alpine/originals/tiny-1.tar.gz").read(), b"original")
        self.assertEqual(len(names), len(set(names)))
        self.assertEqual(len(names), 3 + 2 + 1)
        for line in names:
            self.assertIn(f"aulora-sources-1.tar  {line.removeprefix('aulora-sources/')}", text)

    def test_a_missing_source_stops_whatever_becomes_public(self):
        root = pathlib.Path(__file__).resolve().parents[3]
        workflow = (root / ".github/workflows/rust-release.yml").read_text()
        self.assertIn("STRICT: ${{ needs.plan.outputs.publish == 'true' && '--strict' || '' }}", workflow)
        self.debian()
        lists = self.lists(tools=[row("Debian", "tiny1", "tiny", "1:1.0-1"), row("Debian", "gone", "gone", "2")])
        self.assertIn("gone 2\n  for gone in aulora-tools\n  MISSING", self.collect(lists))
        self.assertIn("::warning title=A source is missing::Debian: gone 2", self.said)
        with self.assertRaisesRegex(Missing, "needs all"):
            self.collect(lists, strict=True)
        self.assertIn("::error title=A source is missing::Debian: gone 2", self.said)

    def test_a_library_inside_of_a_python_package_has_to_be_written_down(self):
        with self.assertRaisesRegex(Missing, "nobody has written down"):
            collect.python(row("Python", "numpy: libquadmath", "numpy", "9.9"))
        with self.assertRaisesRegex(Missing, "nobody has written down"):
            collect.python(row("Python", "numpy", "numpy", "2.5.4"))
        place = "https://example.com/gcc.src.rpm"
        self.servers[place] = b"gcc"
        with mock.patch.object(collect, "BUNDLED", {("numpy", "1"): (place, sha("sha256", b"gcc"))}):
            found = collect.python(row("Python", "numpy: libquadmath", "numpy", "1"))
        self.assertEqual(found, {"python/numpy-1/gcc.src.rpm": b"gcc"})

    def test_the_program_of_the_appimage_comes_with_all_of_its_source(self):
        root = pathlib.Path(__file__).resolve().parents[3]
        listed = json.loads(collect.RUNTIME.read_text())
        # Whoever takes another runtime has to look what is in it.
        script = (collect.RUNTIME.parents[1] / "linux.sh").read_text()
        self.assertIn(f"RUNTIME_SHA256={listed['runtime_sha256']}\n", script)
        self.assertEqual({one["name"].split()[0] for one in listed["parts"]},
                         {"AppImage", "libfuse", "squashfuse", "musl", "zstd", "zlib", "mimalloc"})
        for one in listed["parts"]:
            self.assertGreater(len((root / "rust" / one["text"]).read_text()), 400, one["name"])
            self.assertRegex(one["sha256"], "^[0-9a-f]{64}$")
        self.debian()
        lists = self.lists(tools=[row("Debian", "tiny1", "tiny", "1:1.0-1")])
        place = "https://example.com/fuse-1.tar.xz"
        self.servers[place] = b"fuse"
        about = {"kind": "AppImage", "source": "libfuse", "number": "1", "place": place,
                 "sha256": sha("sha256", b"fuse")}
        with contextlib.redirect_stdout(io.StringIO()):
            collect.archive(lists, self.place / "out", True, [(about, {"libfuse": {"the AppImage"}})])
        with tarfile.open(self.place / "out/aulora-sources-1.tar") as tar:
            self.assertEqual(tar.extractfile("aulora-sources/appimage/libfuse-fuse-1.tar.xz").read(), b"fuse")
        self.assertEqual(len(list(collect.runtime())), len(listed["parts"]))

    def test_an_archive_stays_below_what_github_takes(self):
        with mock.patch.object(collect, "LIMIT", 10_000):
            archives = collect.Archives(self.place)
            self.assertEqual([archives.add(name, name.encode() * 5_000) for name in "abca"], [1, 2, 3, 1])
            archives.close()
        self.assertEqual(sorted(path.name for path in self.place.iterdir()),
                         [f"aulora-sources-{number}.tar" for number in (1, 2, 3)])
        with self.assertRaisesRegex(Missing, "two different"):
            archives.add("a", b"other")

    def test_the_texts_of_a_source_are_found(self):
        data = io.BytesIO()
        with tarfile.open(fileobj=data, mode="w:gz") as tar:
            for name, text in [("tiny-1/COPYING", "MIT\r\n"), ("tiny-1/src/LICENSE", "of another"),
                               ("tiny-1/COPYING.GPL", "  GNU GENERAL PUBLIC LICENSE\n"), ("tiny-1/copy.c", "code")]:
                info = tarfile.TarInfo(name)
                info.size = len(text)
                tar.addfile(info, io.BytesIO(text.encode()))
        self.assertEqual(list(collect.found_texts(data.getvalue())), [("COPYING", "MIT")])


if __name__ == "__main__":
    unittest.main()
