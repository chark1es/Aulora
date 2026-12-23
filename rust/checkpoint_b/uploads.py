"""Receive evidence files. The sender picks a kind, never a file name."""
import os
import tempfile
from pathlib import Path

MAX_UPLOAD = 64 * 1024 * 1024
# kind to the suffix it gets after the member's name.
DESKTOP_KINDS = {"log": "", "snapshot": "", "original": ".original",
                 "capture-log": ".presentmon.log", "margins": ".margins.txt"}
OBSERVER_KINDS = {"observer": "observer.csv", "observer-probes": "observer-probes.csv",
                  "observer-log": "observer.stderr"}


class Refused(ValueError):
    pass


def destination(directory, role, member, kind):
    """Where a kind lands inside the current attempt directory."""
    if role == "observer" and kind in OBSERVER_KINDS:
        return directory / OBSERVER_KINDS[kind]
    if role in ("sender", "receiver") and kind in DESKTOP_KINDS:
        if kind == "snapshot":
            return directory / "calibration" / member
        return directory / (member + DESKTOP_KINDS[kind])
    raise Refused("this machine may not upload that")


async def receive(chunks, path, limit=MAX_UPLOAD):
    """Stream to a temporary file. A calibration snapshot may be replaced."""
    replace = path.parent.name == "calibration"
    if path.exists() and not replace:
        raise Refused("already uploaded")
    path.parent.mkdir(exist_ok=True)
    descriptor, name = tempfile.mkstemp(dir=path.parent, suffix=".part")
    temporary = Path(name)
    size = 0
    try:
        with os.fdopen(descriptor, "wb") as stream:
            async for chunk in chunks:
                size += len(chunk)
                if size > limit:
                    raise Refused("upload too large")
                stream.write(chunk)
        os.replace(temporary, path)
    finally:
        temporary.unlink(missing_ok=True)
    return size
