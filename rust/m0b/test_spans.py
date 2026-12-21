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
        # The copy holds this series alone, so later series' logs are absent.
        verify_setup_logs(dest, {revision: ledger[revision]})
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
            verify_setup_logs(dest, {revision: ledger[revision]})


def complete(number):
    return {"attempt": number, "complete": True, "extra_retries": 0, "p95": 100 + number, "warned": False,
            "contended": True, "ready": True, "gate": "g", "cargo": "c"}


def setup(number, failure="RuntimeError"):
    return {"attempt": number, "complete": False, "failure": failure, "setup": True, "cargo": "c"}


def oplog(build, attempts, finished=True, digests=None):
    """A whole operator log: (sender, number, exit, phase, failure) per
    attempt, with each attempt's capture digest from `digests`, or none."""
    lines = [f"2026-12-24T00:00:00Z plan fixed; build {build}; load 2.00"]
    for sender, number, status, phase, failure in attempts:
        digest = (digests or {}).get((sender, number), "none")
        lines += [f"2026-12-24T00:00:01Z start {sender} trial {number} after 0s wait, load 2.00",
                  f"2026-12-24T00:00:02Z end {sender} trial {number} exit {status}, phase {phase}, "
                  f"failure {failure}, digest {digest}, load 2.00"]
    if finished:
        counts = {s: max((n for t, n, *_ in attempts if t == s), default=0) for s in ("mira", "theo")}
        lines.append(f"2026-12-24T00:00:03Z series finished: mira {counts['mira']}, theo {counts['theo']}")
    return "\n".join(lines) + "\n"


def series(rows):
    from attempts import summarize

    return {sender: summarize(trials) for sender, trials in rows.items()}


