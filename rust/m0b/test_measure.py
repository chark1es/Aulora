import io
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
        with self.assertRaises(ValueError):
            proxy.attempt(frame)
