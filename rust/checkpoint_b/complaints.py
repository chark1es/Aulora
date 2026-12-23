"""Every complaint the harness's checks have, not only the first.

`reduce.report` stops at the first failed check, so the order it happens to check
in would decide a result. Here the harness's own functions run on a temporary
copy with `require` collecting instead of raising, each step on its own, and the
latency is computed whatever the limit says. Nothing here can pass a run: only
`run.reduce_run` on the untouched files does that.
"""
import contextlib
import json

from .config import RETRIES, SENDS

LIMIT_MS = 200
EXPECTED = {"attempts": SENDS + RETRIES, "dropped": RETRIES, "rows": SENDS, "operations": SENDS}
# `bad send order` is two checks in one. This is the half the clocks decide.
CALIBRATION = "sender calibration incomplete"


class Collected:
    def __init__(self):
        self.messages = []

    def add(self, message):
        if message not in self.messages:
            self.messages.append(message)

    def require(self, condition, reason):
        if not condition:
            self.add(reason)

    def step(self, function, *arguments):
        """Run one check. An error after its own complaint is only a consequence."""
        before = len(self.messages)
        try:
            return function(*arguments)
        except (OSError, MemoryError):
            raise
        except Exception as error:  # whatever the harness raises is its judgement
            if len(self.messages) == before:
                text = str(error) if isinstance(error, ValueError) else repr(error)
                self.add(text or type(error).__name__)
            return None


@contextlib.contextmanager
def collecting(found):
    import reduce

    original, reduce.require = reduce.require, found.require
    try:
        yield reduce
    finally:
        reduce.require = original


def read_logs(found, reduce, copy, names, diagnostic):
    import run as m0b

    logs = []
    for name in names:
        found.step(m0b.sanitize, copy / name, copy)
        logs.append(found.step(reduce.records, copy / f"{name}.csv") or {})
    return logs


def evaluate(copy, sender, diagnostic):
    """(every complaint, p95 in ms or None) about the files in `copy`."""
    import fixture

    found = Collected()
    ids = fixture.fixture()
    counts = found.step(lambda: json.loads((copy / "host.json").read_text()))
    found.require(counts == EXPECTED, "incomplete Host capture")
    with collecting(found) as reduce:
        names = reduce.direction(sender)
        logs = read_logs(found, reduce, copy, names, diagnostic)
        joins = [found.step(reduce.display_joins, log, diagnostic) or {} for log in logs]
        for log in logs:
            found.step(reduce.displays, log, ids, diagnostic)
        found.step(reduce.report, copy, diagnostic, sender)
        p95 = found.step(reduce.latency, ids, logs, joins[1], copy, diagnostic)
        found.require(p95 is None or p95 <= LIMIT_MS, f"reference latency exceeded {LIMIT_MS} ms")
        found.step(reduce.receiver_stages, logs[1], joins[1], ids, copy, diagnostic)
        found.step(reduce.viewport, logs, diagnostic)
        split_send_order(found, reduce, logs[0], ids)
    return found.messages, p95


def split_send_order(found, reduce, log, ids):
    """Entries in order but too early is a clock problem, not a product one."""
    if "bad send order" not in found.messages:
        return
    order = [row[0] for row in log.get("entry", [])]
    if order == ids:
        at = found.messages.index("bad send order")
        found.messages[at] = CALIBRATION
