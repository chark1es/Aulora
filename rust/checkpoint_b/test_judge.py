"""Precedence, through the harness's own reducer on a complete synthetic attempt."""
import tempfile
import unittest
from pathlib import Path

from . import evidence, judge, synthetic
from .schedule import interrupted


def trailing(lines):
    """A frame begun after everything was on screen, with no feedback."""
    at = synthetic.entry(1005)
    lines += [f"conversion,1000,{at},{at},{at}", f"submit,1000,{at}"]


def drop(lines, prefix):
    lines.remove(next(line for line in lines if line.startswith(prefix)))


def change(lines, prefix, replacement):
    lines[lines.index(next(line for line in lines if line.startswith(prefix)))] = replacement


class Judged(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.directory = Path(directory.name) / "attempt"

    def judge(self, mutate=None, delay=40, events=synthetic.FINISHED, extra=()):
        contents = synthetic.files(delay)
        if mutate:
            mutate(contents)
        synthetic.write(self.directory, contents, events)
        for event, reason in extra:
            evidence.add(self.directory, event, reason)
        return judge.decide(self.directory)

    def expect(self, record, status, reason):
        self.assertEqual(record["status"], status, record)
        if reason:
            self.assertIn(reason, record["reason"], record)


class Order(Judged):
    def test_a_clean_attempt_passes_with_its_latency(self):
        record = self.judge()
        self.expect(record, "passed", None)
        self.assertAlmostEqual(record["p95_ms_including_error"], 40, delta=2)

    def test_over_the_limit_fails(self):
        self.expect(self.judge(delay=250), "failed", "latency exceeded")

    def test_a_frame_our_stop_cut_is_invalid_and_still_reports_latency(self):
        record = self.judge(lambda f: trailing(f["theo"]))
        self.expect(record, "invalid", "the runner stopped the app")
        self.assertAlmostEqual(record["p95_ms_including_error"], 40, delta=2)

    def test_a_cut_frame_does_not_excuse_a_slow_run(self):
        record = self.judge(lambda f: trailing(f["theo"]), delay=250)
        self.expect(record, "failed", "latency exceeded")

    def test_a_cut_frame_on_one_desktop_hides_nothing_on_the_other(self):
        def mutate(files):
            trailing(files["theo"])
            files["mira"].insert(10, next(s for s in files["mira"] if s.startswith("delivery,")))

        self.expect(self.judge(mutate), "failed", "duplicate delivery")

    def test_an_unusable_measurement_is_not_judged_on_latency(self):
        def slower_display(files):
            files["theo"][:] = [s.replace(",0,16666667", ",0,8333333") for s in files["theo"]]

        record = self.judge(slower_display, delay=250)
        self.expect(record, "invalid", "60 Hz")
        self.assertGreater(record["p95_ms_including_error"], 200)

    def test_a_correctness_fault_stands_over_any_measurement_problem(self):
        def mutate(files):
            files["theo"].append("disconnect")
            files["proxy.csv"].append("reject,-,changed retry,5")

        record = self.judge(mutate, extra=[(evidence.UNUSABLE, "lost the linux agent"),
                                           (evidence.CLEANUP, "drop database failed")])
        self.expect(record, "failed", "changed retry")
        self.assertIn("drop database failed", record["cleanup"])

    def test_an_observed_crash_stands_and_cleanup_never_replaces_it(self):
        record = self.judge(events=("phase", "sending"),
                            extra=[(evidence.FAULT, "windows: app crashed (status 101): boom"),
                                   (evidence.UNUSABLE, "lost the mac agent")])
        self.expect(record, "failed", "app crashed")


class Measurement(Judged):
    def test_no_whole_burst_after_the_last_presentation_is_invalid(self):
        def mutate(files):
            last = synthetic.entry(999) + 40 * synthetic.MS
            files["theo"][:] = [s for s in files["theo"] if not (
                s.startswith("probe,") and int(s.split(",")[3]) > last)]

        self.expect(self.judge(mutate), "invalid", "no whole probe burst")

    def test_wrong_window_and_cut_line_are_invalid(self):
        record = self.judge(lambda f: change(f["theo"], "viewport", "viewport,1280,800"))
        self.expect(record, "invalid", None)
        self.assertTrue(any("1280x800" in reason for reason in record["unusable"]))

    def test_the_reducers_instrumentation_messages_are_invalid(self):
        def no_probes(files):
            files["theo"][:] = [s for s in files["theo"] if not s.startswith("probe,50,")]

        self.expect(self.judge(no_probes), "invalid", "invalid probe")


class Product(Judged):
    def test_a_frame_without_feedback_mid_run_fails(self):
        record = self.judge(lambda f: drop(f["theo"], "present,500,"))
        self.expect(record, "failed", "missing or ambiguous presentation")

    def test_an_id_never_presented_fails(self):
        def mutate(files):
            change(files["theo"], "present,500,", "discard,500")

        self.expect(self.judge(mutate), "failed", "never presented")

    def test_a_missing_delivery_after_the_drain_fails(self):
        self.expect(self.judge(lambda f: drop(f["theo"], "delivery,m0b-v12-0500")),
                    "failed", None)

    def test_a_malformed_product_record_is_the_reducers_judgement(self):
        record = self.judge(lambda f: change(f["theo"], "present,500,",
                                             "present,500,abc,0,16666667"))
        self.expect(record, "failed", None)

    def test_a_workload_driver_error_is_the_apps_fault(self):
        record = self.judge(lambda f: f["mira"].append("driver-error,journal full"),
                            events=("phase", "sending"))
        self.expect(record, "failed", "driver-error")

    def test_a_crash_just_before_our_stop_is_read_from_the_log(self):
        line = ("subprocess.CalledProcessError: Command '[...]' returned non-zero exit "
                "status 101.")
        self.expect(self.judge(lambda f: f["theo"].append(line)), "failed", "app crashed")

    def test_our_own_stop_and_a_panicking_thread_are_not_a_crash(self):
        lines = ["thread 'probe' panicked at evidence.rs: probe failed", "M0B_RUNNER_STOP",
                 "subprocess.CalledProcessError: Command '[...]' died with <Signals.SIGTERM: 15>."]
        self.expect(self.judge(lambda f: f["theo"].extend(lines)), "passed", None)

    def test_an_unrecognised_complaint_after_sending_fails(self):
        def mutate(files):
            files["observer.csv"][:] = files["observer.csv"][:-1]
            files["mira"][:] = [s for s in files["mira"] if not s.startswith("ack,m0b-v12-0007")]

        self.expect(self.judge(mutate), "failed", None)


class Interrupted(Judged):
    def test_an_interrupted_attempt_never_passes_and_is_flagged(self):
        synthetic.write(self.directory)  # complete and clean, but no verdict
        record = interrupted(self.directory)
        self.expect(record, "invalid", "interrupted")
        self.assertIn("owner must review", record["owner_review"])

    def test_a_fault_found_in_what_was_collected_stays_failed(self):
        synthetic.write(self.directory, events=("phase", "sending"))
        (self.directory / "proxy.csv").write_text("reject,-,non-idempotent ack,5\n")
        record = interrupted(self.directory)
        self.expect(record, "failed", "non-idempotent ack")
        self.assertTrue(record["owner_review"])


if __name__ == "__main__":
    unittest.main()
