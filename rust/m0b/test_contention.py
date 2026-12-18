import unittest
from pathlib import Path
from tempfile import TemporaryDirectory

from contention import intervals, summary, verify_contention
from reduce import receiver_stages


class Contention(unittest.TestCase):
    def check_capture(self, wait, contended):
        # Exclude the busy calibration interval before the first delivery.
        samples = [[0, "1:9:0 2:9:0", "3:9:1", 1, 4], [100, "1:9:90 2:9:0", "3:9:1", 2, 4],
                   [200, f"1:9:90 2:9:{wait}", "3:9:6", 3, 4], [300, f"1:9:91 2:9:{wait}", "3:9:6", 4, 4]]
        log = {"scheduler": samples, "delivery": [["id", "1", "125"]], "paint": [["6", "175"]]}
        joins = {"id": (250, 0, "1", "1", "6")}
        with TemporaryDirectory() as tmp:
            out = Path(tmp)
            report = receiver_stages(log, joins, ["id"], out)
            signal = report["contention"]
            self.assertIs(signal["contended"], contended)
            self.assertEqual(signal["total_wait_ns"], wait + 6)
            self.assertEqual(signal["receiver_peak_percent"], wait)
            self.assertEqual(signal["load1_peak"], 4)
            self.assertEqual(signal["cpu_count"], 4)
            self.assertEqual((out / "stages.csv").read_text(),
                             f"id,50,75,100,100,{wait},{wait},5,5,3.0,4,{wait+5}.0,{int(not contended)},{int(contended)}\n")
            trace = "".join("scheduler," + ",".join(map(str, row)) + "\n" for row in samples)
            (out / "theo.csv").write_text(trace + "delivery,id,1,125\n")
            (out / "theo-display.csv").write_text("id,250,0,1,1,6\n")
            verify_contention(out, "theo", report, strict=False)
            for row in samples:
                row[2] = "-"
            if contended:
                with self.assertRaisesRegex(ValueError, "contended"):
                    receiver_stages(log, joins, ["id"], out, diagnostic=False)
                signal["contended"] = False
                with self.assertRaisesRegex(ValueError, "contended"):
                    verify_contention(out, "theo", report, strict=True)
            else:
                verify_contention(out, "theo", report, strict=True)
                native = receiver_stages(log, joins, ["id"], out, diagnostic=False)
                self.assertEqual(native["contention"]["receiver_peak_percent"], wait)

    def test_warning_at_threshold(self):
        self.check_capture(5, False)

    def test_contended_over_threshold(self):
        self.check_capture(6, True)

    def test_only_non_linux_reference_can_omit_schedstat(self):
        log = {"delivery": [["id", "1", "125"]]}
        joins = {"id": (250, 0, "1", "1", "6")}
        with self.assertRaisesRegex(ValueError, "scheduler coverage"):
            receiver_stages(log, joins, ["id"], None, diagnostic=False)
        log["scheduler-unavailable"] = [["macos"]]
        self.assertEqual(receiver_stages(log, joins, ["id"], None, diagnostic=False), {})
        with self.assertRaisesRegex(ValueError, "scheduler coverage"):
            receiver_stages(log, joins, ["id"], None)

    def test_xvfb_alone_can_contend(self):
        rows = [[0, "1:9:10", "2:9:50 3:9:10", 0, 4], [100, "1:9:10", "2:9:51 3:9:25", 0, 4]]
        windows = intervals(rows, 1, 99)
        report = summary(windows, False)
        self.assertEqual(report["xvfb_peak_percent"], 15)
        self.assertEqual(report["thread_wait_max_ns"], 15)
        self.assertEqual(report["total_wait_ns"], 16)
        with self.assertRaisesRegex(ValueError, "contended"):
            summary(windows, True)

    def test_native_worker_churn(self):
        rows = [[0, "1:9:10 2:9:100", "-", 0, 4], [100, "1:9:11 3:9:12", "-", 0, 4]]
        window, = intervals(rows, 1, 99, diagnostic=False)
        self.assertEqual((window.receiver_max, window.receiver_total), (12, 13))
        with self.assertRaises(ValueError):
            intervals(rows, 1, 99)

    def test_delayed_interval_is_not_clean(self):
        rows = [[0, "1:9:0", "2:9:0", 1, 4], [1_800_000_000, "1:9:150000000", "2:9:0", 1, 4]]
        with self.assertRaisesRegex(ValueError, "instrumentation starved"):
            intervals(rows, 100, 200)

    def test_missing_or_invalid_samples(self):
        for end in ([150, "1:9:5", "2:9:1", 1, 4], [201, "1:9:0", "2:9:1", 1, 4],
                    [201, "1:9:10", "2:9:1", float("nan"), 4], [201, "1:9:10", "2:9:1", 1, 0],
                    [201, "1:9:1 1:9:2", "2:9:1", 1, 4], [201, "1:9:1", "", 1, 4]):
            with self.subTest(end=end), self.assertRaises(ValueError):
                intervals([[0, "1:9:1", "2:9:1", 1, 4], end], 100, 200)

    def test_archived_theo_to_mira(self):
        # Exact maxima and totals from 5779f62d stages.csv, including an
        # aggregate-only failure on the first delivery.
        from contention import Interval
        first = Interval(6005811184, 750682311, 11654686, 53457341, 36349893, 36349893, 4.51, 14)
        worst = Interval(9014608133, 750710538, 55168304, 191827827, 71359688, 71359688, 4.51, 14)
        report = summary([first, worst], False)
        self.assertAlmostEqual(report["path_peak_percent"], 35.058455, places=6)
        self.assertEqual(report["contended_intervals"], 2)
        with self.assertRaisesRegex(ValueError, "contended"):
            summary([first], True)

    def test_warning_and_thread_only_failure(self):
        for wait, warned, contended in [(4, False, False), (5, True, False), (6, False, True)]:
            rows = [[0, "1:9:0", "-", 0, 4], [100, f"1:9:{wait}", "-", 0, 4]]
            report = summary(intervals(rows, 1, 99, diagnostic=False), False)
            self.assertEqual((report["warned"], report["contended"]), (warned, contended))

    def test_zero_wait_is_not_evidence(self):
        windows = intervals([[t, "1:9:0", "2:9:0", 0, 4] for t in (0, 100, 200)], 1, 199)
        self.assertFalse(summary(windows, False)["instrumentation_ready"])
        with self.assertRaisesRegex(ValueError, "instrumentation not ready"):
            summary(windows, True)

    def test_reused_tid_counts_new_lifetime(self):
        rows = [[0, "1:9:100", "2:9:1", 0, 4], [100, "1:10:7", "2:10:4", 0, 4]]
        window, = intervals(rows, 1, 99)
        self.assertEqual((window.receiver_total, window.xvfb_total), (7, 4))
