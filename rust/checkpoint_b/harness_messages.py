"""Every message the M0b harness can raise, and what it means for a run.

A message is matched from its start, never as a substring. test_messages.py
collects every `require` and `raise` from the modules listed there and fails if
one is missing here.
"""

# The product did something wrong. Final, whatever else happened.
FAULT = "fault"
# The measurement, or our equipment, can't be used.
UNUSABLE = "unusable"
# Over the limit. Counts when the measurement is usable.
LATENCY = "latency"
# Product-shaped, but it can follow from a measurement problem, such as lost
# capture or a reconnect. Counts when the measurement is usable.
STRICT = "strict"

TABLE = {
    # reduce.py
    "trace interrupted": UNUSABLE,
    "missing clock burst": UNUSABLE,
    "invalid probe": UNUSABLE,
    "instrumentation not ready": UNUSABLE,
    "missing probe interval": UNUSABLE,
    "instrumentation starved": UNUSABLE,
    "unbracketed event": UNUSABLE,
    "bad clock": UNUSABLE,
    "clock uncertainty": UNUSABLE,
    "missing or inconsistent viewport": UNUSABLE,
    "wrong diagnostic viewport": UNUSABLE,
    "invalid sender": UNUSABLE,
    "expected 1,000 sends": STRICT,
    "wrong workload duration": UNUSABLE,
    "wrong send cadence": UNUSABLE,
    "bad send order": STRICT,
    "unordered entries": STRICT,
    "sender calibration incomplete": UNUSABLE,
    "receiver calibration incomplete": UNUSABLE,
    "observer calibration incomplete": UNUSABLE,
    "observer evidence": UNUSABLE,
    "observer order": UNUSABLE,
    "observer clock": UNUSABLE,
    "late pre-run denial": UNUSABLE,
    "outside send window": UNUSABLE,
    "early post-run denial": UNUSABLE,
    "conflicting scheduler evidence": UNUSABLE,
    "repeated screen transition": UNUSABLE,
    "ambiguous record": STRICT,
    "missing submission": STRICT,
    "missing or ambiguous presentation": STRICT,
    "wrong surface": STRICT,
    "visibility without submission": STRICT,
    "missing presentations": STRICT,
    "invalid viewport capture": STRICT,
    "missing receiver paint": STRICT,
    "receiver clock order": STRICT,
    "missing proxy attempts": STRICT,
    "duplicate visible row": FAULT,
    "bad delivery": STRICT,
    "bad insert": STRICT,
    "operation order": STRICT,
    "stream order": STRICT,
    "missing ack": STRICT,
    "receiver sent commands": FAULT,
    "missing optimistic row": FAULT,
    "unexpected optimistic row": FAULT,
    "reference latency exceeded": LATENCY,
    # contention.py
    "missing scheduler counters": UNUSABLE,
    "unexpected Xvfb counters": UNUSABLE,
    "invalid scheduler sample": UNUSABLE,
    "invalid scheduler counter": UNUSABLE,
    "invalid scheduler interval": UNUSABLE,
    "scheduler counter regressed": UNUSABLE,
    "missing scheduler coverage": UNUSABLE,
    "contended receiver or display path": UNUSABLE,
    "receiver contention report mismatch": UNUSABLE,
    # observer.py. Only a leak is the product's: the rest is test equipment.
    "unauthorized delivery": FAULT,
    "observer received unsolicited data": FAULT,
    "missing denial": UNUSABLE,
    "not observer": UNUSABLE,
    # proxy.py
    "wrong fixture": FAULT,
    "changed retry": FAULT,
    "invalid ack": FAULT,
    "non-idempotent ack": FAULT,
    "invalid frame": FAULT,
    "proxy rejected frames": FAULT,
    "proxy forwarding failed": UNUSABLE,
    "missing sends": STRICT,
    "wrong dropped set": STRICT,
    "wrong attempt count": STRICT,
    # run.py
    "wrong rows": FAULT,
    "bad counts": FAULT,
    "commit mismatch": FAULT,
    "incomplete Host capture": STRICT,
    "Docker": UNUSABLE,
    "use a fresh database": UNUSABLE,
    "two independent captures required": UNUSABLE,
    "wrong subscriber": UNUSABLE,
    "stale start flag": UNUSABLE,
    "Missing screen joins": STRICT,
    "workload driver failed": FAULT,
    "invalid environment": UNUSABLE,
    "GPUI lock timed out": UNUSABLE,
    # hardware.py
    "fresh run": UNUSABLE,
    "supply the opposite capture": UNUSABLE,
    # seed.py and fixture.py
    "axum exited before readiness": UNUSABLE,
    "axum /health did not become ready": UNUSABLE,
    "generator drift": UNUSABLE,
    "fixture drift": UNUSABLE,
}


def lookup(message):
    """The category of the longest entry the message starts with, or None."""
    known = [prefix for prefix in TABLE if message.startswith(prefix)]
    return TABLE[max(known, key=len)] if known else None