class OperatorLog(unittest.TestCase):
    """The operator log and the registered attempts must match both ways."""

    def test_deleting_and_renumbering_logged_setup_failures_fails(self):
        from attempts import describe, summarize
        from provenance import REPORT, ROOT, verify_series, verify_setup_logs

        root = ROOT / REPORT
        ledger = json.loads((root / "attempts.json").read_text())
        revision = next(rev for rev in ledger if rev.startswith("9968cb8c"))
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        dest = Path(tmp.name)
        for path in ("supplemental/9968cb8c/theo", "xvfb/9968cb8c"):
            copytree(root / path, dest / path)
        verify_setup_logs(dest, {revision: ledger[revision]})
        # Drop Theo's two setup failures, renumber trials 3-8 as 1-6 and
        # regenerate the summary. The series is consistent on its own.
        for number in (1, 2):
            for path in (dest / f"xvfb/9968cb8c/theo/{number}").iterdir():
                path.unlink()
            (dest / f"xvfb/9968cb8c/theo/{number}").rmdir()
        (dest / "xvfb/9968cb8c/theo").rmdir()
        trials = dest / "supplemental/9968cb8c/theo"
        for number in range(3, 9):
            (trials / str(number)).rename(trials / str(number - 2))
        theo = summarize([describe(trials / str(n), n) for n in range(1, 7)])
        verify_series(dest, revision, "theo", theo, False)
        tampered = {revision: ledger[revision] | {"theo": theo}}
        # The log still records Theo 1 and 2 as failed launches.
        with self.assertRaisesRegex(ValueError, "operator log disagrees on theo 1"):
            verify_setup_logs(dest, tampered)

    def whole_series(self, rows, attempts):
        """A series with a whole operator log that records the capture
        digest of each complete trial's traces and report."""
        from attempts import capture_digest

        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        dest = Path(tmp.name)
        build = "b" * 40
        digests = {}
        for sender, trials in rows.items():
            for row in filter(lambda row: row["complete"], trials):
                out = dest / f"supplemental/bbbbbbbb/{sender}/{row['attempt']}"
                out.mkdir(parents=True)
                (out / "report.json").write_text(f"{sender} {row['attempt']}")
                (out / "proxy.csv").write_text(f"proxy,{sender},{row['attempt']}")
                digests[sender, row["attempt"]] = capture_digest(out)
        (dest / "xvfb/bbbbbbbb").mkdir(parents=True)
        (dest / "xvfb/bbbbbbbb/operator.log").write_text(oplog(build, attempts, digests=digests))
        return dest, build, {build: series(rows)}

    def test_relabelled_setup_failure_fails(self):
        from provenance import BUILD, verify_setup, verify_setup_logs

        rows = {"mira": [setup(1), complete(2), complete(3)], "theo": [complete(1), complete(2), complete(3)]}
        attempts = [("mira", 1, 1, "setup", "RuntimeError")] + [
            (s, n, 0, "capture", "none") for n in (1, 2, 3) for s in ("mira", "theo") if (s, n) != ("mira", 1)]
        attempts.sort(key=lambda a: (a[1], a[0] != "mira"))
        dest, build, ledger = self.whole_series(rows, attempts)
        verify_setup_logs(dest, ledger)
        # Relabel the record and regenerate its row: the record still passes.
        record = dest / "xvfb/bbbbbbbb/mira/1"
        record.mkdir(parents=True)
        cargo = json.dumps({"commit": build, "command": BUILD, "compiler": "rustc 1.100.0",
                            "binaries": {"aulora-desktop": "a" * 64, "aulora-server": "b" * 64}})
        (record / "cargo.json").write_text(cargo)
        (record / "failure.txt").write_text("OSError\n")
        from hashlib import sha256
        row = setup(1, "OSError") | {"cargo": sha256(cargo.encode()).hexdigest()}
        verify_setup(record, build, row)
        rows["mira"][0] = row
        with self.assertRaisesRegex(ValueError, "operator log disagrees on mira 1"):
            verify_setup_logs(dest, {build: series(rows)})

    def test_fabricated_setup_record_fails(self):
        from provenance import verify_setup_logs

        rows = {"mira": [complete(1), complete(2), complete(3)], "theo": [complete(1), complete(2), complete(3)]}
        attempts = [(s, n, 0, "capture", "none") for n in (1, 2, 3) for s in ("mira", "theo")]
        dest, build, ledger = self.whole_series(rows, attempts)
        verify_setup_logs(dest, ledger)
        # A setup failure that never ran, registered after the logged ones.
        record = dest / "xvfb/bbbbbbbb/mira/4"
        record.mkdir(parents=True)
        (record / "cargo.json").write_text("{}")
        (record / "failure.txt").write_text("RuntimeError\n")
        rows["mira"].append(setup(4))
        with self.assertRaisesRegex(ValueError, "operator log lacks mira 4"):
            verify_setup_logs(dest, {build: series(rows)})
        # Logging it after the operator's count does not help.
        log = dest / "xvfb/bbbbbbbb/operator.log"
        log.write_text(log.read_text() + "2026-12-24T00:00:04Z start mira trial 4 after 0s wait, load 2.00\n"
                       "2026-12-24T00:00:05Z end mira trial 4 exit 1, phase setup, failure RuntimeError, digest none, "
                       "load 2.00\n")
        with self.assertRaisesRegex(ValueError, "continues past its series"):
            verify_setup_logs(dest, {build: series(rows)})

    def test_measured_trial_logged_as_complete_cannot_become_setup(self):
        from provenance import verify_setup_logs

        rows = {"mira": [complete(1), complete(2), complete(3)], "theo": [complete(1), complete(2), complete(3)]}
        attempts = [(s, n, 0, "capture", "none") for n in (1, 2, 3) for s in ("mira", "theo")]
        dest, build, _ = self.whole_series(rows, attempts)
        rows["mira"][1] = setup(2)
        with self.assertRaisesRegex(ValueError, "operator log disagrees on mira 2"):
            verify_setup_logs(dest, {build: series(rows)})

    def test_a_whole_log_is_required_from_now_on(self):
        from provenance import verify_setup_logs

        rows = {"mira": [complete(1)], "theo": [complete(1)]}
        dest, build, ledger = self.whole_series(rows, [("mira", 1, 0, "capture", "none"),
                                                       ("theo", 1, 0, "capture", "none")])
        verify_setup_logs(dest, ledger)
        (dest / "xvfb/bbbbbbbb/operator.log").unlink()
        (dest / "xvfb/bbbbbbbb").rmdir()
        with self.assertRaisesRegex(ValueError, "missing operator log for bbbbbbbb"):
            verify_setup_logs(dest, ledger)


