"""Which attempt comes next. State survives a killed coordinator."""
import json

from . import attempt, judge
from .config import schedule_runs

FINAL = ("passed", "failed")


class Escalation(RuntimeError):
    """A second invalid attempt. The plan sends this to the owner."""


def load_state(path):
    try:
        return json.loads(path.read_text())
    except ValueError:
        raise SystemExit(f"{path} is unreadable. Keep the session directory, start a new "
                         "--session and ask the owner about the old one.") from None


class Schedule:
    def __init__(self, path, data, runs=None):
        self.path = path
        self.data = data
        self.runs = runs or schedule_runs()

    @classmethod
    def load(cls, path, commit, kind, runs=None):
        data = {"commit": commit, "kind": kind, "attempts": {}}
        if path.exists():
            data = load_state(path)
            if (data["commit"], data.get("kind")) != (commit, kind):
                raise ValueError(
                    f"this session is a {data.get('kind')} session of build "
                    f"{data['commit'][:8]}. Use a new --session directory.")
        state = cls(path, data, runs)
        state.reconcile()
        state.save()
        return state

    def save(self):
        judge.write_atomic(self.path, self.data)

    def attempts(self, run):
        return self.data["attempts"].get(run.id, [])

    def directory(self, run_id, number):
        return self.path.parent / "runs" / f"{run_id}-a{number}"

    def reconcile(self):
        """A written verdict is authoritative. One that is missing is judged now."""
        for run_id, attempts in self.data["attempts"].items():
            for entry in attempts:
                directory = self.directory(run_id, entry["attempt"])
                verdict = judge.verdict_of(directory)
                if verdict is not None:
                    self.belongs(verdict, directory, run_id)
                elif entry["status"] == "running":
                    verdict = interrupted(directory, self.data["kind"], self.data["commit"])
                if verdict:
                    entry.update(status=verdict["status"], reason=verdict["reason"],
                                 p95_ms_including_error=verdict["p95_ms_including_error"],
                                 owner_review=verdict.get("owner_review", False))

    def belongs(self, verdict, directory, run_id):
        """A verdict is authoritative only for the attempt it was written for."""
        wanted = {"kind": self.data["kind"], "attempt": directory.name, "run": run_id,
                  "commit": self.data["commit"]}
        other = [key for key, value in wanted.items() if verdict.get(key) != value]
        if other:
            raise SystemExit(f"{directory}/verdict.json does not belong to this attempt "
                             f"(its {', '.join(other)} differs). Keep the session and ask "
                             "the owner.")

    def status(self, run):
        attempts = self.attempts(run)
        final = [a["status"] for a in attempts if a["status"] in FINAL]
        if final:
            return final[0]
        if not attempts:
            return "pending"
        return "escalated" if len(attempts) >= 2 else "invalid"

    def next(self):
        """(run, attempt number), or None when every run has a result."""
        stuck = [run.id for run in self.runs if self.status(run) == "escalated"]
        if stuck:
            raise Escalation(
                f"{stuck[0]} was invalid twice. Stop and escalate to the owner. "
                "Do not judge product performance from these attempts.")
        for run in self.runs:
            if self.status(run) not in FINAL:
                return run, len(self.attempts(run)) + 1
        return None

    def begin(self, run, note=None):
        number = len(self.attempts(run)) + 1
        if self.status(run) in FINAL or number > 2:
            raise ValueError(f"{run.id} may not run again")
        if number == 2 and not note:
            raise ValueError(
                f"{run.id} had one invalid attempt: {self.attempts(run)[0].get('reason')}\n"
                "Repair it, then start the host again with --repaired \"what you fixed\". "
                "Only one rerun is allowed.")
        entry = {"attempt": number, "status": "running", "repaired": note}
        self.data["attempts"].setdefault(run.id, []).append(entry)
        self.save()
        return f"{run.id}-a{number}"

    def finish(self, run, verdict):
        entry = self.attempts(run)[-1]
        if entry["status"] != "running":
            raise ValueError(f"{run.id} has no running attempt")
        entry.update(status=verdict["status"], reason=verdict["reason"],
                     p95_ms_including_error=verdict["p95_ms_including_error"],
                     owner_review=verdict.get("owner_review", False))
        self.save()

    def for_review(self):
        return [f"{run_id}-a{entry['attempt']}" for run_id, attempts in
                self.data["attempts"].items() for entry in attempts if entry.get("owner_review")]

    def summary(self):
        counts = {}
        for run in self.runs:
            counts[self.status(run)] = counts.get(self.status(run), 0) + 1
        text = ", ".join(f"{count} {status}" for status, count in sorted(counts.items()))
        if review := self.for_review():
            text += f". INTERRUPTED, for the owner to review: {', '.join(review)}"
        return text


def interrupted(directory, kind="real", commit=None):
    """Judge what an interrupted attempt left. It can fail but never pass.

    A fault stays failed, and so does latency over the limit when everything
    was collected: a rerun must not be bought by stopping the Host.
    """
    review = "interrupted before it had a verdict. The owner must review it."
    if not directory.exists():
        return {"status": "invalid", "reason": "interrupted: nothing had started",
                "p95_ms_including_error": None, "owner_review": review}
    attempt.unstage(directory)
    status, reason, details = judge.judge(directory)
    if status != "failed":
        status, reason = "invalid", "interrupted: the coordinator stopped" + judge.where(
            judge.facts(directory))
    owner = judge.read_record(directory) or {"kind": kind, "commit": commit}
    return judge.record_verdict(directory, status, reason, details, owner_review=review,
                                kind=owner["kind"], commit=owner.get("commit"))
