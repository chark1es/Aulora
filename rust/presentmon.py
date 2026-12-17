"""Join PresentMon 2.4.1 v1 metrics to DXGI/marker ETW on raw QPC ticks."""
import csv
import io
import math
import re
import sys
import unicodedata
from decimal import Decimal, DecimalException
from pathlib import Path


class CaptureError(ValueError):
    pass


def require(ok, reason):
    if not ok:
        raise CaptureError("capture-error," + reason)


def join(log, events, metrics, *, report=None):
    try:
        return _join(log, events, metrics, report)
    except CaptureError:
        raise
    except (DecimalException, ValueError, OverflowError, KeyError, IndexError, TypeError, csv.Error) as error:
        raise CaptureError("capture-error,malformed app, ETW or PresentMon record") from error


UINT = r"(?:0|[1-9][0-9]*)"
NUMBER = rf"(?:{UINT}|[0-9]+\.[0-9]+)"
ADDRESS = r"0x[0-9a-fA-F]{1,16}"
SUMMARY = re.compile(rf"(?:10|300)s · ({UINT}) app render samples · p95 ({NUMBER}) ms")
MAX_COUNT = 2 * sys.maxsize + 1  # Rust usize on the same host.
U32 = 2**32 - 1
U64 = 2**64 - 1
# Literal record name, numeric fields in producer order. None denotes milliseconds.
FIELDS = {
    "qpc": (U32, U64, U64, U64),
    "dxgi": (U32, U32, U64),
    "capture-start": (U64,),
    "render": (MAX_COUNT, None),
    "submit": (MAX_COUNT, U64),
    "present": (MAX_COUNT, U64, U64, U64),
    "discard": (MAX_COUNT,),
    "flags": (MAX_COUNT, U32),
    "output": (MAX_COUNT, U32),
}
RESERVED = (*FIELDS, "build,", "capture-error", "wp_presentation", "frame,")


def unsigned(value, limit=U64):
    require(len(value) <= 20 and re.fullmatch(UINT, value), "malformed unsigned integer")
    result = int(value)
    require(result <= limit, "malformed unsigned integer")
    return result


def milliseconds(value):
    require(re.fullmatch(NUMBER, value) and math.isfinite(float(value)), "malformed milliseconds")


# Keep in sync with reserved_record in summarize.rs. LF already ends a record.
RECORD_SPACE = re.compile(r"[\x09-\x0d\x1c-\x20\x85\xa0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f\u3000]+")
ASCII_LOWER = str.maketrans("ABCDEFGHIJKLMNOPQRSTUVWXYZ", "abcdefghijklmnopqrstuvwxyz")


def record_kind(line):
    """Classify raw syntax before applying Windows-specific join constraints."""
    if line in ("build,debug_assertions=0", "build,debug_assertions=1"):
        return "build"
    name, *values = line.split(",")
    if name in FIELDS:
        fields = FIELDS[name]
        require(len(fields) == len(values), f"malformed {name} record")
        for value, limit in zip(values, fields, strict=True):
            if limit is None:
                milliseconds(value)
            else:
                unsigned(value, limit)
        return name
    for prefix in ("presentation clock ", "wp_presentation version "):
        if line.startswith(prefix):
            unsigned(line[len(prefix):], U32)
            return "metadata"
    match = SUMMARY.fullmatch(line)
    if match:
        unsigned(match[1], MAX_COUNT)
        milliseconds(match[2])
        return "summary"

    # Normalize only for detecting malformed variants, never to parse values.
    normalized = RECORD_SPACE.sub(" ", line).strip(" ").translate(ASCII_LOWER)
    require(not normalized.startswith("capture-error"), "app capture failed")
    require(not normalized.startswith(RESERVED), "malformed reserved record")
    require(not re.match(r"(?:10|300) ?s(?: |·|$)", normalized)
            and "app render samples" not in normalized, "malformed app summary")
    first = normalized.partition(",")[0].strip(" ")
    if normalized.count(",") >= 3:
        # Rust char::is_numeric uses the Unicode Number categories.
        digits = [c for c in first if c not in "+-._e"]
        require(not digits or not all(unicodedata.category(c).startswith("N") for c in digits),
                "malformed mixed CSV")
    return "diagnostic"


def app_records(lines):
    output = []
    saw_summary = False
    for line in lines:
        kind = record_kind(line)
        if kind == "summary":
            require(not saw_summary, "duplicate app summary")
            saw_summary = True
        # Windows obtains terminal feedback exclusively from the ETW/PM join.
        require(kind not in ("present", "discard", "flags", "output", "metadata"),
                "malformed app log, unexpected presentation feedback or metadata")
        if kind in ("build", "render", "submit", "capture-start", "summary"):
            output.append(line)
    return output


def _etw_calls(events, pid, frequency, count):
    rows = list(csv.reader(events, strict=True))
    require(rows.pop() == ["complete", str(frequency)], "incomplete ETL or clock mismatch")
    calls = [(unsigned(tid, U32), unsigned(t), data)
             for process, tid, t, data in rows if unsigned(process, U32) == pid]
    markers = [t for _, t, data in calls if data != "start"]
    require(len(markers) == 2 * count, "marker count")
    first, last = markers[0], markers[-1]
    calls = [row for row in calls if first <= row[1] <= last]
    require(len(calls) == 3 * count, "extra or missing DXGI call")
    return calls, markers


