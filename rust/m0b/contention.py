"""Receiver scheduling evidence in the same monotonic domain as GPUI."""
from bisect import bisect_right
from itertools import pairwise
from math import isfinite
from typing import NamedTuple

THREAD_LIMIT = 5
PATH_LIMIT = 10
PATH_WARNING = 5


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
    def path_percent(self):
        return (self.receiver_total + self.xvfb_total) * 100 / self.duration

    @property
    def contended(self):
        peak = max(self.receiver_max, self.xvfb_max)
        return peak * 100 > self.duration * THREAD_LIMIT or self.path_percent > PATH_LIMIT

    @property
    def warned(self):
        return self.path_percent >= PATH_WARNING and not self.contended


def counters(field):
    result = {}
    seen = set()
    for item in field.split():
        tid, start, wait = map(int, item.split(":"))
        if tid <= 0 or tid in seen or min(start, wait) < 0:
            raise ValueError("invalid scheduler counter")
        seen.add(tid)
        result[tid, start] = wait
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
        if elapsed > 1_000_000_000:
            raise ValueError("instrumentation starved, scheduler gap over one second")
        if elapsed <= 0 or a.cpus != b.cpus:
            raise ValueError("instrumentation not ready, invalid scheduler interval")
        window = Interval(a.time, elapsed, *delta(a.receiver, b.receiver),
                          *delta(a.xvfb, b.xvfb), b.load, b.cpus)
        if a.time < last and b.time > first:
            windows.append(window)
    return windows


def stage(windows, arrival):
    index = bisect_right(windows, arrival, key=lambda w: w.start) - 1
    window = windows[index]
    return (*window, window.path_percent, int(window.warned), int(window.contended))


def summary(windows, strict):
    failures = sum(w.contended for w in windows)
    warnings = sum(w.warned for w in windows)
    total = sum(w.receiver_total + w.xvfb_total for w in windows)
    if strict and not total:
        raise ValueError("instrumentation not ready, no runnable wait recorded")
    if failures and strict:
        raise ValueError("contended receiver or display path, stop competing CPU workloads and rerun")
    return {
        "contended": failures > 0,
        "warned": not failures and warnings > 0,
        "instrumentation_ready": total > 0,
        "intervals": len(windows),
        "contended_intervals": failures,
        "warning_intervals": warnings,
        "thread_wait_limit_percent": THREAD_LIMIT,
        "path_wait_limit_percent": PATH_LIMIT,
        "path_warning_percent": PATH_WARNING,
        "path_peak_percent": max(w.path_percent for w in windows),
        **wait_peaks(windows),
        "total_wait_ns": total,
        "sampled_ns": sum(w.duration for w in windows),
        "load1_peak": max(w.load for w in windows),
        "cpu_count": windows[0].cpus,
    }


def wait_peaks(windows):
    return {
        "receiver_peak_percent": max(w.receiver_max * 100 / w.duration for w in windows),
        "xvfb_peak_percent": max(w.xvfb_max * 100 / w.duration for w in windows),
        "thread_wait_max_ns": max(max(w.receiver_max, w.xvfb_max) for w in windows),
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
