"""Join message visibility to platform presentation and budget clock error."""
from bisect import bisect_right
from collections import Counter, defaultdict
from itertools import pairwise
from math import ceil

from contention import intervals, stage, summary
from fixture import fixture
from proxy import require

MS = 1_000_000
TAGS = {"viewport", "driver-error", "entry", "probe", "delivery", "insert", "ack", "visible", "paint", "screen", "conversion",
        "scheduler", "scheduler-unavailable", "submit", "present", "discard", "ready", "disconnect", "capture-error"}


def records(path, live=False):
    result = defaultdict(list)
    text = path.read_text()
    if live:
        # The producer may still be writing the final record.
        text = text.rpartition("\n")[0]
    for line in text.splitlines():
        tag, *data = line.split(",")
        if tag in TAGS:
            result[tag].append(data)
    require(not result["driver-error"] and not result["capture-error"] and not result["disconnect"], "trace interrupted")
    return result


def samples(probes):
    require(len(probes) >= 40 and len(probes) % 8 == 0, "missing clock burst")
    result = []
    for i in range(0, len(probes), 8):
        burst = []
        for j, row in enumerate(probes[i:i + 8]):
            n, k, start, host, end = map(int, row)
            require((n, k) == (i // 8, j) and start <= end, "invalid probe")
            mid = (start + end) / 2
            burst.append((end - start, mid, host - mid))
        rtt, mid, offset = min(burst)
        require(rtt <= MS, f"instrumentation not ready, burst {i//8} RTT {rtt}")
        if result:
            require(0.8e9 <= mid - result[-1][0] <= 1.2e9, "missing probe interval")
        result.append((mid, offset, rtt / 2))
    return result


def budget(a, b):
    return max(a[2], b[2]) + abs(a[1] - b[1])


def calibrate(sender, receiver):
    clocks = [samples(log["probe"]) for log in (sender, receiver)]
    worst = sum(max(budget(a, b) for a, b in pairwise(clock)) for clock in clocks)
    require(worst <= 5 * MS, "instrumentation not ready, combined clock error")
    return clocks


def correct(clock, t):
    i = bisect_right(clock, t, key=lambda sample: sample[0])
    require(0 < i < len(clock), "unbracketed event")
    a, b = clock[i - 1:i + 1]
    offset = a[1] + (t - a[0]) * (b[1] - a[1]) / (b[0] - a[0])
    return t + offset, budget(a, b)


def unique(rows):
    mapping = {row[0]: row[1:] for row in rows}
    require(len(mapping) == len(rows), "ambiguous record")
    return mapping


def presentations(log, diagnostic):
    if diagnostic:
        times = {}
        for window, generation, frame, time in log["screen"]:
            key = window, generation, frame
            require(key not in times, "repeated screen transition")
            times[key] = int(time), 0
        return times
    submits = unique(log["submit"])
    discarded = unique(log["discard"])
    presented = unique(log["present"])
    conversions = unique(log["conversion"])
    require(list(submits) == [str(i) for i in range(len(submits))], "missing submission")
    require(submits.keys() == conversions.keys() == discarded.keys() | presented.keys()
            and not discarded.keys() & presented.keys(), "missing or ambiguous presentation")
    times = {}
    for frame, (time, *_) in presented.items():
        before, native, after = map(int, conversions[frame])
        require(0 <= after - before <= MS and int(time) >= int(submits[frame][0]), "bad clock")
        times["1", "1", frame] = int(time) - native + (before + after) / 2, (after - before) / 2
    return times


def display_joins(log, diagnostic):
    times = presentations(log, diagnostic)
    submitted = {row[0] for row in log["submit"]}
    seen = defaultdict(set)
    joins = {}
    for window, generation, frame, key in log["visible"]:
        token = window, generation, frame
        require((window, generation) == ("1", "1"), "wrong surface")
        require(diagnostic or frame in submitted, "visibility without submission")
        require(key not in seen[token], "duplicate visible row")
        seen[token].add(key)
        if token in times:
            candidate = (*times[token], *token)
            joins[key] = min(candidate, joins.get(key, candidate))
    return joins


class ViewportOverflow(ValueError):
    """Invalid environment. An inserted row never reached a visible paint."""


def viewport(logs, diagnostic):
    sizes = [log["viewport"] for log in logs]
    require(sizes[0] == sizes[1] and len(sizes[0]) == 1, "missing or inconsistent viewport")
    width, height = map(int, sizes[0][0])
    require(not diagnostic or (width, height) == (1440, 1800), "wrong diagnostic viewport")
    return {"width": width, "height": height}


def displays(log, ids, diagnostic):
    joins = display_joins(log, diagnostic)
    for name in ("delivery", "insert"):
        require(Counter(row[0] for row in log[name]) == Counter(ids), f"bad {name}")
    unpainted = set(ids) - {row[-1] for row in log["visible"]}
    if unpainted:
        raise ViewportOverflow(f"invalid viewport capture, unpainted IDs {sorted(unpainted)[:10]}")
    require(joins.keys() == set(ids), f"missing presentations {len(set(ids)-joins.keys())}")
    require([row[0] for row in log["delivery"]] == ids, "operation order")
    require([int(row[1]) for row in log["delivery"]] == list(range(1, 1001)), "stream order")
    return joins


def cadence(times):
    require(len(times) == 1000, "expected 1,000 sends")
    require(abs(times[-1] - times[0] - 999 * 100 * MS) <= 100 * MS, "wrong workload duration")
    require(all(abs(b - a - 100 * MS) <= 20 * MS for a, b in pairwise(times)),
            "wrong send cadence")


def latency(ids, logs, joins, out, diagnostic):
    sender, receiver = logs
    left, right = calibrate(sender, receiver)
    entries = unique(sender["entry"])
    require(list(entries) == ids and int(entries[ids[0]][0]) >= left[4][0], "bad send order")
    require(Counter(row[0] for row in sender["ack"]) == Counter(ids), "missing ack")
    start_times = [int(entries[key][0]) for key in ids]
    require(all(a < b for a, b in pairwise(start_times)), "unordered entries")
    if not diagnostic:
        cadence(start_times)
    first, first_error = correct(left, start_times[0])
    last, last_error = correct(left, start_times[-1])
    validate_observer(out, (first, first_error), (last, last_error))
    require(first >= right[4][0] + right[4][1], "receiver calibration incomplete")
    rows = []
    for key in ids:
        start, a = correct(left, int(entries[key][0]))
        time, conversion, *token = joins[key]
        end, b = correct(right, time)
        error = a + b + conversion
        require(error <= 5 * MS and end + error >= start, "clock uncertainty")
        rows.append((key, *token, round(end-start), ceil(error), ceil(end-start+error)))
    write(out / "latency.csv", rows)
    return sorted(row[-1] for row in rows)[949] / MS


def write(path, rows):
    path.write_bytes("".join(",".join(map(str, row)) + "\n" for row in rows).encode())


def validate_observer(out, first, last):
    probes = (out / "observer-probes.csv").read_text().splitlines()
    clock = samples([line.split(",") for line in probes])
    rows = [line.split(",") for line in (out / "observer.csv").read_text().splitlines()]
    proxy = [line.split(",") for line in (out / "proxy.csv").read_text().splitlines()]
    attempts = [int(time) for tag, _, _, time in proxy if tag == "attempt"]
    require(len(attempts) >= 1100 and attempts == sorted(attempts), "missing proxy attempts")
    check_denials(clock, rows, first, last, attempts[-1])


def check_denials(clock, rows, first, last, drained):
    expected = [[stage, kind, "0", "Denied"] for stage in ("before", "during", "after")
                for kind in ("Subscribe", "Replay")]
    require([row[:-2] for row in rows] == expected, "observer evidence")
    begin, a = first
    end, b = last
    require(clock[4][0] + clock[4][1] < begin - a, "observer calibration incomplete")
    previous = -1
    for phase, _, _, _, sent, received in rows:
        require(previous < int(sent) < int(received), "observer order")
        previous = int(received)
        start, left = correct(clock, int(sent))
        stop, right = correct(clock, previous)
        require(start < stop and max(left, right) + max(a, b) <= 5 * MS, "observer clock")
        if phase == "before":
            require(stop + right < begin - a, "late pre-run denial")
        elif phase == "during":
            require(begin + a < start - left and stop + right < end - b, "outside send window")
        else:
            require(start - left > max(end + b, drained), "early post-run denial")


def direction(sender):
    require(sender in ("mira", "theo"), "invalid sender")
    return sender, "theo" if sender == "mira" else "mira"


def receiver_stages(log, joins, ids, out, diagnostic=True):
    if not diagnostic and log.get("scheduler-unavailable") in ([["macos"]], [["windows"]]):
        require(not log.get("scheduler"), "conflicting scheduler evidence")
        return {}
    first = min(int(row[2]) for row in log["delivery"])
    last = max(join[0] for join in joins.values())
    windows = intervals(log.get("scheduler", []), first, last, diagnostic)
    metrics = {"contention": summary(windows, strict=not diagnostic)}
    if not diagnostic:
        return metrics
    # All three timestamps use the receiver's monotonic clock. Match the
    # exact frame selected by displays(), even when a row spans many frames.
    deliveries = unique(log["delivery"])
    paints = unique(log["paint"])
    rows = []
    for key in ids:
        _, arrival = deliveries[key]
        screen, _, _, _, frame = joins[key]
        require(frame in paints, "missing receiver paint")
        paint = int(paints[frame][0])
        require(int(arrival) <= paint <= screen, "receiver clock order")
        rows.append((key, paint - int(arrival), screen - paint, *stage(windows, int(arrival))))
    write(out / "stages.csv", rows)
    rank = ceil(len(rows) * 0.95) - 1
    return {**metrics, "delivery_to_paint_p95_ms": sorted(row[1] for row in rows)[rank] / MS,
            "paint_to_screen_p95_ms": sorted(row[2] for row in rows)[rank] / MS}


def report(out, diagnostic, sender):
    names = direction(sender)
    ids = fixture()
    logs = [records(out / f"{name}.csv") for name in names]
    for name, log in zip(names, logs):
        joins = displays(log, ids, diagnostic)
        write(out / f"{name}-display.csv", [(key, *joins[key]) for key in ids])
    require(not logs[1]["entry"] and not logs[1]["ack"], "receiver sent commands")
    require(all(row[2] == "0" for row in logs[0]["insert"]), "missing optimistic row")
    require(all(row[2] != "0" for row in logs[1]["insert"]), "unexpected optimistic row")
    p95 = latency(ids, logs, joins, out, diagnostic)
    require(diagnostic or p95 <= 200, "reference latency exceeded 200 ms")
    stages = receiver_stages(logs[1], joins, ids, out, diagnostic)
    return {**stages, "viewport": viewport(logs, diagnostic), "sender": sender, "receiver": names[1], "deliveries_each": len(ids), "displays_each": len(joins), "duplicate_displays": 0,
            "p95_ms_including_error": p95, "diagnostic": diagnostic}
