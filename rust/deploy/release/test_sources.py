"""Tests of sources.py, without a network and without a real image."""
import copy
import hashlib
import io
import json
import pathlib
import tarfile
import tempfile
import unittest
from unittest import mock

import sources
from sources import Refused

ELF = b"\x7fELF and more"
STATUS = """Package: bash
Status: install ok installed
Version: 5.2-2+b3
Source: bash (5.2-2)
Description: a shell
 Package: nobody

Package: gone
Status: deinstall ok config-files
Version: 1

Package: libncursesw6
Status: install ok installed
Version: 6.5-2
Source: ncurses
"""
BASH = "Format: https://www.debian.org/doc/copyright\n\nFiles: *\nLicense: GPL-3+\n text\n\nLicense: MIT\n text\n"
APK = """C:Q1
P:busybox-binsh
V:1.37.0-r30
L:GPL-2.0-only
o:busybox
c:0123456789012345678901234567890123456789
F:bin
R:sh
Z:Q1

P:nginx
V:1.30.0-r1
L:2-clause BSD-like license
F:usr/sbin
R:nginx

P:odd
V:1-r0
L:BSD-2-Clause AND custom
o:odd
c:0123456789012345678901234567890123456789
"""


def packed(files):
    """A layer. A text that begins with -> is a link."""
    out = io.BytesIO()
    with tarfile.open(fileobj=out, mode="w") as tar:
        for name, content in files.items():
            info = tarfile.TarInfo(name)
            if isinstance(content, str) and content.startswith("->"):
                info.type, info.linkname = tarfile.SYMTYPE, content[2:]
                tar.addfile(info)
                continue
            content = content if isinstance(content, bytes) else content.encode()
            info.size = len(content)
            tar.addfile(info, io.BytesIO(content))
    return out.getvalue()


def tree(*layers):
    made = sources.Tree()
    for layer in layers:
        made.add(io.BytesIO(packed(layer)))
    return made


DEBIAN = {
    "var/lib/dpkg/status": STATUS,
    "var/lib/dpkg/info/bash.list": "/.\n/bin/bash\n",
    "usr/bin/bash": ELF,
    "usr/share/doc/bash/copyright": BASH,
    "usr/share/doc/libncursesw6": "->libtinfo6",
    "usr/share/doc/libtinfo6/copyright": BASH.replace("GPL-3+", "X11"),
}


def source(name, content, **changes):
    digest = "sha256:" + hashlib.sha256(content).hexdigest()
    return {
        "from": "debian", "name": name, "version": "1:5.2-2", "licences": ["GPL-3+"],
        "packages": {"tools": [name]},
        "parts": [{"at": ["https://a/", "https://b/"], "files": {f"{name}.tar": [len(content), digest]}}],
        **changes,
    }


class Images(unittest.TestCase):
    def test_debian_says_what_is_installed_and_from_which_source(self):
        found = {p["package"]: p for p in sources.packages(tree(DEBIAN))}
        self.assertEqual(set(found), {"bash", "libncursesw6"})
        # The version of the source, not of a package that was only built again.
        self.assertEqual(sources.key(found["bash"]), ("debian", "bash", "5.2-2"))
        self.assertEqual(found["bash"]["licences"], ["GPL-3+", "MIT"])
        self.assertEqual(found["libncursesw6"]["name"], "ncurses")
        self.assertEqual(found["libncursesw6"]["licences"], ["MIT", "X11"], "it is behind a link")

    def test_distroless_has_one_file_for_each_package(self):
        found = tree({
            "var/lib/dpkg/status.d/libc6": "Package: libc6\nVersion: 2.41-12\nSource: glibc\n",
            "var/lib/dpkg/status.d/libc6.md5sums": "aa  usr/lib/libc.so.6\n",
            "usr/lib/libc.so.6": ELF, "aulora": ELF,
        })
        self.assertEqual([sources.key(p) for p in sources.packages(found)], [("debian", "glibc", "2.41-12")])
        self.assertEqual(sources.loose(found), ["aulora"])

    def test_alpine_says_which_recipe(self):
        busybox, nginx, odd = sources.packages(tree({"lib/apk/db/installed": APK}))
        self.assertEqual(sources.key(busybox), ("alpine", "busybox", "1.37.0-r30"))
        self.assertEqual(busybox["licences"], ["GPL-2.0-only"])
        self.assertEqual((nginx["from"], nginx["licences"]), ("nginx", ["BSD-2-Clause"]))
        self.assertEqual(odd["licences"], [], "a word that says nothing is no licence")

    def test_prose_and_empty_words_are_no_licence(self):
        for text in ("This is under the GPL.", "Format: x\n\nFiles: *\nLicense: ad-hoc\n", ""):
            self.assertEqual(sources.in_words(text), [], text)

    def test_an_image_is_what_its_layers_leave(self):
        found = tree(
            {"opt/a/old": ELF, "opt/b/old": ELF, "opt/c": ELF, "opt/d": ELF},
            {"opt/a/new": ELF, "opt/a/.wh..wh..opq": "", "opt/.wh.b": "", "opt/c": "a script", "opt/d": "->c"},
        )
        self.assertEqual(sources.loose(found), ["opt/a/new"])

    def test_an_image_without_a_list_is_refused(self):
        with self.assertRaisesRegex(Refused, "no list"):
            sources.packages(tree({"aulora": ELF}))

    def test_what_docker_and_buildx_save_is_read(self):
        layer, config = packed(DEBIAN), json.dumps({"architecture": "arm64"}).encode()

        def entry(content):
            return {"digest": "sha256:" + hashlib.sha256(content).hexdigest(), "size": len(content)}
        manifest = json.dumps({"config": entry(config), "layers": [entry(layer)]}).encode()
        blobs = {sources.blob(entry(c)["digest"]): c for c in (layer, config, manifest)}
        shapes = [
            {"index.json": json.dumps({"manifests": [entry(manifest)]}), **blobs},
            {"manifest.json": json.dumps([{"Config": "c.json", "Layers": ["l.tar"]}]),
             "c.json": config, "l.tar": layer},
        ]
        with tempfile.TemporaryDirectory() as place:
            for files in shapes:
                path = pathlib.Path(place) / "image.tar"
                path.write_bytes(packed(files))
                found, arch = sources.saved(path)
                self.assertEqual((len(sources.packages(found)), arch), (2, "arm64"))


