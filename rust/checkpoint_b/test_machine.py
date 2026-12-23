"""Substitutions, confirmations, rehearsal refusal and the Windows capture."""
import io
import json
import tempfile
import unittest
from pathlib import Path

from . import machine, scratch, windows
from .config import SLOTS, practice_runs
from .export import export

LINUX = {"os": "Ubuntu 24.04.1 LTS", "model": "Laptop 13 (AMD Ryzen 7040Series)",
         "cpu": "AMD Ryzen 5 7640U w/ Radeon 760M Graphics", "memory_gib": 15.3}


class Substitutions(unittest.TestCase):
    def test_reference_hardware_has_none(self):
        self.assertEqual(machine.substitutions("linux", LINUX), [])
        host = {"os": "Ubuntu 24.04 LTS", "cpus": 4, "memory_gib": 7.8}
        self.assertEqual(machine.substitutions("host", host), [])

    def test_any_difference_or_unreadable_value_is_a_substitution(self):
        for change in ({"cpu": "AMD Ryzen 7 7840U"}, {"os": "Debian 13"}, {"model": None},
                       {"memory_gib": 32.0}):
            self.assertTrue(machine.substitutions("linux", {**LINUX, **change}), change)
        self.assertTrue(machine.substitutions("host", {"os": "Ubuntu 24.04", "cpus": 8,
                                                       "memory_gib": 7.8}))


class Preflight(unittest.TestCase):
    def test_confirmations_are_recorded_as_confirmations(self):
        findings = [machine.judge("wired", True, "wired", ""),
                    machine.judge("wifi-off", None, "Wi-Fi is off", "")]
        results = machine.settle(findings, ask=lambda _: "yes")
        self.assertEqual(results["wired"], "measured")
        self.assertIn("not measured", results["wifi-off"])
        with self.assertRaisesRegex(SystemExit, "Not confirmed"):
            machine.settle(findings, ask=lambda _: "")

    def test_a_failure_says_how_to_fix_it(self):
        with self.assertRaisesRegex(SystemExit, "Turn it off"):
            machine.settle([machine.judge("wifi-off", False, "Wi-Fi is off", "Turn it off.")])

    def test_the_host_never_binds_every_interface(self):
        # Not a bind: an address the Host must refuse.
        for address, rehearsal in (("0.0.0.0", False), ("::", False), ("127.0.0.1", False),  # nosec B104
                                   ("192.0.2.1", True)):
            with self.assertRaises(SystemExit, msg=address):
                machine.check_bind(address, rehearsal)
        machine.check_bind("192.0.2.1", False)


class Rehearsal(unittest.TestCase):
    def test_export_refuses_rehearsal_output(self):
        with tempfile.TemporaryDirectory() as directory:
            session = Path(directory) / "session"
            (session / "runs").mkdir(parents=True)
            (session / "state.json").write_text(json.dumps({"kind": "rehearsal"}))
            with self.assertRaisesRegex(SystemExit, "rehearsal"):
                export(session, Path(directory) / "out")

    def test_an_export_names_every_substituted_attempt(self):
        with tempfile.TemporaryDirectory() as directory:
            session = Path(directory) / "session"
            attempt = session / "runs/mac-linux-r1-a1"
            attempt.mkdir(parents=True)
            (session / "state.json").write_text(json.dumps({"kind": "real"}))
            (attempt / "record.json").write_text(
                json.dumps({"kind": "real", "substitution_reasons": ["linux: cpu is another"]}))
            (attempt / "mira").write_text("raw log")
            out = Path(directory) / "out"
            export(session, out)
            self.assertIn("mac-linux-r1-a1: linux: cpu is another",
                          (out / "SUBSTITUTIONS.txt").read_text())
            self.assertFalse((out / "mac-linux-r1-a1/mira").exists(), "raw logs stay behind")

    def test_the_reference_reducer_refuses_xvfb_traces(self):
        import reduce

        log = {"screen": [["1", "1", "1", "5"]], "submit": [], "visible": [],
               "delivery": [], "insert": [], "present": [], "discard": [], "conversion": []}
        with self.assertRaisesRegex(ValueError, "bad delivery|presentation|submission"):
            reduce.displays(log, ["m0b-v12-0001"], False)


