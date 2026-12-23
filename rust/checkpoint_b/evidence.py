"""What happened during an attempt, appended as it happens.

The coordinator and agents record facts here. Only judge.py draws a
conclusion, from this file and the files collected beside it.
"""
import json
from pathlib import Path

FILE = "events.jsonl"

FAULT = "fault"        # the product did something wrong
UNUSABLE = "unusable"  # the measurement or our equipment can't be used
CLEANUP = "cleanup"    # a problem while tidying up. Never decides anything.


def scrub(reason):
    """Evidence gets checked in, so the home directory is not spelled out."""
    text = str(reason).replace(str(Path.home()), "~")
    return "".join(c if c.isprintable() else " " for c in text)[:600]


def add(directory, event, reason="", **details):
    reason = scrub(reason)
    line = json.dumps({"event": event, "reason": reason, **details})
    with (directory / FILE).open("a", encoding="utf-8") as stream:
        stream.write(line + "\n")


def read(directory):
    path = directory / FILE
    events = []
    for line in path.read_text(encoding="utf-8").splitlines() if path.exists() else []:
        try:
            events.append(json.loads(line))
        except ValueError:
            continue  # the Host died while writing this line
    return events


class Stop(Exception):
    """Ends an attempt early, recording why."""

    def __init__(self, event, reason):
        super().__init__(reason)
        self.event = event
