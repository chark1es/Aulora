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

    def test_real_signup_unicode_password_verified_by_importer(self):
        fixture, _ = verified()
        user, = [u for u in fixture["accounts"] if u.get("unicodePassword")]
        report = json.loads((HERE.parent / "evidence/m0c/diagnostic/runs.json").read_text())[0]
        restored = {u["id"]: u for u in report["target"]["accounts"]}
        self.assertTrue(restored[user["id"]]["passwordVerified"])

    def test_download_gates_and_stale_membership(self):
        path = HERE.parent / "evidence/m0c/diagnostic/runs.json"
        answers = json.loads(path.read_text())[0]["answers"]
        banned = {r["case"]["group"]: r["allow"] for r in answers if r["case"]["user"] == 81}
        self.assertEqual(banned, {
            "role": True, "override": True, "private": True, "ban": False, "attachment": False,
        })
        downloads = [r for r in answers if r["case"]["group"] == "attachment"]
        pairs = {(r["case"]["user"], r["case"]["resource"]) for r in downloads}
        self.assertEqual(len(pairs), 40)
        for row in downloads:
            self.assertEqual(row["allow"], "denial" not in row["case"])
        self.assertIn((43, 1), pairs)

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

    def test_required_provenance(self):
        path = HERE.parent / "evidence/m0c/diagnostic/runs.json"
        fields = ["binary", "command", "platform", "compiler", "commit", "kernel"]
        cases = [("build", key) for key in fields]
        for section, field in cases + [("clocks", "source"), ("clocks", "target")]:
            report = json.loads(path.read_text())[0]
            del report[section][field]
            with self.assertRaises(ValueError):
                verify_run(report)
            report[section][field] = "invalid"
            with self.assertRaises(ValueError):
                verify_run(report)

    def test_changed_input_probes(self):
        path = HERE.parent / "evidence/m0c/diagnostic/runs.json"
        report = json.loads(path.read_text())[0]
        report["rejectedInput"][1]["cursor"] = 60
        with self.assertRaises(ValueError):
            verify_run(report)
        report["rejectedInput"][1]["cursor"] = 50
        for probe in report["rejectedInput"]:
            probe["events"][0]["input"] = "bad"
        with self.assertRaises(ValueError):
            verify_run(report)


class InventoryTests(unittest.TestCase):
    def test_multiple_bans_without_membership(self):
        from snapshot import AUTH, identities

        bans = [{"_id": key, "userId": "b"} for key in ("old", "new")]
        tables = {
            AUTH + "user": [{"_id": "b", "email": "b@example.test"}],
            AUTH + "account": [{"userId": "b"}],
            AUTH + "twoFactor": [],
            "server": [{"ownerId": "b", "ownerIds": ["b"]}],
            "members": [],
            "bans": bans,
        }
        row, = identities(tables, {"ids": {"test": "b"}})
        self.assertEqual(row["bans"], bans[::-1])
        self.assertFalse(row["member"])
        self.assertEqual(row["roles"], [])
        tables["bans"] = []
        row, = identities(tables, {"ids": {"test": "b"}})
        self.assertFalse(row["member"])
        self.assertEqual(row["bans"], [])
        tables["members"] = [{"userId": "missing"}]
        with self.assertRaises(ValueError):
            list(identities(tables, {"ids": {"test": "b"}}))


if __name__ == "__main__":
    unittest.main()