class Lock(unittest.TestCase):
    def lock(self):
        return {"format": 1, "bases": sources.bases(sources.DOCKERFILE.read_text()), "sources": [
            source("bash", b"one", version="5.2-2"),
            source("ncurses", b"two", version="6.5-2", packages={"tools": ["libncursesw6"]}),
        ]}

    def test_what_nobody_knows_is_named(self):
        good, lock = tree(DEBIAN), self.lock()
        self.assertEqual(sources.compare("tools", good, lock), [])
        self.assertIn("bash 5.2-2 isn't in the list", sources.compare("proxy", good, lock)[0])
        for layer, word in [
            ({"var/lib/dpkg/status": STATUS.replace("(5.2-2)", "(5.2-3)")}, "bash 5.2-3 has no source"),
            ({"usr/share/doc/bash/copyright": "some prose"}, "nobody knows its licence"),
            ({"usr/local/bin/tool": ELF}, "/usr/local/bin/tool belongs to no package"),
        ]:
            found = sources.compare("tools", tree(DEBIAN, layer), lock)
            self.assertEqual(len(found), 1, found)
            self.assertIn(word, found[0])

    def test_the_web_client_is_the_only_wasm_that_is_known(self):
        found = tree({"srv/aulora/assets/app.wasm": "\0asm and more", "srv/other.wasm": "\0asm and more"})
        self.assertEqual(sources.strangers(found, sources.LOOSE["proxy"]), ["srv/other.wasm"])

    def test_a_lock_with_a_gap_is_no_lock(self):
        dockerfile = sources.DOCKERFILE.read_text()
        self.assertEqual(sources.faults(self.lock(), dockerfile), [])
        for change, word in [
            (lambda one: one.update(licences=[]), "licence"),
            (lambda one: one.update(parts=[]), "no source"),
            (lambda one: one["parts"][0].update(at=[]), "no address"),
            (lambda one: one["parts"][0].update(files={"a": [1, "sha1:aa"]}), "no checksum"),
            (lambda one: one["parts"][0]["files"].update(a=[3 * 1024**3, "sha256:" + "a" * 64]), "too large"),
        ]:
            lock = self.lock()
            change(lock["sources"][0])
            found = sources.faults(lock, dockerfile)
            self.assertTrue(len(found) == 1 and word in found[0], found)
        other = dockerfile.replace("FROM postgres:17.11@sha256:ff", "FROM postgres:17.11@sha256:00")
        self.assertIn("other base images", sources.faults(self.lock(), other)[0])
        with self.assertRaisesRegex(Refused, "which can change"):
            sources.bases("FROM postgres:17 AS postgres\n")

    def test_the_real_lock_and_lists_are_up_to_date(self):
        sources.check([])
        lock = json.loads(sources.LOCK.read_text())
        # Those that began this.
        names = {(s["from"], s["name"]) for s in lock["sources"]}
        self.assertLessEqual({("alpine", "busybox"), ("debian", "glibc"), ("debian", "base-files")}, names)
        for entry in lock["sources"]:
            for part in entry["parts"]:
                for at in part["at"]:
                    self.assertTrue(at.startswith("https://") and at.endswith("/"), at)

    def test_a_list_names_every_package_of_its_image(self):
        text = sources.listing("tools", self.lock())
        self.assertIn("bash 5.2-2\n    GPL-3+\n", text)
        self.assertIn("libncursesw6 6.5-2\n    from the source ncurses\n", text)
        self.assertIn("/aulora\n    Aulora itself", text)

    def test_the_tools_are_the_server_and_a_little_more(self):
        lock = json.loads(sources.LOCK.read_text())
        has = {image: {name for s in lock["sources"] for name in s["packages"].get(image, [])}
               for image in sources.IMAGES}
        self.assertEqual(has["tools"] - has["server"], sources.COLLECTED)
        self.assertLessEqual(has["server"], has["tools"])


