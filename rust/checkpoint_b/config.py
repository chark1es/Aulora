"""The plan's six directions, three runs each, and the fixed local ports."""
from dataclasses import dataclass

SLOTS = ("mac", "windows", "linux")
# The first of each pair signs in as mira and the second as theo in both
# directions, which is what `run.py --reference FORWARD REVERSE` expects.
PAIRS = (("mac", "windows"), ("mac", "linux"), ("windows", "linux"))
REPEATS = 3

CONTROL_PORT = 38450
# Fixed by the M0b harness.
AXUM_PORT = 38124
INGRESS_PORT = 38443
CLOCK_PORT = 38444

SENDS = 1000
RETRIES = 100


@dataclass(frozen=True)
class Run:
    sender: str
    receiver: str
    repeat: int

    @property
    def id(self):
        return f"{self.sender}-{self.receiver}-r{self.repeat}"

    @property
    def observer(self):
        (slot,) = set(SLOTS) - {self.sender, self.receiver}
        return slot

    def member(self, slot):
        if slot == self.observer:
            return "observer"
        pair = next(p for p in PAIRS if set(p) == {self.sender, self.receiver})
        return ("mira", "theo")[pair.index(slot)]

    def role(self, slot):
        if slot == self.observer:
            return "observer"
        return "sender" if slot == self.sender else "receiver"

    def reverse(self):
        return Run(self.receiver, self.sender, self.repeat)


def practice_runs():
    """A short tour: every desktop sends once, receives once and observes once."""
    return [Run("mac", "windows", 1), Run("windows", "linux", 1), Run("linux", "mac", 1)]


def schedule_runs():
    """Forward and reverse stay adjacent, then every pair repeats."""
    return [Run(*order, repeat)
            for repeat in range(1, REPEATS + 1)
            for first, second in PAIRS
            for order in ((first, second), (second, first))]
