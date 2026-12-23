"""Follow one desktop's raw log. Only counts leave the machine while it runs."""

INTERRUPTIONS = ("disconnect", "capture-error", "driver-error")
# A final complete burst after the last display, with margin.
BURSTS_AFTER_PAINT = 3
FRAME_60HZ_NS = 16_666_667


class LogWatch:
    def __init__(self, path, expected_ids, feedback=True):
        self.path = path
        self.ids = set(expected_ids)
        # Windows gets presentation feedback from ETW after the app exits.
        self.feedback = feedback
        self.offset = 0
        self.ready = False
        self.bursts = 0
        self.painted_at = None
        self.delivered = self.acked = self.entries = 0
        self.painted = set()
        self.pending = set()
        self.periods = set()
        self.viewport = None
        self.interrupted = None

    def update(self):
        if not self.path.exists():
            return self
        with self.path.open("rb") as stream:
            stream.seek(self.offset)
            data = stream.read()
        complete = data[:data.rfind(b"\n") + 1]
        self.offset += len(complete)
        for line in complete.decode(errors="replace").splitlines():
            self.line(line.split(","))
        if self.painted_at is None and self.painted >= self.ids:
            self.painted_at = self.bursts
        return self

    def line(self, row):
        tag, data = row[0], row[1:]
        if tag == "ready" and data == ["0"]:
            self.ready = True
        elif tag == "probe" and len(data) > 1 and data[1] == "7":
            self.bursts += 1
        elif tag == "delivery":
            self.delivered += 1
        elif tag == "entry":
            self.entries += 1
        elif tag == "ack":
            self.acked += 1
        elif tag == "visible" and data:
            self.painted.add(data[-1])
        elif tag in INTERRUPTIONS:
            self.interrupted = self.interrupted or tag
        else:
            self.frame(tag, data)

    def frame(self, tag, data):
        if tag == "conversion" and data:
            self.pending.add(data[0])
        elif tag in ("present", "discard") and data:
            self.pending.discard(data[0])
            if tag == "present" and len(data) == 4:
                self.periods.add(int(data[3]))
        elif tag == "viewport" and len(data) == 2:
            self.viewport = f"{data[0]}x{data[1]}"

    @property
    def settled(self):
        return (self.painted_at is not None
                and self.bursts >= self.painted_at + BURSTS_AFTER_PAINT
                and (not self.feedback or not self.pending))

    def counters(self):
        return {"ready": self.ready, "bursts": self.bursts, "delivered": self.delivered,
                "entries": self.entries,
                "acked": self.acked, "painted": len(self.painted & self.ids),
                "settled": self.settled, "interrupted": self.interrupted or "",
                "viewport": self.viewport or "", "periods": sorted(self.periods)[:8]}


def environment_fault(counters, viewport):
    """What the desktop's own log says about its window and refresh rate."""
    if counters["viewport"] and counters["viewport"] != viewport:
        return (f"invalid environment: window is {counters['viewport']} logical pixels, "
                f"not {viewport}. Set the scale and keep the window at its first size.")
    if any(abs(period - FRAME_60HZ_NS) > 100_000 for period in counters["periods"]):
        return ("invalid environment: the display does not refresh at a fixed 60 Hz "
                f"(periods {counters['periods']} ns). Set 60 Hz and disable adaptive refresh.")
    return None


def calibration_snapshot(text):
    """Whole lines only, ending at the last complete probe burst."""
    lines = text[:text.rfind("\n") + 1].splitlines()
    probes = [i for i, line in enumerate(lines) if line.startswith("probe,")]
    whole = len(probes) - len(probes) % 8
    partial = set(probes[whole:])
    return "".join(line + "\n" for i, line in enumerate(lines) if i not in partial)
