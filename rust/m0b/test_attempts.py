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
            for warned, latency, attempts in [(True, 1, 1100), (False, 10, 1101),
                                              (False, 120, 1100), (False, 80, 1100)]:
                out = fresh(root)
                self.assertFalse((out / "database.csv").exists())
                (out / "build.json").touch()
                signal = {"warned": warned, "contended": False, "instrumentation_ready": True}
                report = {"attempts": attempts, "contention": signal, "p95_ms_including_error": latency}
                (out / "report.json").write_text(json.dumps(report))
            result = selection(root)
            self.assertEqual(result["retained"], 4)
            self.assertEqual((result["completed"], result["total"]), (4, 5))
            self.assertEqual(result["p95_ms"], [1, 10, 120, 80])
            self.assertEqual(result["median_p95_ms"], 45)


class Driver(unittest.IsolatedAsyncioTestCase):
    async def test_failed_enqueue_aborts_wait(self):
        from run import wait_for

        with TemporaryDirectory() as tmp:
            sender = Path(tmp) / "mira"
            sender.write_text("entry,m0b-v12-0033,42\ndriver-error,outbox full\n")
            with self.assertRaisesRegex(RuntimeError, "workload driver failed"):
                await wait_for(lambda: False, 1, sender)


class Archives(unittest.TestCase):
    def test_rewritten_ledger_and_zip_fail(self):
        from shutil import copytree
        from zipfile import ZipFile

        from provenance import REPORT, ROOT, verify_series

        root = ROOT / REPORT
        ledger = json.loads((root / "attempts.json").read_text())
        revision = next(rev for rev in ledger if rev.startswith("10b4e6c8"))
        trials = ledger[revision]["mira"]
        path = Path("supplemental") / revision[:8] / "mira"
        with TemporaryDirectory() as tmp:
            dest = Path(tmp)
            copytree(root / path, dest / path)
            verify_series(dest, revision, "mira", trials, False)
            with self.assertRaisesRegex(ValueError, "ledger mismatch"):
                verify_series(dest, revision, "mira", trials | {"retained": 1}, False)
            with ZipFile(dest / path / "1/traces.zip", "a") as archive:
                archive.writestr("extra.csv", "extra")
            with self.assertRaisesRegex(ValueError, "digest mismatch"):
                verify_series(dest, revision, "mira", trials, False)


class Gate(unittest.TestCase):
    def test_timeout_records_time_after_a_stalled_sample_write(self):
        from unittest.mock import patch

        from provenance import verify_gate
        from quiet import quiet_window

        with TemporaryDirectory() as tmp:
            out = Path(tmp)
            with (patch("quiet.time.monotonic", side_effect=[0, 0, 0, 5, 5, 180, 180]),
                  patch("quiet.time.sleep"), patch("quiet.busy_ticks", side_effect=[0, 1000]),
                  patch("quiet.os.sysconf", return_value=100)):
                with self.assertRaises(TimeoutError):
                    quiet_window(out)
            gate = json.loads((out / "gate.json").read_text())
            self.assertEqual((gate["sampled"], gate["elapsed"]), (5, 180))
            verify_gate(out, {"complete": False, "failure": "TimeoutError"})

    def test_filesystem_times_cannot_qualify_a_current_timeout(self):
        from provenance import verify_gate
        from quiet import SETUP

        with TemporaryDirectory() as tmp:
            out = Path(tmp)
            row = {"complete": False, "failure": "TimeoutError", "window": "historical"}
            (out / "gate.json").write_text(json.dumps(SETUP | {"samples": [2], "elapsed": 5}))
            window = {"created_ns": 0, "last_write_ns": 170_000_000_000}
            (out / "window.json").write_text(json.dumps(window))
            verify_gate(out, row, current=False)
            with self.assertRaises(ValueError):
                verify_gate(out, row)

    def test_timeout_requires_full_window_and_no_quiet_sample(self):
        from provenance import verify_gate
        from quiet import SETUP

        with TemporaryDirectory() as tmp:
            out = Path(tmp)
            row = {"complete": False, "failure": "TimeoutError"}
            for samples in ([1.21] * 31, [1.2] + [2] * 30, [2]):
                gate = SETUP | {"samples": samples, "elapsed": len(samples) * 5.01}
                (out / "gate.json").write_text(json.dumps(gate))
                if min(samples) > 1.2 and len(samples) == 31:
                    verify_gate(out, row)
                else:
                    with self.assertRaises(ValueError):
                        verify_gate(out, row)

    def test_quiet_host_pins_both_clients(self):
        from unittest.mock import patch

        from quiet import docker_client
        from seed import sql

        with patch.dict("os.environ", M0B_QUIET="1", DATABASE_URL="postgres:///fixture"):
            prefix = ["taskset", "-c", "0,1"]
            with patch("seed.subprocess.check_output", return_value="1\n") as command:
                self.assertEqual(sql("SELECT 1"), ["1"])
                self.assertEqual(command.call_args.args[0][:4], prefix + ["psql"])
            self.assertEqual(docker_client(["/bin/docker"]), prefix + ["env", "GOMAXPROCS=1", "/bin/docker"])
