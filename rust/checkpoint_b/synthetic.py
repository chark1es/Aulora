"""Test helper: a complete attempt the harness's real reducer accepts.

Made-up records on one clock: 1,000 sends at 10/s, a frame per message 40 ms
after its entry, and probes every second. Tests break it one way at a time.
"""
import json

from . import harness  # noqa: F401  for the fixture
from . import evidence

SECOND = 1_000_000_000
MS = 1_000_000
PERIOD = 16_666_667
FIRST = 10 * SECOND
END = 116


def entry(n):
    return FIRST + n * 100 * MS


def bursts(count=END):
    lines = []
    for burst in range(count):
        for sample in range(8):
            start = burst * SECOND + sample * MS
            lines.append(f"probe,{burst},{sample},{start},{start + 50_000},{start + 100_000}")
    return lines


def desktop(ids, sender, delay=40):
    lines = ["viewport,1440,900", "ready,0", "scheduler-unavailable,macos"]
    for n, key in enumerate(ids):
        at = entry(n)
        if sender:
            lines += [f"entry,{key},{at}", f"insert,{key},{n},0", f"ack,{key},{n + 1}"]
        else:
            lines.append(f"insert,{key},{n},{n + 1}")
        drawn = at + (10 if sender else 30) * MS
        lines += [f"delivery,{key},{n + 1},{at + 20 * MS}",
                  f"conversion,{n},{drawn},{drawn},{drawn}", f"submit,{n},{drawn}",
                  f"visible,1,1,{n},{key}", f"present,{n},{at + delay * MS},0,{PERIOD}"]
    return lines + bursts()


def observer_rows():
    rows = []
    for phase, at in (("before", 6), ("during", 60), ("after", 113)):
        for n, kind in enumerate(("Subscribe", "Replay")):
            sent = at * SECOND + n * 10 * MS
            rows.append(f"{phase},{kind},0,Denied,{sent},{sent + MS}")
    return rows


def files(delay=40):
    """Every file of a passing attempt, as lists of lines."""
    import fixture

    ids = fixture.fixture()
    return {
        "mira": desktop(ids, True),
        "theo": desktop(ids, False, delay),
        "observer.csv": observer_rows(),
        "observer-probes.csv": [line.removeprefix("probe,") for line in bursts()],
        "proxy.csv": [f"attempt,{ids[n % 1000]},1,{FIRST + n * 90 * MS}" for n in range(1100)],
        "server.log": [f"commit,{key},{n + 1}" for n, key in enumerate(ids)],
        "host.json": [json.dumps({"attempts": 1100, "dropped": 100, "rows": 1000,
                                  "operations": 1000})],
    }


RECORD = {"kind": "real", "substitution": False, "reference_evidence": True,
          "roles": {"mac": "sender", "windows": "receiver", "linux": "observer"},
          "members": {"mac": "mira", "windows": "theo", "linux": "observer"}}

FINISHED = ("phase", "sending", "drained", "collected")


def write(directory, contents=None, events=FINISHED, record=RECORD):
    directory.mkdir(parents=True, exist_ok=True)
    for name, lines in (contents or files()).items():
        (directory / name).write_text("".join(f"{line}\n" for line in lines))
    (directory / "record.json").write_text(json.dumps(record))
    for event in events:
        evidence.add(directory, event, "after" if event == "phase" else "")
    return directory
