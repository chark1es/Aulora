"""Receiver scheduling evidence in the same monotonic domain as GPUI."""
from bisect import bisect_right
from itertools import pairwise
from math import isfinite
from typing import NamedTuple

LIMIT_PERCENT = 10


class Sample(NamedTuple):
    time: int
    wait: int
    load: float
    cpus: int


class Interval(NamedTuple):
    start: int
    duration: int
    wait: int
    load: float
    cpus: int

    @property
    def contended(self):
        return self.wait * 100 > self.duration * LIMIT_PERCENT


def intervals(rows, first, last):
    samples = [Sample(int(t), int(w), float(load), int(cpus)) for t, w, load, cpus in rows]
    if not samples or not samples[0].time <= first < last <= samples[-1].time:
        raise ValueError("missing scheduler coverage")
    windows = []
    for a, b in pairwise(samples):
        elapsed = b.time - a.time
        if not (0 < elapsed <= 2_000_000_000 and 0 <= a.wait <= b.wait
                and a.cpus == b.cpus > 0 and isfinite(b.load) and b.load >= 0):
            raise ValueError("invalid scheduler sample")
        if a.time < last and b.time > first:
            windows.append(Interval(a.time, elapsed, b.wait - a.wait, b.load, b.cpus))
    return windows


def stage(windows, arrival):
    index = bisect_right(windows, arrival, key=lambda w: w.start) - 1
    window = windows[index]
    return (*window, int(window.contended))


def summary(windows, strict):
    contended = any(w.contended for w in windows)
    if contended and strict:
        raise ValueError("contended receiver UI thread, stop competing CPU workloads and rerun")
    return {
        "contended": contended,
        "ui_wait_limit_percent": LIMIT_PERCENT,
        "ui_wait_peak_percent": max(w.wait * 100 / w.duration for w in windows),
        "ui_wait_ns": sum(w.wait for w in windows),
        "sampled_ns": sum(w.duration for w in windows),
        "load1_peak": max(w.load for w in windows),
        "cpu_count": windows[0].cpus,
    }


def verify_contention(out, receiver, report, strict):
    rows = [line.split(",") for line in (out / f"{receiver}.csv").read_text().splitlines()]
    samples = [row[1:] for row in rows if row[0] == "scheduler"]
    first = min(int(row[3]) for row in rows if row[0] == "delivery")
    displays = (out / f"{receiver}-display.csv").read_text().splitlines()
    last = max(int(row.split(",")[1]) for row in displays)
    expected = summary(intervals(samples, first, last), strict)
    if report.get("contention") != expected:
        raise ValueError("receiver contention report mismatch")
