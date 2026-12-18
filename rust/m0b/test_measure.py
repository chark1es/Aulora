import io
import sys
import unittest

from fixture import fixture
from proxy import Proxy
from reduce import calibrate, correct, presentations, samples


def clock(offset=0):
    return [[i, j, i*10**9+j*100, i*10**9+j*100+offset+10, i*10**9+j*100+20]
            for i in range(5) for j in range(8)]


class Evidence(unittest.TestCase):
    def test_clock(self):
        raw = clock()
        raw[0][-1] += 5_000_000
        selected = samples(raw)
        self.assertEqual(selected[0], (110, 0, 10))
        self.assertEqual(correct([(0, 4, 3), (20, 8, 2)], 10), (16, 7))
        with self.assertRaises(ValueError):
            correct(selected, 0)

    def test_probe_failures(self):
        raw = clock()
        with self.assertRaises(ValueError):
            samples(raw[:-1])
        for row in raw[:8]:
            row[-1] += 1_000_000
        with self.assertRaises(ValueError):
            samples(raw)
        skewed = clock()
        for row in skewed[8:16]:
            row[3] += 3_000_000
        with self.assertRaises(ValueError):
            calibrate({"probe": skewed}, {"probe": skewed})

    def test_native_feedback(self):
        log = {"submit": [["0", "5"], ["1", "8"]], "discard": [["0"]],
               "conversion": [["0", "15", "4", "17"], ["1", "20", "7", "22"]],
               "present": [["1", "10", "0", "16666667"]]}
        self.assertEqual(presentations(log, False), {("1", "1", "1"): (24, 1)})
        log["discard"].append(["1"])
        with self.assertRaises(ValueError):
            presentations(log, False)
        log["discard"].clear()
        with self.assertRaises(ValueError):
            presentations(log, False)

    @unittest.skipUnless(sys.platform == "linux", "Xvfb diagnostics only")
    def test_diagnostic_excludes_gpui_suite_and_releases_on_exit(self):
        import fcntl
        import os
        from pathlib import Path

        from run import isolated_display

        crate = Path(__file__).resolve().parents[1] / "crates/ui-gpui"
        fd = os.open(crate, os.O_RDONLY | os.O_DIRECTORY)
        self.addCleanup(os.close, fd)
        with isolated_display(), self.assertRaises(BlockingIOError):
            fcntl.flock(fd, fcntl.LOCK_SH | fcntl.LOCK_NB)
        fcntl.flock(fd, fcntl.LOCK_SH | fcntl.LOCK_NB)
        with self.assertRaisesRegex(TimeoutError, "Stop aulora-ui-gpui"), isolated_display(timeout=0):
            self.fail("shared lock ignored")

    def test_receiver_stages_use_presented_frame(self):
        from pathlib import Path
        from tempfile import TemporaryDirectory

        from reduce import receiver_stages

        log = {"delivery": [["id", "1", "100"]], "scheduler": [[0, "1:9:10", "2:9:0", 2, 4], [200, "1:9:30", "2:9:1", 3, 4]],
               "paint": [["6", "120"], ["7", "180"]]}
        joins = {"id": (200, 0, "1", "1", "7")}
        with TemporaryDirectory() as tmp:
            out = Path(tmp)
            result = receiver_stages(log, joins, ["id"], out)
            self.assertEqual(result["delivery_to_paint_p95_ms"], 0.00008)
            self.assertEqual((out / "stages.csv").read_text(), "id,80,20,0,200,20,20,1,1,3.0,4,10.5,0,1\n")
            log["paint"].pop()
            with self.assertRaisesRegex(ValueError, "missing receiver paint"):
                receiver_stages(log, joins, ["id"], out)
            log["paint"].append(["7", "201"])
            with self.assertRaisesRegex(ValueError, "clock order"):
                receiver_stages(log, joins, ["id"], out)

    def test_first_ack_only(self):
        ids = fixture()
        proxy = Proxy(None, ids, io.StringIO(), False)
        frame = {"id": ids[9], "body": ids[9], "epoch": 42}
        ack = {"id": ids[9], "seq": 10}
        proxy.attempt(frame)
        self.assertTrue(proxy.drop(ack))
        with self.assertRaises(ValueError):
            proxy.attempt(dict(frame, epoch=43))
        proxy.attempt(frame)
        self.assertFalse(proxy.drop(ack))
        proxy.attempt(frame)
        self.assertEqual(len(proxy.attempts[ids[9]]), 3)
        self.assertIn("reject,-,changed retry", proxy.log.getvalue())
        retry = {"id": ids[0], "body": ids[0], "epoch": 42}
        proxy.attempt(retry)
        proxy.attempt(retry)
        self.assertEqual(len(proxy.attempts[ids[0]]), 2)

    def test_observer_clock_brackets_denials_and_retries(self):
        from reduce import check_denials
        second = 10**9
        clock_data = [(n * second, 50, 10) for n in range(12)]
        rows = [[stage, kind, "0", "Denied", n * second, n * second + 1000]
                for n, (stage, kind) in zip((1, 2, 5, 6, 9, 10),
                    ((stage, kind) for stage in ("before", "during", "after")
                     for kind in ("Subscribe", "Replay")))]

        def check(data, probes=clock_data, retry=8 * second):
            check_denials(probes, data, (4.5 * second, 20), (7 * second, 20), retry)

        check(rows)
        with self.assertRaises(ValueError):
            check(rows, clock_data[:-2])
        with self.assertRaises(ValueError):
            check(rows, retry=10 * second)
        for index, time in ((1, 4.6), (2, 3), (3, 7.2), (4, 6.5)):
            changed = [row.copy() for row in rows]
            changed[index][-2:] = [int(time * second), int(time * second) + 1]
            with self.assertRaises(ValueError):
                check(changed)

    def test_reference_direction_and_strict_gate(self):
        from pathlib import Path
        from unittest.mock import patch

        import reduce
        sender = {"viewport": [["1440", "1800"]], "insert": [["id", "1", "0"]]}
        receiver = {"viewport": sender["viewport"], "entry": [], "ack": [], "insert": [["id", "1", "1"]]}
        with (patch("reduce.fixture", return_value=["id"]),
              patch("reduce.records", side_effect=[sender, receiver] * 3) as logs,
              patch("reduce.displays", return_value={"id": (42,)}) as joins,
              patch("reduce.write"),
              patch("reduce.receiver_stages", return_value={}),
              patch("reduce.latency", side_effect=[200, 200.001, 300])):
            out = Path("run")
            self.assertEqual(reduce.report(out, False, "theo")["receiver"], "mira")
            self.assertEqual(logs.call_args_list[0].args[0], out / "theo.csv")
            self.assertFalse(joins.call_args.args[-1])
            with self.assertRaises(ValueError):
                reduce.report(out, False, "mira")
            self.assertTrue(reduce.report(out, True, "mira")["diagnostic"])

    def test_workload_rejects_slow_or_bunched_sends(self):
        from reduce import MS, cadence

        times = [i * 100 * MS for i in range(1000)]
        cadence(times)
        for step in (101, 200):
            with self.assertRaisesRegex(ValueError, "duration"):
                cadence([i * step * MS for i in range(1000)])
        times[500] += 30 * MS
        with self.assertRaisesRegex(ValueError, "cadence"):
            cadence(times)

    def test_strict_requires_both_directions(self):
        from pathlib import Path
        from tempfile import TemporaryDirectory
        from unittest.mock import call, patch

        from run import reference

        with TemporaryDirectory() as tmp:
            a, b = Path(tmp) / "a", Path(tmp) / "b"
            for path in (a, b):
                path.mkdir()
                (path / "report.json").touch()
            with (patch("run.reduce_run", side_effect=[{}, ValueError("slow")]) as gate,
                  self.assertRaisesRegex(ValueError, "slow")):
                reference(a, b, "mira")
            self.assertEqual(gate.call_args_list, [call(a, "mira"), call(b, "theo")])
            self.assertFalse(any(Path(tmp).glob("*/report.json")))
            with self.assertRaises(ValueError):
                reference(a, a, "theo")

    def test_strict_requires_history_and_local_capture_needs_a_completed_attempt(self):
        from unittest.mock import patch
        import provenance

        with patch("provenance.git", return_value="true"), self.assertRaisesRegex(ValueError, "full Git history"):
            provenance.verify_inputs("a" * 40, "a" * 40, strict=True)
        with (patch("provenance.clean_revision", return_value="b" * 40),
              patch("provenance.attempts", return_value=[]),
              self.assertRaisesRegex(ValueError, "no complete local capture for mira")):
            provenance.verify_run("mira", local=True)

    def test_capture_and_rebuild_remap_the_checkout_as_one_argument(self):
        from pathlib import Path
        from unittest.mock import patch
        import provenance

        with patch("provenance.ROOT", Path("/other checkout/rust")):
            env = provenance.build_environment()
        self.assertEqual(env["CARGO_INCREMENTAL"], "0")
        self.assertEqual(env["CONST_RANDOM_SEED"], "aulora-m0b-diagnostic-v1")
        self.assertEqual(env["CARGO_ENCODED_RUSTFLAGS"],
                         "--remap-path-prefix=/other checkout/rust=/aulora/rust")

    def test_manifest_and_clean_worktree(self):
        from unittest.mock import patch

        import provenance

        with patch("provenance.git", return_value=" M file"), self.assertRaisesRegex(ValueError, "dirty"):
            provenance.record(None)
        binaries = {name: "a" * 64 for name in provenance.BINARIES}
        build = {"commit": "c" * 40, "binaries": binaries}
        manifest = dict(build, command=provenance.BUILD, compiler="rustc 1.100.0")
        provenance.check_manifest(build, manifest)
        tampered = dict(build, binaries=dict(binaries, **{"aulora-desktop": "b" * 64}))
        with self.assertRaisesRegex(ValueError, "manifest"):
            provenance.check_manifest(tampered, manifest)

    def test_verify_hashes_executables_and_rejects_missing_in_strict_mode(self):
        from pathlib import Path
        from tempfile import TemporaryDirectory
        from unittest.mock import patch

        import provenance

        with TemporaryDirectory() as tmp:
            binary = Path(tmp) / "desktop"
            with patch.object(provenance, "BINARIES", {"desktop": binary}):
                binary.write_bytes(b"original")
                expected = provenance.executables()
                provenance.verify_executables(expected, strict=True)
                binary.write_bytes(b"changed")
                with self.assertRaisesRegex(ValueError, "digest mismatch"):
                    provenance.verify_executables(expected)
                binary.unlink()
                with self.assertRaisesRegex(ValueError, "missing"):
                    provenance.verify_executables(expected, strict=True)
                with patch("provenance.subprocess.run", side_effect=lambda *a, **kw: binary.write_bytes(b"original")):
                    provenance.verify_executables(expected)
