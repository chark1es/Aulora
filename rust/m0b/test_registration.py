"""Registered attempts are bound to what ran: a failure after admission is
logged in the capture phase, each archived capture matches the digest the
operator logged as it ended, and pinned series without a span stay fixed."""
import json
import re
import unittest
from pathlib import Path
from shutil import copytree, rmtree
from tempfile import TemporaryDirectory
from zipfile import ZipFile

# Module imports, so discovery does not run the imported cases twice.
import test_spans as base


def gated(out, gate, failure, traces=False):
    """A gated attempt that failed, with its gate record and Cargo manifest."""
    from attempts import describe
    from provenance import archived_digest

    out.mkdir(parents=True)
    (out / "gate.json").write_text(json.dumps(gate))
    (out / "cargo.json").write_text("{}")
    (out / "failure.txt").write_text(failure + "\n")
    if traces:
        with ZipFile(out / "traces.zip", "w") as archive:
            archive.writestr("backend.csv", "123,clock,456\n")
        (out / "traces.json").write_text(json.dumps(archived_digest(out)))
    return describe(out)


class Admission(unittest.TestCase):
    """The validated gate record, not the failure's name, decides whether a
    gated failure happened at the gate or after admission."""

    def series(self, failed, phase, failure):
        from attempts import capture_digest
        from quiet import SETUP

        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        dest = Path(tmp.name)
        build = "b" * 40
        trial = dest / "supplemental/bbbbbbbb/mira"
        if failed == "admitted":
            gate = SETUP | {"host_cpus": 2, "load1": [1, 1], "samples": [2, 1.2], "elapsed": 10}
            row = gated(trial / "2", gate, failure, traces=True)
        else:
            gate = SETUP | {"host_cpus": 2, "load1": [13] * 31, "samples": [0] * 31, "sampled": 155, "elapsed": 160}
            row = gated(trial / "2", gate, failure)
        rows = {"mira": [base.complete(1), row], "theo": [base.complete(1)]}
        digests = {}
        for sender in ("mira", "theo"):
            out = dest / f"supplemental/bbbbbbbb/{sender}/1"
            out.mkdir(parents=True, exist_ok=True)
            (out / "report.json").write_text(sender)
            digests[sender, 1] = capture_digest(out)
        digests["mira", 2] = capture_digest(trial / "2")
        attempts = [("mira", 1, 0, "capture", "none"), ("theo", 1, 0, "capture", "none"), ("mira", 2, 1, phase, failure)]
        (dest / "xvfb/bbbbbbbb").mkdir(parents=True)
        (dest / "xvfb/bbbbbbbb/operator.log").write_text(base.oplog(build, attempts, digests=digests))
        return dest, {build: base.series(rows)}

    def test_a_timeout_after_admission_is_logged_in_the_capture_phase(self):
        from provenance import verify_setup_logs

        # wait_for or drain_screens timed out after the gate admitted Mira 2.
        verify_setup_logs(*self.series("admitted", "capture", "TimeoutError"))
        verify_setup_logs(*self.series("admitted", "capture", "ViewportOverflow"))
        # The same admitted record cannot be logged as rejected at the gate.
        with self.assertRaisesRegex(ValueError, "operator log disagrees on mira 2"):
            verify_setup_logs(*self.series("admitted", "gate", "TimeoutError"))

    def test_a_gate_rejection_is_logged_in_the_gate_phase(self):
        from provenance import verify_setup_logs

        verify_setup_logs(*self.series("rejected", "gate", "HostBusy"))
        with self.assertRaisesRegex(ValueError, "operator log disagrees on mira 2"):
            verify_setup_logs(*self.series("rejected", "capture", "HostBusy"))
        # A rejection's record must still be a valid rejection.
        with self.assertRaisesRegex(ValueError, "invalid pre-admission failure"):
            verify_setup_logs(*self.series("rejected", "gate", "TimeoutError"))


class CaptureDigests(unittest.TestCase):
    """Astra's swap: in a copy of the 84b9e276 series, replace Mira trial 3
    with trial 4 and regenerate the ledger before registration."""

    def copy(self, prefix, *senders):
        from provenance import REPORT, ROOT

        root = ROOT / REPORT
        ledger = json.loads((root / "attempts.json").read_text())
        revision = next(rev for rev in ledger if rev.startswith("84b9e276"))
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        dest = Path(tmp.name)
        for sender in senders:
            copytree(root / f"supplemental/84b9e276/{sender}", dest / f"supplemental/{prefix}/{sender}")
        return root, dest, revision, ledger[revision]

    @staticmethod
    def swap(trials):
        from attempts import describe, summarize

        rmtree(trials / "3")
        copytree(trials / "4", trials / "3")
        return summarize([describe(trials / str(n), n) for n in range(1, 7)])

    def test_a_capture_swapped_under_its_log_fails(self):
        from attempts import capture_digest
        from provenance import verify_setup_logs

        root, dest, revision, entry = self.copy("cccccccc", "mira", "theo")
        build, trials = "c" * 40, dest / "supplemental/cccccccc"
        original = (root / "xvfb/84b9e276/operator.log").read_text().replace(revision, build)
        (dest / "xvfb/cccccccc").mkdir(parents=True)
        log = dest / "xvfb/cccccccc/operator.log"
        # A new series must log digests. Only the two pinned logs may lack them.
        log.write_text(original)
        with self.assertRaisesRegex(ValueError, "lacks a capture digest at mira 1"):
            verify_setup_logs(dest, {build: entry})

        # The log as series.sh now writes it, each end with its capture digest.
        def ended(match):
            return f"{match[0]}, digest {capture_digest(trials / match[1] / match[2])}"
        log.write_text(re.sub(r"end (mira|theo) trial ([0-9]+) exit 0, phase capture, failure none", ended, original))
        verify_setup_logs(dest, {build: entry})
        mira = self.swap(trials / "mira")
        self.assertNotEqual(mira["median_p95_ms"], entry["mira"]["median_p95_ms"])
        with self.assertRaisesRegex(ValueError, "capture digest differs from the operator log on mira 3"):
            verify_setup_logs(dest, {build: entry | {"mira": mira}})
        # Logging trial 4's digest for trial 3 too repeats a capture.
        text = log.read_text()
        fourth = re.search(r"end mira trial 4 .* digest ([0-9a-f]{64})", text)[1]
        log.write_text(re.sub(r"(end mira trial 3 .* digest )[0-9a-f]{64}", rf"\g<1>{fourth}", text))
        with self.assertRaisesRegex(ValueError, "repeats a mira capture"):
            verify_setup_logs(dest, {build: entry | {"mira": mira}})

    def test_a_duplicate_capture_fails(self):
        from provenance import verify_series

        _, dest, revision, entry = self.copy("84b9e276", "mira")
        verify_series(dest, revision, "mira", entry["mira"], False)
        mira = self.swap(dest / "supplemental/84b9e276/mira")
        with self.assertRaisesRegex(ValueError, "duplicate mira capture in trial 4"):
            verify_series(dest, revision, "mira", mira, False)