class Archive(unittest.TestCase):
    def setUp(self):
        place = tempfile.TemporaryDirectory()
        self.addCleanup(place.cleanup)
        self.place = pathlib.Path(place.name)
        self.lock = {"format": 1, "bases": {}, "sources": [source("a", b"of a"), source("b", b"of b")]}

    def answers(self, given):
        def ask(url, headers=None, method="GET"):
            if url not in given:
                raise OSError("nobody is there")
            return io.BytesIO(given[url])
        return mock.patch.object(sources, "ask", ask)

    def fetch(self, given):
        with self.answers(given):
            sources.fetch(self.place / "files", self.lock)

    def test_the_second_address_counts_too_and_only_the_right_bytes(self):
        # The first has another file, and that one is never taken.
        self.fetch({"https://a/a.tar": b"else", "https://b/a.tar": b"of a", "https://a/b.tar": b"of b"})
        out = self.place / "one.tar"
        sources.pack(self.place / "files", out, self.lock, "2.0.0")
        with tarfile.open(out) as tar:
            names = tar.getnames()
            top = "aulora-sources-2.0.0"
            self.assertIn(f"{top}/debian/a_1%3a5.2-2/a.tar", names)
            self.assertEqual(json.load(tar.extractfile(f"{top}/MANIFEST.json"))["version"], "2.0.0")
            sums = tar.extractfile(f"{top}/SHA256SUMS").read().decode()
        self.assertIn(f"{hashlib.sha256(b'of a').hexdigest()}  debian/a_1%3a5.2-2/a.tar\n", sums)
        again = self.place / "two.tar"
        sources.pack(self.place / "files", again, self.lock, "2.0.0")
        self.assertEqual(out.read_bytes(), again.read_bytes())

    def test_a_missing_source_stops_everything(self):
        with self.assertRaisesRegex(Refused, "b 1:5.2-2: b.tar: .*nobody is there"):
            self.fetch({"https://a/a.tar": b"of a"})
        with self.assertRaisesRegex(Refused, "b.tar is missing"):
            sources.pack(self.place / "files", self.place / "out.tar", self.lock, "2.0.0")
        with self.assertRaisesRegex(Refused, "another file"):
            self.fetch({"https://a/b.tar": b"of c", "https://b/b.tar": b"of c"})

    def test_an_archive_of_something_else_is_refused(self):
        self.fetch({"https://a/a.tar": b"of a", "https://a/b.tar": b"of b"})
        out = self.place / "out.tar"
        sources.pack(self.place / "files", out, self.lock, "2.0.0")
        more = copy.deepcopy(self.lock)
        more["sources"].append(source("c", b"of c"))
        with self.assertRaisesRegex(Refused, "isn't that of these images"):
            sources.verify(out, more, "2.0.0")
        with self.assertRaises(Refused):
            sources.verify(out, self.lock, "2.0.1")
        out.write_bytes(out.read_bytes().replace(b"of b", b"of x"))
        with self.assertRaisesRegex(Refused, "damaged"):
            sources.verify(out, self.lock, "2.0.0")


class Archives(unittest.TestCase):
    """What the archives of Debian and Alpine answer."""

    def test_a_description_lists_its_files_with_checksums(self):
        digest = "a" * 64
        dsc = f"Format: 3.0\nChecksums-Sha1:\n bb 3 x\nChecksums-Sha256:\n {digest} 12 x.tar.xz\nFiles:\n c 1 x\n"
        self.assertEqual(sources.described(dsc.encode()), {"x.tar.xz": [12, f"sha256:{digest}"]})
        with self.assertRaises(Refused):
            sources.described(b"Format: 3.0\n")

    def test_nginx_comes_from_its_own_page(self):
        with mock.patch.object(sources, "get", lambda url: url.encode()):
            part = sources.from_nginx({"name": "nginx", "version": "1.30.0-r1"})[0]
        self.assertEqual((part["at"], list(part["files"])), ([sources.NGINX], ["nginx-1.30.0.tar.gz"]))
        with self.assertRaisesRegex(Refused, "nobody has said"):
            sources.from_nginx({"name": "nginx-module-njs", "version": "1.30.0.0.9.6-r1"})


if __name__ == "__main__":
    unittest.main()
