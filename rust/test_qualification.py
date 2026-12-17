from contextlib import redirect_stderr, redirect_stdout
import csv
import hashlib
import io
import json
import math
from pathlib import Path
import random
import subprocess
import sys
import tarfile
import tempfile
import threading
import unittest
from unittest.mock import Mock, call, patch

import os_replay
import qualify

from presentmon import CaptureError, app_records, join, record_kind


DIAGNOSTICS = ("GPU test adapter\nviewport 1440x900, scale 1\nwindow=1 surface_generation=1\n"
               "2026-12-16 10:00:00 INFO initialized renderer\n")


class WindowsJoin(unittest.TestCase):
    def setUp(self):
        self.log = "qpc,42,100,10000000,16666667\ndxgi,1,500,123\ndxgi,4,510,321\n"
        self.events = []
        self.pm = ["ProcessID,Runtime,SwapChainAddress,Dropped,QPCTime,msUntilDisplayed"]
        for i in range(4):
            t = 200 + 100 * i
            self.log += f"submit,{i},{(t-100)*100}\nrender,{i},1.000000\n"
            self.events.extend([f"42,15,{t+1},frame={i} chain=0xabc phase=0",
                                f"42,15,{t+2},start",
                                f"42,15,{t+3},frame={i} chain=0xabc phase=1"])
            self.pm.append(f"42,DXGI,0xABC,{int(i==1)},{t+2},{10-i/100}")
        self.events.append("complete,10000000")

    def test_skipped_polls_drop_and_coalescing(self):
        report = io.StringIO()
        result = join(self.log, self.events, self.pm, report=report)
        self.assertEqual(report.getvalue(), "min_marker_to_dxgi_start_ticks=1 min_marker_to_presentmon_ticks=1 "
                         "max_abs_presentmon_dxgi_ticks=0\n")
        self.assertNotIn("0x", result)
        self.assertNotIn("dxgi", result)
        self.assertIn("discard,1", result)
        for i in (0, 2, 3):
            self.assertIn(f"present,{i},10010200,0,16666667", result)

    def test_ambiguous_or_lost(self):
        for bad in ("42,16,202,start", "42,15,201,start", "42,15,203,start"):
            with self.assertRaises(ValueError):
                join(self.log, [self.events[0], bad, *self.events[2:]], self.pm)
        for bad in (self.pm[:-1], self.pm + self.pm[1:2],
                    [self.pm[0], self.pm[1].replace("ABC", "DEF"), *self.pm[2:]],
                    [self.pm[0], self.pm[2], self.pm[1], *self.pm[3:]]):
            with self.assertRaises(ValueError):
                join(self.log, self.events, bad)

    def test_zero_margin_reported_and_rejected(self):
        for dxgi, pm in ((201, 202), (202, 201), (201, 201)):
            with self.subTest(dxgi=dxgi, pm=pm):
                events = [self.events[0], f"42,15,{dxgi},start", *self.events[2:]]
                metrics = [self.pm[0], self.pm[1].replace(",202,", f",{pm},"), *self.pm[2:]]
                report = io.StringIO()
                with self.assertRaisesRegex(CaptureError, "ambiguous marker"):
                    join(self.log, events, metrics, report=report)
                self.assertEqual(report.getvalue(), f"min_marker_to_dxgi_start_ticks={dxgi-201} "
                                 f"min_marker_to_presentmon_ticks={pm-201} "
                                 f"max_abs_presentmon_dxgi_ticks={abs(pm-dxgi)}\n")

    def test_maximum_gap_includes_drops_and_identifies_frame(self):
        events = self.events.copy()
        events[5] = "42,15,310,frame=1 chain=0xabc phase=1"
        for tick in (303, 304, 308):
            metrics = self.pm.copy()
            metrics[2] = metrics[2].replace(",302,", f",{tick},")
            report = io.StringIO()
            gap = tick - 302
            if gap == 1:
                self.assertIn("discard,1", join(self.log, events, metrics, report=report))
            else:
                with self.assertRaisesRegex(CaptureError, f"frame 1 .*gap {gap} ticks"):
                    join(self.log, events, metrics, report=report)
            self.assertIn(f"max_abs_presentmon_dxgi_ticks={gap}\n", report.getvalue())

    def test_count_failures_have_no_margins(self):
        for events, metrics in ((self.events[1:], self.pm),
                                (self.events[:1] + self.events[2:], self.pm),
                                (self.events, self.pm[:-1])):
            report = io.StringIO()
            with self.assertRaises(CaptureError):
                join(self.log, events, metrics, report=report)
            self.assertEqual(report.getvalue(), "")

    def test_windows_numeric_spelling(self):
        for index, values in (
            (0, ("+42", "042", "4_2", "４２")),
            (2, ("+0xABC", "0xA_BC", "0xＡBC", "ABC")),
            (3, ("+0", "00", "０")),
            (4, ("+202", "0202", "2_02", "２０２")),
            (5, ("1__0", "1_0", "1e0", "1.", ".5", "+1", "-1", "01", "１", "１.０", " 10")),
        ):
            for value in values:
                for row in (1, 2):  # displayed and dropped
                    metrics = self.pm.copy()
                    fields = metrics[row].split(",")
                    fields[index] = value
                    metrics[row] = ",".join(fields)
                    with self.subTest(index=index, value=value, row=row), self.assertRaises(CaptureError):
                        join(self.log, self.events, metrics)
        for field, bad in (("42,", "+42,"), (",15,", ",015,"), (",201,", ",2_01,"),
                           ("frame=0", "frame=０"), ("phase=0", "phase=00"), ("0xabc", "0xa_bc")):
            with self.subTest(bad=bad), self.assertRaises(CaptureError):
                join(self.log, [self.events[0].replace(field, bad), *self.events[1:]], self.pm)

    def test_submission_between_presents(self):
        # Frame 0 ends at tick 203 and frame 1 begins at tick 301.
        for ns in (10_100, 10_299, 20_101):
            log = self.log.replace("submit,1,20000", f"submit,1,{ns}")
            with self.subTest(ns=ns), self.assertRaisesRegex(CaptureError, "submission outside"):
                join(log, self.events, self.pm)
        for ns in (10_300, 20_000, 20_100):
            record = f"submit,1,{ns}"
            with self.subTest(ns=ns):
                self.assertIn(record, join(self.log.replace("submit,1,20000", record),
                                           self.events, self.pm))

    def test_release_capture_and_one_tick_skew(self):
        metrics = Path("crates/ui-gpui/fixtures/presentmon-2.4.1.csv").read_text().splitlines()
        log = "qpc,42,100,10000000,16666667\ncapture-start,12\n"
        events = []
        for i, tick in enumerate([31034, 364256, 697921, 14619007]):
            log += f"submit,{i},{(tick - 6 - 100) * 100}\nrender,{i},1.000000\n"
            events.extend([f"42,15,{tick-5},frame={i} chain=0xabc phase=0",
                           f"42,15,{tick+1},start",
                           f"42,15,{tick+5},frame={i} chain=0xabc phase=1"])
        events.append("complete,10000000")
        report = io.StringIO()
        result = join(log, events, metrics, report=report)
        self.assertEqual(report.getvalue(), "min_marker_to_dxgi_start_ticks=6 min_marker_to_presentmon_ticks=5 "
                         "max_abs_presentmon_dxgi_ticks=1\n")
        # The last, dropped frame alone has the smallest gaps.
        events[-4] = "42,15,14619005,frame=3 chain=0xabc phase=0"
        report = io.StringIO()
        self.assertEqual(join(log, events, metrics, report=report), result)
        self.assertEqual(report.getvalue(), "min_marker_to_dxgi_start_ticks=3 min_marker_to_presentmon_ticks=2 "
                         "max_abs_presentmon_dxgi_ticks=1\n")
        self.assertIn("capture-start,12", result)
        self.assertIn("present,0,19346500,0,16666667", result)
        self.assertIn("discard,3", result)
        for tick in (31036, 31039):
            with self.assertRaisesRegex(CaptureError, f"frame 0 .*gap {tick-31034} ticks"):
                join(log, [events[0], f"42,15,{tick},start", *events[2:]], metrics)

    def test_malformed_application_records(self):
        # Extra malformed rows must fail even alongside all valid samples.
        for bad in ("render,0,junk", "render,1,2,3", "render", "capture-start,abc",
                    "capture-start,12,34", "submit,1,1.5", "dxgi,bad", "qpc,42",
                    "render ,1,junk", "render 0,garbage", "submit;0;abc", "capture-start 12",
                    "dxgi 1,2,3", "qpc 42,100,10000000,16666667",
                    "300s · 4 app render samples · p95 1..3 ms"):
            with self.subTest(bad=bad), self.assertRaisesRegex(CaptureError, "capture-error,malformed"):
                join(self.log + bad, self.events, self.pm)

    def test_app_diagnostics(self):
        self.assertEqual(join(DIAGNOSTICS + self.log, self.events, self.pm),
                         join(self.log, self.events, self.pm))

    def test_duplicate_summary(self):
        summary = "300s · 4 app render samples · p95 1.000 ms\n"
        log = self.log + summary
        with self.assertRaisesRegex(CaptureError, "duplicate app summary"):
            join(log + summary, self.events, self.pm)

    def test_reserved_spelling_and_line_boundaries(self):
        for record in ("render,4,1", "submit,4,50000", "capture-start,12", "dxgi,1,2,3",
                       "qpc,42,100,10000000,16666667", "300s · 4 app render samples · p95 1 ms",
                       "capture-error,bad"):
            for bad in (" " + record, "\t" + record, record.upper()):
                with self.subTest(bad=bad), self.assertRaises(CaptureError):
                    join(self.log + bad, self.events, self.pm)
        for separator in ("\x1c", "\x85", "\u2028", "\r"):
            with self.subTest(separator=separator), self.assertRaises(CaptureError):
                join(self.log + "render,4,1" + separator + "GPU adapter", self.events, self.pm)
        self.assertEqual(join(self.log.replace("\n", "\r\n"), self.events, self.pm),
                         join(self.log, self.events, self.pm))

    def test_malformed_capture(self):
        for bad in ([self.pm[0].replace("Dropped", "Discarded"), *self.pm[1:]],
                    [self.pm[0], "42,DXGI,0xABC,0,202,NA", *self.pm[2:]],
                    [self.pm[0], "42,DXGI,0xABC,0,202", *self.pm[2:]]):
            with self.assertRaisesRegex(ValueError, "^capture-error,"):
                join(self.log, self.events, bad)
        with self.assertRaisesRegex(ValueError, "^capture-error,"):
            join(self.log, [], self.pm)


