"""App exits, leftover folders, process trees and the Windows capture commands."""
import os
import sys
import tempfile
import time
import unittest
from pathlib import Path

from . import agent, harness, procs, windows
from .crash import app_exit
from .evidence import FAULT, UNUSABLE

LAUNCHER = ("probe,1,0,1,2,3\nthread 'main' panicked at src/live.rs:12:\nthe journal is gone\n"
            "Traceback (most recent call last):\n  File \"run.py\"\n"
            "subprocess.CalledProcessError: Command '[...]' returned non-zero exit status 101.\n")


class Exits(unittest.TestCase):
    def test_a_crash_is_told_in_the_apps_words(self):
        event, reason = app_exit(LAUNCHER, 1)
        self.assertEqual(event, FAULT)
        self.assertIn("panicked at src/live.rs:12: the journal is gone", reason)
        self.assertNotIn("CalledProcessError", reason)

    def test_a_closed_window_or_a_launcher_that_failed_is_not_the_apps_fault(self):
        self.assertEqual(app_exit("", 0)[0], UNUSABLE)
        event, reason = app_exit("Traceback\nValueError: stale start flag\n", 1)
        self.assertEqual(event, UNUSABLE)
        self.assertIn("did not start", reason)


class Folders(unittest.TestCase):
    def test_only_folders_the_runner_marked_are_tidied(self):
        with tempfile.TemporaryDirectory() as directory:
            ours, theirs = Path(directory, "ours"), Path(directory, "theirs")
            for folder in (ours, theirs):
                (folder / "state").mkdir(parents=True)
                (folder / "ca.pem").write_text("x")
            (ours / agent.MARKER).touch()
            for folder in (ours, theirs):
                agent.tidy(folder)
            self.assertFalse((ours / "state").exists())
            self.assertTrue((theirs / "state").exists() and (theirs / "ca.pem").exists())


# A launcher that leaves a grandchild ignoring SIGTERM behind it.
GRANDCHILD = ("import pathlib,signal,sys,time\n"
              "signal.signal(signal.SIGTERM, signal.SIG_IGN)\n"
              "while True:\n pathlib.Path(sys.argv[1]).touch(); time.sleep(.05)")
PARENT = ("import subprocess,sys,time\n"
          "subprocess.Popen([sys.executable, '-c', sys.argv[1], sys.argv[2]])\n"
          "time.sleep(60)")


@unittest.skipIf(sys.platform == "win32", "Windows uses taskkill, which this can't exercise")
class Trees(unittest.TestCase):
    def test_a_grandchild_that_ignores_the_stop_is_killed_too(self):
        with tempfile.TemporaryDirectory() as directory:
            beat = Path(directory, "beat")
            supervisor = procs.start(
                [sys.executable, "-B", "-m", "checkpoint_b.supervise", "--", sys.executable,
                 "-c", PARENT, GRANDCHILD, beat], cwd=harness.RUST, stdin=procs.PIPE,
                env=dict(os.environ))
            self.addCleanup(supervisor.kill)
            deadline = time.monotonic() + 20
            while not beat.exists() and time.monotonic() < deadline:
                time.sleep(.05)
            supervisor.communicate(b"stop\n", timeout=30)
            stopped = beat.stat().st_mtime_ns
            time.sleep(.5)
            self.assertEqual(beat.stat().st_mtime_ns, stopped, "the grandchild is gone")


class Capture(unittest.TestCase):
    def test_leftovers_are_stopped_and_lost_events_refused(self):
        commands = windows.commands(Path("run/capture"))
        self.assertIn("--stop_existing_session", commands["presentmon"])
        windows.check_presentmon(0, "Started recording.\nStopped recording.\n")
        for status, log in ((0, "warning: 12 ETW events were lost.\n"),
                            (0, "warning: 3 buffers lost\n"), (6, "error: access denied\n")):
            with self.assertRaisesRegex(ValueError, "capture-error", msg=log):
                windows.check_presentmon(status, log)


if __name__ == "__main__":
    unittest.main()
