import io
from pathlib import Path
import subprocess
import sys
import unittest

from presentmon import join


class WindowsJoin(unittest.TestCase):
    def setUp(self):
        self.log = "qpc,42,100,10000000,16666667\ndxgi,1,500,123\ndxgi,4,510,321\n"
        self.events = []
        self.pm = ["ProcessID,Runtime,SwapChainAddress,Dropped,QPCTime,msUntilDisplayed"]
        for i in range(4):
            t = 200 + 100 * i
            self.log += f"submit,{i},{(t-100)*100}\nrender,{i},1.000000\n"
            self.events.extend([f"42,15,{t+1},frame={i} chain=0xabc phase=0",
                                f"42,15,{t+2},start",
                                f"42,15,{t+3},frame={i} chain=0xabc phase=1"])
            self.pm.append(f"42,DXGI,0xABC,{int(i==1)},{t+2},{10-i/100}")
        self.events.append("complete,10000000")

    def test_skipped_polls_drop_and_coalescing(self):
        result = join(self.log, self.events, self.pm)
        self.assertNotIn("0x", result)
        self.assertNotIn("dxgi", result)
        self.assertIn("discard,1", result)
        for i in (0, 2, 3):
            self.assertIn(f"present,{i},10010200,0,16666667", result)

    def test_ambiguous_or_lost(self):
        for bad in ("42,16,202,start", "42,15,201,start", "42,15,203,start"):
            with self.assertRaises(ValueError):
                join(self.log, [self.events[0], bad, *self.events[2:]], self.pm)
        for bad in (self.pm[:-1], self.pm + self.pm[1:2],
                    [self.pm[0], self.pm[1].replace("ABC", "DEF"), *self.pm[2:]],
                    [self.pm[0], self.pm[2], self.pm[1], *self.pm[3:]]):
            with self.assertRaises(ValueError):
                join(self.log, self.events, bad)


class Reduction(unittest.TestCase):
    def test_pause_and_trailing_coverage(self):
        exe = Path("target/debug/examples/summarize" + (".exe" if sys.platform == "win32" else ""))
        fixture = io.StringIO()
        for i in range(596):
            t = 42_000_000 + (i + 6 * (i >= 120)) * 16_666_667
            print(f"render,{i},{101 if i == 120 else 1}\nsubmit,{i},{t-1000}\npresent,{i},{t},0,16666667", file=fixture)
        print("10s · 596 app render samples · p95 1.000 ms", file=fixture)

        def reduce(data):
            return subprocess.run([exe, "60", "0.01"], input=data, capture_output=True, encoding="utf-8")

        run = reduce(fixture.getvalue())
        self.assertEqual(run.returncode, 0, run.stderr)
        self.assertIn("6/600 misses, longest gap 6", run.stderr)
        self.assertEqual(reduce(run.stdout).stdout, run.stdout)
        partial = fixture.getvalue().split("render,594,")[0] + "10s · 594 app render samples · p95 1.000 ms\n"
        self.assertNotEqual(reduce(partial).returncode, 0)

        # Missing hardware feedback must survive a CSV round trip as diagnostic.
        wayland = "presentation clock 4\n" + fixture.getvalue() + "".join(
            f"flags,{i},0\noutput,{i},3\n" for i in range(596))
        run = reduce(wayland)
        self.assertEqual(run.returncode, 0, run.stderr)
        self.assertIn("DIAGNOSTIC ONLY", reduce(run.stdout).stderr)
        self.assertNotEqual(reduce(wayland.replace("output,0,3", "output,0,4")).returncode, 0)
