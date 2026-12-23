"""Receive evidence files. The sender picks a kind, never a file name."""
import os

MAX_UPLOAD = 64 * 1024 * 1024
DESKTOP_KINDS = ("log", "snapshot")
OBSERVER_KINDS = ("observer", "observer-probes")


class Refused(ValueError):
    pass


def destination(directory, role, member, kind):
    """Where a kind lands inside the current attempt directory."""
    if role == "observer" and kind in OBSERVER_KINDS:
        return directory / f"{kind}.csv"
    if role in ("sender", "receiver") and kind in DESKTOP_KINDS:
        return directory / member if kind == "log" else directory / "calibration" / member
    raise Refused("this machine may not upload that")


async def receive(chunks, path, limit=MAX_UPLOAD):
    """Stream to a temporary file. A calibration snapshot may be replaced."""
    replace = path.parent.name == "calibration"
    if path.exists() and not replace:
        raise Refused("already uploaded")
    path.parent.mkdir(exist_ok=True)
    temporary = path.with_name(path.name + ".part")
    size = 0
    try:
        with temporary.open("wb") as stream:
            async for chunk in chunks:
                size += len(chunk)
                if size > limit:
                    raise Refused("upload too large")
                stream.write(chunk)
        os.replace(temporary, path)
    finally:
        temporary.unlink(missing_ok=True)
    return size