class Practice(unittest.TestCase):
    def test_practice_is_labelled_never_exported_and_covers_every_role(self):
        for slot in SLOTS:
            self.assertEqual(sorted(run.role(slot) for run in practice_runs()),
                             ["observer", "receiver", "sender"])
        with tempfile.TemporaryDirectory() as directory:
            session = Path(directory) / "session"
            (session / "tour-1/runs").mkdir(parents=True)
            (session / "PRACTICE.txt").write_text("practice")
            for path in (session, session / "tour-1"):
                (path / "state.json").write_text(json.dumps({"kind": "practice"}))
            for kind in (session, session / "tour-1"):
                with self.assertRaisesRegex(SystemExit, "practice"):
                    export(kind, Path(directory) / "out")

    def test_the_owner_review_list_comes_from_the_state_too(self):
        with tempfile.TemporaryDirectory() as directory:
            session = Path(directory) / "session"
            (session / "runs").mkdir(parents=True)
            state = {"kind": "real", "attempts": {"mac-linux-r1": [
                {"attempt": 1, "owner_review": "interrupted: nothing had started"}]}}
            (session / "state.json").write_text(json.dumps(state))
            out = Path(directory) / "out"
            export(session, out)
            self.assertIn("mac-linux-r1-a1", (out / "OWNER_REVIEW.txt").read_text())

    def test_temporary_copies_are_labelled_and_swept(self):
        with tempfile.TemporaryDirectory() as directory:
            session = Path(directory)
            (session / "runs/mac-linux-r1-a1").mkdir(parents=True)
            with scratch.directory(session / "runs/mac-linux-r1-a1") as copy:
                self.assertTrue((copy / scratch.MARKER).is_file())
                self.assertEqual(copy.parent, session / "scratch")
            for left in (session / "scratch/x", session / "tour-1/scratch/y"):
                left.mkdir(parents=True)
            scratch.sweep(session)
            self.assertFalse((session / "scratch").exists())
            self.assertFalse((session / "tour-1/scratch").exists())

    def test_the_kind_in_the_data_survives_a_move_without_labels(self):
        for where in ("state", "record"):
            with tempfile.TemporaryDirectory() as directory:
                session = Path(directory) / "moved"
                (session / "runs/mac-linux-r1-a1").mkdir(parents=True)
                kinds = {"state": "real", "record": "real", where: "practice"}
                (session / "state.json").write_text(json.dumps({"kind": kinds["state"]}))
                (session / "runs/mac-linux-r1-a1/record.json").write_text(
                    json.dumps({"kind": kinds["record"], "substitution_reasons": []}))
                with self.assertRaisesRegex(SystemExit, "practice", msg=where):
                    export(session, Path(directory) / "out")


class Windows(unittest.TestCase):
    def test_capture_commands_are_argument_lists_for_this_run_only(self):
        commands = windows.commands(Path("run/capture"))
        self.assertIn("--terminate_on_proc_exit", commands["presentmon"])
        self.assertIn("--qpc_time", commands["presentmon"])
        self.assertEqual(commands["stop"], ["logman", "stop", windows.SESSION, "-ets"])
        self.assertIn(str(Path("run/capture.etl")), commands["export"][1])

    def test_only_present_and_discard_lines_are_appended(self):
        joined = "submit,0,1\npresent,0,9,0,16666667\ndiscard,1\ncapture-start,0\n"
        self.assertEqual(windows.append_feedback("ready,0", joined),
                         "ready,0\npresent,0,9,0,16666667\ndiscard,1\n")
        with self.assertRaisesRegex(ValueError, "capture-error"):
            windows.append_feedback("ready,0\n", "submit,0,1\n")

    def test_the_join_accepts_a_log_shaped_like_m0bs(self):
        import presentmon

        log = ("viewport,1440,900\nqpc,7,0,1000000000,16666667\nwindow=1 surface_generation=1\n"
               "conversion,0,90,95,99\nprobe,0,0,1,2,3\nsubmit,0,100\nvisible,1,1,0,m0b-v12-0001\n"
               "scheduler-unavailable,windows\n")
        events = ("7,3,200,frame=0 chain=0x1 phase=0\n7,3,201,start\n"
                  "7,3,210,frame=0 chain=0x1 phase=1\ncomplete,1000000000\n")
        metrics = ("ProcessID,Runtime,SwapChainAddress,Dropped,QPCTime,msUntilDisplayed\n"
                   "7,DXGI,0x1,0,201,1.5\n")
        joined = presentmon.join(log, io.StringIO(events), io.StringIO(metrics))
        self.assertIn("present,0,1500201,0,16666667", windows.append_feedback(log, joined))


if __name__ == "__main__":
    unittest.main()
