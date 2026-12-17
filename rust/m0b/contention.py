"""Receiver scheduling evidence in the same monotonic domain as GPUI."""
from bisect import bisect_right
from itertools import pairwise
from math import isfinite
from typing import NamedTuple

LIMIT_PERCENT = 10


class Sample(NamedTuple):
    time: int
    receiver: dict
    xvfb: dict
    load: float
    cpus: int


class Interval(NamedTuple):
    start: int
    duration: int
    receiver_max: int
    receiver_total: int
    xvfb_max: int
    xvfb_total: int
    load: float
    cpus: int

    @property
    def contended(self):
        return max(self.receiver_max, self.xvfb_max) * 100 > self.duration * LIMIT_PERCENT


def counters(field):
    result = {}
    for item in field.split():
        tid, wait = map(int, item.split(":"))
        if tid <= 0 or tid in result or wait < 0:
            raise ValueError("invalid scheduler counter")
        result[tid] = wait
    if not result:
        raise ValueError("missing scheduler counters")
    return result


def sample(row, diagnostic):
    time, receiver, server, load, cpus = row
    value = Sample(int(time), counters(receiver), counters(server) if diagnostic else {},
                   float(load), int(cpus))
    if not diagnostic and server != "-":
        raise ValueError("unexpected Xvfb counters")
    if not isfinite(value.load) or value.load < 0 or value.cpus <= 0:
        raise ValueError("invalid scheduler sample")
    return value


def delta(before, after):
    # A thread first seen in this interval starts with zero lifetime wait.
    waits = [value - before.get(tid, 0) for tid, value in after.items()]
    if min(waits, default=0) < 0:
        raise ValueError("scheduler counter regressed")
    return max(waits, default=0), sum(waits)


def intervals(rows, first, last, diagnostic=True):
    samples = [sample(row, diagnostic) for row in rows]
    if not samples or not samples[0].time <= first < last <= samples[-1].time:
        raise ValueError("missing scheduler coverage")
    windows = []
    for a, b in pairwise(samples):
        elapsed = b.time - a.time
        if not 0 < elapsed <= 1_000_000_000 or a.cpus != b.cpus:
            raise ValueError("instrumentation not ready, invalid scheduler interval")
        window = Interval(a.time, elapsed, *delta(a.receiver, b.receiver),
                          *delta(a.xvfb, b.xvfb), b.load, b.cpus)
        if a.time < last and b.time > first:
            windows.append(window)
    return windows


def stage(windows, arrival):
    index = bisect_right(windows, arrival, key=lambda w: w.start) - 1
    window = windows[index]
    return (*window, int(window.contended))


def summary(windows, strict):
    contended = any(w.contended for w in windows)
    if contended and strict:
        raise ValueError("contended receiver or Xvfb thread, stop competing CPU workloads and rerun")
    return {
        "contended": contended,
        "thread_wait_limit_percent": LIMIT_PERCENT,
        "receiver_peak_percent": max(w.receiver_max * 100 / w.duration for w in windows),
        "xvfb_peak_percent": max(w.xvfb_max * 100 / w.duration for w in windows),
        "thread_wait_max_ns": max(max(w.receiver_max, w.xvfb_max) for w in windows),
        "total_wait_ns": sum(w.receiver_total + w.xvfb_total for w in windows),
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
