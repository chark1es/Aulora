import json
import tempfile
import unittest
from contextlib import redirect_stderr
from hashlib import sha256
from io import StringIO
from pathlib import Path
from unittest.mock import Mock, patch

from fixture import CLOCK, HERE, NOW, canonical, verified
from snapshot import index
from source import Stack, dependencies
from validate import verify_run


class ClockTests(unittest.TestCase):
    def test_mismatch_rewrites_clock_before_verifying_again(self):
        stack = Mock(spec=Stack)
        errors = StringIO()
        with redirect_stderr(errors), patch("source.call", side_effect=[NOW - 2000, NOW + 2]) as probe:
            self.assertEqual(Stack.set_clock(stack, CLOCK), NOW + 2)
        self.assertEqual(stack.compose.call_count, 2)
        self.assertEqual(stack.compose.call_args_list[0], stack.compose.call_args_list[1])
        self.assertEqual(probe.call_count, 2)
        probe.assert_called_with(stack, "clock", timeout=5)
        self.assertIn("retrying clock reset", errors.getvalue())

    def test_wrong_clock_stops_after_one_retry(self):
        stack = Mock(spec=Stack)
        with patch("source.call", return_value=NOW + 3) as probe, redirect_stderr(StringIO()):
            with self.assertRaisesRegex(ValueError, f"after 2 attempts.*{NOW + 3}.*{NOW}"):
                Stack.set_clock(stack, CLOCK)
        self.assertEqual(stack.compose.call_count, 2)
        self.assertEqual(probe.call_count, 2)


class DependencyTests(unittest.TestCase):
    def test_schema_extension_leaves_hardlinked_cache_untouched(self):
        original = "twoFactor: defineTable({\n})"
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp)
            cache = path / "cache.js"
            cache.write_text(original)
            schema = path / "node_modules/@convex-dev/better-auth/dist/component/schema.js"
            schema.parent.mkdir(parents=True)
            schema.hardlink_to(cache)
            dependencies(path)
            self.assertEqual(cache.read_text(), original)
            self.assertIn("lockedUntil", schema.read_text())
            # An unrecognized component layout must stop the run.
            schema.write_text("unrelated")
            with self.assertRaisesRegex(ValueError, "unexpected auth schema"):
                dependencies(path)


