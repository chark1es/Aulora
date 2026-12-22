import math
import random

# Only the reviewed argument-list calls below start processes.
import subprocess  # nosec B404
import sys
import unittest
from collections.abc import Collection, Mapping
from dataclasses import dataclass
from pathlib import Path

import qualify
from presentmon import CaptureError, app_records, record_kind
from qualification_build import CargoArtifacts, NativeRelease
from qualification_capture import NativeSmoke, WindowsJoin
from qualification_input import NativeInput
from qualification_provenance import Provenance
from qualification_records import DIAGNOSTICS, record_cases

# Keep every case discoverable with python -m unittest test_qualification.
__all__ = ["CargoArtifacts", "NativeInput", "NativeRelease", "NativeSmoke", "Provenance", "Reduction", "WindowsJoin"]


@dataclass
class FrameTiming:
    slow: Collection[int] = ()
    slow_ms: float = 25
    stall_ms: int = 0
    stall_at: int = 200
    submissions: Mapping[int, int] | None = None


class Reduction(unittest.TestCase):
    @staticmethod
    def fixture(count=596, start=3_000_000, latency=8_000_000, discards=0, seconds=10,
                missed=(), hz=60, **timing):
        frame = FrameTiming(**timing)
        rows = []
        times = []
        period = round(1e9 / hz)
        stall_slots = math.ceil(frame.stall_ms * hz / 1000)
        # Schedule backwards from display deadlines so a slow paint can
        # start early without overlapping the preceding frame.
        next_start = math.inf
        for i in reversed(range(count)):
            slot = i + round(hz / 10) * (seconds == 10 and i >= 120)
            if i >= frame.stall_at:
                slot += stall_slots
            t = start + latency + slot * period
            ms = 101 if seconds == 10 and i == 120 else frame.slow_ms if i in frame.slow else 1
            times.append(ms)
            submit = min(t - 1000, next_start)
            if frame.submissions and i in frame.submissions:
                submit = frame.submissions[i]
            next_start = submit - round(ms * 1_000_000)
            outcome = f"discard,{i}" if i < discards or i in missed else f"present,{i},{t},0,{period}"
            rows.append(f"render,{i},{ms}\nsubmit,{i},{submit}\n{outcome}")
        p95 = sorted(times)[(95 * count - 1) // 100]
        summary = f"{seconds}s · {count} app render samples · p95 {p95:.3f} ms"
        return "\n".join(["build,debug_assertions=0", f"capture-start,{start}", *reversed(rows), summary, ""])

    @staticmethod
    def reduce(data, *flags, hz=60):
        exe = Path("target/debug/examples/summarize" + (".exe" if sys.platform == "win32" else ""))
        # The built reducer receives test flags and trace data on stdin.
        # nosemgrep: python.lang.security.audit.dangerous-subprocess-use-audit.dangerous-subprocess-use-audit
        return subprocess.run([exe, *flags, str(hz), "0.01"], input=data, capture_output=True, encoding="utf-8")  # nosec B603

    def calibrate(self, data, hz=60):
        return self.reduce(data, "--calibration", hz=hz)

    def qualify(self, data, hz=60):
        return self.reduce(data, "--qualify", hz=hz)

    def test_explicit_mode_and_verdict(self):
        calibration = self.fixture()
        trace = self.fixture(count=18_001, seconds=300)
        marker = "qualification-passed,300s"
        for run in (self.reduce(trace), self.reduce(trace, "--qualify", "--diagnostic"),
                    self.reduce(trace, "--qualify", "--qualify"),
                    self.qualify(calibration), self.calibrate(trace)):
            self.assertNotEqual(run.returncode, 0)
            self.assertNotIn(marker, run.stderr)
        self.assertNotIn(marker, self.calibrate(calibration).stderr)
        diagnostic = self.reduce(trace, "--diagnostic")
        self.assertEqual(diagnostic.returncode, 2, diagnostic.stderr)
        self.assertNotIn(marker, diagnostic.stderr)
        breached = self.reduce(self.fixture(count=18_001, seconds=300, slow=range(10, 18_000, 18)), "--diagnostic")
        self.assertEqual(breached.returncode, 2, breached.stderr)
        self.assertIn("qualification-failed,render p95", breached.stderr)
        self.assertNotIn(marker, breached.stderr)
        run = self.qualify(trace)
        for result in (run, self.qualify(run.stdout)):
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(result.stderr.splitlines().count(marker), 1)

    def test_assertion_report_required_for_qualification(self):
        trace = self.fixture(count=18_001, seconds=300)
        header = "build,debug_assertions=0\n"
        for report in ("", "build,debug_assertions=1\n"):
            data = trace.replace(header, report)
            diagnostic = self.reduce(data, "--diagnostic")
            self.assertEqual(diagnostic.returncode, 2, diagnostic.stderr)
            for source in (data, diagnostic.stdout):
                result = self.qualify(source)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("requires build,debug_assertions=0", result.stderr)
                self.assertNotIn("qualification-passed", result.stderr)
        self.assertNotEqual(self.qualify(header + trace).returncode, 0)
        saved = self.qualify(trace).stdout
        for value in ("1", "", "00"):
            mixed = saved.replace(",0\n", f",{value}\n", 1)
            self.assertNotEqual(self.qualify(mixed).returncode, 0)

    def test_legacy_csv_without_build_report(self):
        current = self.qualify(self.fixture(count=18_001, seconds=300)).stdout
        legacy = "".join(line.rsplit(",", 1)[0] + "\n" for line in current.splitlines())
        diagnostic = self.reduce(legacy, "--diagnostic")
        self.assertEqual(diagnostic.returncode, 2, diagnostic.stderr)
        self.assertIn("DIAGNOSTIC ONLY", diagnostic.stderr)
        self.assertEqual(diagnostic.stdout, current.replace(",0\n", ",\n"))
        for data in (legacy, diagnostic.stdout):
            rejected = self.qualify(data)
            self.assertNotEqual(rejected.returncode, 0)
            self.assertIn("build", rejected.stderr)

    def test_capture_duration(self):
        for count in (594, 720, 780):
            run = self.calibrate(self.fixture(count=count))
            self.assertNotEqual(run.returncode, 0)
            self.assertIn("capture duration", run.stderr)
        # A single in-flight render may cross the tail but never the drain.
        for ms in (2500, 3000):
            trace = self.fixture(stall_at=595, stall_ms=ms)
            if ms == 2500:
                self.assert_passes_replay(trace, self.calibrate)
            else:
                self.assertIn("capture duration", self.calibrate(trace).stderr)

    def test_duplicate_ids(self):
        trace = self.fixture()
        for record in ("render,0,1", "submit,0,10999000", "discard,0", "present,0,11000000,0,16666667"):
            with self.subTest(record=record):
                self.assertNotEqual(self.calibrate(trace + record).returncode, 0)
        saved = self.calibrate(trace).stdout
        self.assertNotEqual(self.calibrate(saved + saved.splitlines()[1]).returncode, 0)

    def test_invalid_render_and_submission(self):
        trace = self.fixture(missed={1})
        saved = self.calibrate(trace).stdout
        for ms in ("0", "-1", "NaN", "inf"):
            for data in (trace.replace("render,1,1\n", f"render,1,{ms}\n"),
                         saved.replace("1,1,27665667,", f"1,{ms},27665667,")):
                with self.subTest(ms=ms):
                    result = self.calibrate(data)
                    self.assertNotEqual(result.returncode, 0)
                    self.assertIn("invalid render duration", result.stderr)
        for ns in ("10999000", "10998999"):
            for data in (trace, saved):
                result = self.calibrate(data.replace("27665667", ns))
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("non-monotonic submission", result.stderr)

    def test_render_interval_including_discards(self):
        trace = self.fixture(missed={1})
        saved = self.calibrate(trace).stdout
        # Frame zero starts between the epoch and capture-start. The next
        # two intervals end at a discard and immediately after it.
        for i, ns, limit in ((0, 10_999_000, "11.499000"), (1, 27_665_667, "17.166667"),
                             (2, 44_332_334, "17.166667")):
            with self.subTest(frame=i):
                self.assert_passes_replay(trace.replace(f"render,{i},1\n", f"render,{i},{limit}\n"),
                                          self.calibrate)
                for ms in (float(limit) + 0.000001, 1000):
                    for data in (trace.replace(f"render,{i},1\n", f"render,{i},{ms:.6f}\n"),
                                 saved.replace(f"{i},1,{ns},", f"{i},{ms:.6f},{ns},")):
                        run = self.calibrate(data)
                        self.assertNotEqual(run.returncode, 0)
                        self.assertIn(f"render exceeds submission interval at frame {i}", run.stderr)

    def test_impossible_render_below_p95_rank(self):
        trace = self.fixture(count=18_001, seconds=300)
        run = self.qualify(trace.replace("render,500,1\n", "render,500,1000\n"))
        self.assertNotEqual(run.returncode, 0)
        self.assertIn("render exceeds submission interval at frame 500", run.stderr)
        self.assertNotIn("qualification-passed", run.stderr)

    def test_raw_clock_render_stall(self):
        # The final paint spans a two-second RAW interval. Allow 500 ppm
        # of drift plus remaining correction and timer tolerance.
        trace = self.fixture(stall_at=595, stall_ms=2000)
        trace = "wp_presentation version 2\npresentation clock 4\n" + trace + "".join(
            f"flags,{i},7\noutput,{i},3\n" for i in range(596))
        self.assert_passes_replay(trace.replace("render,595,1\n", "render,595,2019\n"), self.calibrate)
        bad = trace.replace("render,595,1\n", "render,595,2020\n")
        self.assertIn("render exceeds submission interval", self.calibrate(bad).stderr)

    def test_deliberate_padding_is_out_of_scope(self):
        # The README assumes an honest operator. Adding 20 fast discards
        # inside the window and rewriting the summary can move the nearest rank.
        # At 50 Hz the 17 ms paints fit in successive 20 ms periods.
        def render(slot):
            return 17 if slot < 751 else 1

        failed = self.qualify(self.paced_trace(render, hz=50), hz=50)
        self.assertIn("qualification-failed,render p95", failed.stderr)
        padded = self.paced_trace(render, bursts=range(1000, 1010), discard=True, hz=50)
        self.assert_passes_replay(padded, self.qualify, hz=50)

    def test_app_diagnostics(self):
        self.assert_passes_replay(DIAGNOSTICS + self.fixture(), self.calibrate)

    def compare_records(self, lines):
        # Feed the Rust parser the Python classification, including diagnostics,
        # in one batch. Bytes preserve the exact spelling on Windows.
        corpus = []
        for line in lines:
            try:
                kind = record_kind(line)
            except CaptureError:
                kind = "malformed"
            corpus.append(f"{kind}\t{line}\n")
        toolchain = qualify.pinned_toolchain(qualify.run_native)
        run = qualify.run_cargo(
            [toolchain.cargo, "test", "--locked", "-p", "aulora-ui-gpui", "--example", "summarize",
             "--", "--ignored", "--exact", "tests::shared_records"],
            check=False, input="".join(corpus).encode(), stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        self.assertEqual(run.returncode, 0, run.stdout.decode(errors="replace"))
        self.assertIn(b"1 passed", run.stdout)

    def test_random_record_parity(self):
        # Fixed seed for reproducible parser cases.
        rng = random.Random(14)  # nosec B311
        templates = (
            "build,debug_assertions={}", "qpc,42,100,10000000,{}", "dxgi,{},2,3", "capture-start,{}", "render,0,{}",
            "submit,{},10999000", "present,0,11000000,{},16666667", "discard,{}",
            "flags,0,{}", "output,{},3", "presentation clock {}", "wp_presentation version {}",
            "10s · {} app render samples · p95 1 ms", "300s · 4 app render samples · p95 {} ms",
            "frame,render_ms,{}", "{},1,2,3", "capture-error,{}", "GPU adapter {}",
        )
        values = ("0", "1", "1.25", "00.5", "01", "1__0", ".5", "1.", "1e0", "+0", "+1",
                  "-1", "１", "١", "", "NaN", str(2**32), str(2**64), "9" * 400)
        changes = ("", ",", " ", "\t", "\r", "\x1c", "\x85", "\u2005", "\u2028", "·", "ſ", "+", "0", "_")
        lines = []
        for _ in range(10_000):
            value = rng.choice(values) if rng.randrange(2) else str(rng.randrange(10**8))
            line = rng.choice(templates).format(value)
            if rng.randrange(4) == 0:
                line = line.upper()
            if rng.randrange(2):
                pos = rng.randrange(len(line) + 1)
                line = line[:pos] + rng.choice(changes) + line[pos + rng.randrange(2):]
            if rng.randrange(4) == 0:
                line = rng.choice(changes) + line
            lines.append(line)
        self.compare_records(lines)

    def test_csv_numeric_spelling(self):
        saved = self.calibrate(self.fixture()).stdout
        header, row, tail = saved.split("\n", 2)
        for index, values in ((0, ("+0", "00")), (1, ("1e0", "1.", ".5", "+1", "01", "１")),
                              (2, ("+10999000",)), (4, ("+0",)), (14, ("+3000000",))):
            for value in values:
                fields = row.split(",")
                fields[index] = value
                with self.subTest(index=index, value=value):
                    self.assertNotEqual(self.calibrate("\n".join([header, ",".join(fields), tail])).returncode, 0)

    def test_shared_record_classification(self):
        # Check malformed records both alone and next to a valid summary.
        trace = self.fixture()
        body, summary = trace.rstrip().rsplit("\n", 1)
        cases = record_cases(summary)
        self.compare_records(line for lines in cases.values() for line in lines)
        for expected, lines in cases.items():
            for line in lines:
                with self.subTest(line=line, expected=expected):
                    if expected == "valid":
                        self.assertEqual(app_records([line]), [line])
                        if line.startswith("300s"):
                            long_body = self.fixture(count=18_001, seconds=300).rstrip().rsplit("\n", 1)[0]
                            run = self.qualify(long_body + "\n" + line)
                        else:
                            run = self.calibrate(body + "\n" + line)
                        self.assertEqual(run.returncode, 0, run.stderr)
                    elif expected == "feedback":
                        # Valid native feedback conflicts with an already complete capture.
                        with self.assertRaises(CaptureError):
                            app_records([line])
                        self.assertNotEqual(self.calibrate(trace + line).returncode, 0)
                    elif expected == "malformed":
                        with self.assertRaises(CaptureError):
                            app_records([line])
                        with self.assertRaisesRegex(CaptureError, "malformed|app capture failed"):
                            app_records([summary, line])
                        self.assertNotEqual(self.calibrate(body + "\n" + line).returncode, 0)
                        run = self.calibrate(trace + line)
                        self.assertNotEqual(run.returncode, 0)
                        self.assertIn("malformed trace record", run.stderr)
                    else:
                        self.assertEqual(app_records([line]), [])
                        run = self.calibrate(trace + line)
                        self.assertEqual(run.returncode, 0, run.stderr)

    def test_strict_summary(self):
        trace = self.fixture()
        summary = trace.rstrip().rsplit("\n", 1)[1]
        for bad in (summary, summary.replace("596", "595")):
            self.assertNotEqual(self.calibrate(trace + bad).returncode, 0)
        self.assertIn("frame count", self.calibrate(trace.replace("596 app", "595 app")).stderr)
        self.assert_passes_replay(trace.replace("1.000 ms", "1 ms"), self.calibrate)
        for ms in ("0.999500", "1.000500", "1.000501", "0.999499", "2"):
            data = trace.replace(",1\nsubmit,", f",{ms}\nsubmit,")
            result = self.calibrate(data)
            if ms in ("0.999500", "1.000500"):
                self.assertEqual(result.returncode, 0, result.stderr)
            else:
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("reported p95", result.stderr)
        saved = self.calibrate(trace).stdout
        self.assertNotEqual(self.calibrate(saved.replace("\n", f"\n{summary}\n", 1)).returncode, 0)

    def assert_passes_replay(self, trace, reduce, hz=60):
        run = reduce(trace, hz)
        self.assertEqual(run.returncode, 0, run.stderr)
        replay = reduce(run.stdout, hz)
        self.assertEqual(replay.returncode, 0, replay.stderr)
        self.assertEqual(replay.stdout, run.stdout)

    @staticmethod
    def paced_trace(render_ms=lambda slot: 1, skipped=(), bursts=(), discard=False, burst_size=3,
                    hz=60, queued=(), jitter_ns=0):
        # Start work on vsync, submit after paint, display at the next refresh.
        period = round(1e9 / hz)
        rows = ["build,debug_assertions=0", "capture-start,0"]
        times = []
        for slot in range(302 * hz):
            if slot in skipped:
                continue
            ms = render_ms(slot)
            ns = slot * period + round(ms * 1_000_000)
            display = (ns // period + 1) * period + (slot % 3 - 1) * jitter_ns
            if slot in queued:
                # Paint drawables back to back, then display one per refresh.
                ns = queued[0] * period + (slot - queued[0] + 1) * 1_000_000
            size = burst_size if slot in bursts else 1
            for j in range(size):
                i = len(times)
                times.append(ms)
                outcome = (f"discard,{i}" if discard and j < size - 1
                           else f"present,{i},{display},0,{period}")
                rows.append(f"render,{i},{ms}\nsubmit,{i},{ns + j * 1_000_000}\n{outcome}")
        p95 = sorted(times)[(95 * len(times) - 1) // 100]
        rows.append(f"300s · {len(times)} app render samples · p95 {p95:.3f} ms")
        return "\n".join(rows)

    def test_submission_jitter(self):
        for name, render, skipped in (
            ("alternating", lambda i: 2 if i % 2 else 12, ()),
            ("fast after slow", lambda i: {20: 10, 21: 0.5}.get(i, 1), ()),
            ("hitch", lambda i: 30 if i == 20 else 1, (21,)),
        ):
            with self.subTest(name=name):
                self.assert_passes_replay(self.paced_trace(render, skipped), self.qualify)

        # Vary the recovery phase reproducibly across the next refresh.
        trace = self.fixture()
        ns = 3_000_000 + 8_000_000 + 127 * 16_666_667 - 1000
        # Fixed seed for reproducible frame timing.
        rng = random.Random(120)  # nosec B311
        for _ in range(10):
            advance = rng.randrange(15_666_667)
            recovered = trace.replace(f"submit,121,{ns}", f"submit,121,{ns - advance}")
            self.assert_passes_replay(recovered, self.calibrate)

    def test_fast_discards_and_stall_recovery(self):
        self.assert_passes_replay(self.paced_trace(bursts={100, 105, 110, 18_060}, discard=True), self.qualify)
        # Two periods between submissions, then four coalesced presentations.
        self.assert_passes_replay(self.paced_trace(skipped={99}, bursts={100, 18_060}, burst_size=4), self.qualify)
        self.assert_passes_replay(self.paced_trace(bursts={100, 200, 300, 400}, burst_size=2), self.qualify)

    def test_high_refresh_jitter_and_metal_queue(self):
        for hz in (120, 144):
            with self.subTest(hz=hz):
                # Refresh rate seeds synthetic timing cases.
                rng = random.Random(hz)  # nosec B311
                trace = self.paced_trace(lambda _: round(rng.uniform(0.5, 6), 6), hz=hz, jitter_ns=100_000)
                self.assert_passes_replay(trace, self.qualify, hz)
        self.assert_passes_replay(self.paced_trace(hz=144, queued=range(100, 103)), self.qualify, 144)

    def test_os_stalls(self):
        # Stalls are valid in calibration and in the coverage tail. Moving
        # the same gap into the measured grid trips the performance gate.
        for hz in (60, 144):
            for ms in (50, 150):
                with self.subTest(hz=hz, ms=ms):
                    trace = self.fixture(count=10 * hz + 1, hz=hz, stall_ms=ms)
                    self.assert_passes_replay(trace, self.calibrate, hz)
                    capture = dict(count=301 * hz, seconds=300, hz=hz, stall_ms=ms)
                    self.assert_passes_replay(self.fixture(**capture, stall_at=300 * hz + 1), self.qualify, hz)
                    run = self.qualify(self.fixture(**capture), hz)
                    self.assertNotEqual(run.returncode, 0)
                    self.assertIn("qualification-failed,consecutive misses", run.stderr)

    def test_raw_clock_tail_slack(self):
        def wayland(hz, ppm, clock=4):
            # Tag until 302 s of MONOTONIC have elapsed, on a fixed RAW grid.
            cutoff = 302 * (1_000_000_000 + ppm * 1000)
            count = math.ceil(cutoff / round(1e9 / hz))
            trace = self.fixture(count=count, seconds=300, latency=1_000_000, hz=hz)
            return f"wp_presentation version 2\npresentation clock {clock}\n" + trace + "".join(
                f"flags,{i},7\noutput,{i},3\n" for i in range(count))

        for hz in (60, 144):
            for ppm in (-200, 120, 200):
                with self.subTest(hz=hz, ppm=ppm):
                    self.assert_passes_replay(wayland(hz, ppm), self.qualify, hz)
            for ppm, clock in ((200, 1), (800, 4)):
                run = self.qualify(wayland(hz, ppm, clock), hz)
                self.assertNotEqual(run.returncode, 0)
                self.assertIn("capture duration", run.stderr)

    def test_mixed_raw_records(self):
        trace = "wp_presentation version 2\npresentation clock 1\n" + self.fixture() + "".join(
            f"flags,{i},7\noutput,{i},3\n" for i in range(596))
        saved = self.calibrate(trace).stdout
        for record in ("  presentation clock 0", "\tPRESENTATION CLOCK 4", " wp_presentation version 1",
                       " FLAGS,0,0", " OUTPUT,0,4", "  capture-error,failed", " Capture-Start,0",
                       "present", " Present ,2,42", " 10s · 596", " frame,render_ms,present_ns,refresh_index"):
            with self.subTest(record=record):
                self.assertNotEqual(self.calibrate(record + "\n" + trace).returncode, 0)
        for row in (saved.splitlines()[1], "  600,1,123,4", "600,1,1000,,,,,10,601,1,1"):
            with self.subTest(row=row):
                self.assertNotEqual(self.calibrate(trace + row).returncode, 0)

    def test_duplicate_metadata(self):
        wayland = "wp_presentation version 2\npresentation clock 1\n" + self.fixture() + "".join(
            f"flags,{i},7\noutput,{i},3\n" for i in range(596))
        saved = self.calibrate(wayland).stdout
        for record in ("presentation clock 0", "presentation clock 1", "wp_presentation version 2",
                       "flags,0,7", "output,0,3", "capture-start,3000000", "10s · 596"):
            with self.subTest(record=record):
                self.assertNotEqual(self.calibrate(record + "\n" + wayland).returncode, 0)
                self.assertNotEqual(self.calibrate(record + "\n" + saved).returncode, 0)
                self.assertNotEqual(self.calibrate(saved + record).returncode, 0)
        header = saved.splitlines()[0]
        for bad in (header + "\n" + saved, saved.replace(",1,3,7,", ",4,3,7,", 1),
                    saved.replace(",3000000,2,0\n", ",3000000,,0\n", 1)):
            self.assertNotEqual(self.calibrate(bad).returncode, 0)

    def test_csv_precision_at_p95_boundary(self):
        trace = self.fixture(count=18_001, seconds=300, slow=range(10, 18_000, 18), slow_ms=16.7000004)
        run = self.qualify(trace)
        replay = self.qualify(run.stdout)
        for result in (run, replay):
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("p95 16.7000004 ms", result.stderr)
            self.assertIn("qualification-failed,render p95", result.stderr)
            self.assertNotIn("qualification-passed", result.stderr)
        self.assertEqual(run.stdout, replay.stdout)

    def test_pause_and_trailing_coverage(self):
        run = self.calibrate(self.fixture())
        self.assertEqual(run.returncode, 0, run.stderr)
        self.assertIn("6/600 misses, longest gap 6", run.stderr)
        self.assertEqual(self.calibrate(run.stdout).stdout, run.stdout)
        short = self.calibrate(self.fixture(missed={594, 595}))
        self.assertNotEqual(short.returncode, 0)
        self.assertIn("insufficient trailing feedback", short.stderr)

    def test_startup(self):
        run = self.qualify(self.fixture(count=18_001, seconds=300, discards=10))
        self.assertIn("10/18000 misses, longest gap 0", run.stderr)
        self.assertIn("capture-error,first display", run.stderr)
        self.assertNotEqual(run.returncode, 0)
        run = self.calibrate(self.fixture(latency=1_200_000_000))
        self.assertNotEqual(run.returncode, 0)
        self.assertIn("capture-error,first display", run.stderr)
        self.assertNotEqual(self.calibrate(self.fixture().replace("capture-start,3000000\n", "")).returncode, 0)

    def test_five_minute_gates(self):
        def trace(**kwargs):
            return self.fixture(count=18_001, seconds=300, **kwargs)

        isolated = set(range(10, 186, 2))
        boundary = dict(latency=2 * 16_666_667, missed=isolated, slow=range(10, 18_000, 18))
        run = self.qualify(trace(**boundary, slow_ms=16.7))
        self.assertEqual(run.returncode, 0, run.stderr)
        self.assertIn("90/18000 misses, longest gap 1", run.stderr)
        self.assertIn("2 lead-in misses", run.stderr)
        self.assertEqual(self.qualify(run.stdout).returncode, 0)
        limit = self.qualify(trace(latency=4 * 16_666_667))
        self.assertEqual(limit.returncode, 0, limit.stderr)
        for reason, data in [
            ("render p95", trace(**boundary)),
            ("more than 90", trace(latency=2 * 16_666_667, missed=isolated | {190})),
            ("consecutive misses", trace(missed={100, 101})),
            ("consecutive misses", trace(missed={17998, 17999})),
            ("first display", trace(latency=4 * 16_666_667 + 1)),
        ]:
            with self.subTest(reason=reason):
                failed = self.qualify(data)
                self.assertNotEqual(failed.returncode, 0)
                self.assertIn(reason, failed.stderr)

    def test_p95_excludes_coverage_tail(self):
        for hz in (60, 144):
            measured = 300 * hz
            slow = set(range(10, measured, 20))  # Exactly 5% of the measured frames.
            capture = dict(count=302 * hz, seconds=300, hz=hz, start=3_000_000, latency=1_000_000)
            # One slow render beyond 5% fails even though the fast tail
            # brings the app's nearest rank down to 1 ms.
            with self.subTest(hz=hz, tail="fast"):
                trace = self.fixture(**capture, slow=slow | {5})
                run = self.qualify(trace, hz)
                for result in (run, self.qualify(run.stdout, hz)):
                    self.assertNotEqual(result.returncode, 0)
                    self.assertIn("app p95 1 ms", result.stderr)
                    self.assertIn(f"{measured} measured frames, gate p95 25 ms", result.stderr)
                    self.assertIn("qualification-failed,render p95", result.stderr)
                    self.assertNotIn("qualification-passed", result.stderr)
            # The same 25 ms paint displays after the end in all three
            # cases. Only its submission decides whether it crosses 5%.
            end = capture["start"] + 300_000_000_000
            slow.update(range(measured, capture["count"], 10))
            for offset in (-1, 0, 1):
                with self.subTest(hz=hz, tail="slow", offset=offset):
                    trace = self.fixture(**capture, slow=slow, submissions={measured: end + offset})
                    run = self.qualify(trace, hz)
                    for result in (run, self.qualify(run.stdout, hz)):
                        self.assertIn("app p95 25 ms", result.stderr)
                        if offset < 0:
                            self.assertNotEqual(result.returncode, 0)
                            self.assertIn(f"{measured + 1} measured frames, gate p95 25 ms", result.stderr)
                            self.assertIn("qualification-failed,render p95", result.stderr)
                        else:
                            self.assertEqual(result.returncode, 0, result.stderr)
                            self.assertIn(f"{measured} measured frames, gate p95 1 ms", result.stderr)
                            self.assertIn("qualification-passed,300s", result.stderr)

    def test_p95_includes_lead_discard(self):
        # The initial discard makes 30 slow renders including the pause.
        # The pause skips six slots, leaving two renders in the tail.
        run = self.calibrate(self.fixture(discards=1, slow=[0, *range(2, 30)], slow_ms=7))
        self.assertEqual(run.returncode, 0, run.stderr)
        self.assertIn("596 frames, app p95 7 ms, 7/600 misses", run.stderr)
        self.assertIn("594 measured frames, gate p95 7 ms", run.stderr)
        self.assertEqual(self.calibrate(run.stdout).stdout, run.stdout)

    def test_wayland_gates_and_drift(self):
        wayland = "wp_presentation version 2\npresentation clock 4\n" + self.fixture() + "".join(
            f"flags,{i},7\noutput,{i},3\n" for i in range(596))
        run = self.calibrate(wayland)
        self.assertEqual(run.returncode, 0, run.stderr)
        self.assertEqual(self.calibrate(run.stdout).stdout, run.stdout)
        for bad in (wayland.replace("version 2", "version 1"),
                    wayland.replace("flags,0,7", "flags,0,3"),
                    wayland.replace("flags,0,7", "flags,0,5"),
                    wayland.replace("output,0,3\n", ""),
                    "capture-error,Wayland missing output,0\n" + wayland.replace("output,0,3\n", "")):
            self.assertNotEqual(self.calibrate(bad).returncode, 0)
            diag = self.reduce(bad, "--diagnostic")
            self.assertEqual(diag.returncode, 2, diag.stderr)
            self.assertIn("DIAGNOSTIC ONLY", diag.stderr)
            self.assertNotEqual(self.calibrate(diag.stdout).returncode, 0)
        self.assertNotEqual(self.calibrate(wayland.replace("output,0,3", "output,0,4")).returncode, 0)
        jitter = wayland.replace("flags,0,7", "flags,0,0").replace(
            "present,1,27666667", "present,1,33666667")
        run = self.reduce(jitter, "--diagnostic")
        self.assertNotEqual(run.returncode, 0)
        self.assertIn("refresh drift", run.stderr)