class Unspanned(unittest.TestCase):
    """DeepSeek's retrofit of a pinned series that never became current."""

    PINNED = "d" * 40
    OLD, SERIES = base.History.OLD, base.History.SERIES
    setUp = base.History.setUp
    commit = base.History.commit
    trees = base.History.trees
    ledger = base.History.ledger
    entry = base.History.entry

    def pins(self):
        from spans import entry_digest

        tree = self.run("rev-parse", "HEAD:rust/evidence/m0b/supplemental/dddddddd")
        return {"dddddddd": (entry_digest(self.entry(2)), tree)}

    def check(self, pins, history=True):
        from spans import verify_series_history, verify_unspanned

        ledger = json.loads((self.report / "attempts.json").read_text())
        verify_unspanned(ledger, pins, history, self.repo)
        verify_series_history(history, self.repo, unspanned=set(pins))

    def test_a_retrofitted_setup_record_fails(self):
        from spans import verify_series_history, verify_unspanned

        trials = {f"supplemental__dddddddd__mira__{n}__report.json": f"p95 {n}" for n in (1, 2)}
        self.commit(notes="before", **trials, **self.ledger(**{self.PINNED: self.entry(2)}))
        self.commit(self.OLD, **{self.SERIES + "report.json": "p95 120"},
                    **self.ledger(**{self.PINNED: self.entry(2), self.OLD: self.entry()}))
        pins = self.pins()
        self.check(pins)
        # A setup record for Mira 3, a matching setup row, a recomputed
        # summary and a forged operator log. The supplemental tree is unchanged.
        record = {"xvfb__dddddddd__mira__3__cargo.json": "{}", "xvfb__dddddddd__mira__3__failure.txt": "OSError\n",
                  "xvfb__dddddddd__operator.log": f"2026-12-24T00:00:00Z plan fixed; build {self.PINNED}; load 1\n"}
        forged = self.entry(3, attempts=[base.complete(1), base.complete(2), base.setup(3, "OSError")])
        self.commit(**record, **self.ledger(**{self.PINNED: forged, self.OLD: self.entry()}))
        ledger = json.loads((self.report / "attempts.json").read_text())
        with self.assertRaisesRegex(ValueError, "pinned series without a build span changed: dddddddd"):
            verify_unspanned(ledger, pins, True, self.repo)
        with self.assertRaisesRegex(ValueError, "pinned series without a build span changed: dddddddd setup path"):
            verify_series_history(True, self.repo, unspanned=set(pins))
        # With the entry restored, the record at HEAD fails even without history.
        self.commit(**self.ledger(**{self.PINNED: self.entry(2), self.OLD: self.entry()}))
        with self.assertRaisesRegex(ValueError, "pinned series without a build span changed: dddddddd"):
            self.check(pins, history=False)
        # Removing it again does not erase the history.
        self.run("rm", "-rq", "evidence/m0b/xvfb")
        self.commit()
        ledger = json.loads((self.report / "attempts.json").read_text())
        self.check(pins, history=False)
        with self.assertRaisesRegex(ValueError, "pinned series without a build span changed: dddddddd"):
            verify_unspanned(ledger, pins, True, self.repo)
        with self.assertRaisesRegex(ValueError, "dddddddd setup path"):
            verify_series_history(True, self.repo, unspanned=set(pins))

    def test_a_rewritten_pinned_trial_or_entry_fails(self):
        trials = {f"supplemental__dddddddd__mira__{n}__report.json": f"p95 {n}" for n in (1, 2)}
        self.commit(notes="before", **trials, **self.ledger(**{self.PINNED: self.entry(2)}))
        pins = self.pins()
        self.check(pins)
        self.commit(**{"supplemental__dddddddd__mira__2__report.json": "p95 1"})
        with self.assertRaisesRegex(ValueError, "pinned series without a build span changed: dddddddd"):
            self.check(pins)
        self.commit(**{"supplemental__dddddddd__mira__2__report.json": "p95 2"})
        with self.assertRaisesRegex(ValueError, "pinned series without a build span changed: dddddddd"):
            self.check(pins)
        self.check(pins, history=False)
        # A changed entry fails at HEAD alone, without history.
        self.commit(**self.ledger(**{self.PINNED: self.entry(3)}))
        with self.assertRaisesRegex(ValueError, "pinned series without a build span changed: dddddddd"):
            self.check(pins, history=False)


if __name__ == "__main__":
    unittest.main()