class FixtureTests(unittest.TestCase):
    def test_fixture(self):
        fixture, digest = verified()
        self.assertEqual(digest, sha256(canonical(fixture)).hexdigest())
        self.assertEqual(
            len({u["subject"] for u in fixture["accounts"] if "subject" in u}), 40
        )
        self.assertEqual(sum(r["version"] == "1" for r in fixture["files"]), 25)
        self.assertEqual(sum(r["version"] == "1" for r in fixture["bodies"]), 54)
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

    def test_membership_and_deleted_category_overrides(self):
        fixture, _ = verified()
        path = HERE.parent / "evidence/m0c/diagnostic/runs.json"
        report = json.loads(path.read_text())[0]
        users = {u["id"]: u for u in report["target"]["accounts"]}
        decisions = {
            (r["case"]["group"], r["case"]["user"]): r["allow"]
            for r in report["answers"] if r["case"]["group"] != "attachment"
        }
        downloads = {
            (r["case"]["user"], fixture["files"][r["case"]["resource"]]["channel"]):
                (r["allow"], r["case"].get("denial"))
            for r in report["answers"] if r["case"]["group"] == "attachment"
        }
        for actor in range(57, 61):
            self.assertFalse(users[f"user{actor:03}"]["member"])
            self.assertEqual(downloads[actor, "channel"], (False, "Not a member of this workspace"))
        self.assertFalse(decisions["override", 60])
        self.assertEqual(users["user021"]["roles"], [])
        self.assertTrue(decisions["private", 21])
        self.assertEqual(downloads[21, "restricted"], (True, None))
        self.assertTrue(fixture["accounts"][22]["private"])
        self.assertFalse(decisions["private", 23])
        self.assertEqual(downloads[23, "restricted"], (False, "Missing permission"))

    def test_unpruned_ban_is_preserved_and_inactive(self):
        path = HERE.parent / "evidence/m0c/diagnostic/runs.json"
        report = json.loads(path.read_text())[0]
        target = report["target"]
        users = {u["id"]: u for u in target["accounts"]}
        ban, = users["user057"]["bans"]
        self.assertEqual(report["sourceBanTimes"]["user057"], [ban["at"]])
        self.assertLess(ban["expiresAt"], target["clock"])
        self.assertEqual(ban["expiresAt"] - ban["at"], 1000)
        self.assertEqual(users["user059"]["bans"], [])
        answers = [r["allow"] for r in report["answers"]
                   if r["case"]["user"] == 57 and r["case"]["group"] == "ban"]
        self.assertEqual(answers, [True])
        verify_run(report)

    def test_truncated_policy_rejected_even_with_intact_manifest(self):
        from validate import POLICY_COUNTS, validate_payload

        policy = {kind: [{}] * count for kind, count in POLICY_COUNTS.items()}
        data = {"manifest": {"fixture": "fixture", "counts": POLICY_COUNTS},
                "accounts": [{}] * 100, "records": [{}] * 154, "policy": policy}
        validate_payload(data, "fixture")
        for kind, rows in policy.items():
            truncated = policy | {kind: rows[:-1]}
            with self.subTest(kind=kind), self.assertRaisesRegex(ValueError, kind):
                validate_payload(data | {"policy": truncated}, "fixture")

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
            ("target", "recordArrays"),
            ("export", "recordArrays"),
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

    def test_consistently_rewritten_links_fail(self):
        path = HERE.parent / "evidence/m0c/diagnostic/runs.json"
        from snapshot import MESSAGE_ARRAYS, TIMESTAMPS

        for name, field in ([("root", key) for key in MESSAGE_ARRAYS[1:]] +
                            [("body001", "attachmentIds"), ("reply", "replyToId"),
                             ("thread", "threadRootId"), ("notice", "systemTargetId"),
                             ("root", "editedAt"), ("root", "pinnedAt"), ("reply", "deletedAt")]):
            report = json.loads(path.read_text())[0]
            records = report["sourceRecords"]
            logical = "file002" if field == "attachmentIds" else "body001"
            native = records[logical][1]
            if field in TIMESTAMPS:
                logical = native = records[name][2][field] + 1
            elif field in MESSAGE_ARRAYS:
                if field in ("mentionUserIds", "broadcastDirectUserIds", "replyParticipantIds"):
                    logical = "user002"
                    native = report["seedMap"]["ids"][logical]
                logical, native = [logical], [native]
            records[name][2][field] = native
            report["sourceLinks"][name][field] = logical
            digest = sha256(canonical(records)).hexdigest()
            for side in ("target", "export"):
                report[side]["recordArrays"] = digest
            with self.subTest(field=field), self.assertRaisesRegex(ValueError, "source links"):
                verify_run(report)
            report["sourceLinks"] = json.loads(path.read_text())[0]["sourceLinks"]
            with self.subTest(native=field), self.assertRaisesRegex(ValueError, "message records"):
                verify_run(report)

    def test_rewritten_seed_time_and_recomputed_inventory_fail(self):
        report = json.loads((HERE.parent / "evidence/m0c/diagnostic/runs.json").read_text())[0]
        records = report["sourceRecords"]
        for fields in (report["historyTimes"]["root"], report["sourceLinks"]["root"],
                       records["root"][2]):
            fields["editedAt"] += 1000
        digest = sha256(canonical(records)).hexdigest()
        for side in ("target", "export"):
            report[side]["recordArrays"] = digest
        with self.assertRaisesRegex(ValueError, "message timestamp"):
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
