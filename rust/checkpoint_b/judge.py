"""The one place that decides a result, from everything an attempt left.

In this order:

1. A correctness fault is `failed`, whatever else went wrong.
2. An unusable measurement is `invalid`.
3. Latency over the limit is `failed`. A frame our own stop cut off doesn't
   excuse it: a temporary copy without that frame is reduced, and that copy can
   only turn `invalid` into `failed`.
4. The reducer accepts the untouched files: `passed`. Anything unrecognised
   after sending began: `failed`.

The judge reads only the attempt directory, so a restarted Host reaches the
same verdict.
"""
import json
import os
import shutil
import tempfile
from dataclasses import dataclass, field
from pathlib import Path

from . import evidence, harness, reduction, traces
from .harness_messages import FAULT, LATENCY, STRICT, UNUSABLE, lookup

VERDICT = "verdict.json"
WINDOW = {True: "1440x1800", False: "1440x900"}
HOST_COUNTS = "host-counts.json"
INPUTS = ("mira", "theo", "observer.csv", "observer-probes.csv", "proxy.csv", "server.log")
OUTPUTS = ("mira.csv", "theo.csv", "mira-display.csv", "theo-display.csv", "latency.csv",
           "stages.csv")


@dataclass
class Case:
    """Everything the judge concluded on the way."""

    faults: list = field(default_factory=list)
    unusable: list = field(default_factory=list)
    strict: list = field(default_factory=list)  # faults only if nothing is unusable

    def add(self, category, reason):
        target = self.faults if category == evidence.FAULT else self.unusable
        if reason not in target:
            target.append(reason)


@dataclass
class Facts:
    directory: Path
    events: list
    record: dict

    def has(self, name, reason=None):
        return any(e["event"] == name and reason in (None, e["reason"]) for e in self.events)

    @property
    def rehearsal(self):
        return self.record.get("kind") == "rehearsal"

    def members(self):
        """member name to (slot, role)."""
        return {member: (slot, self.record["roles"][slot])
                for slot, member in self.record.get("members", {}).items() if member != "observer"}

    def sender(self):
        return next(m for m, (_, role) in self.members().items() if role == "sender")


def facts(directory):
    path = directory / "record.json"
    record = json.loads(path.read_text()) if path.exists() else {}
    return Facts(directory, evidence.read(directory), record)


def fixture_ids():
    import fixture

    return fixture.fixture()


def from_events(case, attempt):
    for event in attempt.events:
        if event["event"] in (evidence.FAULT, evidence.UNUSABLE):
            case.add(event["event"], event["reason"])


def from_proxy(case, attempt):
    path = attempt.directory / "proxy.csv"
    lines = path.read_text(errors="replace").splitlines() if path.exists() else []
    for line in lines:
        row = line.split(",")
        if row[0] == "reject" and len(row) > 2:
            case.add(evidence.FAULT, f"proxy rejected a frame: {row[2]}")


def from_tracebacks(case, attempt):
    """The observer's and the Host checks' own judgement, out of their tracebacks."""
    for name, event in (("observer.stderr", "observer-failed"),
                        ("hardware-host.stderr", "host-check-failed")):
        path = attempt.directory / name
        if not path.exists():
            continue
        found = traces.raised(path.read_text(errors="replace"))
        judged = [(lookup(message), message) for _, message in found]
        for category, message in judged:
            if category == FAULT:
                case.add(evidence.FAULT, message)
        if event != "host-check-failed" or not attempt.has(event):
            continue
        for (category, message), (kind, _) in zip(judged, found, strict=True):
            if kind == "ValueError" and category in (STRICT, None):
                case.strict.append(message)  # the check names what the product did


def from_logs(case, attempt):
    ids = fixture_ids()
    collected, drained = attempt.has("collected"), attempt.has("drained")
    for member, (slot, role) in attempt.members().items():
        path = attempt.directory / member
        if not path.exists():
            if collected:
                case.add(evidence.UNUSABLE, f"the {slot} desktop's log was not collected")
            continue
        log = traces.Log(path.read_bytes())
        for fault in traces.correctness(log, ids, role):
            case.add(evidence.FAULT, f"{slot}: {fault}")
        intact = collected and not {"capture-error", "disconnect"} & log.rows.keys() and not (
            attempt.has("capture-lost", slot))
        if drained and collected:
            for fault in traces.missing(log, ids, role, intact):
                case.add(evidence.FAULT, f"{slot}: {fault}")
        problems = traces.environment(log, WINDOW[attempt.rehearsal])
        if collected:
            problems += traces.final_burst(log)
        for problem in problems:
            case.add(evidence.UNUSABLE, f"{slot}: {problem}")


@dataclass
class Reduction:
    """What the harness's reducer said about a copy of the files."""

    category: str = None  # None when it accepted them
    message: str = ""
    counts: dict = field(default_factory=dict)
    p95: float = None

    @property
    def accepted(self):
        return not self.message


def complete(attempt):
    directory = attempt.directory
    counts = (directory / "host.json").exists() or (directory / HOST_COUNTS).exists()
    return counts and attempt.has("collected") and all((directory / n).exists() for n in INPUTS)


def stage(directory, copy, trimmed):
    """A temporary copy the reducer may write to. `trimmed` replaces whole logs."""
    for name in INPUTS:
        shutil.copy(directory / name, copy / name)
    counts = directory / "host.json"
    shutil.copy(counts if counts.exists() else directory / HOST_COUNTS, copy / "host.json")
    for name, text in trimmed.items():
        (copy / name).write_text(text)


