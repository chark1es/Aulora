"""Superseded builds come from history, merges that change no evidence are
skipped, and registered setup failures are checked, not trusted."""
import json
import unittest
from pathlib import Path
from shutil import copytree
from tempfile import TemporaryDirectory

# A module import, so discovery does not run the imported cases twice.
import test_attempts as base


class History(unittest.TestCase):
    """Scripted repositories, with the helpers of the retained-pair tests."""

    OLD, NEW = base.SupersededSeries.OLD, base.SupersededSeries.NEW
    SERIES = base.SupersededSeries.SERIES
    setUp = base.RetainedPair.setUp
    commit = base.RetainedPair.commit
    trees = base.RetainedPair.trees
    verify = base.RetainedPair.verify
    ledger = base.SupersededSeries.ledger
    entry = base.SupersededSeries.entry
    check = base.SupersededSeries.check

    def old_series(self):
        self.commit(self.OLD, **{self.SERIES + "report.json": "p95 120"}, **self.ledger(**{self.OLD: self.entry()}))

    def superseded(self):
        self.commit(self.NEW, **self.ledger(**{self.OLD: self.entry(), self.NEW: self.entry(0)}))

    def test_deleting_a_superseded_entry_with_its_directory_fails(self):
        self.commit(notes="before")
        self.old_series()
        self.superseded()
        self.check()
        self.run("rm", "-rq", "evidence/m0b/supplemental")
        self.commit(**self.ledger(**{self.NEW: self.entry(0)}))
        with self.assertRaisesRegex(ValueError, "aaaaaaaa has no ledger entry"):
            self.check()

    def test_a_build_that_becomes_current_again_fails(self):
        self.commit(notes="before")
        self.old_series()
        self.superseded()
        # Naming the old build current again would reopen its span.
        self.commit(self.OLD, **{self.SERIES + "report.json": "p95 80"},
                    **self.ledger(**{self.OLD: self.entry(p95=[80]), self.NEW: self.entry(0)}))
        with self.assertRaisesRegex(ValueError, "current more than once"):
            self.check(self.OLD)

    def test_a_ledger_entry_that_was_never_current_must_be_pinned(self):
        from spans import verify_superseded

        self.commit(notes="before")
        self.old_series()
        ledger = {self.OLD: self.entry(), "e" * 40: self.entry()}
        with self.assertRaisesRegex(ValueError, "unpinned series without a build span: eeeeeeee"):
            verify_superseded(ledger, self.OLD, True, self.repo)
        verify_superseded(ledger, self.OLD, True, self.repo, pinned={"eeeeeeee"})

    def test_only_the_pinned_late_log_may_join_a_frozen_series(self):
        from spans import verify_superseded

        self.commit(notes="before")
        self.old_series()
        self.superseded()
        log = "xvfb/aaaaaaaa/operator.log"
        self.commit(**{log.replace("/", "__"): "start mira trial 1"})
        blob = self.run("rev-parse", f"HEAD:rust/evidence/m0b/{log}")
        ledger = json.loads((self.report / "attempts.json").read_text())
        with self.assertRaisesRegex(ValueError, "superseded series changed"):
            self.check()
        verify_superseded(ledger, self.NEW, True, self.repo, late={f"evidence/m0b/{log}": blob})
        # A later build that supersedes the next one keeps it admitted.
        later = "e" * 40
        self.commit(later, **self.ledger(**{self.OLD: self.entry(), self.NEW: self.entry(0), later: self.entry(0)}))
        ledger = json.loads((self.report / "attempts.json").read_text())
        verify_superseded(ledger, later, True, self.repo, late={f"evidence/m0b/{log}": blob})
        # Any other content, or a later edit, is still a change.
        self.commit(**{log.replace("/", "__"): "rewritten"})
        with self.assertRaisesRegex(ValueError, "superseded series changed"):
            verify_superseded(ledger, later, True, self.repo, late={f"evidence/m0b/{log}": blob})

    def branch_with_two_builds(self):
        """A base without evidence, then a branch that pairs the old build
        and supersedes it."""
        (self.repo / "README").write_text("base")
        self.run("add", "-A")
        self.run("commit", "-q", "-m", "base")
        self.run("checkout", "-q", "-b", "feature")
        trees = self.commit(self.OLD, mira__report="mira", theo__report="theo")
        old = {sender: {"total": 1, "retained": None, "tree": trees[sender]} for sender in trees}
        self.commit(**{self.SERIES + "report.json": "p95 120"}, **self.ledger(**{self.OLD: old}))
        self.commit(self.NEW, **self.ledger(**{self.OLD: old, self.NEW: self.entry(0)}))
        self.run("checkout", "-q", "main")
        (self.repo / "README").write_text("main moved on")
        self.run("commit", "-qam", "main")
        return trees

    def test_no_ff_merge_onto_a_base_without_current_passes(self):
        trees = self.branch_with_two_builds()
        self.run("merge", "-q", "--no-ff", "--no-edit", "feature")
        self.verify(trees, self.OLD)
        self.check()

    def test_merge_that_also_changes_evidence_on_the_base_is_walked(self):
        trees = self.branch_with_two_builds()
        self.report.mkdir(parents=True)
        (self.report / "notes").write_text("written on main")
        self.run("add", "-A")
        self.run("commit", "-q", "-m", "evidence on main")
        self.run("merge", "-q", "--no-ff", "--no-edit", "feature")
        with self.assertRaisesRegex(ValueError, "current more than once"):
            self.check()
        with self.assertRaisesRegex(ValueError, "outside its build's series"):
            self.verify(trees, self.OLD)


