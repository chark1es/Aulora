"""Tests of sources.py, with lists of packages that were made up."""
import json
import pathlib
import re
import tempfile
import unittest

import sources

DEPLOY = pathlib.Path(__file__).resolve().parents[1]

DEBIAN = """\
Package: libc6
Status: install ok installed
Source: glibc
Version: 2.41-12+deb13u6
Description: a library
 with a second line: that is no field

Package: login
Status: install ok installed
Source: shadow (1:4.17.4-2)
Version: 1:4.16.0-2+really2.41-5

Package: gone
Status: deinstall ok config-files
Version: 1

Package: libpq5
Status: install ok installed
Source: postgresql-18
Version: 18.4-1.pgdg13+1

Package: libpqxx
Status: install ok installed
Version: 7-1.pgdg13+1
"""
ALPINE = f"""\
C:Q1made=
P:ssl_client
V:1.37.0-r30
L:GPL-2.0-only
o:busybox
m:Somebody <somebody@alpinelinux.org>
c:{'a1' * 20}
F:usr
R:P
a:0:0:755

P:nginx-module-njs
V:1.30.0.0.9.6-r1
L:2-clause BSD-like license
o:nginx-module-njs
m:NGINX Packaging <nginx-packaging@f5.com>
"""


class Sources(unittest.TestCase):
    def setUp(self):
        place = tempfile.TemporaryDirectory()
        self.addCleanup(place.cleanup)
        self.root = pathlib.Path(place.name) / "image"
        self.put("etc/os-release", 'NAME="Made up"\nPRETTY_NAME="Made up 13"\n')

    def put(self, name, text):
        file = self.root / name
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_text(text, encoding="utf-8")

    def debian(self):
        self.put("var/lib/dpkg/status", DEBIAN)
        self.put("usr/share/doc/libc6/copyright", "The GNU Lesser General Public License\n")
        self.put("usr/share/doc/login/copyright", "License: GPL-2+\n")
        for name in ("libpq5", "libpqxx"):
            self.put(f"usr/share/doc/{name}/copyright", "Everybody may use this.\n")

    def alpine(self, database=ALPINE):
        self.put("lib/apk/db/installed", database)
        self.put("etc/alpine-release", "3.23.4\n")
        self.put("usr/share/licenses/nginx-module-njs/COPYRIGHT", "Everybody may use this.\n")

    def write(self, image="aulora-proxy"):
        sources.write(image, self.root, self.root / "given", self.root / "out")
        return (self.root / "out/packages.txt").read_text(encoding="utf-8")

    def test_debian_says_where_the_source_of_each_package_is(self):
        self.debian()
        rows = list(sources.debian(self.root))
        self.assertEqual({row["name"]: (row["source"], row["number"], row["place"]) for row in rows}, {
            "libc6": ("glibc", "2.41-12+deb13u6", "https://snapshot.debian.org/package/glibc/2.41-12%2Bdeb13u6/"),
            "login": ("shadow", "1:4.17.4-2", "https://snapshot.debian.org/package/shadow/1%3A4.17.4-2/"),
            "libpq5": ("postgresql-18", "18.4-1.pgdg13+1",
                       "https://apt-archive.postgresql.org/pub/repos/apt/pool/main/p/postgresql-18/"),
            "libpqxx": ("libpqxx", "7-1.pgdg13+1",
                        "https://apt-archive.postgresql.org/pub/repos/apt/pool/main/libp/libpqxx/"),
        })
        self.assertEqual([row["name"] for row in rows if row["gpl"]], ["libc6", "login"])

    def test_an_image_without_a_package_manager_is_read_too(self):
        self.put("var/lib/dpkg/status.d/libc6", "Package: libc6\nSource: glibc\nVersion: 2.41-12\n")
        self.put("var/lib/dpkg/status.d/libc6.md5sums", "0123  usr/lib/libc.so.6\n")
        with self.assertRaisesRegex(sources.Unknown, "licence of libc6"):
            list(sources.debian(self.root))
        self.put("usr/share/doc/libc6/copyright", "GPL\n")
        self.assertEqual([row["name"] for row in sources.debian(self.root)], ["libc6"])

    def test_alpine_names_the_state_that_it_was_built_from(self):
        self.alpine()
        busybox, njs = sources.alpine(self.root)
        self.assertEqual((busybox["source"], busybox["commit"], busybox["release"]), ("busybox", "a1" * 20, "v3.23"))
        self.assertEqual(busybox["place"], f"{sources.APORTS}{'a1' * 20}")
        self.assertEqual(njs["place"], "https://github.com/nginx/pkg-oss/tree/1.30.0-1")
        self.assertEqual((busybox["gpl"], njs["gpl"]), (True, False))
        text = self.write()
        self.assertIn("ssl_client 1.37.0-r30\n  licence: GPL-2.0-only\n  text:    common/GPL-2\n", text)
        self.assertIn("  text:    /usr/share/licenses/nginx-module-njs/COPYRIGHT\n", text)

    def test_a_licence_without_its_text_stops_the_build(self):
        name = "P:tiny-libs\nV:1.2-r3\nL:MIT AND LGPL-2.1-or-later\no:tiny\n"
        self.alpine(f"{name}c:{'b2' * 20}\n")
        with self.assertRaisesRegex(sources.Unknown, "alpine/tiny-1.2.txt is missing"):
            self.write()
        # The text of another version isn't good enough.
        self.put("given/tiny-1.1.txt", "MIT")
        with self.assertRaisesRegex(sources.Unknown, "alpine/tiny-1.2.txt is missing"):
            self.write()
        self.put("given/tiny-1.2.txt", "MIT")
        self.assertIn("  text:    common/LGPL-2.1\n  text:    alpine/tiny-1.2.txt\n", self.write())
        self.assertTrue((self.root / "out/alpine/tiny-1.2.txt").is_file())

    def test_what_is_common_or_free_needs_no_text_of_its_own(self):
        for licence, needs in [
            ("GPL-2.0-or-later AND 0BSD AND Public-Domain AND LGPL-2.1-or-later", False),
            ("(Apache-2.0 OR MPL-2.0)", False), ("BSD-3-Clause OR GPL-2.0-or-later", True), ("custom", True),
        ]:
            row = {"name": "tiny", "source": "tiny", "version": "1-r0", "licence": licence}
            if needs:
                with self.assertRaises(sources.Unknown):
                    sources.alpine_texts(self.root, row, self.root)
            else:
                self.assertIsNone(sources.alpine_texts(self.root, row, self.root)[1])
        # Nobody may take this for a text that is missing, nor for the name of a file.
        self.alpine(f"P:zones\nV:1-r0\nL:Public-Domain\no:zones\nc:{'b2' * 20}\n")
        self.assertIn("zones 1-r0\n  licence: Public-Domain\n  text:    none needed\n", self.write())

    def test_what_has_no_known_source_stops_the_build(self):
        self.alpine("P:odd\nV:1-r0\nL:GPL-2.0-only\n")
        with self.assertRaisesRegex(sources.Unknown, "odd 1-r0"):
            self.write()
        (self.root / "lib/apk/db/installed").unlink()
        with self.assertRaisesRegex(sources.Unknown, "no list"):
            self.write()

    def test_python_says_what_its_packages_bring_along(self):
        self.debian()
        place = "usr/local/lib/python3.12/site-packages"
        self.put(f"{place}/numpy-2.5.4.dist-info/METADATA",
                 "Metadata-Version: 2.4\nName: numpy\nVersion: 2.5.4\n"
                 "License-Expression: BSD-3-Clause\n\nLicense: no\n")
        parts = "".join(
            f"Name: {name}\nFiles: numpy.libs/{name}*.so\nDescription: a library\nLicense: {licence}\n  More\n\n"
            for name, licence in [("libquadmath", "LGPL-2.1-or-later"), ("libblas", "BSD"), ("libgone", "GPL-3.0")]
        )
        self.put(f"{place}/numpy-2.5.4.dist-info/licenses/LICENSE.txt", f"Copyright\n\n{parts}")
        for name in ("libquadmath-1.so.0", "libblas-1.so"):
            self.put(f"{place}/numpy.libs/{name}", "")
        self.put(f"{place}/old-1.dist-info/METADATA",
                 "Metadata-Version: 2.1\nName: old\nVersion: 1\n"
                 "Classifier: License :: OSI Approved :: MIT License\n\nText\n")
        text = self.write("aulora-speech")
        for part in ("What aulora-speech contains", "Made up 13", "== Debian: 4", "== Python: 3",
                     "/usr/share/doc/login/copyright", "numpy 2.5.4\n  licence: BSD-3-Clause",
                     "numpy: libquadmath 2.5.4\n  licence: LGPL-2.1-or-later",
                     "old 1\n  licence: MIT License\n  text:    not in the package",
                     "https://pypi.org/project/numpy/2.5.4/#files"):
            self.assertIn(part, text)
        self.assertNotIn("libgone", text)
        rows = json.loads((self.root / "out/packages.json").read_text())
        self.assertEqual({row["name"] for row in rows if row["gpl"]}, {"libc6", "login", "numpy: libquadmath"})
        self.assertEqual({row["image"] for row in rows}, {"aulora-speech"})

    def test_everything_that_the_transcriber_installs_has_a_checksum(self):
        text = (DEPLOY / "speech-requirements.txt").read_text(encoding="utf-8")
        locked = {}
        for entry in re.split(r"\n(?=[a-z])", re.sub(r"^\s*#.*\n", "", text, flags=re.M)):
            found = re.fullmatch(r"([a-z0-9-]+)==(\S+)((?: \\\n    --hash=sha256:[0-9a-f]{64})+)\s*", entry)
            self.assertTrue(found, entry)
            locked[found[1]] = found[2]
        asked = (DEPLOY / "speech-requirements.in").read_text(encoding="utf-8")
        for name, version in re.findall(r"^([A-Za-z0-9_.-]+)(?:\[\w+\])?==(\S+)$", asked, re.M):
            self.assertEqual(locked.get(re.sub(r"[-_.]+", "-", name).lower()), version, name)


if __name__ == "__main__":
    unittest.main()
