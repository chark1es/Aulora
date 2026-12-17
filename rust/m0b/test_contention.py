import unittest
from pathlib import Path
from tempfile import TemporaryDirectory

from contention import intervals, summary, verify_contention
from reduce import receiver_stages


class Contention(unittest.TestCase):
    def check_capture(self, wait, contended):
        # Exclude the busy calibration interval before the first delivery.
        samples = [[0, "1:0 2:0", "3:1", 1, 4], [100, "1:90 2:0", "3:1", 2, 4],
                   [200, f"1:90 2:{wait}", "3:8", 3, 4], [300, f"1:91 2:{wait}", "3:8", 4, 4]]
        log = {"scheduler": samples, "delivery": [["id", "1", "125"]], "paint": [["6", "175"]]}
        joins = {"id": (250, 0, "1", "1", "6")}
        with TemporaryDirectory() as tmp:
            out = Path(tmp)
            report = receiver_stages(log, joins, ["id"], out)
            signal = report["contention"]
            self.assertIs(signal["contended"], contended)
            self.assertEqual(signal["total_wait_ns"], wait + 8)
            self.assertEqual(signal["receiver_peak_percent"], wait)
            self.assertEqual(signal["load1_peak"], 4)
            self.assertEqual(signal["cpu_count"], 4)
            self.assertEqual((out / "stages.csv").read_text(),
                             f"id,50,75,100,100,{wait},{wait},7,7,3.0,4,{int(contended)}\n")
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

    def test_clean_at_threshold(self):
        self.check_capture(10, False)

    def test_contended_over_threshold(self):
        self.check_capture(11, True)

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
        rows = [[0, "1:10", "2:50 3:10", 0, 4], [100, "1:10", "2:51 3:25", 0, 4]]
        windows = intervals(rows, 1, 99)
        report = summary(windows, False)
        self.assertEqual(report["xvfb_peak_percent"], 15)
        self.assertEqual(report["thread_wait_max_ns"], 15)
        self.assertEqual(report["total_wait_ns"], 16)
        with self.assertRaisesRegex(ValueError, "contended"):
            summary(windows, True)

    def test_native_worker_churn(self):
        rows = [[0, "1:10 2:100", "-", 0, 4], [100, "1:11 3:12", "-", 0, 4]]
        window, = intervals(rows, 1, 99, diagnostic=False)
        self.assertEqual((window.receiver_max, window.receiver_total), (12, 13))
        with self.assertRaises(ValueError):
            intervals(rows, 1, 99)

    def test_delayed_interval_is_not_clean(self):
        rows = [[0, "1:0", "2:0", 1, 4], [1_800_000_000, "1:150000000", "2:0", 1, 4]]
        with self.assertRaisesRegex(ValueError, "instrumentation not ready"):
            intervals(rows, 100, 200)

    def test_missing_or_invalid_samples(self):
        for end in ([150, "1:5", "2:1", 1, 4], [201, "1:0", "2:1", 1, 4],
                    [201, "1:10", "2:1", float("nan"), 4], [201, "1:10", "2:1", 1, 0],
                    [201, "1:1 1:2", "2:1", 1, 4], [201, "1:1", "", 1, 4]):
            with self.subTest(end=end), self.assertRaises(ValueError):
                intervals([[0, "1:1", "2:1", 1, 4], end], 100, 200)
