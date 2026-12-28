"""Tests of sources.py, with lists of packages that were made up."""
import pathlib
import tempfile
import unittest

import sources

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
        file.write_text(text)

    def test_debian_says_where_the_source_of_each_package_is(self):
        self.put("var/lib/dpkg/status", DEBIAN)
        found = {name: (source, place) for name, _, _, source, place in sources.debian(self.root)}
        self.assertEqual(found, {
            "libc6": ("glibc 2.41-12+deb13u6",
                      "https://snapshot.debian.org/package/glibc/2.41-12%2Bdeb13u6/"),
            "login": ("shadow 1:4.17.4-2", "https://snapshot.debian.org/package/shadow/1%3A4.17.4-2/"),
            "libpq5": ("postgresql-18 18.4-1.pgdg13+1",
                       "https://apt-archive.postgresql.org/pub/repos/apt/pool/main/p/postgresql-18/"),
            "libpqxx": ("libpqxx 7-1.pgdg13+1",
                        "https://apt-archive.postgresql.org/pub/repos/apt/pool/main/libp/libpqxx/"),
        })

    def test_an_image_without_a_package_manager_is_read_too(self):
        self.put("var/lib/dpkg/status.d/libc6", "Package: libc6\nSource: glibc\nVersion: 2.41-12\n")
        self.put("var/lib/dpkg/status.d/libc6.md5sums", "0123  usr/lib/libc.so.6\n")
        self.assertEqual([name for name, *_ in sources.debian(self.root)], ["libc6"])

    def test_alpine_names_the_state_that_it_was_built_from(self):
        self.put("lib/apk/db/installed", ALPINE)
        self.assertEqual(list(sources.alpine(self.root)), [
            ("ssl_client", "1.37.0-r30", "GPL-2.0-only", "busybox", f"{sources.APORTS}{'a1' * 20}"),
            ("nginx-module-njs", "1.30.0.0.9.6-r1", "2-clause BSD-like license", "nginx-module-njs",
             "https://github.com/nginx/pkg-oss/tree/1.30.0-1"),
        ])

    def test_what_has_no_known_source_stops_the_build(self):
        self.put("lib/apk/db/installed", "P:odd\nV:1-r0\nL:GPL-2.0-only\n")
        with self.assertRaisesRegex(sources.Unknown, "odd 1-r0"):
            sources.write("aulora-proxy", self.root, self.root / "out")
        (self.root / "lib/apk/db/installed").unlink()
        with self.assertRaisesRegex(sources.Unknown, "no list"):
            sources.write("aulora-proxy", self.root, self.root / "out")

    def test_the_file_has_everything(self):
        self.put("var/lib/dpkg/status", DEBIAN)
        self.put("usr/local/lib/python3.12/site-packages/numpy-2.5.4.dist-info/METADATA",
                 "Metadata-Version: 2.4\nName: numpy\nVersion: 2.5.4\n"
                 "License-Expression: BSD-3-Clause\n\nLicense: no\n")
        self.put("usr/local/lib/python3.12/site-packages/old-1.dist-info/METADATA",
                 "Metadata-Version: 2.1\nName: old\nVersion: 1\n"
                 "Classifier: License :: OSI Approved :: MIT License\n\nText\n")
        sources.write("aulora-speech", self.root, self.root / "out")
        text = (self.root / "out/packages.txt").read_text()
        for part in ("aulora-speech", "Made up 13", "== Debian: 4", "== Python: 2", "/usr/share/doc/login/copyright",
                     "numpy 2.5.4\n  licence: BSD-3-Clause", "old 1\n  licence: MIT License",
                     "https://pypi.org/project/numpy/2.5.4/#files"):
            self.assertIn(part, text)


if __name__ == "__main__":
    unittest.main()
