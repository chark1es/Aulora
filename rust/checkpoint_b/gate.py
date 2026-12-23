"""Decide each phase from evidence, never from a person's timing."""
from dataclasses import dataclass, field

from .config import RETRIES, SENDS

PHASES = ("start", "during", "after", "stop", "verify")
MIDWAY = SENDS // 2


@dataclass
class Evidence:
    observer_calibrated: bool = False
    clocks_ready: bool = False
    committed: int = 0
    attempts: int = 0
    dropped: int = 0
    delivered: dict = field(default_factory=lambda: {"sender": 0, "receiver": 0})
    acked: int = 0
    observer_done: bool = False
    settled: dict = field(default_factory=lambda: {"sender": False, "receiver": False})


def drained(e):
    return (min(e.delivered.values()) >= SENDS and e.acked >= SENDS
            and e.attempts >= SENDS + RETRIES and e.dropped >= RETRIES)


READY = {
    "start": lambda e: e.observer_calibrated and e.clocks_ready,
    "during": lambda e: e.committed >= MIDWAY,
    "after": drained,
    "stop": lambda e: e.observer_done and all(e.settled.values()),
    "verify": lambda e: True,
}


def next_phase(done, evidence):
    """The next phase in order, once its evidence is in. Never skips one."""
    for phase in PHASES:
        if phase not in done:
            return phase if READY[phase](evidence) else None
    return None
