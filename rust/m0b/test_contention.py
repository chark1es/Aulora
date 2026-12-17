import unittest
from pathlib import Path
from tempfile import TemporaryDirectory

from contention import intervals, verify_contention
from reduce import receiver_stages


class Contention(unittest.TestCase):
    def check_capture(self, wait, contended):
        # Exclude the busy calibration interval before the first delivery.
        samples = [[0, 0, 1, 4], [100, 90, 2, 4], [200, 90 + wait, 3, 4], [300, 91 + wait, 4, 4]]
        log = {"scheduler": samples, "delivery": [["id", "1", "125"]], "paint": [["6", "175"]]}
        joins = {"id": (250, 0, "1", "1", "6")}
        with TemporaryDirectory() as tmp:
            out = Path(tmp)
            report = receiver_stages(log, joins, ["id"], out)
            signal = report["contention"]
            self.assertIs(signal["contended"], contended)
            self.assertEqual(signal["ui_wait_ns"], wait + 1)
            self.assertEqual(signal["ui_wait_peak_percent"], wait)
            self.assertEqual(signal["load1_peak"], 4)
            self.assertEqual(signal["cpu_count"], 4)
            self.assertEqual((out / "stages.csv").read_text(),
                             f"id,50,75,100,100,{wait},3.0,4,{int(contended)}\n")
            trace = "".join("scheduler," + ",".join(map(str, row)) + "\n" for row in samples)
            (out / "theo.csv").write_text(trace + "delivery,id,1,125\n")
            (out / "theo-display.csv").write_text("id,250,0,1,1,6\n")
            verify_contention(out, "theo", report, strict=False)
            if contended:
                with self.assertRaisesRegex(ValueError, "contended"):
                    receiver_stages(log, joins, ["id"], out, diagnostic=False)
                signal["contended"] = False
                with self.assertRaisesRegex(ValueError, "contended"):
                    verify_contention(out, "theo", report, strict=True)
            else:
                verify_contention(out, "theo", report, strict=True)
                self.assertEqual(receiver_stages(log, joins, ["id"], out, diagnostic=False)["contention"], signal)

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

    def test_missing_or_invalid_samples(self):
        for end in ([150, 5, 1, 4], [201, 0, 1, 4], [201, 10, float("nan"), 4],
                    [201, 10, 1, 0], [3_000_000_000, 10, 1, 4]):
            with self.subTest(end=end), self.assertRaises(ValueError):
                intervals([[0, 1, 1, 4], end], 100, 200)
