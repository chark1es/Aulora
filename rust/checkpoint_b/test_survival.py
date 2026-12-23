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
BOUNDARIES = ("after-begin", "during-collection", "after-collection", "after-verdict",
              "after-state")
RUN = Run("mac", "windows", 1)


def contents(case):
    files = synthetic.files(250 if case == "slow" else 40)
    if case == "trailing":
        at = synthetic.entry(1005)
        files["theo"] += [f"conversion,1000,{at},{at},{at}", f"submit,1000,{at}"]
    return files


def doom(here):
    if os.environ["BOUNDARY"] == here:
        os._exit(9)


class Measurement:
    """In place of the real attempt: writes what one would have collected."""

    def __init__(self, control, run, directory, settings, inject=False):
        self.directory = directory

    async def execute(self):
        record = json.loads((self.directory / "record.json").read_text())
        doom("after-begin")
        synthetic.write(self.directory, contents(os.environ["CASE"]), ("phase", "sending"),
                        {**synthetic.RECORD, **{"kind": record["kind"]}})
        doom("during-collection")
        for event in ("drained", "collected"):
            evidence.add(self.directory, event)
        doom("after-collection")


def session(base):
    args = SimpleNamespace(rehearsal=False, practice=False, session=base, repaired=None,
                           bind="127.0.0.1", inject_failure=None, runs=None)
    built = coordinator.Session(args)
    built.control = Control(Pairing(), harness.revision(), SLOTS)
    for desk in built.control.desks.values():
        desk.record = {"substitutions": []}
    built.root.mkdir(parents=True, exist_ok=True)
    built.load_schedule([RUN])
    return built


def coordinate(base):
    built = session(Path(base))
    coordinator.Attempt = Measurement
    write = judge.write_atomic

    def doomed_write(path, data):
        write(path, data)
        if path.name == "verdict.json":
            doom("after-verdict")

    judge.write_atomic = doomed_write
    finish = built.schedule.finish

    def doomed_finish(run, record):
        finish(run, record)
        doom("after-state")

    built.schedule.finish = doomed_finish
    asyncio.run(built.run_one(RUN, 1))


class Survival(unittest.TestCase):
    def restarted(self, case, boundary):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        base = Path(temporary.name) / "session"
        result = procs.run([sys.executable, "-B", "-m", "checkpoint_b.test_survival", base],
                           cwd=harness.RUST, env=dict(os.environ, CASE=case, BOUNDARY=boundary),
                           capture_output=True, text=True)
        self.assertEqual(result.returncode, 9, result.stderr)
        state = Schedule.load(base / "state.json", harness.revision(), "real", [RUN])
        return state.attempts(RUN)[0]

    def test_a_written_verdict_is_authoritative(self):
        for case, status in CASES.items():
            for boundary in ("after-verdict", "after-state"):
                with self.subTest(case, boundary=boundary):
                    self.assertEqual(self.restarted(case, boundary)["status"], status)

    def test_without_a_verdict_only_a_fault_survives_and_the_owner_is_told(self):
        for boundary in ("after-begin", "during-collection", "after-collection"):
            with self.subTest(boundary):
                entry = self.restarted("clean", boundary)
                self.assertEqual(entry["status"], "invalid")
                self.assertIn("owner must review", entry["owner_review"])

    def test_a_slow_run_killed_before_its_verdict_stays_failed(self):
        entry = self.restarted("slow", "after-collection")
        self.assertTrue(entry["owner_review"])
        self.assertEqual(entry["status"], "failed")
        self.assertGreater(entry["p95_ms_including_error"], 200)


if __name__ == "__main__":
    coordinate(sys.argv[1])
