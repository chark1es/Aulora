"""Kill the coordinator at each write boundary. The result survives the restart.

Run as a script this is the doomed coordinator: the real `Session.run_one`, a
stand-in for the measurement, and `os._exit` at the chosen boundary.
"""
import asyncio
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace

from . import coordinator, evidence, harness, judge, procs, synthetic
from .config import SLOTS, Run
from .control import Control
from .schedule import Schedule
from .security import Pairing

# The measurement each case leaves, and what it means.
CASES = {"clean": "passed", "slow": "failed", "trailing": "invalid"}
RUN = Run("mac", "windows", 1)


def contents(case, run):
    files = synthetic.files(250 if case == "slow" else 40)
    if case == "trailing":
        at = synthetic.entry(1005)
        files["theo"] += [f"conversion,1000,{at},{at},{at}", f"submit,1000,{at}"]
    if run.member(run.sender) == "theo":  # the reverse direction swaps the logs
        files["mira"], files["theo"] = files["theo"], files["mira"]
    return files


def record(run, kind):
    return {**synthetic.RECORD, "kind": kind, "commit": harness.revision(),
            "roles": {slot: run.role(slot) for slot in SLOTS},
            "members": {slot: run.member(slot) for slot in SLOTS}}


def doom(here):
    if os.environ["BOUNDARY"] == here:
        os._exit(9)


class Measurement:
    """In place of the real attempt: writes what one would have collected."""

    def __init__(self, control, run, directory, settings, inject=False):
        self.directory = directory
        self.run = run

    async def execute(self):
        kind = json.loads((self.directory / "record.json").read_text())["kind"]
        synthetic.write(self.directory, contents(os.environ["CASE"], self.run),
                        ("phase", "sending", "drained"), record(self.run, kind))
        doom("before-collected")
        evidence.add(self.directory, "collected")
        doom("after-collection")


def session(base, runs):
    args = SimpleNamespace(rehearsal=False, practice=False, session=base, repaired=None,
                           bind="127.0.0.1", inject_failure=None, runs=None)
    built = coordinator.Session(args)
    built.control = Control(Pairing(), harness.revision(), SLOTS)
    for desk in built.control.desks.values():
        desk.record = {"substitutions": []}
    built.root.mkdir(parents=True, exist_ok=True)
    built.load_schedule(runs)
    return built


def doom_after(target, name, boundary, only=lambda *a: True):
    original = getattr(target, name)

    def doomed(*arguments, **options):
        result = original(*arguments, **options)
        if only(*arguments):
            doom(boundary)
        return result

    setattr(target, name, doomed)


def half_published(pair, kind):
    """run.py --reference writes one report and dies inside the other."""
    (pair[0] / "report.json").write_text(json.dumps(judge.verdict_of(pair[0])["counts"]))
    (pair[1] / "report.json").write_text('{"sender": "th')
    doom("during-publication")


def coordinate(base):
    runs = [RUN, RUN.reverse()]
    built = session(Path(base), runs)
    coordinator.Attempt = Measurement
    doom_after(built.schedule, "begin", "after-begin")
    doom_after(judge, "write_atomic", "after-verdict", lambda p, _: p.name == "verdict.json")
    doom_after(judge, "write_atomic_bytes", "during-derived-copy",
               lambda p, _: p.name == "mira.csv")
    doom_after(built.schedule, "finish", "after-state")
    coordinator.publish_pair = half_published
    for run in runs if os.environ["BOUNDARY"] == "during-publication" else runs[:1]:
        asyncio.run(built.run_one(run, 1))


class Survival(unittest.TestCase):
    def restarted(self, case, boundary):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        base = Path(temporary.name) / "session"
        result = procs.run([sys.executable, "-B", "-m", "checkpoint_b.test_survival", base],
                           cwd=harness.RUST, env=dict(os.environ, CASE=case, BOUNDARY=boundary),
                           capture_output=True, text=True)
        self.assertEqual(result.returncode, 9, result.stderr)
        self.base = base
        state = Schedule.load(base / "state.json", harness.revision(), "real", [RUN])
        return state.attempts(RUN)[0]

    def test_a_written_verdict_is_authoritative(self):
        for case, status in CASES.items():
            for boundary in ("after-verdict", "after-state"):
                with self.subTest(case, boundary=boundary):
                    self.assertEqual(self.restarted(case, boundary)["status"], status)

    def test_without_a_verdict_only_a_fault_survives_and_the_owner_is_told(self):
        for boundary in ("after-begin", "before-collected", "after-collection",
                         "during-derived-copy"):
            with self.subTest(boundary):
                entry = self.restarted("clean", boundary)
                self.assertEqual(entry["status"], "invalid")
                self.assertIn("owner must review", str(entry["owner_review"]))

    def test_a_finished_slow_run_stays_failed_wherever_the_host_died(self):
        for boundary in ("before-collected", "after-collection", "during-derived-copy"):
            with self.subTest(boundary):
                entry = self.restarted("slow", boundary)
                self.assertEqual(entry["status"], "failed")
                self.assertGreater(entry["p95_ms_including_error"], 200)

    def test_a_half_written_publication_is_published_again(self):
        self.restarted("clean", "during-publication")
        built = session(self.base, [RUN, RUN.reverse()])
        self.assertEqual(len(built.unpublished()), 1)

    def test_a_verdict_from_somewhere_else_is_not_trusted(self):
        self.restarted("clean", "after-state")
        path = self.base / "runs/mac-windows-r1-a1/verdict.json"
        written = json.loads(path.read_text())
        for field, value in (("kind", "practice"), ("attempt", "linux-mac-r1-a1"),
                             ("run", "linux-mac-r1"), ("commit", "0" * 40)):
            path.write_text(json.dumps({**written, field: value}))
            with self.subTest(field), self.assertRaisesRegex(SystemExit, "does not belong"):
                Schedule.load(self.base / "state.json", harness.revision(), "real", [RUN])


if __name__ == "__main__":
    coordinate(sys.argv[1])
