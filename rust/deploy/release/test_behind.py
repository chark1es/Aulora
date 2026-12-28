"""Tests of behind.py, without a network."""
import json
import re
import unittest
from unittest import mock

import behind

A, B = "sha256:" + "a" * 64, "sha256:" + "b" * 64


class Behind(unittest.TestCase):
    def test_every_image_that_we_ship_has_a_line(self):
        texts = [(behind.DEPLOY / name).read_text(encoding="utf-8") for name in behind.FILES]
        found = behind.pins(texts)
        self.assertEqual({name for name, _, _ in found}, set(behind.LINES))
        # Each in one version only, also between the two ways to install.
        self.assertEqual(len(found), len(behind.LINES))
        # Nothing with a digest is written in a way that isn't seen here.
        for text in texts:
            seen = len(behind.PIN.findall(text))
            self.assertEqual(seen, len(re.findall(r"^[^#\n]*@sha256:[0-9a-f]{64}", text, re.M)))

    def test_an_image_without_a_line_is_not_forgotten(self):
        with self.assertRaisesRegex(SystemExit, "line of redis:8.0"):
            behind.pins([f"    image: redis:8.0@{A}\n"])
        with self.assertRaisesRegex(SystemExit, "line of nginx:1.31.0-alpine"):
            behind.pins([f"FROM nginx:1.31.0-alpine@{A} AS proxy-base\n"])

    def test_the_newest_is_the_highest_number_of_the_same_line(self):
        tags = [("1.30.9-alpine", A), ("1.30.10-alpine", B), ("1.31.0-alpine", A), ("1.30.11", A),
                ("1.30.12-alpine-slim", A)]
        self.assertEqual(behind.newest("nginx", tags), ("1.30.10-alpine", B))
        self.assertIsNone(behind.newest("nginx", [("1.31.0-alpine", A)]))

    def test_an_image_is_behind_by_its_number_or_its_digest(self):
        asked = []

        def fetch(address, **_):
            asked.append(address)
            return json.dumps({"next": None, "results": [{"name": "17.12", "digest": B}]}).encode(), {}

        with mock.patch.object(behind, "fetch", fetch):
            self.assertIsNone(behind.image(("postgres", "17.12", B)))
            self.assertIn(f"now postgres:17.12@{B}", behind.image(("postgres", "17.11", A)))
            self.assertIn(f"now postgres:17.12@{B}", behind.image(("postgres", "17.12", A)))
            behind.image(("sourcemation/minio", "RELEASE.1-1-1T1-1-1Z-1", A))
        self.assertIn("/library/postgres/tags?", asked[0])
        self.assertTrue(asked[0].endswith("&name=17."), asked[0])
        self.assertTrue(asked[-1].endswith("/sourcemation/minio/tags?page_size=100&ordering=last_updated&name=RELEASE."))

    def test_a_hole_that_was_taken_back_is_none(self):
        self.assertEqual(behind.locked("# one==1\none==1.2 \\\n    --hash=sha256:00\n"), [("one", "1.2")])
        for holes, said in [([], None), ([{"id": "X-1", "withdrawn": "2026-01-01"}], None),
                            ([{"id": "X-2", "withdrawn": None}], "one 1.2 has known holes: X-2")]:
            answer = json.dumps({"vulnerabilities": holes}).encode(), {}
            with mock.patch.object(behind, "fetch", return_value=answer):
                self.assertEqual(behind.package(("one", "1.2")), said)


if __name__ == "__main__":
    unittest.main()
