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

from . import complaints, evidence, reduction, scratch, traces
from .harness_messages import FAULT, LATENCY, STRICT, UNUSABLE, lookup
from .logwatch import calibration_snapshot

VERDICT = "verdict.json"
WINDOW = {True: "1440x1800", False: "1440x900"}
HOST_COUNTS = "host-counts.json"
INPUTS = ("mira", "theo", "observer.csv", "observer-probes.csv", "proxy.csv", "server.log")
OUTPUTS = ("mira.csv", "theo.csv", "mira-display.csv", "theo-display.csv", "latency.csv",
           "stages.csv")
KINDS = ("real", "practice", "rehearsal", "standin")
ROLES = {"sender", "receiver", "observer"}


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


def read_record(directory):
    """The record, or an empty one when it is missing or unusable."""
    try:
        record = json.loads((directory / "record.json").read_text())
        valid = (record["kind"] in KINDS and set(record["roles"]) == set(record["members"])
                 and set(record["roles"].values()) == ROLES
                 and sorted(record["members"].values()) == ["mira", "observer", "theo"])
    except (OSError, ValueError, KeyError, TypeError, AttributeError):
        return {}
    return record if valid else {}


def facts(directory):
    return Facts(directory, evidence.read(directory), read_record(directory))


def fixture_ids():
    import fixture

    return fixture.fixture()


def from_events(case, attempt):
    for event in attempt.events:
        if event["event"] in (evidence.FAULT, evidence.UNUSABLE):
            case.add(event["event"], event["reason"])


def proxy_rows(attempt):
    path = attempt.directory / "proxy.csv"
    lines = path.read_text(errors="replace").splitlines() if path.exists() else []
    return [line.split(",") for line in lines]


def from_proxy(case, attempt):
    for row in proxy_rows(attempt):
        if row[0] == "reject" and len(row) > 2:
            case.add(evidence.FAULT, f"proxy rejected a frame: {row[2]}")


def file_category(case, category, message):
    """Put one finding where its category says it counts."""
    if category == FAULT:
        case.add(evidence.FAULT, message)
    elif category == UNUSABLE:
        case.add(evidence.UNUSABLE, message)
    else:
        case.strict.append(message)


def from_observer(case, attempt):
    path = attempt.directory / "observer.stderr"
    if not path.exists():
        return
    for category, message in traces.observer_findings(path.read_text(errors="replace")):
        if category in (FAULT, UNUSABLE):
            file_category(case, category, message)


def from_host_checks(case, attempt):
    """What hardware.py's own checks said, when they ended the run."""
    path = attempt.directory / "hardware-host.stderr"
    if not path.exists():
        return
    failed = attempt.has("host-check-failed")
    for kind, message in traces.raised(path.read_text(errors="replace")):
        category = lookup(message)
        if category == FAULT:
            case.add(evidence.FAULT, message)
        elif failed and kind == "ValueError":
            file_category(case, category, message)  # the check names what it found


def committed_sequences(attempt):
    return {row[1]: row[2] for row in proxy_rows(attempt)
            if row[0] == "committed-ack" and len(row) > 2}


def raw_logs(attempt, member):
    """The collected log and, where Windows joined into a copy, the original."""
    paths = [attempt.directory / member, attempt.directory / f"{member}.original"]
    return [traces.Log(path.read_bytes()) for path in paths if path.exists()]


def intact(attempt, log, slot):
    """Can presentation records be trusted to be all there?"""
    lost = {"capture-error", "disconnect"} & log.rows.keys()
    return not (lost or attempt.has("capture-lost", slot))


def from_log(case, attempt, member, whole):
    slot, role = attempt.members()[member]
    logs = raw_logs(attempt, member)
    ids, committed = fixture_ids(), committed_sequences(attempt)
    for log in logs:
        for fault in traces.correctness(log, ids, role, committed):
            case.add(evidence.FAULT, f"{slot}: {fault}")
    if not logs:
        if whole:
            case.add(evidence.UNUSABLE, f"the {slot} desktop's log was not collected")
        return
    log = logs[0]
    if attempt.has("drained"):  # only then is a missing row the product's
        faults, strict = traces.missing(log, ids, role, intact(attempt, log, slot))
        for fault in faults:
            case.add(evidence.FAULT, f"{slot}: {fault}")
        case.strict += [f"{slot}: {reason}" for reason in strict]
    problems = traces.environment(log, WINDOW[attempt.rehearsal], whole)
    if whole:
        problems += traces.final_burst(log)
    for problem in problems:
        case.add(evidence.UNUSABLE, f"{slot}: {problem}")


@dataclass
class Reduction:
    """What the harness said about a temporary copy of the files."""

    messages: list = field(default_factory=list)  # every complaint
    counts: dict = field(default_factory=dict)
    accepted: bool = False  # by run.reduce_run itself
    p95: float = None

    def of(self, *categories):
        return [m for m in self.messages if (lookup(m) or STRICT) in categories]


def counts_path(directory):
    path = directory / "host.json"
    return path if path.exists() else directory / HOST_COUNTS


def complete(attempt):
    """Every input file is there and whole. No event has to say so."""
    directory = attempt.directory
    try:
        rows = (directory / "observer.csv").read_text().splitlines()
        probes = (directory / "observer-probes.csv").read_bytes()
        counts = json.loads(counts_path(directory).read_text())
        proxy = (directory / "proxy.csv").read_bytes()
    except (OSError, ValueError):
        return False
    return (isinstance(counts, dict) and len(rows) == 6 and probes.endswith(b"\n")
            and proxy.endswith(b"\n") and all((directory / n).exists() for n in INPUTS))


