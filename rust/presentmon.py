"""Join PresentMon 2.4.1 v1 metrics to DXGI/marker ETW on raw QPC ticks."""
import csv
from decimal import Decimal
from pathlib import Path
import re
import sys


def require(ok, reason):
    if not ok:
        raise ValueError("capture-error," + reason)


def join(log, events, metrics):
    lines = log.splitlines()
    require(not any(s.startswith("capture-error") for s in lines), "app capture failed")
    clock, = (s for s in lines if s.startswith("qpc,"))
    pid, epoch, frequency, period = map(int, clock.split(",")[1:])
    require(frequency > 0 and period > 0, "invalid clock")
    submissions = [tuple(map(int, s.split(",")[1:])) for s in lines if s.startswith("submit,")]
    require(submissions and [i for i, _ in submissions] == list(range(len(submissions))),
            "missing or unordered submissions")
    rows = list(csv.reader(events))
    require(rows.pop() == ["complete", str(frequency)], "incomplete ETL or clock mismatch")
    calls = [(int(tid), int(t), data) for process, tid, t, data in rows if int(process) == pid]
    markers = [t for _, t, data in calls if data != "start"]
    require(len(markers) == 2 * len(submissions), "marker count")
    first, last = markers[0], markers[-1]
    calls = [row for row in calls if first <= row[1] <= last]
    require(len(calls) == 3 * len(submissions), "extra or missing DXGI call")
    # PresentMon v1 omits TID. Resolve it through the exact DXGI start event
    # shared by both QPC sessions. Never pair rows by nearest time.
    presents = []
    reader = csv.DictReader(metrics)
    require(reader.fieldnames and len(set(reader.fieldnames)) == len(reader.fieldnames),
            "ambiguous CSV header")
    for row in reader:
        if int(row["ProcessID"]) == pid and first <= int(row["QPCTime"]) <= last:
            presents.append(row)
    require(len(presents) == len(submissions), "extra or missing PresentMon row")

    def ns(t):
        return (t - epoch) * 1_000_000_000 // frequency

    output = [s for s in lines if re.fullmatch(
        r"(?:render|submit),\d+,\d+(?:\.\d+)?|(?:10|300)s · \d+ app render samples · p95 [\d.]+ ms", s)]
    previous = epoch
    identity = None
    for (i, submit), row in zip(submissions, presents, strict=True):
        begin, start, end = calls[3*i:3*i+3]
        tid, qpc, kind = start
        chain = int(row["SwapChainAddress"], 16)
        if identity is None:
            identity = tid, chain
        require(identity == (tid, chain) and row["Runtime"] == "DXGI", "surface or thread changed")
        require(previous < begin[1] < qpc < end[1] and ns(begin[1]) >= submit,
                "ambiguous marker interval")
        previous = end[1]
        require(kind == "start" and int(row["QPCTime"]) == qpc, "DXGI start mismatch")
        for phase, marker in enumerate((begin, end)):
            match = re.fullmatch(r"frame=(\d+) chain=(0x[0-9a-fA-F]+) phase=(\d+)", marker[2])
            require(marker[0] == tid and match and int(match[1]) == i
                    and int(match[2], 16) == chain and int(match[3]) == phase,
                    "marker identity or phase mismatch")
        if row["Dropped"] == "1":
            output.append(f"discard,{i}")
        else:
            delay = Decimal(row["msUntilDisplayed"])
            require(row["Dropped"] == "0" and delay.is_finite() and delay > 0, "unknown display outcome")
            display = ns(qpc) + round(delay * 1_000_000)
            output.append(f"present,{i},{display},0,{period}")
    return "\n".join(output) + "\n"


if __name__ == "__main__":
    if len(sys.argv) != 4:
        sys.exit("usage: python presentmon.py APP.log ETW.csv PRESENTMON.csv")
    app, etw, pm = (Path(p).read_text(encoding="utf-8-sig") for p in sys.argv[1:])
    sys.stdout.buffer.write(join(app, etw.splitlines(), pm.splitlines()).encode())
