"""Phases follow evidence. Desktop log watching feeds that evidence."""
import tempfile
import unittest
from pathlib import Path

from . import gate
from .logwatch import LogWatch, calibration_snapshot, environment_fault


def drained(**changes):
    values = {"observer_calibrated": True, "clocks_ready": True, "committed": 1000,
              "attempts": 1100, "dropped": 100, "delivered": {"sender": 1000, "receiver": 1000},
              "acked": 1000, "observer_done": True,
              "settled": {"sender": True, "receiver": True}}
    return gate.Evidence(**{**values, **changes})


class Phases(unittest.TestCase):
    def phases(self, evidence):
        done = []
        while phase := gate.next_phase(set(done), evidence):
            done.append(phase)
        return done

    def test_sending_waits_for_both_desktops_and_the_observer(self):
        self.assertEqual(self.phases(drained(clocks_ready=False)), [])
        self.assertEqual(self.phases(drained(observer_calibrated=False)), [])

    def test_during_waits_until_sending_is_under_way(self):
        self.assertEqual(self.phases(drained(committed=499)), ["start"])

    def test_after_waits_for_every_delivery_ack_and_retry(self):
        for missing in ({"delivered": {"sender": 1000, "receiver": 999}}, {"acked": 999},
                        {"attempts": 1099}, {"dropped": 99}):
            self.assertEqual(self.phases(drained(**missing)), ["start", "during"], missing)

    def test_desktops_stop_only_after_the_observer_and_settled_clocks(self):
        for missing in ({"observer_done": False},
                        {"settled": {"sender": True, "receiver": False}}):
            self.assertEqual(self.phases(drained(**missing)), ["start", "during", "after"])
        self.assertEqual(self.phases(drained()), list(gate.PHASES))


def burst(n):
    return "".join(f"probe,{n},{k},1,2,3\n" for k in range(8))


class Logs(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.path = Path(directory.name) / "raw.log"
        self.watch = LogWatch(self.path, ["a", "b"])

    def write(self, text):
        with self.path.open("ab") as stream:
            stream.write(text.encode())
        return self.watch.update()

    def test_settles_after_every_id_is_painted_presented_and_bursts_continue(self):
        self.write("ready,0\n" + burst(0) + "conversion,0,1,2,3\nvisible,1,1,0,a\n")
        self.write("visible,1,1,0,b\n")
        watch = self.write(burst(1) + burst(2) + burst(3))
        self.assertFalse(watch.settled, "frame 0 still has no presentation")
        self.assertTrue(self.write("present,0,5,0,16666667\n").settled)

    def test_a_partial_line_is_read_once_it_is_complete(self):
        self.assertEqual(self.write("deli").delivered, 0)
        self.assertEqual(self.write("very,a,1,2\n").delivered, 1)

    def test_disconnects_and_wrong_window_or_refresh_are_reported(self):
        self.assertEqual(self.write("disconnect\n").interrupted, "disconnect")
        counters = self.write("viewport,1280,800\n").counters()
        self.assertIn("1280x800", environment_fault(counters, "1440x900"))
        counters = self.write("viewport,1440,900\npresent,0,5,0,8333333\n").counters()
        self.assertIsNone(environment_fault({**counters, "periods": [16666667]},
                                            counters["viewport"]))

    def test_entries_show_that_the_workload_began(self):
        self.assertEqual(self.write("entry,a,1\n").entries, 1)

    def test_a_snapshot_ends_on_a_whole_probe_burst(self):
        text = "ready,0\n" + burst(0) + "probe,1,0,1,2,3\nprobe,1,1,1"
        self.assertEqual(calibration_snapshot(text), "ready,0\n" + burst(0))


if __name__ == "__main__":
    unittest.main()