def stage(directory, copy, trimmed):
    """A temporary copy the reducer may write to. `trimmed` replaces whole logs."""
    for name in INPUTS:
        shutil.copy(directory / name, copy / name)
    shutil.copy(counts_path(directory), copy / "host.json")
    for name, text in trimmed.items():
        (copy / name).write_text(text)


def publish_outputs(copy, directory):
    """Derived files, replaced whole. Nothing ever decides from them."""
    for name in OUTPUTS:
        if (copy / name).exists():
            write_atomic_bytes(directory / name, (copy / name).read_bytes())


def reduce_copy(attempt, trimmed=None):
    """Every complaint about a copy, and whether reduce_run accepts it."""
    result = Reduction()
    with scratch.directory(attempt.directory) as judged, scratch.directory(
            attempt.directory) as examined:
        try:
            stage(attempt.directory, judged, trimmed or {})
            stage(attempt.directory, examined, trimmed or {})
            result.messages, result.p95 = complaints.evaluate(
                examined, attempt.sender(), attempt.rehearsal)
            result.counts = reduction.reduce_files(judged, attempt.sender(), attempt.rehearsal)
            result.accepted = True
        except (OSError, MemoryError) as error:
            result.messages.append(f"reduction failed: {error}")
        except Exception as error:  # whatever the reducer raises is its judgement
            text = str(error) if isinstance(error, ValueError) else repr(error)
            if not result.messages:
                result.messages.append(text or type(error).__name__)
        if trimmed is None:
            publish_outputs(judged if result.accepted else examined, attempt.directory)
    return result


def without_cut_frames(attempt):
    """Logs for a second look, and what our stop did to them."""
    trimmed, cut = {}, []
    ids = fixture_ids()
    for member, (slot, _) in attempt.members().items():
        log = traces.Log((attempt.directory / member).read_bytes())
        frames = log.cut_frames(ids)
        if frames or log.cut_mid_line:
            trimmed[member] = calibration_snapshot(log.without(frames))
        if frames:
            cut.append(f"{slot}: the runner stopped the app before {len(frames)} frame(s), "
                       "begun after all 1,000 IDs were on screen, got presentation feedback")
        if log.cut_mid_line:
            cut.append(f"{slot}: {traces.MID_LINE}")
    return trimmed, cut


def judge_complaints(case, result):
    for message in result.messages:
        category = lookup(message) or STRICT
        file_category(case, UNUSABLE if message.startswith("reduction failed") else category,
                      message)


def judge_trimmed(case, attempt, untouched, trimmed, cut):
    """Our stop cut these logs. A copy without the cut can only add a failure."""
    result = reduce_copy(attempt, trimmed)
    for message in untouched.of(FAULT) + result.of(FAULT):
        case.add(evidence.FAULT, message)
    for reason in cut:
        case.add(evidence.UNUSABLE, reason)
    # Unusable for another reason than the cut: that decides, latency does not.
    genuine = set(case.unusable) - set(cut) or result.of(UNUSABLE)
    if not genuine:
        for message in result.of(LATENCY, STRICT):
            case.add(evidence.FAULT, message)
    for message in result.of(UNUSABLE) + untouched.of(UNUSABLE):
        case.add(evidence.UNUSABLE, message)
    return result


def measured(case, attempt):
    """Steps 1 to 4 for an attempt whose files are all here."""
    untouched = reduce_copy(attempt)
    trimmed, cut = without_cut_frames(attempt)
    if not trimmed or untouched.accepted:
        judge_complaints(case, untouched)
        for reason in cut:
            case.add(evidence.UNUSABLE, reason)
        return untouched, untouched.p95
    result = judge_trimmed(case, attempt, untouched, trimmed, cut)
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
    from_observer(case, attempt)
    from_host_checks(case, attempt)
    result, p95 = Reduction(), None
    if not attempt.record:
        case.add(evidence.UNUSABLE, "no valid record.json: kind, roles and members")
    else:
        finished = complete(attempt)
        for member in attempt.members():
            from_log(case, attempt, member, finished or attempt.has("collected"))
        if finished:
            result, p95 = measured(case, attempt)
    status, reason = ruling(case, attempt, result)
    return status, reason, {"p95_ms_including_error": p95, "faults": case.faults,
                            "unusable": case.unusable, "counts": result.counts}


def ruling(case, attempt, result):
    """The order of precedence, over everything that was found."""
    if not case.faults and not case.unusable:
        case.faults = list(dict.fromkeys(case.strict))
    if case.faults:
        return "failed", case.faults[0]
    if case.unusable:
        return "invalid", case.unusable[0]
    if result.accepted:
        return "passed", None
    return "invalid", "the attempt did not finish" + where(attempt)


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


def write_atomic_bytes(path, data):
    descriptor, temporary = tempfile.mkstemp(dir=path.parent, suffix=".part")
    with os.fdopen(descriptor, "wb") as stream:
        stream.write(data)
    os.replace(temporary, path)


def decide(directory, **extra):
    """Judge an attempt and record it."""
    return record_verdict(directory, *judge(directory), **extra)


def record_verdict(directory, status, reason, details, **extra):
    """The written file is authoritative."""
    attempt = facts(directory)
    record = {"attempt": directory.name, "run": directory.name.rsplit("-a", 1)[0],
              "commit": attempt.record.get("commit"), "status": status,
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
