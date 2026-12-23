"""Failed or invalid. Only invalid attempts earn the single rerun.

A failed run is a measurement that the product did not pass. It is final and
blocks the checkpoint, so nothing the runner does may produce it. Each place
that ends an attempt names a cause. Only two paths can say `failed`: a cause
that is the product's, and the harness's own reducer and Host checks, where an
unrecognised message counts against the product so it can't buy a rerun.
"""

# Product failures wherever they turn up, even before the first send.
PRODUCT = ("unauthorized delivery", "observer received unsolicited data",
           "reference latency exceeded")

# Messages from reduce.py, contention.py and observer.py.
INSTRUMENTATION = (
    "instrumentation not ready", "instrumentation starved", "missing probe interval",
    "missing clock burst", "invalid probe", "unbracketed event", "clock uncertainty",
    "observer clock", "observer calibration incomplete", "receiver calibration incomplete",
    "bad clock", "trace interrupted", "contended receiver", "scheduler", "capture-error",
    "invalid environment", "invalid viewport capture", "late pre-run denial",
    "early post-run denial", "outside send window", "wrong send cadence",
    "wrong workload duration",
)

# The attempt never produced a measurement, or the runner couldn't collect it.
NO_MEASUREMENT = (
    "lost",             # an agent or its connection went away
    "closed",           # the app window was closed
    "setup",            # something failed to start, or the workload never began
    "capture",          # ETW or PresentMon
    "collection",       # post-run transfer and processing, after the drain
    "runner",           # an error in this tool or the test ingress
    "instrumentation",  # the log or window says the measurement can't be used
)


class Stopped(Exception):
    """Ends an attempt. `cause` is None only where the message has to decide."""

    def __init__(self, cause, reason):
        super().__init__(reason)
        self.cause = cause


def classify(reason, sending, cause=None):
    text = reason.lower()
    if any(marker in text for marker in PRODUCT):
        return "failed"
    if cause in NO_MEASUREMENT or not sending:
        return "invalid"
    if any(marker in text for marker in INSTRUMENTATION):
        return "invalid"
    return "failed"
