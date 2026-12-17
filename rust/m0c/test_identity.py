import json
import unittest
from hashlib import sha256

from fixture import HERE, canonical, verified
from snapshot import index
from validate import verify_run


class FixtureTests(unittest.TestCase):
    def test_fixture(self):
        fixture, digest = verified()
        self.assertEqual(digest, sha256(canonical(fixture)).hexdigest())
        self.assertEqual(
            len({u["subject"] for u in fixture["accounts"] if "subject" in u}), 40
        )
        self.assertEqual(sum(r["version"] == "1" for r in fixture["files"]), 25)
        self.assertEqual(sum(r["version"] == "1" for r in fixture["bodies"]), 50)
        self.assertEqual(len(fixture["cases"]), 200)

    def test_duplicate_account_rejected(self):
        with self.assertRaises(ValueError):
            index([{"id": "a"}, {"id": "a"}], "id")

    def test_tamper_detection(self):
        path = HERE.parent / "evidence/m0c/diagnostic/runs.json"
        for section, key in [
            ("logs", 1),
            ("answers", 0),
            ("rejects", None),
            ("target", "accounts"),
            ("target", "digests"),
            ("target", "policy"),
            ("export", "tag"),
        ]:
            report = json.loads(path.read_text())[0]
            if key is None:
                report[section].append({"index": 0})
            elif section == "answers":
                report[section][key]["source"] += 1000
            elif section == "logs":
                report[section][key][0]["input"] = "0" * 64
            else:
                report[section][key] = []
            with self.assertRaises(ValueError):
                verify_run(report)


if __name__ == "__main__":
    unittest.main()
