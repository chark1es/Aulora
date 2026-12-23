"""Check one finished run with the harness's own reducer."""
import asyncio
import json
import sys

from . import harness, procs
from .config import RETRIES, SENDS


def diagnostic(directory, sender):
    """Rehearsal only. Xvfb has no compositor feedback, so this can't qualify."""
    import reduce
    import run as m0b

    counts = json.loads((directory / "host.json").read_text())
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


def reduce_files(directory, sender, rehearsal):
    """The harness's reduction of a temporary copy. It writes into the copy."""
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
    result = procs.run([sys.executable, "-B", "m0b/run.py", "--reference", forward, reverse,
                        "--sender", "mira"], cwd=harness.RUST, capture_output=True, text=True)
    if result.returncode:
        lines = result.stderr.strip().splitlines()
        reason = lines[-1][:300] if lines else f"exit status {result.returncode}, no message"
        raise ValueError(f"run.py --reference: {reason}")


async def calibrate(directory):
    """`hardware.py calibrate`. Returns None when ready, else its reason."""
    process = await procs.spawn(
        [sys.executable, "-B", "m0b/hardware.py", "calibrate", directory],
        cwd=harness.RUST, stdout=procs.PIPE, stderr=procs.PIPE)
    _, errors = await process.communicate()
    if not process.returncode:
        return None
    lines = errors.decode(errors="replace").strip().splitlines()
    return lines[-1][:300] if lines else "calibration failed"
