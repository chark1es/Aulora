"""The second council round's findings, through the harness's real reducer."""
import json
import tempfile
import time
import unittest
from pathlib import Path

from . import evidence, judge, synthetic, traces

SECOND, MS = synthetic.SECOND, synthetic.MS


def contention(lines):
    """Replace the receiver's "not available" with a starved thread's samples."""
    lines.remove("scheduler-unavailable,macos")
    for n in range(240):
        lines.append(f"scheduler,{n * SECOND // 2},7:1:{n * 50 * MS},-,1.0,8")


def trailing(lines):
    at = synthetic.entry(1005)
    lines += [f"conversion,1000,{at},{at},{at}", f"submit,1000,{at}"]


def edit(lines, prefix, replacement=None):
    at = next(n for n, line in enumerate(lines) if line.startswith(prefix))
    lines[at:at + 1] = [] if replacement is None else [replacement]


class Judged(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.directory = Path(directory.name) / "runs/mac-windows-r1-a1"

    def judge(self, mutate=None, delay=40, events=synthetic.FINISHED, prepare=None):
        contents = synthetic.files(delay)
        if mutate:
            mutate(contents)
        synthetic.write(self.directory, contents, events)
        if prepare:
            prepare(self.directory)
        return judge.decide(self.directory)

    def expect(self, record, status, reason=None):
        self.assertEqual(record["status"], status, record)
        if reason:
            self.assertIn(reason, record["reason"], record)


class EveryComplaint(Judged):
    """Item 1: the order the reducer checks in decides nothing."""

    def test_a_contended_slow_run_is_invalid(self):
        self.expect(self.judge(lambda f: contention(f["theo"]), delay=250), "invalid", "contended")

    def test_a_slow_run_without_its_viewport_row_is_invalid(self):
        record = self.judge(lambda f: edit(f["theo"], "viewport"), delay=250)
        self.expect(record, "invalid")

    def test_a_slow_run_without_scheduler_data_is_invalid(self):
        record = self.judge(lambda f: edit(f["theo"], "scheduler-unavailable"), delay=250)
        self.expect(record, "invalid", "scheduler")


class Data(Judged):
    """Item 2: wrong data is a fault whatever the measurement looks like."""

    def faulty(self, mutate, word):
        def also_unusable(files):
            mutate(files)
            files["theo"].append("disconnect")

        self.expect(self.judge(also_unusable), "failed", word)

    def test_a_wrong_ack_sequence_fails_even_with_clean_files(self):
        def mutate(files):
            files["proxy.csv"] += [f"committed-ack,m0b-v12-0007,7,{synthetic.FIRST}"]
            edit(files["mira"], "ack,m0b-v12-0007", "ack,m0b-v12-0007,9")

        self.expect(self.judge(mutate), "failed", "ack sequence")

    def test_duplicate_ack_wrong_delivery_sequence_and_optimistic_rows(self):
        cases = (
            (lambda f: f["mira"].append("ack,m0b-v12-0007,7"), "duplicate ack"),
            (lambda f: edit(f["theo"], "delivery,m0b-v12-0007",
                            f"delivery,m0b-v12-0007,99,{synthetic.FIRST}"), "delivery sequence"),
            (lambda f: edit(f["mira"], "insert,m0b-v12-0007", "insert,m0b-v12-0007,6,7"),
             "optimistic"),
        )
        for mutate, word in cases:
            with self.subTest(word):
                self.faulty(mutate, word)

    def test_a_missing_insert_in_a_whole_log_fails(self):
        self.faulty(lambda f: edit(f["theo"], "insert,m0b-v12-0007"), "insert")

    def test_missing_rows_in_an_unfinished_log_are_not_a_fault(self):
        def half(files):
            del files["theo"][600:]

        record = self.judge(half, events=("phase", "sending"))
        self.expect(record, "invalid")

    def test_the_original_log_is_checked_too(self):
        def original(directory):
            lines = synthetic.files()["theo"]
            lines.append(next(s for s in lines if s.startswith("delivery,")))
            (directory / "theo.original").write_text("".join(f"{s}\n" for s in lines))

        self.expect(self.judge(prepare=original), "failed", "duplicate delivery")

    def test_an_id_inserted_but_never_painted_follows_the_measurement(self):
        def unpainted(files):
            edit(files["theo"], "visible,1,1,500,")

        self.expect(self.judge(unpainted), "failed")

        def and_contended(files):
            unpainted(files)
            contention(files["theo"])

        self.expect(self.judge(and_contended), "invalid", "contended")


class HostChecks(Judged):
    """Item 3: what hardware.py requires is judged by what it says."""

    def checks(self, message):
        def failed(directory):
            (directory / "host.json").unlink()
            (directory / "hardware-host.stderr").write_text(
                f"Traceback (most recent call last):\nValueError: {message}\n")
            evidence.add(directory, "host-check-failed", "host checks")

        return self.judge(events=("phase", "sending", "drained"), prepare=failed)

    def test_strict_and_unknown_complaints_fail_the_run(self):
        for message in ("missing sends", "wrong attempt count", "wrong dropped set", "novel"):
            with self.subTest(message):
                self.expect(self.checks(message), "failed", message)


class Table(Judged):
    """Item 5."""

    def test_entry_order_is_strict_and_late_calibration_is_the_clocks(self):
        def swapped(files):
            at = next(n for n, s in enumerate(files["mira"]) if s.startswith("entry,m0b-v12-0500"))
            later = next(n for n, s in enumerate(files["mira"])
                         if s.startswith("entry,m0b-v12-0501"))
            mira = files["mira"]
            mira[at], mira[later] = mira[later], mira[at]

        self.expect(self.judge(swapped), "failed", "send order")

        def late_probes(files):
            files["mira"][:] = [s for s in files["mira"] if not s.startswith("probe,")]
            files["mira"] += synthetic.bursts()[80:]

        self.expect(self.judge(late_probes), "invalid")


class CutLine(Judged):
    """Item 6."""

    def test_a_half_written_line_after_a_cut_frame_hides_nothing(self):
        def cut(directory):
            with (directory / "theo").open("a") as log:
                log.write("present,10")

        record = self.judge(lambda f: trailing(f["theo"]), delay=250, prepare=cut)
        self.expect(record, "failed", "latency exceeded")


class Missing(Judged):
    """Item 7."""

    def test_a_presentation_without_a_refresh_period_cannot_pass(self):
        for replacement in ("present,500,{at},0", "present,500,{at},0,0"):
            at = synthetic.entry(500) + 40 * MS
            record = self.judge(lambda f: edit(f["theo"], "present,500,",
                                               replacement.format(at=at)))
            self.expect(record, "invalid", "refresh")

    def test_two_viewport_rows_cannot_pass(self):
        self.expect(self.judge(lambda f: f["theo"].append("viewport,1440,900")), "invalid")

    def test_no_attempt_passes_without_a_valid_record(self):
        for text in ("", "{}", json.dumps({"kind": "real"}), "{"):
            with self.subTest(text):
                record = self.judge(prepare=lambda d: (d / "record.json").write_text(text))
                self.expect(record, "invalid", "record")


class Recovery(Judged):
    """Item 8."""

    def test_a_partial_derived_file_is_regenerated_not_read(self):
        def partial(directory):
            (directory / "latency.csv").write_text("m0b-v12-0001,1,1,")

        self.expect(self.judge(prepare=partial), "passed")
        self.assertEqual(len((self.directory / "latency.csv").read_text().splitlines()), 1000)

    def test_complete_files_decide_without_the_collected_event(self):
        record = self.judge(delay=250, events=("phase", "sending", "drained"))
        self.expect(record, "failed", "latency exceeded")


class Exits(unittest.TestCase):
    """Item 9."""

    def crashed(self, *lines):
        return traces.app_crashed(traces.Log("".join(f"{s}\n" for s in lines).encode()))

    def test_only_an_exit_we_asked_for_is_ours(self):
        sigterm = "subprocess.CalledProcessError: Command '[]' died with <Signals.SIGTERM: 15>."
        sigkill = sigterm.replace("SIGTERM: 15", "SIGKILL: 9")
        code = "subprocess.CalledProcessError: Command '[]' returned non-zero exit status 1."
        self.assertFalse(self.crashed("M0B_RUNNER_STOP", sigterm))
        self.assertFalse(self.crashed("M0B_RUNNER_STOP", "M0B_RUNNER_KILL", sigkill))
        self.assertFalse(self.crashed("M0B_RUNNER_STOP", "M0B_RUNNER_KILL", code),
                         "a forced Windows stop")
        self.assertTrue(self.crashed(sigterm), "nobody asked for this one")
        self.assertTrue(self.crashed(sigkill), "the out of memory killer")
        self.assertTrue(self.crashed("M0B_RUNNER_STOP", code), "it exited badly while stopping")

    def test_a_force_kill_is_unusable(self):
        log = traces.Log(b"viewport,1440,900\nM0B_RUNNER_STOP\nM0B_RUNNER_KILL\n")
        self.assertTrue(any("force" in p for p in traces.environment(log, "1440x900")))


class Parsing(unittest.TestCase):
    def test_a_huge_line_is_read_quickly(self):
        line = "a." * 2_000_000 + "Error"
        started = time.monotonic()
        traces.raised(line + "\n" + "x" * 4_000_000)
        self.assertLess(time.monotonic() - started, 1)


class Precedence(Judged):
    def test_all_eight_combinations(self):
        for fault in (False, True):
            for unusable in (False, True):
                for slow in (False, True):
                    def mutate(files, fault=fault, unusable=unusable):
                        if fault:
                            files["mira"].append("ack,m0b-v12-0007,7")
                        if unusable:
                            contention(files["theo"])

                    expected = ("failed" if fault else "invalid" if unusable
                                else "failed" if slow else "passed")
                    with self.subTest(fault=fault, unusable=unusable, slow=slow):
                        self.expect(self.judge(mutate, delay=250 if slow else 40), expected)


if __name__ == "__main__":
    unittest.main()
