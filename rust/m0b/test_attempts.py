import json
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory

from attempts import fresh, selection


class Selection(unittest.TestCase):
    def test_failure_warning_and_slower_first_clean(self):
        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            (fresh(root) / "database.csv").touch()
            for warned, latency in [(True, 1), (False, 120), (False, 80)]:
                out = fresh(root)
                self.assertFalse((out / "database.csv").exists())
                (out / "build.json").touch()
                signal = {"warned": warned, "contended": False, "instrumentation_ready": True}
                report = {"contention": signal, "p95_ms_including_error": latency}
                (out / "report.json").write_text(json.dumps(report))
            result = selection(root)
            self.assertEqual(result["retained"], 3)
            self.assertEqual((result["completed"], result["total"]), (3, 4))
            self.assertEqual(result["p95_ms"], [1, 120, 80])


class Driver(unittest.IsolatedAsyncioTestCase):
    async def test_failed_enqueue_aborts_wait(self):
        from run import wait_for

        with TemporaryDirectory() as tmp:
            sender = Path(tmp) / "mira"
            sender.write_text("entry,m0b-v12-0033,42\ndriver-error,outbox full\n")
            with self.assertRaisesRegex(RuntimeError, "workload driver failed"):
                await wait_for(lambda: False, 1, sender)
