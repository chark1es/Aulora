import json
import subprocess
from hashlib import sha256
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase

from archive import archive, archive_setup, register, report, row
from attempts import capture_digest, describe
from spans import SENDERS, TREE

CLEAN = {"attempts": 1100, "p95_ms_including_error": 90.5,
         "contention": {"warned": False, "contended": False, "instrumentation_ready": True}}
CONTENDED = CLEAN | {"contention": CLEAN["contention"] | {"contended": True}}


def attempt(directory, number, *, traces=("mira.csv", "theo.csv"), counts=None, failure=None, gate=True):
    out = directory / str(number)
    out.mkdir(parents=True)
    (out / "cargo.json").write_text("{}\n")
    if gate:
        (out / "gate.json").write_text(json.dumps({"samples": [number]}))
    for name in traces:
        (out / name).write_text(f"{directory.name},{number},{name}\n")
    if counts:
        (out / "report.json").write_text(json.dumps(counts))
        (out / "build.json").write_text("{}\n")
    if failure:
        (out / "failure.txt").write_text(failure + "\n")
    return out


class Archive(TestCase):
    def setUp(self):
        directory = TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name) / "rust"
        self.root.mkdir()

    def names(self, path):
        return {entry.name for entry in path.iterdir()}

    def test_a_complete_trial_keeps_its_ledger_row_and_capture(self):
        out = attempt(self.root / "mira", 1, counts=CONTENDED)
        archive(out, self.root / "archived" / "1")
        dest = self.root / "archived" / "1"
        self.assertEqual(self.names(dest), {"build.json", "cargo.json", "gate.json", "report.json", "traces.zip"})
        self.assertEqual(describe(dest), describe(out))
        self.assertEqual(capture_digest(dest), capture_digest(out))

    def test_a_failure_after_admission_lists_its_traces(self):
        out = attempt(self.root / "mira", 2, failure="ExceptionGroup")
        dest = self.root / "archived" / "2"
        archive(out, dest)
        self.assertEqual(json.loads((dest / "traces.json").read_text()),
                         {path.name: sha256(path.read_bytes()).hexdigest() for path in out.glob("*.csv")})
        self.assertEqual(describe(dest), describe(out))

    def test_a_rejection_at_the_gate_has_no_traces(self):
        out = attempt(self.root / "mira", 1, traces=(), failure="HostBusy")
        dest = self.root / "archived" / "1"
        archive(out, dest)
        self.assertEqual(self.names(dest), {"cargo.json", "gate.json", "failure.txt"})

    def test_a_setup_failure_is_registered_as_one(self):
        out = attempt(self.root / "mira", 1, traces=(), failure="RuntimeError", gate=False)
        self.assertTrue(row(out)["setup"])
        archive_setup(out, self.root / "setup" / "1")
        self.assertEqual(self.names(self.root / "setup" / "1"), {"cargo.json", "failure.txt"})
        (out / "mira.csv").write_text("measured\n")
        with self.assertRaisesRegex(ValueError, "invalid setup failure"):
            archive_setup(out, self.root / "setup" / "2")

    def test_an_unknown_file_stops_the_archive(self):
        out = attempt(self.root / "mira", 1, counts=CLEAN)
        (out / "raw-stderr.txt").write_text("a token\n")
        with self.assertRaisesRegex(ValueError, "unexpected files"):
            archive(out, self.root / "archived" / "1")

    def git(self, *args):
        return subprocess.check_output(["git", *args], cwd=self.root, text=True).strip()

    def series(self, counts):
        """An evidence tree with a retained pair, and a finished new series."""
        evidence = self.root / "evidence/m0b"
        old = "a" * 40
        ledger = {old: {}}
        for sender in SENDERS:
            attempt(evidence / "x" / sender, 1, counts=CLEAN).rename(evidence / sender)
            attempt(evidence / "x" / sender, 2, counts=CLEAN).rename(evidence / sender / "moved")
            archive(evidence / sender / "moved", evidence / "supplemental" / old[:8] / sender / "2")
            for path in (evidence / sender / "moved").iterdir():
                path.unlink()
            (evidence / sender / "moved").rmdir()
            ledger[old][sender] = {"retained": 1, TREE: "0" * 40}
        (evidence / "attempts.json").write_text(json.dumps(ledger))
        (self.root / "apps").mkdir()
        (self.root / "apps/main.rs").write_text("fn main() {}\n")
        self.git("init", "-q", "..")
        self.git("add", ".")
        self.git("-c", "user.name=t", "-c", "user.email=t@example.test", "commit", "-qm", "build")
        build = self.git("rev-parse", "HEAD")
        for sender in SENDERS:
            for number, count in enumerate(counts[sender], 1):
                attempt(self.root / "target/m0b" / build / sender, number, counts=count)
        log = self.root / "target/m0b" / build / "operator.log"
        log.write_text("t plan fixed; build b; load 0\nt series finished: mira 3, theo 3\n")
        return evidence, old, build

    def test_a_clean_pair_replaces_the_old_one_and_is_bound_to_its_trees(self):
        evidence, old, build = self.series({"mira": [CONTENDED, CLEAN, CLEAN], "theo": [CLEAN, CLEAN, CLEAN]})
        before = {sender: capture_digest(evidence / sender) for sender in SENDERS}
        trials = register(self.root, build)
        self.assertEqual([trials[sender]["retained"] for sender in SENDERS], [2, 1])
        staged = self.git("write-tree")
        ledger = json.loads((evidence / "attempts.json").read_text())
        for sender in SENDERS:
            self.assertNotIn(TREE, ledger[old][sender])
            self.assertEqual(ledger[build][sender][TREE],
                             self.git("rev-parse", f"{staged}:rust/evidence/m0b/{sender}"))
            archived = evidence / "supplemental" / old[:8] / sender / "1"
            self.assertEqual(capture_digest(archived), before[sender])
        self.assertEqual(self.names(evidence / "supplemental" / build[:8] / "mira"), {"1", "3"})
        self.assertEqual((evidence / "current.txt").read_text(), build + "\n")
        self.assertIn("apps", (evidence / "inputs.txt").read_text())
        self.assertIn("has the retained pair", report(build, trials))

    def test_without_a_pair_every_trial_is_archived_and_the_old_pair_stays(self):
        evidence, old, build = self.series({"mira": [CLEAN] * 3, "theo": [CONTENDED] * 3})
        before = {sender: self.names(evidence / sender) for sender in SENDERS}
        trials = register(self.root, build)
        ledger = json.loads((evidence / "attempts.json").read_text())
        for sender in SENDERS:
            self.assertEqual(self.names(evidence / sender), before[sender])
            self.assertIn(TREE, ledger[old][sender])
            self.assertNotIn(TREE, ledger[build][sender])
            self.assertEqual(self.names(evidence / "supplemental" / build[:8] / sender), {"1", "2", "3"})
        self.assertIn("No qualifying pair", report(build, trials))
        with self.assertRaisesRegex(ValueError, "already registered"):
            register(self.root, build)

    def test_an_unfinished_series_is_refused(self):
        _, _, build = self.series({"mira": [CLEAN] * 3, "theo": [CLEAN] * 3})
        (self.root / "target/m0b" / build / "operator.log").write_text("t plan fixed; build b; load 0\n")
        with self.assertRaisesRegex(ValueError, "did not finish"):
            register(self.root, build)