class SeriesHistory(History):
    """A current series is append-only, and a setup path never held a
    measured trial."""

    BUILD = "b" * 40
    TRIAL = "supplemental__bbbbbbbb__{}__{}__{}"
    RECORD = "xvfb__bbbbbbbb__{}__{}__{}"
    LOG = "xvfb__bbbbbbbb__operator.log"

    def trial(self, sender, number):
        return {self.TRIAL.format(sender, number, name): f"{sender} {number} {name}"
                for name in ("gate.json", "build.json", "report.json", "traces.zip")}

    def record(self, sender, number):
        return {self.RECORD.format(sender, number, name): f"{sender} {number} {name}"
                for name in ("cargo.json", "failure.txt")}

    def files(self, rows, attempts, finished=True):
        return {self.LOG: oplog(self.BUILD, attempts, finished), "attempts.json": json.dumps({self.BUILD: rows})}

    def history(self):
        from provenance import verify_series_history

        verify_series_history(True, self.repo)

    def begin(self):
        """Mira 1-2 and Theo 1 measured, Theo 2 failed at setup."""
        self.commit(notes="before")
        rows = {"mira": {"attempts": [complete(1), complete(2)]}, "theo": {"attempts": [complete(1), setup(2)]}}
        attempts = [("mira", 1, 0, "capture", "none"), ("theo", 1, 0, "capture", "none"),
                    ("mira", 2, 0, "capture", "none"), ("theo", 2, 1, "setup", "RuntimeError")]
        self.commit(self.BUILD, **self.trial("mira", 1), **self.trial("mira", 2), **self.trial("theo", 1),
                    **self.record("theo", 2), **self.files(rows, attempts, finished=False))
        self.history()
        return rows, attempts

    def test_legitimate_append_passes(self):
        rows, attempts = self.begin()
        rows["mira"]["attempts"].append(complete(3))
        rows["theo"]["attempts"].append(complete(3))
        attempts += [("mira", 3, 0, "capture", "none"), ("theo", 3, 0, "capture", "none")]
        self.commit(**self.trial("mira", 3), **self.trial("theo", 3), **self.files(rows, attempts))
        self.commit(notes="after the series")
        self.history()

    def test_moved_measured_trial_fails(self):
        rows, attempts = self.begin()
        # Mira 2 moves to a setup path stripped of its gate, report and
        # traces, with a consistent row and a rewritten log.
        self.run("rm", "-rq", "evidence/m0b/supplemental/bbbbbbbb/mira/2")
        rows["mira"]["attempts"][1] = setup(2)
        attempts[2] = ("mira", 2, 1, "setup", "RuntimeError")
        self.commit(**self.record("mira", 2), **self.files(rows, attempts, finished=False))
        with self.assertRaisesRegex(ValueError, "changed inside its build's span: bbbbbbbb"):
            self.history()

    def test_measured_files_on_a_setup_path_fail_even_after_removal(self):
        rows, attempts = self.begin()
        # A new attempt first committed with its gate and report on a setup
        # path, then stripped in a later commit.
        rows["mira"]["attempts"].append(setup(3))
        attempts.append(("mira", 3, 1, "setup", "RuntimeError"))
        measured = {self.RECORD.format("mira", 3, name): name for name in ("gate.json", "report.json")}
        self.commit(**self.record("mira", 3), **measured, **self.files(rows, attempts, finished=False))
        with self.assertRaisesRegex(ValueError, "setup record held measured files: bbbbbbbb"):
            self.history()
        self.run("rm", "-q", "evidence/m0b/xvfb/bbbbbbbb/mira/3/gate.json", "evidence/m0b/xvfb/bbbbbbbb/mira/3/report.json")
        self.commit()
        with self.assertRaisesRegex(ValueError, "bbbbbbbb"):
            self.history()

    def test_fabricated_setup_record_inserted_in_history_fails(self):
        rows, attempts = self.begin()
        # A setup failure inserted before the committed Mira 2, renumbering it.
        self.run("mv", "evidence/m0b/supplemental/bbbbbbbb/mira/2", "evidence/m0b/supplemental/bbbbbbbb/mira/3")
        rows["mira"]["attempts"] = [complete(1), setup(2), complete(3)]
        attempts = attempts[:2] + [("mira", 2, 1, "setup", "RuntimeError"), ("theo", 2, 1, "setup", "RuntimeError"),
                                   ("mira", 3, 0, "capture", "none")]
        self.commit(**self.record("mira", 2), **self.files(rows, attempts, finished=False))
        with self.assertRaisesRegex(ValueError, "changed inside its build's span: bbbbbbbb"):
            self.history()

    def test_edited_setup_record_fails(self):
        self.begin()
        self.commit(**{self.RECORD.format("theo", 2, "failure.txt"): "OSError\n"})
        with self.assertRaisesRegex(ValueError, "changed inside its build's span: bbbbbbbb"):
            self.history()
