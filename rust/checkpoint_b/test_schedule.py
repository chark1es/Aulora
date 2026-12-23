"""Scheduling, resume, the single rerun and the failed or invalid split."""
import tempfile
import unittest
from pathlib import Path

from . import verdict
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

    def load(self, commit="a" * 40, rehearsal=False):
        return Schedule.load(self.path, commit, rehearsal)

    def finish_next(self, schedule, status, note=None):
        run, _ = schedule.next()
        schedule.begin(run, note)
        schedule.finish(run, status, "reason")
        return run

    def test_finished_runs_are_skipped_after_a_restart_and_never_repeated(self):
        first = self.finish_next(self.load(), "passed")
        second = self.finish_next(self.load(), "failed")
        schedule = self.load()
        self.assertNotIn(schedule.next()[0], (first, second))
        for run in (first, second):
            with self.assertRaises(ValueError):
                schedule.begin(run, "again")

    def test_a_high_latency_run_is_final(self):
        schedule = self.load()
        status = verdict.classify("reference latency exceeded 200 ms", True)
        first = self.finish_next(schedule, status)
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
        with self.assertRaises(ValueError):
            self.load(rehearsal=True)


class Verdicts(unittest.TestCase):
    def test_instrumentation_is_invalid_and_product_faults_fail(self):
        for reason in ("instrumentation not ready, combined clock error", "missing probe interval",
                       "trace interrupted", "outside send window"):
            self.assertEqual(verdict.classify(reason, True), "invalid", reason)
        for reason in ("wrong rows", "unauthorized delivery", "missing presentations 3",
                       "reference latency exceeded 200 ms", "something nobody has seen"):
            self.assertEqual(verdict.classify(reason, True), "failed", reason)

    def test_nothing_before_the_first_send_counts_except_a_leak(self):
        self.assertEqual(verdict.classify("Host server exited", False), "invalid")
        self.assertEqual(verdict.classify("observer failed: unauthorized delivery", False), "failed")

    def test_a_lost_machine_is_invalid_and_a_crash_fails(self):
        self.assertEqual(verdict.classify("lost the mac agent", True, "lost"), "invalid")
        self.assertEqual(verdict.classify("the app window was closed", True, "closed"), "invalid")
        self.assertEqual(verdict.classify("app crashed with status 101", True, "crash"), "failed")
        self.assertEqual(verdict.classify("app crashed with status 1", False, "crash"), "invalid")


if __name__ == "__main__":
    unittest.main()
