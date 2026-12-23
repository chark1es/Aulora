"""Read the raw files an attempt collected. Nothing here changes them."""
from collections import Counter

from .harness_messages import FAULT, UNUSABLE, lookup
from .logwatch import FRAME_60HZ_NS

RAISED = ("Error", "Exception", "Exit", "Interrupt")
GROUPS = ("ExceptionGroup", "BaseExceptionGroup")
UNSOLICITED = "observer received unsolicited data"
# What `observer_wrap.py` saw last, when it was not a delivery.
CLOSINGS = ("CLOSE", "CLOSING", "CLOSED", "ERROR")


def raised(text):
    """(type, message) for every exception in a traceback, groups opened."""
    found = []
    for line in text.splitlines():
        # `  | ValueError: unauthorized delivery` inside a group, or bare.
        name, _, message = line.lstrip(" |+-").rstrip().partition(": ")
        name = name.rsplit(".", 1)[-1]
        if name.isidentifier() and name.endswith(RAISED) and name not in GROUPS:
            found.append((name, message))
    return found


def unsolicited(text):
    """The harness raises one message for data and for a closed connection alike."""
    seen = [s.split()[-1] for s in text.splitlines() if s.startswith("M0B_FINAL_MESSAGE ")]
    last = seen[-1] if seen else None
    if last in CLOSINGS:
        return UNUSABLE, f"the observer's connection closed or dropped ({last}), no delivery"
    if last in ("TEXT", "BINARY"):
        return FAULT, UNSOLICITED
    return FAULT, f"{UNSOLICITED} (could not tell data from a closed connection)"


def observer_findings(text):
    """(category, reason) for each exception in the observer's traceback."""
    return [unsolicited(text) if message == UNSOLICITED else (lookup(message), message or name)
            for name, message in raised(text)]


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

    def forced(self):
        return "M0B_RUNNER_KILL" in self.rows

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

    def refresh_faults(self):
        """Native presentations without a valid 60 Hz period."""
        bad = set()
        for row in self.rows.get("present", []):
            period = row[3] if len(row) == 4 and row[3].isdigit() else ""
            if not period or abs(int(period) - FRAME_60HZ_NS) > 100_000:
                bad.add(period or "none")
        return sorted(bad)[:4]


# run.py --native raises this when the app ends badly. The rehearsal prints the other.
EXIT_REPORTS = ("M0B_APP_EXIT", "subprocess.CalledProcessError")
# How an app reports the signal our stop sends it.
ASKED_FOR = ("Signals.SIGTERM", "M0B_APP_EXIT 143", "M0B_APP_EXIT -15")


def app_crashed(log):
    """An exit we did not ask for. A panicking thread alone is not an exit.

    The supervisor marks the log before it stops the app, and again before it
    forces it, so a stop of ours is never read as the app's own exit.
    """
    stopped = killed = False
    for line in log.lines:
        stopped = stopped or line == "M0B_RUNNER_STOP"
        killed = killed or line == "M0B_RUNNER_KILL"
        if line.startswith(EXIT_REPORTS) and not killed:
            if not (stopped and any(ours in line for ours in ASKED_FOR)):
                return True
    return False


def record_faults(log, ids):
    """Duplicate or unknown deliveries, displays and acks."""
    faults = []
    for tag, label in (("delivery", "delivery"), ("insert", "displayed row"), ("ack", "ack")):
        keys = Counter(log.column(tag, 0))
        if any(count > 1 for count in keys.values()):
            faults.append(f"duplicate {label}")
        if set(keys) - set(ids):
            faults.append(f"wrong {label}")
    if any(len(keys) != len(set(keys)) for keys in log.shown().values()):
        faults.append("duplicate visible row")
    return faults


def sequence_faults(log, ids, committed):
    """Order and sequence numbers, against the proxy's committed ones."""
    faults = []
    delivered = log.column("delivery", 0)
    # A resume replays through a snapshot, so rows may be skipped after one.
    if "disconnect" not in log.rows and delivered != ids[:len(delivered)]:
        faults.append("operation order")
    place = {key: str(n) for n, key in enumerate(ids, 1)}  # one ordered sender
    for tag, label in (("delivery", "delivery"), ("ack", "ack")):
        pairs = list(zip(log.column(tag, 0), log.column(tag, 1)))
        if any(place.get(key, number) != number for key, number in pairs):
            faults.append(f"wrong {label} sequence")
        if any(committed.get(key, number) != number for key, number in pairs):
            faults.append(f"wrong {label} sequence against the committed one")
    return faults


def correctness(log, ids, role, committed):
    """Wrong data. It is wrong in a partial log too, whatever was measured."""
    faults = record_faults(log, ids) + sequence_faults(log, ids, committed)
    optimistic = log.column("insert", 2)
    if any((seq == "0") != (role == "sender") for seq in optimistic):
        faults.append("missing or unexpected optimistic row")
    if app_crashed(log):
        faults.append("app crashed (from its log)")
    if "driver-error" in log.rows:
        faults.append("the app's workload driver failed (driver-error)")
    if role == "receiver" and (log.rows.get("entry") or log.rows.get("ack")):
        faults.append("receiver sent commands")
    return faults


def missing(log, ids, role, capture_intact):
    """(faults, strict) for rows a whole, drained log still lacks."""
    faults = [f"missing {label}" for tag, label, wanted in
              (("delivery", "delivery", True), ("insert", "insert", True),
               ("ack", "ack", role == "sender"))
              if wanted and set(ids) - set(log.column(tag, 0))]
    presented, shown = log.presented(), log.shown()
    if not (capture_intact and presented and not log.waiting()):
        return faults, []
    painted = {key for keys in shown.values() for key in keys}
    on_screen = {key for frame in presented for key in shown.get(frame, ())}
    strict = []
    if set(ids) - painted:
        # The plan: one displayed message per ID. Contention can also cause it.
        strict.append(f"{len(set(ids) - painted)} IDs never painted")
    if (set(ids) & painted) - on_screen:
        faults.append(f"{len((set(ids) & painted) - on_screen)} IDs never presented")
    return faults, strict


def environment(log, window, whole=False):
    """What makes this desktop's measurement unusable."""
    problems = [f"{tag} in the log" for tag in ("disconnect", "capture-error") if tag in log.rows]
    rows = ["x".join(row) for row in log.rows.get("viewport", [])]
    if len(rows) > 1 or (whole and not rows):
        problems.append(f"invalid environment: {len(rows)} viewport rows, not one")
    elif rows and rows != [window]:
        problems.append(f"invalid environment: window {rows[0]}, not {window}")
    if bad := log.refresh_faults():
        problems.append(f"invalid environment: not a fixed 60 Hz refresh (periods {bad} ns)")
    if log.forced():
        problems.append("the runner had to force-kill the app")
    if log.cut_mid_line:
        problems.append(MID_LINE)
    return problems


MID_LINE = "the log ends in the middle of a record"


def final_burst(log):
    last = log.last_presentation()
    if last is None or log.burst_after(last):
        return []
    return ["instrumentation not ready: no whole probe burst after the last presentation"]
