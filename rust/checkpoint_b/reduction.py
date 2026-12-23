"""Check one finished run with the harness's own reducer."""
import asyncio
import json
import subprocess
import sys

from . import harness
from .config import RETRIES, SENDS

REHEARSAL_HOST = "rehearsal-host.json"


def diagnostic(directory, sender):
    """Rehearsal only. Xvfb has no compositor feedback, so this can't qualify."""
    import reduce
    import run as m0b

    counts = json.loads((directory / "host.json").read_text())
    (directory / "host.json").rename(directory / REHEARSAL_HOST)
    expected = {"attempts": SENDS + RETRIES, "dropped": RETRIES, "rows": SENDS, "operations": SENDS}
    if counts != expected:
        raise ValueError("incomplete Host capture")
    for name in reduce.direction(sender):
        m0b.sanitize(directory / name, directory)
    counts.update(reduce.report(directory, True, sender))
    if counts["p95_ms_including_error"] > 200:
        raise ValueError("reference latency exceeded 200 ms (rehearsal)")
    counts.update(denials=6, unauthorized_deliveries=0, rehearsal=True)
    return counts


def reduce_attempt(directory, sender, rehearsal):
    import run as m0b

    return diagnostic(directory, sender) if rehearsal else m0b.reduce_run(directory, sender)


def sanitize_logs(directory):
    """Keep the harness's sanitized lines for attempts that never reduced."""
    import run as m0b

    for name in ("mira", "theo"):
        raw = directory / name
        if raw.exists() and not (directory / f"{name}.csv").exists():
            m0b.sanitize(raw, directory)


def measured_p95(directory):
    """From latency.csv, which the reducer writes before it applies the limit."""
    path = directory / "latency.csv"
    if not path.exists():
        return None
    rows = sorted(int(line.split(",")[-1]) for line in path.read_text().splitlines())
    return rows[949] / 1_000_000 if len(rows) == SENDS else None


def publish_pair(forward, reverse):
    """`run.py --reference`, once both directions of a repeat have passed."""
    command = [sys.executable, "-B", "m0b/run.py", "--reference", str(forward), str(reverse),
               "--sender", "mira"]
    result = subprocess.run(command, cwd=harness.RUST, capture_output=True, text=True)
    if result.returncode:
        raise ValueError(f"run.py --reference: {result.stderr.strip().splitlines()[-1][:300]}")


async def calibrate(directory):
    """`hardware.py calibrate`. Returns None when ready, else its reason."""
    process = await asyncio.create_subprocess_exec(
        sys.executable, "-B", "m0b/hardware.py", "calibrate", str(directory),
        cwd=harness.RUST, stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.PIPE)
    _, errors = await process.communicate()
    if not process.returncode:
        return None
    lines = errors.decode(errors="replace").strip().splitlines()
    return lines[-1][:300] if lines else "calibration failed"