class SetupFailures(unittest.TestCase):
    """The four Xvfb launch failures registered in the 9968cb8c series."""

    def series(self):
        from provenance import REPORT, ROOT

        root = ROOT / REPORT
        ledger = json.loads((root / "attempts.json").read_text())
        revision = next(rev for rev in ledger if rev.startswith("9968cb8c"))
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        dest = Path(tmp.name)
        for path in ("supplemental/9968cb8c/mira", "xvfb/9968cb8c"):
            copytree(root / path, dest / path)
        return dest, revision, ledger

    def test_registered_setup_failures_are_verified(self):
        from provenance import verify_series, verify_setup_logs

        dest, revision, ledger = self.series()
        trials = ledger[revision]["mira"]
        self.assertEqual((trials["completed"], trials["total"]), (6, 8))
        self.assertEqual([row.get("setup") for row in trials["attempts"]], [True, True] + [None] * 6)
        verify_series(dest, revision, "mira", trials, False)
        verify_setup_logs(dest, ledger)
        setup = dest / "xvfb/9968cb8c/mira/2"
        for change, error in ((lambda: (setup / "gate.json").write_text("{}"), "invalid setup failure"),
                              (lambda: (setup / "failure.txt").write_text("HostBusy\n"), "invalid setup failure"),
                              (lambda: (setup / "failure.txt").unlink(), "invalid setup failure"),
                              (lambda: (setup / "cargo.json").write_text(
                                  (setup / "cargo.json").read_text().replace(revision, "f" * 40)),
                               "manifest mismatch")):
            saved = {path.name: path.read_bytes() for path in setup.iterdir()}
            change()
            with self.assertRaisesRegex(ValueError, error):
                verify_series(dest, revision, "mira", trials, False)
            for path in setup.iterdir():
                path.unlink()
            for name, data in saved.items():
                (setup / name).write_bytes(data)
        verify_series(dest, revision, "mira", trials, False)

    def test_classification_follows_the_record_location(self):
        from provenance import verify_series, verify_setup_logs

        dest, revision, ledger = self.series()
        trials = ledger[revision]["mira"]
        # A ledger that drops the setup mark no longer matches its record.
        plain = [{k: v for k, v in row.items() if k not in ("setup", "cargo")} if row.get("setup") else row
                 for row in trials["attempts"]]
        with self.assertRaisesRegex(ValueError, "ledger mismatch"):
            verify_series(dest, revision, "mira", trials | {"attempts": plain}, False)
        # A setup record also numbered among the gated trials is rejected.
        copytree(dest / "xvfb/9968cb8c/mira/1", dest / "xvfb/9968cb8c/mira/3")
        with self.assertRaisesRegex(ValueError, "duplicate trial"):
            verify_series(dest, revision, "mira", trials, False)
        (dest / "xvfb/9968cb8c/mira/3/cargo.json").unlink()
        (dest / "xvfb/9968cb8c/mira/3/failure.txt").unlink()
        (dest / "xvfb/9968cb8c/mira/3").rmdir()
        # The operator's log must record each failed launch.
        log = dest / "xvfb/9968cb8c/operator.log"
        log.write_text("".join(line for line in log.read_text().splitlines(True) if "mira trial 2" not in line))
        with self.assertRaisesRegex(ValueError, "operator log lacks mira 2"):
            verify_setup_logs(dest, ledger)