class Reduction(unittest.TestCase):
    @staticmethod
    def fixture(count=596, start=3_000_000, latency=8_000_000, discards=0, slow=(), seconds=10,
                missed=(), slow_ms=25, hz=60, stall_ms=0, stall_at=200, submissions=None):
        rows = []
        times = []
        period = round(1e9 / hz)
        stall_slots = math.ceil(stall_ms * hz / 1000)
        # Schedule backwards from display deadlines so a slow paint can
        # start early without overlapping the preceding frame.
        next_start = math.inf
        for i in reversed(range(count)):
            slot = i + round(hz / 10) * (seconds == 10 and i >= 120)
            if i >= stall_at:
                slot += stall_slots
            t = start + latency + slot * period
            ms = 101 if seconds == 10 and i == 120 else slow_ms if i in slow else 1
            times.append(ms)
            submit = min(t - 1000, next_start)
            if submissions and i in submissions:
                submit = submissions[i]
            next_start = submit - round(ms * 1_000_000)
            outcome = f"discard,{i}" if i < discards or i in missed else f"present,{i},{t},0,{period}"
            rows.append(f"render,{i},{ms}\nsubmit,{i},{submit}\n{outcome}")
        p95 = sorted(times)[(95 * count - 1) // 100]
        summary = f"{seconds}s · {count} app render samples · p95 {p95:.3f} ms"
        return "\n".join([f"capture-start,{start}", *reversed(rows), summary, ""])

    @staticmethod
    def reduce(data, *flags, hz=60):
        exe = Path("target/debug/examples/summarize" + (".exe" if sys.platform == "win32" else ""))
        return subprocess.run([exe, *flags, str(hz), "0.01"], input=data, capture_output=True, encoding="utf-8")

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
        run = subprocess.run(
            ["cargo", "test", "--locked", "-p", "aulora-ui-gpui", "--example", "summarize",
             "--", "--ignored", "--exact", "tests::shared_records"],
            input="".join(corpus).encode(), stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        self.assertEqual(run.returncode, 0, run.stdout.decode(errors="replace"))
        self.assertIn(b"1 passed", run.stdout)

    def test_random_record_parity(self):
        rng = random.Random(14)
        templates = (
            "qpc,42,100,10000000,{}", "dxgi,{},2,3", "capture-start,{}", "render,0,{}",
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
        short_count = "300s · 4 app render samples · p95 1 ms"
        spaces = ("\t\v\f\r\x1c\x1d\x1e\x1f \x85\xa0\u1680\u2028\u2029\u202f\u205f\u3000"
                  + "".join(map(chr, range(0x2000, 0x200b))))
        cases = {
            "valid": (summary, summary.replace("1.000", "1"),
                      "300s · 18001 app render samples · p95 1.000 ms"),
            "windows": ("qpc,42,100,10000000,16666667", "dxgi,1,2,3"),
            "feedback": ("discard,0", "present,0,11000000,0,16666667", "flags,0,7", "output,0,3",
                         "presentation clock 1", "wp_presentation version 2"),
            "malformed": (
                "present,broken", "0,1,2,3", "qpc,42", "DXGI,bad", "dxgi,bad", "frame,",
                "  600,1,123,4", "600,1,1000,,,,,10,601,1,1", " frame,render_ms,present_ns,refresh_index",
                "render,0,junk", "render,1,2,3", "render", "capture-start,abc", "capture-start,12,34",
                "submit,1,1.5", "render ,1,junk", "render 0,garbage", "submit;0;abc", "capture-start 12",
                "dxgi 1,2,3", "qpc 42,100,10000000,16666667", "  presentation clock 0",
                "\tPRESENTATION CLOCK 4", " wp_presentation version 1", " FLAGS,0,0", " OUTPUT,0,4",
                "  capture-error,failed", " Capture-Start,0", "present", " Present ,2,42",
                "render,+0,1", "submit,+0,10999000", "capture-start,+3000000", "flags,+0,7",
                "output,0,+3", "presentation clock +1", "wp_presentation version +2", "discard,+0",
                "present,0,11000000,+0,16666667", "dxgi,+1,2,3", "qpc,+42,100,10000000,16666667",
                "discard,00", "qpc,4294967296,100,10000000,16666667", "dxgi,1,2,18446744073709551616",
                *(f"{value},1,2,3" for value in ("+0", "00", "１", "1__0", "1e0", str(2**64))),
                *(f"render,0,{value}" for value in ("1e0", "1.", ".5", "+1", "1__0", "01", "１", "١.٠")),
                *(f"render,4,1{sep}GPU adapter" for sep in ("\x1c", "\x85", "\u2028", "\r")),
                *(variant for raw in ("render,4,1", "submit,4,50000", "capture-start,12", "dxgi,1,2,3",
                                      "qpc,42,100,10000000,16666667", "capture-error,bad", "discard,0")
                  for variant in (" " + raw, "\t" + raw, raw.upper())),
                "10s\ttruncated", "300s\u2003· 4", "10s ", "300s", "10s\x1c· 4",
                "10 s · 4", "300s· 4", "10s·truncated", "foo app\x1crender samples",
                "300s· 18001 app\trender samples · p95 1.000 ms",
                "300 s · 5 app  render  samples · p95 1 ms",
                "10\u00a0S· 4", "300\t \u00a0s", "extra APP\u00a0RENDER\t SAMPLES",
                "extra app  render  samples", "10s · 596 garbage", "10s · 596",
                "10s · 596 app render samples", "300s\t· 18000 app render",
                "10s\u2003· 596 app render", "10s", " 10s · 596",
                "300s · 4 app render samples · p95 1..3 ms",
                " " + short_count, "\t" + short_count, short_count.upper(),
                " " + summary, "\t" + summary, summary.upper(), summary + " ", summary + " extra",
                summary.replace("596", "+596"), summary.replace("596", "0596"), summary.replace("596", str(2**64)),
                summary.replace("10s", "010s"), summary.replace(" · ", "  · "),
                *(summary.replace("1.000", value) for value in
                  ("NaN", "inf", "1e0", "+1", "-1", "1.", ".1", "1..0", "9" * 400)),
                *(f"{s}10{s}S{s}truncated" for s in spaces),
                "\x1cReNdEr,0,1", "\u2003SUBMIT,0,1", "\x1fCapture-Start,0", " Capture-Error,bad",
            ),
            "diagnostic": (*DIAGNOSTICS.rstrip().split("\n"), "app render sampleẞ", "10ſ·truncated",
                           "ſubmit,0,1", "10sometime", "10s\u200b· 4", "app\u200brender samples"),
        }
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
        rows = ["capture-start,0"]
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
        rng = random.Random(120)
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
                rng = random.Random(hz)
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
                    saved.replace(",3000000,2\n", ",3000000,\n", 1)):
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
        self.assertNotEqual(self.calibrate(self.fixture().split("\n", 1)[1]).returncode, 0)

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


class Provenance(unittest.TestCase):
    def test_archive_layout(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            archive = root / "cache/index/test-1.crate"
            archive.parent.mkdir(parents=True)
            package = {"name": "test", "version": "1", "source": "registry",
                       "manifest_path": root / "src/index/test-1/Cargo.toml"}

            def unpack(*members):
                with tarfile.open(archive, "w:gz") as tar:
                    for member in members:
                        tar.addfile(member)
                checksum = hashlib.sha256(archive.read_bytes()).hexdigest()
                qualify.extract(package, {"package": [dict(package, checksum=checksum)]}, root)

            unpack(tarfile.TarInfo("test-1/src/lib.rs"))
            original = root / "test/src/lib.rs"
            self.assertTrue(original.is_file())
            link = tarfile.TarInfo("test-1/link")
            link.type = tarfile.SYMTYPE
            link.linkname = "src/lib.rs"
            for member in (tarfile.TarInfo("test-1/../other"), tarfile.TarInfo("test-1/src/../other"),
                           tarfile.TarInfo(r"test-1/..\other"), tarfile.TarInfo("test-1/C:/other"),
                           tarfile.TarInfo("/test-1/file"), tarfile.TarInfo("other/file"), link):
                with self.subTest(member=member.name), self.assertRaisesRegex(ValueError, "invalid archive"):
                    unpack(tarfile.TarInfo("test-1/ok"), member)
                self.assertTrue(original.is_file())
            directory = tarfile.TarInfo("test-1/src")
            directory.type = tarfile.DIRTYPE
            for members in ((), (directory,)):
                with self.subTest(members=members), self.assertRaisesRegex(ValueError, "empty archive"):
                    unpack(*members)
                self.assertTrue(original.is_file())
            unpack(directory, tarfile.TarInfo("test-1/src/new.rs"))
            self.assertFalse(original.exists())
            self.assertTrue((root / "test/src/new.rs").is_file())

    def test_windows_install_failure_restores_previous_tree(self):
        with tempfile.TemporaryDirectory() as d:
            dest = Path(d) / "renderer"
            dest.mkdir()
            (dest / "lib.rs").write_bytes(b"original")
            with tempfile.TemporaryDirectory(dir=d) as temp:
                staged = Path(temp) / "renderer"
                staged.mkdir()
                with (patch.object(sys, "platform", "win32"),
                      patch.object(Path, "replace", side_effect=PermissionError("busy")),
                      self.assertRaisesRegex(PermissionError, "busy")):
                    qualify.install_tree(staged, dest)
            self.assertEqual((dest / "lib.rs").read_bytes(), b"original")

    def test_locked_archive(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            archive = root / "cache/index/test-1.crate"
            archive.parent.mkdir(parents=True)
            archive.write_bytes(b"corrupt")
            package = {"name": "test", "version": "1", "source": "registry",
                       "manifest_path": root / "src/index/test-1/Cargo.toml"}
            with self.assertRaisesRegex(ValueError, "differs from Cargo.lock"):
                qualify.extract(package, {"package": [dict(package, checksum="wrong")]}, root)

    def test_record_checks_all_inputs(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d) / "target/qualification"
            fresh = root / "fresh"
            binary = root / "release/app"
            binary.parent.mkdir(parents=True)
            for base in (root, fresh):
                (base / "renderer").mkdir(parents=True)
                (base / "renderer/lib.rs").write_bytes(b"patched")
            binary.write_bytes(b"exe")
            (root / "app").write_bytes(b"exe")
            hashes = dict(pristine_sha256="original", patch_sha256="patch", source_revision="a" * 40)
            record = dict(hashes, executable_sha256=hashlib.sha256(b"exe").hexdigest())

            manifest = Path(d) / "owner.json"
            manifest.write_text(json.dumps(record))

            def verify(expected):
                (root / "build.json").write_text(json.dumps(expected))
                return qualify.verify_record(root, fresh, ["renderer"], hashes.copy(), binary, manifest)

            self.assertEqual(json.loads(verify(record)), record)
            for field in record:
                with self.assertRaisesRegex(ValueError, "build.json"):
                    verify({**record, field: "forged"})
            binary.write_bytes(b"changed")
            with self.assertRaisesRegex(ValueError, "binary changed"):
                verify(dict(record, executable_sha256=hashlib.sha256(b"changed").hexdigest()))
            (root / "app").write_bytes(b"changed")
            with self.assertRaisesRegex(ValueError, "manifest"):
                verify(dict(record, executable_sha256=hashlib.sha256(b"changed").hexdigest()))
            hashes["source_revision"] = "b" * 40
            binary.write_bytes(b"exe")
            (root / "app").write_bytes(b"exe")
            with self.assertRaisesRegex(ValueError, "manifest"):
                verify(dict(record, source_revision=hashes["source_revision"]))
            (root / "renderer/lib.rs").write_bytes(b"changed")
            with self.assertRaisesRegex(ValueError, "tree changed"):
                verify(record)

    def test_native_build_and_record(self):
        with tempfile.TemporaryDirectory() as d:
            target = Path(d) / "target"
            run = Path(d) / "run"
            run.mkdir()
            manifest = Path(d) / "owner.json"
            binary = target / "release" / ("aulora-desktop.exe" if sys.platform == "win32" else "aulora-desktop")
            binary.parent.mkdir(parents=True)
            binary.write_bytes(b"release")

            def prepare(metadata, root, platform, check):
                renderer = root / "renderer"
                renderer.mkdir()
                (renderer / "lib.rs").write_bytes(b"patched")
                return ["renderer"], renderer, [], dict(pristine_sha256="original", patch_sha256="patch")

            argv = ["qualify.py", "--manifest", str(manifest)]
            with (patch.object(sys, "argv", argv), redirect_stdout(io.StringIO()),
                  patch.object(qualify, "source_revision", return_value="a" * 40) as revision,
                  patch.object(qualify, "prepare", side_effect=prepare),
                  patch.object(subprocess, "check_output", return_value=json.dumps({"target_directory": str(target)})),
                  patch.object(subprocess, "run")):
                qualify.run()
                self.assertEqual(json.loads(manifest.read_bytes())["source_revision"], "a" * 40)
                argv.extend(["--record", str(run)])
                qualify.run()
                self.assertEqual((run / "build.json").read_bytes(), manifest.read_bytes())
                revision.return_value = "b" * 40
                with self.assertRaisesRegex(ValueError, "build.json"):
                    qualify.run()

    def test_manifest_location(self):
        target = Path("target")
        with self.assertRaisesRegex(ValueError, "outside target"):
            qualify.external_path(target / "release/../owner.json", target)


class NativeInput(unittest.TestCase):
    def test_fixture_and_timing_bounds(self):
        steps = list(os_replay.script())
        self.assertEqual(len(steps), 603)
        self.assertEqual(steps[3], (0, 16, "move", "divider", 912, 333))
        self.assertEqual(steps[9], (1, 16, "move", "divider", 880, 333))
        self.assertEqual([s[2] for s in steps[-3:]], ["board", "alt-shift-left", "ctrl-w"])
        row = dict(cycle="0", delay_ms="16", action="move", expected="divider", focus="divider",
                   x="912", y="333", ok="true", timing_ok="true", actual_us="16230")
        os_replay.check(row, steps[3], 16000)
        for actual, sent in [(85281, 16000), (16230, 85281), (7999, 16000)]:
            with self.assertRaisesRegex(ValueError, "timing deviation"):
                os_replay.check(dict(row, actual_us=actual), steps[3], sent)

        os_replay.check(dict(row, x="911.5", y="333.5"), steps[3], 16000)
        for change in (dict(x="911.49"), dict(action="down"), dict(focus="paper")):
            with self.assertRaises(ValueError):
                os_replay.check(dict(row, **change), steps[3], 16000)

    def test_layout_and_scale(self):
        for platform, layout, scale in (("linux", "English (US)", 1), ("win32", "00000409", 1),
                                        ("darwin", "com.apple.keylayout.US", 2),
                                        ("darwin", "com.apple.keylayout.ABC", 2)):
            source = layout if platform == "darwin" else ""
            os_replay.check_desktop(platform, layout, scale, source)
            with self.assertRaisesRegex(ValueError, "US keyboard"):
                os_replay.check_desktop(platform, "French", scale)
            with self.assertRaisesRegex(ValueError, "scale"):
                os_replay.check_desktop(platform, layout, 1.5, source)

    def test_mac_input_source(self):
        layout = "com.apple.keylayout.US"
        for source in ("", "com.apple.inputmethod.Kotoeri.Japanese", "com.apple.inputmethod.SCIM.ITABC"):
            app = Mock(stdout=[f"ready,2,573,513,{layout},{source}"])
            driver = Mock()
            with (patch.object(sys, "platform", "darwin"),
                  self.assertRaisesRegex(ValueError, "active input source")):
                os_replay.replay(app, driver, (240, 90))
            driver.send.assert_not_called()
        rows = self.run_protocol(Mock(), platform="darwin", ready=f"ready,2,573,513,{layout},{layout}")
        self.assertTrue(all(row["input_source"] == row["layout"] == layout for row in rows))

    def test_windows_click_and_dpi(self):
        driver = os_replay.Windows.__new__(os_replay.Windows)
        driver.size = (1920, 1080)
        driver.api = Mock()
        driver.api.GetWindowThreadProcessId.side_effect = lambda _, owner: setattr(owner._obj, "value", 42)
        driver.api.GetDpiForSystem.return_value = 96
        driver.api.GetDpiForWindow.return_value = 96
        driver.emit = Mock()
        driver.mouse = lambda *args: args
        driver.send(42, "board", 758, 160)
        move, down, up = driver.emit.call_args.args[0]
        self.assertEqual((move[2], down[2], up[2]), (0x8001, 2, 4))
        self.assertEqual(tuple(v * n // 65536 for v, n in zip(move, driver.size)), (758, 160))
        for n in driver.size:
            for v in range(n):
                self.assertEqual(os_replay.windows_axis(v, n) * n // 65536, v)
        for system, window in ((96, 144), (144, 96)):
            driver.api.GetDpiForSystem.return_value = system
            driver.api.GetDpiForWindow.return_value = window
            with self.assertRaisesRegex(RuntimeError, "96 DPI"):
                driver.send(42, "probe", 813, 603)
        driver.emit.assert_called_once()

    def test_mac_points_and_click(self):
        driver = os_replay.Mac.__new__(os_replay.Mac)
        driver.workspace = Mock()
        driver.workspace.frontmostApplication().processIdentifier.return_value = 42
        driver.q = Mock(kCGEventFlagMaskAlternate=1, kCGEventFlagMaskShift=2,
                        kCGEventMouseMoved=5, kCGEventLeftMouseDown=1, kCGEventLeftMouseUp=2)
        driver.send(42, "board", *os_replay.screen_point((240, 90), 518, 70))
        self.assertEqual(driver.q.CGEventCreateMouseEvent.call_args_list,
                         [call(None, kind, (758, 160), 0) for kind in (5, 1, 2)])
        self.assertEqual(driver.q.CGEventPost.call_count, 3)
        driver.send(42, "probe", 813, 603)
        driver.q.CGEventCreateMouseEvent.assert_called_with(None, 5, (813, 603), 0)

        driver.q.CGEventCreateKeyboardEvent.return_value = None
        with self.assertRaisesRegex(RuntimeError, "failed to create CGEvent"):
            driver.send(42, "f6", 0, 0)
        driver.q.CGEventSetFlags.assert_not_called()
        self.assertEqual(driver.q.CGEventPost.call_count, 4)

    def test_wayland_mapping_and_click(self):
        evdev = Mock()
        evdev.ecodes = e = Mock(KEY_ESC=1, KEY_COMPOSE=127, EV_ABS=3, EV_KEY=1, ABS_X=0, ABS_Y=1)
        evdev.AbsInfo.side_effect = lambda *args: args
        with patch.dict(sys.modules, evdev=evdev):
            driver = os_replay.Wayland(1920, 1080)
        axes = evdev.UInput.call_args.args[0][e.EV_ABS]
        for (_, (_, low, high, *_)), extent in zip(axes, (1920, 1080), strict=True):
            for v in (0, 758, extent - 1):
                self.assertEqual((v - low) * extent / (high - low + 1), v)
        driver.send(42, "board", 758, 160)
        self.assertEqual(driver.pointer.method_calls, [
            call.write(3, 0, 758), call.write(3, 1, 160), call.syn(),
            call.write(1, e.BTN_LEFT, 1), call.syn(), call.write(1, e.BTN_LEFT, 0), call.syn()])

    def test_failed_preflight(self):
        sent = threading.Event()

        def observations():
            yield "ready,1,573,513,English (US)"
            if sent.wait(timeout=2):
                yield "probe,573,512.49"

        app = Mock(pid=42, stdout=observations())
        driver = Mock()
        driver.send.side_effect = lambda *args: sent.set()
        with patch.object(sys, "platform", "linux"), self.assertRaisesRegex(ValueError, "pointer preflight expected"):
            os_replay.replay(app, driver, (240, 90))
        driver.send.assert_called_once_with(42, "probe", 813, 603)

    def run_protocol(self, driver, fail=None, platform="linux", ready="ready,1,573,513,English (US)",
                     output=None, trailing=()):
        rows = Path("evidence/m0a/wslg-anchored/focus.csv").read_text().splitlines()
        done = threading.Event()

        def observations():
            yield ready
            yield "probe,573.25,512.5"
            yield rows[0] + ",timing_ok"
            for i, line in enumerate(rows[1:]):
                # Withhold all timed observations until the last injection.
                if i == 1 and not done.wait(timeout=2):
                    return
                fields = line.split(",")
                fields[2] = str(1000 * int(fields[1]))
                yield ",".join(fields) + ",true"
            yield from trailing

        app = Mock(pid=42, stdout=observations())
        app.poll.return_value = None
        app.wait.return_value = 0
        output = output or io.StringIO()
        lines = os_replay.queue.Queue()
        with (patch.object(sys, "platform", platform), patch.object(os_replay, "time") as clock,
              patch.object(os_replay.queue, "Queue", return_value=lines), redirect_stdout(output)):
            clock.now = 0
            clock.perf_counter_ns.side_effect = lambda: clock.now
            # No queue checks or process polling between waking up and sending.
            empty = lines.empty
            awake = False

            def check_queue():
                self.assertFalse(awake)
                return empty()

            lines.empty = check_queue
            app.poll.side_effect = lambda: self.assertFalse(awake)

            def sleep(t):
                nonlocal awake
                awake = True
                clock.now += round(t * 1e9)
                if clock.now == 50_000_000:
                    clock.now += 4_000_000

            def send(pid, action, x, y):
                nonlocal awake
                awake = False
                if action == fail:
                    raise RuntimeError("partial send")
                if action == "ctrl-w":
                    done.set()

            clock.sleep.side_effect = sleep
            driver.send.side_effect = send
            try:
                os_replay.replay(app, driver, (240, 90))
            finally:
                done.set()
        return list(csv.DictReader(io.StringIO(output.getvalue())))

    def test_external_protocol(self):
        driver = Mock()
        rows = self.run_protocol(driver)
        self.assertEqual(len(rows), 603)
        self.assertEqual(driver.send.call_count, 504)
        self.assertEqual(driver.send.call_args_list[3].args, (42, "move", 1152, 423))
        self.assertEqual(driver.send.call_args_list[-1].args[1], "ctrl-w")
        driver.release.assert_not_called()
        self.assertEqual(rows[0]["layout"], "English (US)")
        self.assertEqual(rows[0]["probe_y"], "512.5")
        self.assertEqual([row["send_jitter_us"] for row in rows[1:4]], ["4000", "-4000", "0"])
        self.assertGreater(int(rows[1]["round_trip_us"]), 20_000_000)

    def test_blank_line_is_not_eof(self):
        for trailing in (("\n",), (" \r\n", "unexpected observation\n")):
            with self.subTest(trailing=trailing), self.assertRaisesRegex(ValueError, "extra observations"):
                self.run_protocol(Mock(), trailing=trailing)

    def test_failed_release_preserves_observations_and_send_error(self):
        driver = Mock()
        driver.release.side_effect = RuntimeError("release failure")
        output, errors = io.StringIO(), io.StringIO()
        with redirect_stderr(errors), self.assertRaisesRegex(RuntimeError, "partial send"):
            self.run_protocol(driver, fail="down", output=output)
        self.assertIn("release failure", errors.getvalue())
        self.assertEqual([row["action"] for row in csv.DictReader(io.StringIO(output.getvalue()))], ["start"])

    def test_release_after_partial_send(self):
        for action in ("board", "down", "move", "up", "ctrl-w"):
            driver = Mock()
            with self.subTest(action=action), self.assertRaisesRegex(RuntimeError, "partial send"):
                self.run_protocol(driver, fail=action)
            if action == "ctrl-w":  # board already released
                driver.release.assert_not_called()
            else:
                driver.release.assert_called_once_with(*driver.send.call_args.args[-2:])
