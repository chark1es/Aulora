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
    async def test_wait_for_last_screen_on_both_clients(self):
        import asyncio
        from run import drain_screens
        from reduce import ViewportOverflow

        with TemporaryDirectory() as tmp:
            paths = [Path(tmp) / member for member in ("mira", "theo")]
            prefix = "delivery,last,1000,1\ninsert,last,999,1000\n"
            paint = "visible,1,1,42,last\npaint,42,2\n"
            screen = "screen,1,1,42,3\n"
            paths[0].write_text(prefix + paint + screen)
            paths[1].write_text(prefix)
            with self.assertRaisesRegex(ViewportOverflow, "theo.*unpainted.*last"):
                await drain_screens(paths, {"last"}, .02)
            paths[1].write_text(prefix + paint + "screen,1,1,41,3\nscreen,1,1,42,")
            with self.assertRaisesRegex(TimeoutError, "theo.*last.*42"):
                await drain_screens(paths, {"last"}, .02)
            asyncio.get_running_loop().call_later(.02, paths[1].write_text, prefix + paint + screen)
            await drain_screens(paths, {"last"}, 1)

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
    def test_only_pinned_cpu_tick_fractions_count(self):
        from unittest.mock import patch
        from quiet import busy_cpus, cpu_ticks

        rows = """cpu 123456 0 0 0
cpu0 250 0 0 250 0 0 0 0 200 0
cpu1 350 0 0 100 50 0 0 0 0 0
cpu2 500 0 0 0 0 0 0 0 0 0"""
        with patch("quiet.Path.read_text", return_value=rows):
            self.assertEqual(busy_cpus([(0, 0), (0, 0)], cpu_ticks()), 1.2)

    def test_nested_quota_and_affinity_limit_capacity(self):
        from unittest.mock import patch
        from quiet import cpu_capacity

        with TemporaryDirectory() as tmp, patch("quiet.os.sched_getaffinity", return_value={0, 1}):
            root = Path(tmp)
            (root / "a/b").mkdir(parents=True)
            member = root / "membership"
            member.write_text("0::/a/b")
            (root / "a/b/cpu.max").write_text("max 100000")
            self.assertEqual(cpu_capacity(root, member), 2)
            (root / "a/cpu.max").write_text("150000 100000")
            self.assertEqual(cpu_capacity(root, member), 1.5)

    def test_admits_first_jointly_quiet_sample_after_build(self):
        from unittest.mock import patch
        from quiet import quiet_window
        from provenance import verify_gate

        with TemporaryDirectory() as tmp:
            out = Path(tmp)
            with (patch("quiet.cpu_capacity", return_value=14),
                  patch("quiet.os.getloadavg", side_effect=[(8.8,), (7,)]),
                  patch("quiet.time.monotonic", side_effect=[0, 0, 5, 5, 10]),
                  patch("quiet.time.sleep"),
                  patch("quiet.cpu_ticks", side_effect=[[(0, 0)] * 2, [(0, 500)] * 2] * 2)):
                environment = quiet_window(out)
            self.assertEqual(environment["load1"], [8.8, 7])
            (out / "build.json").write_text(json.dumps({"environment": environment}))
            verify_gate(out, {"complete": True})

    @staticmethod
    def timeout_clock():
        windows = [t for start in range(0, 155, 5) for t in (start, start + 5)]
        return [0, *windows, 155.1, 155.1, 160]

    def test_busy_host_vetoes_even_idle_client_cpus(self):
        from unittest.mock import patch
        from provenance import verify_gate
        from quiet import HostBusy, quiet_window

        with TemporaryDirectory() as tmp:
            out = Path(tmp)
            with (patch("quiet.cpu_capacity", return_value=14),
                  patch("quiet.os.getloadavg", return_value=(13, 0, 0)),
                  patch("quiet.time.monotonic", side_effect=self.timeout_clock()),
                  patch("quiet.time.sleep"),
                  patch("quiet.cpu_ticks", side_effect=[[(0, 0)] * 2, [(0, 500)] * 2] * 31)):
                with self.assertRaises(HostBusy):
                    quiet_window(out)
            row = {"complete": False, "failure": "HostBusy"}
            verify_gate(out, row)
            with self.assertRaises(ValueError):
                verify_gate(out, row | {"complete": True})
            (out / "traces.zip").touch()
            with self.assertRaises(ValueError):
                verify_gate(out, row)

    def test_legacy_timeout_rejects_traces_without_git_history(self):
        from shutil import copytree
        from provenance import REPORT, ROOT, legacy_timeout

        with TemporaryDirectory() as tmp:
            out = Path(tmp) / "1"
            copytree(ROOT / REPORT / "supplemental/3650b9c8/mira/1", out)
            row = {"complete": False, "failure": "TimeoutError", "window": True}
            legacy_timeout(out, row)
            (out / "traces.json").touch()
            with self.assertRaises(ValueError):
                legacy_timeout(out, row)

    def test_timeout_waits_out_remaining_budget(self):
        from unittest.mock import patch
        from provenance import verify_gate
        from quiet import quiet_window

        with TemporaryDirectory() as tmp:
            out = Path(tmp)
            with (patch("quiet.os.getloadavg", return_value=(0, 0, 0)),
                  patch("quiet.time.monotonic", side_effect=self.timeout_clock()),
                  patch("quiet.time.sleep") as sleep,
                  patch("quiet.cpu_ticks", side_effect=[[(0, 0)] * 2, [(500, 0)] * 2] * 31)):
                with self.assertRaises(TimeoutError):
                    quiet_window(out)
                self.assertAlmostEqual(sleep.call_args.args[0], 4.9)
            gate = json.loads((out / "gate.json").read_text())
            self.assertEqual((gate["sampled"], gate["elapsed"]), (155, 160))
            verify_gate(out, {"complete": False, "failure": "TimeoutError"})

    def test_timeout_rejects_incomplete_or_discontinuous_samples(self):
        from provenance import verify_gate
        from quiet import SETUP

        with TemporaryDirectory() as tmp:
            out = Path(tmp)
            for count, sampled in ((1, 5), (20, 100), (20, 155), (31, 160)):
                gate = SETUP | {"host_cpus": 2, "load1": [3] * count, "samples": [2] * count,
                                "sampled": sampled, "elapsed": 160}
                (out / "gate.json").write_text(json.dumps(gate))
                with self.subTest(count=count, sampled=sampled), self.assertRaises(ValueError):
                    verify_gate(out, {"complete": False, "failure": "HostBusy"})

    def test_timeout_requires_full_window_and_no_quiet_sample(self):
        from provenance import verify_gate
        from quiet import SETUP

        with TemporaryDirectory() as tmp:
            out = Path(tmp)
            row = {"complete": False, "failure": "TimeoutError"}
            for samples, elapsed in (([1.21] * 31, 159.99), ([1.2, 2], 160), ([2, 1.1], 10),
                                     ([2, 1.1], 160), ([2.01], 160), ([2], 5)):
                gate = SETUP | {"host_cpus": 2, "load1": [1] * len(samples), "samples": samples, "elapsed": elapsed}
                (out / "gate.json").write_text(json.dumps(gate))
                with self.subTest(gate=gate), self.assertRaises(ValueError):
                    verify_gate(out, row)

    def test_timeout_after_admission_requires_bound_backend_trace(self):
        from zipfile import ZipFile
        from provenance import archived_digest, verify_gate
        from quiet import SETUP

        with TemporaryDirectory() as tmp:
            out = Path(tmp)
            row = {"complete": False, "failure": "TimeoutError"}
            gate = SETUP | {"host_cpus": 2, "load1": [1, 1], "samples": [2, 1.2], "elapsed": 10}
            (out / "gate.json").write_text(json.dumps(gate))
            with ZipFile(out / "traces.zip", "w") as archive:
                archive.writestr("backend.csv", "123,clock,456\n")
            manifest = out / "traces.json"
            manifest.write_text(json.dumps(archived_digest(out)))
            verify_gate(out, row)
            manifest.write_text("{}")
            with self.assertRaisesRegex(ValueError, "digest"):
                verify_gate(out, row)
            with ZipFile(out / "traces.zip", "w") as archive:
                archive.writestr("backend.csv", "")
            manifest.write_text(json.dumps(archived_digest(out)))
            with self.assertRaisesRegex(ValueError, "clock"):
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
