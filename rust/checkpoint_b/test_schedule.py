"""Scheduling, resume and the single rerun."""
import tempfile
import unittest
from pathlib import Path

from .config import SLOTS, schedule_runs
from .schedule import Escalation, Schedule


class Plan(unittest.TestCase):
    def test_six_directions_three_times_with_the_third_desktop_observing(self):
        runs = schedule_runs()
        self.assertEqual(len(runs), 18)
        self.assertEqual(len({run.id for run in runs}), 18)
        self.assertEqual(len({(run.sender, run.receiver) for run in runs}), 6)
        for run in runs:
            self.assertEqual({run.role(slot) for slot in SLOTS}, {"sender", "receiver", "observer"})

    def test_a_pair_matches_the_reference_reducers_member_order(self):
        forward, reverse = schedule_runs()[:2]
        self.assertEqual(reverse, forward.reverse())
        self.assertEqual(forward.member(forward.sender), "mira")
        self.assertEqual(reverse.member(reverse.sender), "theo")
        self.assertEqual(forward.member(forward.sender), reverse.member(reverse.receiver))


class Resume(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.path = Path(directory.name) / "state.json"

    def load(self, commit="a" * 40, kind="real"):
        return Schedule.load(self.path, commit, kind)

    def finish_next(self, schedule, status, note=None):
        run, _ = schedule.next()
        schedule.begin(run, note)
        schedule.finish(run, {"status": status, "reason": "reason",
                              "p95_ms_including_error": None})
        return run

    def test_finished_runs_are_skipped_after_a_restart_and_never_repeated(self):
        first = self.finish_next(self.load(), "passed")
        second = self.finish_next(self.load(), "failed")
        schedule = self.load()
        self.assertNotIn(schedule.next()[0], (first, second))
        for run in (first, second):
            with self.assertRaises(ValueError):
                schedule.begin(run, "again")

    def test_a_failed_run_is_final(self):
        schedule = self.load()
        first = self.finish_next(schedule, "failed")
        self.assertEqual(schedule.status(first), "failed")
        self.assertNotEqual(schedule.next()[0], first)

    def test_a_killed_attempt_is_kept_and_needs_one_repair_note(self):
        schedule = self.load()
        run, _ = schedule.next()
        schedule.begin(run)
        resumed = self.load()
        self.assertEqual(resumed.next(), (run, 2))
        self.assertIn("interrupted", resumed.attempts(run)[0]["reason"])
        with self.assertRaisesRegex(ValueError, "--repaired"):
            resumed.begin(run)
        self.assertEqual(resumed.begin(run, "reseated the cable"), f"{run.id}-a2")
        self.assertEqual(len(resumed.attempts(run)), 2)

    def test_a_second_invalid_attempt_stops_the_session(self):
        schedule = self.load()
        run = self.finish_next(schedule, "invalid")
        self.finish_next(schedule, "invalid", "repair")
        with self.assertRaisesRegex(Escalation, run.id):
            self.load().next()

    def test_another_build_or_kind_cannot_reuse_the_session(self):
        self.load()
        with self.assertRaises(ValueError):
            self.load(commit="b" * 40)
        with self.assertRaisesRegex(ValueError, "real session"):
            self.load(kind="practice")


if __name__ == "__main__":
    unittest.main()
