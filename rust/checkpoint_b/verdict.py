"""Failed or invalid. Only invalid attempts earn the single rerun.

A failed run is a measurement that the product did not pass. An invalid one
never produced a measurement. Anything not named here counts as failed, so an
unrecognised error can't buy a rerun.
"""

# Product failures, even before the first send.
PRODUCT = ("unauthorized delivery", "observer received unsolicited data",
           "reference latency exceeded")

# Messages from reduce.py, contention.py, observer.py and the runner's checks.
INSTRUMENTATION = (
    "instrumentation not ready", "instrumentation starved", "missing probe interval",
    "missing clock burst", "invalid probe", "unbracketed event", "clock uncertainty",
    "observer clock", "observer calibration incomplete", "receiver calibration incomplete",
    "bad clock", "trace interrupted", "contended receiver", "scheduler", "capture-error",
    "invalid environment", "invalid viewport capture", "late pre-run denial",
    "early post-run denial", "outside send window", "wrong send cadence",
    "wrong workload duration",
)

# The attempt was cut short: an agent, window or setup step went away.
CUT_SHORT = ("lost", "closed", "setup")


def classify(reason, sending, cause=None):
    text = reason.lower()
    if any(marker in text for marker in PRODUCT):
        return "failed"
    if cause in CUT_SHORT or not sending:
        return "invalid"
    if any(marker in text for marker in INSTRUMENTATION):
        return "invalid"
    return "failed"
