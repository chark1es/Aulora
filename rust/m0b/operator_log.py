"""Match a series' operator log and its registered attempts both ways."""
import re

SENDERS = ("mira", "theo")
PLAN = re.compile(r"\S+ plan fixed; build ([0-9a-f]{40});.*")
ATTEMPT = re.compile(r"\S+ (start|end) (mira|theo) trial ([1-9][0-9]*) (.*)")
OUTCOME = re.compile(r"exit ([0-9]+)(?:, phase (setup|gate|capture|none), failure ([A-Z][A-Za-z]*|none)"
                     r"(?:, digest ([0-9a-f]{64}|none))?)?, load [0-9.]+")
FINISHED = re.compile(r"\S+ series finished: mira ([0-9]+), theo ([0-9]+)")


def logged_attempts(log, revision, name, whole=True, digests=False):
    """Each attempt the operator log records, keyed by sender and number,
    with its exit status, phase, failure and capture digest.

    Every plan line names the build and the log starts with one. Attempts
    run one at a time, numbered from 1 per sender, each start followed by
    its end. A whole log records each end's phase and failure, and ends
    with the operator's count of attempts in each direction. With
    `digests`, every end also records the attempt's capture digest.
    """
    lines = log.splitlines()
    if not lines or not PLAN.fullmatch(lines[0]):
        raise ValueError(f"operator log does not start with its plan in {name}")
    attempts, open_, finished = {}, None, None
    counts = dict.fromkeys(SENDERS, 0)
    for line in lines:
        plan, attempt, done = PLAN.fullmatch(line), ATTEMPT.fullmatch(line), FINISHED.fullmatch(line)
        if plan and plan[1] != revision or finished and (attempt or plan or done):
            raise ValueError(f"operator log continues past its series in {name}")
        if done:
            if open_ or tuple(map(int, done.groups())) != (counts["mira"], counts["theo"]):
                raise ValueError(f"operator log miscounts its attempts in {name}")
            finished = done
        elif attempt:
            kind, sender, number, rest = attempt[1], attempt[2], int(attempt[3]), attempt[4]
            if kind == "start" and open_ is None and number == counts[sender] + 1:
                open_ = (sender, number)
                counts[sender] = number
                continue
            outcome = OUTCOME.fullmatch(rest) if kind == "end" else None
            if open_ != (sender, number) or not outcome or whole == (outcome[2] is None):
                raise ValueError(f"operator log out of order at {sender} {number} in {name}")
            if digests == (outcome[4] is None):
                problem = "lacks a capture digest" if digests else "has an unpinned capture digest"
                raise ValueError(f"operator log {problem} at {sender} {number} in {name}")
            attempts[open_] = (int(outcome[1]), outcome[2], outcome[3], outcome[4])
            open_ = None
        elif " trial " in line:
            raise ValueError(f"malformed operator log line in {name}")
    if open_ or whole and not finished:
        raise ValueError(f"operator log has an unfinished series in {name}")
    return attempts


def logged_as(entry, row, admitted=False):
    """Whether a logged outcome is the registered attempt's. Exit 0 is a
    complete capture. A setup failure failed in the setup phase with the
    failure its record names. A gated attempt that its validated gate record
    did not admit failed in the gate phase, and one it admitted failed in
    the capture phase, each with the failure its record names."""
    status, phase, failure = entry[:3]
    if row["complete"] or status == 0:
        return row["complete"] and status == 0 and phase in (None, "capture") and failure in (None, "none")
    if phase is None:
        return row.get("setup") is True
    if failure != (row["failure"] if row["failure"] != "interrupted" else "none"):
        return False
    if row.get("setup"):
        return phase == "setup"
    return "gate" in row and phase == ("capture" if admitted else "gate")


def reconcile(log, revision, series, name, setup_only=False, admission=None, digests=None):
    """Match the operator log and the registered attempts both ways. Each
    logged attempt is exactly one registered attempt with its number,
    sender and outcome, and each registered attempt is logged. A setup-only
    log accounts for the setup failures alone.

    `admission(sender, number, row)` decides from the validated gate record
    whether a gated failure was admitted. `digests(sender, number)` returns
    the archived attempt's capture digest, which must be the logged one.
    No two attempts in a direction may log the same capture.
    """
    logged = logged_attempts(log, revision, name, not setup_only, digests is not None)
    registered = {(sender, row["attempt"]): row for sender, trials in series.items() for row in trials["attempts"]}
    for sender, number in sorted(registered):
        if (sender, number) not in logged and (registered[sender, number].get("setup") or not setup_only):
            raise ValueError(f"operator log lacks {sender} {number} in {name}")
    for (sender, number), entry in sorted(logged.items()):
        row = registered.get((sender, number))
        gated = row is not None and not row["complete"] and "gate" in row and not row.get("setup")
        admitted = bool(gated and admission and admission(sender, number, row))
        if row is None or setup_only and not row.get("setup") or not logged_as(entry, row, admitted):
            raise ValueError(f"operator log disagrees on {sender} {number} in {name}")
        if digests is not None and entry[3] != digests(sender, number):
            raise ValueError(f"capture digest differs from the operator log on {sender} {number} in {name}")
    for sender in SENDERS:
        captures = [entry[3] for (s, _), entry in logged.items() if s == sender and entry[3] not in (None, "none")]
        if len(captures) != len(set(captures)):
            raise ValueError(f"operator log repeats a {sender} capture in {name}")