def _presentmon_rows(metrics, pid, first, last):
    presents = []
    reader = csv.DictReader(metrics, strict=True)
    require(reader.fieldnames and len(set(reader.fieldnames)) == len(reader.fieldnames),
            "ambiguous CSV header")
    required = {"ProcessID", "Runtime", "SwapChainAddress", "Dropped", "QPCTime", "msUntilDisplayed"}
    require(required.issubset(reader.fieldnames), "invalid PresentMon schema")
    for row in reader:
        require(None not in row and None not in row.values(), "malformed PresentMon row")
        if unsigned(row["ProcessID"], U32) != pid:
            continue
        tick = unsigned(row["QPCTime"])
        if first <= tick <= last:
            require(re.fullmatch(ADDRESS, row["SwapChainAddress"]), "malformed swap-chain address")
            require(row["Dropped"] in ("0", "1") and re.fullmatch(NUMBER, row["msUntilDisplayed"]),
                    "malformed display outcome")
            presents.append((tick, row))
    return presents


def _report_gaps(report, markers, calls, presents):
    # Report even a zero gap before rejecting the tie. Include dropped frames.
    begins = markers[::2]
    starts = [t for _, t, data in calls if data == "start"]
    dxgi_gap = min(t - b for t, b in zip(starts, begins, strict=True))
    pm_gap = min(t - b for (t, _), b in zip(presents, begins, strict=True))
    skew = max(abs(t - start) for (t, _), start in zip(presents, starts, strict=True))
    print(f"min_marker_to_dxgi_start_ticks={dxgi_gap} min_marker_to_presentmon_ticks={pm_gap} "
          f"max_abs_presentmon_dxgi_ticks={skew}", file=report)


def _join(log, events, metrics, report):
    lines = log.replace("\r\n", "\n").split("\n")
    output = app_records(lines)
    clock, = (s for s in lines if s.startswith("qpc,"))
    pid, epoch, frequency, period = map(int, clock.split(",")[1:])
    require(frequency > 0 and period > 0, "invalid clock")
    submissions = [tuple(map(int, s.split(",")[1:])) for s in lines if s.startswith("submit,")]
    require(submissions and [i for i, _ in submissions] == list(range(len(submissions))),
            "missing or unordered submissions")
    calls, markers = _etw_calls(events, pid, frequency, len(submissions))
    # v1 omits TID. Each disjoint marker interval must contain exactly one
    # same-thread DXGI start and one PM row. Allow one tick across sessions
    # only inside that interval. Ties at a marker are ambiguous.
    presents = _presentmon_rows(metrics, pid, markers[0], markers[-1])
    require(len(presents) == len(submissions), "extra or missing PresentMon row")

    if report is not None:
        _report_gaps(report, markers, calls, presents)

    def ns(t):
        return (t - epoch) * 1_000_000_000 // frequency

    previous = epoch
    identity = None
    for (i, submit), (pm_tick, row) in zip(submissions, presents, strict=True):
        begin, start, end = calls[3*i:3*i+3]
        tid, qpc, kind = start
        chain = int(row["SwapChainAddress"], 16)
        if identity is None:
            identity = tid, chain
        require(identity == (tid, chain) and row["Runtime"] == "DXGI", "surface or thread changed")
        gap = abs(pm_tick - qpc)
        require(gap <= 1, f"frame {i} PresentMon/DXGI gap {gap} ticks exceeds 1 tick")
        require(previous < begin[1] < qpc < end[1], "ambiguous marker interval")
        require(ns(previous) <= submit <= ns(begin[1]), "submission outside marker gap")
        previous = end[1]
        require(kind == "start" and begin[1] < pm_tick < end[1],
                "DXGI start mismatch or ambiguous marker boundary")
        for phase, marker in enumerate((begin, end)):
            match = re.fullmatch(rf"frame=({UINT}) chain=({ADDRESS}) phase=({UINT})", marker[2])
            require(marker[0] == tid and match and match[1] == str(i)
                    and int(match[2], 16) == chain and match[3] == str(phase),
                    "marker identity or phase mismatch")
        if row["Dropped"] == "1":
            output.append(f"discard,{i}")
        else:
            delay = Decimal(row["msUntilDisplayed"])
            require(delay > 0, "unknown display outcome")
            display = ns(pm_tick) + round(delay * 1_000_000)
            output.append(f"present,{i},{display},0,{period}")
    return "\n".join(output) + "\n"


if __name__ == "__main__":
    if len(sys.argv) != 4:
        sys.exit("usage: python presentmon.py APP.log ETW.csv PRESENTMON.csv")
    try:
        app, etw, pm = (Path(p).read_bytes().decode("utf-8-sig") for p in sys.argv[1:])
        sys.stdout.buffer.write(join(app, io.StringIO(etw), io.StringIO(pm), report=sys.stderr).encode())
    except CaptureError as error:
        sys.exit(str(error))
    except (OSError, UnicodeError):
        sys.exit("capture-error,unreadable capture input")
