"""A supervised child never outlives the process that started it."""
import os
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path

from . import harness

BEAT = "import pathlib,sys,time\nwhile True:\n pathlib.Path(sys.argv[1]).touch(); time.sleep(.05)"


class Supervision(unittest.TestCase):
    def test_closing_the_pipe_stops_the_child_tree(self):
        with tempfile.TemporaryDirectory() as directory:
            beat = Path(directory) / "beat"
            supervisor = subprocess.Popen(
                [sys.executable, "-B", "-m", "checkpoint_b.supervise", "--",
                 sys.executable, "-c", BEAT, str(beat)],
                cwd=harness.RUST, stdin=subprocess.PIPE, env=dict(os.environ))
            self.addCleanup(supervisor.kill)
            deadline = time.monotonic() + 20
            while not beat.exists() and time.monotonic() < deadline:
                time.sleep(.05)
            self.assertTrue(beat.exists(), "child started")
            supervisor.stdin.close()  # what the parent's death does
            self.assertEqual(supervisor.wait(20), 0)
            stopped = beat.stat().st_mtime_ns
            time.sleep(.5)
            self.assertEqual(beat.stat().st_mtime_ns, stopped, "child is gone")


if __name__ == "__main__":
    unittest.main()
