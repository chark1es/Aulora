"""Read the raw files an attempt collected. Nothing here changes them."""
import re
from collections import Counter

from .logwatch import FRAME_60HZ_NS

# `  | ValueError: unauthorized delivery` inside a grouped traceback, or bare.
RAISED = re.compile(r"^[ |+-]*(?:[A-Za-z_]\w*\.)*([A-Za-z]\w*(?:Error|Exception|Exit|Interrupt))"
                    r"(?:: (.*))?$")


def raised(text):
    """(type, message) for every exception in a traceback, groups opened."""
    found = []
    for line in text.splitlines():
        match = RAISED.match(line.rstrip())
        if match and match[1] not in ("ExceptionGroup", "BaseExceptionGroup"):
            found.append((match[1], match[2] or ""))
    return found


class Log:
    """One desktop's raw log, split by record."""

    def __init__(self, data):
        self.cut_mid_line = bool(data) and not data.endswith(b"\n")
        whole = data[:data.rfind(b"\n") + 1]
        self.lines = whole.decode(errors="replace").splitlines()
        self.rows = {}
        for line in self.lines:
            tag, *values = line.split(",")
            self.rows.setdefault(tag, []).append(values)

    def column(self, tag, index):
        return [row[index] for row in self.rows.get(tag, []) if len(row) > index]

    def numbers(self, tag, key, value):
        found = {}
        for row in self.rows.get(tag, []):
            try:
                found[int(row[key])] = int(row[value])
            except (ValueError, IndexError):
                continue  # the reducer judges malformed records
        return found

    def shown(self):
        """The IDs each frame drew."""
        frames = {}
        for row in self.rows.get("visible", []):
            if len(row) == 4 and row[2].isdigit():
                frames.setdefault(int(row[2]), []).append(row[3])
        return frames

    def presented(self):
        """Frame to presentation time, on the presentation clock."""
        if "screen" in self.rows:  # the Xvfb diagnostic
            return self.numbers("screen", 2, 3)
        return self.numbers("present", 0, 1)

    def started(self):
        """Frame to the moment it was begun, on the presentation clock."""
        return {**self.numbers("conversion", 0, 2), **self.numbers("submit", 0, 1)}

    def waiting(self):
        """Frames without a presentation or discard."""
        discarded = set(self.numbers("discard", 0, 0))
        return set(self.started()) - set(self.presented()) - discarded

    def complete_at(self, ids):
        """When the last of the IDs first reached the screen, or None."""
        first, shown = {}, self.shown()
        for frame, time in self.presented().items():
            for key in shown.get(frame, ()):
                first[key] = min(time, first.get(key, time))
        return max(first[key] for key in ids) if first.keys() >= set(ids) else None

    def cut_frames(self, ids):
        """Frames our stop cut off: all of those waiting, or none.

        Only if each was begun after every ID had already been presented.
        """
        waiting = self.waiting()
        done = self.complete_at(ids) if waiting else None
        if done is None or any(self.started()[frame] <= done for frame in waiting):
            return set()
        return waiting

    def without(self, frames):
        """A temporary copy's text with these frames left out."""
        at = {"conversion": 1, "submit": 1, "visible": 3}
        keep = []
        for line in self.lines:
            row = line.split(",")
            index = at.get(row[0])
            if index is None or len(row) <= index or not (
                    row[index].isdigit() and int(row[index]) in frames):
                keep.append(line)
        return "".join(line + "\n" for line in keep)

    def offsets(self):
        """Desktop clock minus presentation clock, per frame."""
        found = {}
        for row in self.rows.get("conversion", []):
            try:
                frame, before, native, after = map(int, row)
                found[frame] = (before + after) / 2 - native
            except ValueError:
                continue
        return found

    def last_presentation(self):
        """On the desktop's own clock, which the probes use. None if unknown."""
        presented = self.presented()
        if "screen" in self.rows:
            return max(presented.values(), default=None)
        offsets = self.offsets()
        return max((time + offsets[frame] for frame, time in presented.items()
                    if frame in offsets), default=None)

    def burst_after(self, moment):
        """Is there a whole probe burst sent after this moment?"""
        sent = {}
        for row in self.rows.get("probe", []):
            try:
                sent.setdefault(int(row[0]), []).append(int(row[2]))
            except (ValueError, IndexError):
                continue
        return any(len(starts) == 8 and min(starts) > moment for starts in sent.values())

    def periods(self):
        return set(self.numbers("present", 0, 3).values())


# run.py prints this only when the app ended by itself: our stop signals kill
# run.py before it can say anything. A panicking thread alone is not an exit.
OUR_SIGNALS = ("Signals.SIGTERM", "Signals.SIGKILL")


def app_crashed(log):
    """Read from the log, so a crash just before our stop can't slip past."""
    return any(line.startswith("M0B_APP_EXIT") or (
        line.startswith("subprocess.CalledProcessError")
        and not any(ours in line for ours in OUR_SIGNALS)) for line in log.lines)


def record_faults(log, ids):
    """Duplicate or unknown deliveries and displays."""
    faults = []
    for tag, label in (("delivery", "delivery"), ("insert", "displayed row")):
        keys = Counter(log.column(tag, 0))
        if any(count > 1 for count in keys.values()):
            faults.append(f"duplicate {label}")
        if set(keys) - set(ids):
            faults.append(f"wrong {label}")
    if any(len(keys) != len(set(keys)) for keys in log.shown().values()):
        faults.append("duplicate visible row")
    return faults


def correctness(log, ids, role):
    """Duplicate or wrong records. These are wrong in a partial log too."""
    faults = record_faults(log, ids)
    delivered = log.column("delivery", 0)
    if "disconnect" not in log.rows and not faults and delivered != ids[:len(delivered)]:
        faults.append("operation order")
    if app_crashed(log):
        faults.append("app crashed (from its log)")
    if "driver-error" in log.rows:
        faults.append("the app's workload driver failed (driver-error)")
    if role == "receiver" and (log.rows.get("entry") or log.rows.get("ack")):
        faults.append("receiver sent commands")
    return faults


def missing(log, ids, role, capture_intact):
    """What a drained run still lacks."""
    faults = []
    if set(ids) - set(log.column("delivery", 0)):
        faults.append("missing delivery")
    if role == "sender" and set(ids) - set(log.column("ack", 0)):
        faults.append("missing ack")
    presented = log.presented()
    if capture_intact and presented and not log.waiting():
        shown = log.shown()
        on_screen = {key for frame in presented for key in shown.get(frame, ())}
        if set(ids) - on_screen:
            faults.append(f"{len(set(ids) - on_screen)} IDs never presented")
    return faults


def environment(log, window):
    """What makes this desktop's measurement unusable."""
    problems = [f"{tag} in the log" for tag in ("disconnect", "capture-error") if tag in log.rows]
    sizes = {"x".join(row) for row in log.rows.get("viewport", [])}
    if sizes and sizes != {window}:
        problems.append(f"invalid environment: window {sorted(sizes)[0]}, not {window}")
    if any(abs(period - FRAME_60HZ_NS) > 100_000 for period in log.periods()):
        problems.append(f"invalid environment: not a fixed 60 Hz display "
                        f"(periods {sorted(log.periods())[:4]} ns)")
    if log.cut_mid_line:
        problems.append("the log ends in the middle of a record")
    return problems


def final_burst(log):
    last = log.last_presentation()
    if last is None or log.burst_after(last):
        return []
    return ["instrumentation not ready: no whole probe burst after the last presentation"]