def reduce_copy(attempt, trimmed=None, keep_outputs=False):
    with tempfile.TemporaryDirectory() as temporary:
        copy = Path(temporary)
        result = Reduction()
        try:
            stage(attempt.directory, copy, trimmed or {})
            result.counts = reduction.reduce_files(copy, attempt.sender(), attempt.rehearsal)
        except (OSError, MemoryError) as error:
            result.category, result.message = UNUSABLE, f"reduction failed: {error}"
        except Exception as error:  # whatever the reducer raises is its judgement
            text = str(error) if isinstance(error, ValueError) else repr(error)
            result.category = lookup(text) or STRICT
            result.message = text or type(error).__name__
        result.p95 = reduction.measured_p95(copy)
        for name in OUTPUTS if keep_outputs else ():
            if (copy / name).exists():
                shutil.copy(copy / name, attempt.directory / name)
        return result


def without_cut_frames(attempt):
    """Logs for a second reduction, if our stop cut frames off any of them."""
    trimmed, cut = {}, []
    ids = fixture_ids()
    for member, (slot, _) in attempt.members().items():
        log = traces.Log((attempt.directory / member).read_bytes())
        frames = log.cut_frames(ids)
        if frames:
            trimmed[member] = log.without(frames)
            cut.append(f"{slot}: the runner stopped the app before {len(frames)} frame(s), "
                       "begun after all 1,000 IDs were on screen, got presentation feedback")
    return trimmed, cut


def measured(case, attempt):
    """Steps 1 to 4 for an attempt whose files are all here."""
    untouched = reduce_copy(attempt, keep_outputs=True)
    trimmed, cut = without_cut_frames(attempt)
    for reason in cut:
        case.add(evidence.UNUSABLE, reason)
    result = untouched
    if untouched.category == FAULT:
        case.add(evidence.FAULT, untouched.message)
    if cut and not untouched.accepted:
        # This copy can only turn invalid into failed, never into passed.
        result = reduce_copy(attempt, trimmed)
        cut_is_all = set(case.unusable) <= set(cut)
        if result.category == FAULT or (result.category in (LATENCY, STRICT) and cut_is_all):
            case.add(evidence.FAULT, result.message)
    elif untouched.category == UNUSABLE:
        case.add(evidence.UNUSABLE, untouched.message)
    elif untouched.category in (LATENCY, STRICT):
        case.strict.append(untouched.message)
    return untouched, untouched.p95 if untouched.p95 is not None else result.p95


def from_server_log(case, attempt):
    path = attempt.directory / "server.log"
    text = path.read_text(errors="replace") if path.exists() else ""
    if "panicked at" in text:
        case.add(evidence.FAULT, "the server panicked")


def judge(directory):
    """(status, reason, details). Writes nothing but derived CSV files."""
    attempt, case = facts(directory), Case()
    from_events(case, attempt)
    from_proxy(case, attempt)
    from_server_log(case, attempt)
    from_tracebacks(case, attempt)
    if attempt.record.get("members"):
        from_logs(case, attempt)
    result, p95 = Reduction(), reduction.measured_p95(directory)
    if attempt.record.get("members") and complete(attempt):
        result, p95 = measured(case, attempt)
    if not case.faults and not case.unusable:
        case.faults = case.strict
    if case.faults:
        status, reason = "failed", case.faults[0]
    elif case.unusable:
        status, reason = "invalid", case.unusable[0]
    elif not complete(attempt):
        status, reason = "invalid", "the attempt did not finish" + where(attempt)
    elif result.accepted:
        status, reason = "passed", None
    else:  # only reachable if the reducer's complaint fitted nothing above
        status, reason = "failed", result.message
    return status, reason, {"p95_ms_including_error": p95, "faults": case.faults,
                            "unusable": case.unusable, "counts": result.counts}


def where(attempt):
    phases = [e for e in attempt.events if e["event"] == "phase"]
    counters = [e for e in attempt.events if e["event"] == "counters"]
    return (f" (last phase: {phases[-1]['reason'] if phases else 'none'}, "
            f"counters: {counters[-1]['reason'] if counters else 'none'})")


def write_atomic(path, data):
    descriptor, temporary = tempfile.mkstemp(dir=path.parent, suffix=".part")
    with os.fdopen(descriptor, "w", encoding="utf-8") as stream:
        stream.write(json.dumps(data, indent=2) + "\n")
    os.replace(temporary, path)


def decide(directory, **extra):
    """Judge an attempt and record it."""
    return record_verdict(directory, *judge(directory), **extra)


def record_verdict(directory, status, reason, details, **extra):
    """The written file is authoritative."""
    attempt = facts(directory)
    record = {"attempt": directory.name, "status": status,
              "reason": reason and evidence.scrub(reason), **details,
              "cleanup": [e["reason"] for e in attempt.events if e["event"] == evidence.CLEANUP],
              "kind": attempt.record.get("kind"),
              "substitution": attempt.record.get("substitution", False),
              "reference_evidence": attempt.record.get("reference_evidence", False), **extra}
    record["faults"] = [evidence.scrub(r) for r in record["faults"]]
    record["unusable"] = [evidence.scrub(r) for r in record["unusable"]]
    write_atomic(directory / VERDICT, record)
    return record


def verdict_of(directory):
    """The written verdict, or None."""
    path = directory / VERDICT
    if not path.exists():
        return None
    try:
        return json.loads(path.read_text())
    except ValueError:
        raise SystemExit(f"{path} is unreadable. It is written atomically, so something else "
                         "damaged it. Keep the directory and ask the owner.") from None
