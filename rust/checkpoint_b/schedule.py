"""Which attempt comes next. State survives a killed coordinator."""
import json
import os

from .config import schedule_runs

FINAL = ("passed", "failed")


class Escalation(RuntimeError):
    """A second invalid attempt. The plan sends this to the owner."""


class Schedule:
    def __init__(self, path, data, runs=None):
        self.path = path
        self.data = data
        self.runs = runs or schedule_runs()

    @classmethod
    def load(cls, path, commit, rehearsal, runs=None):
        data = {"commit": commit, "rehearsal": rehearsal, "attempts": {}}
        if path.exists():
            data = json.loads(path.read_text())
            if (data["commit"], data["rehearsal"]) != (commit, rehearsal):
                raise ValueError(
                    f"this session belongs to build {data['commit'][:8]} "
                    f"(rehearsal={data['rehearsal']}). Use a new --session directory.")
        state = cls(path, data, runs)
        state.close_interrupted()
        state.save()
        return state

    def save(self):
        temporary = self.path.with_suffix(".tmp")
        temporary.write_text(json.dumps(self.data, indent=2) + "\n")
        os.replace(temporary, self.path)

    def attempts(self, run):
        return self.data["attempts"].get(run.id, [])

    def close_interrupted(self):
        for attempts in self.data["attempts"].values():
            for attempt in attempts:
                if attempt["status"] == "running":
                    attempt.update(status="invalid",
                                   reason="interrupted: the coordinator stopped during this attempt")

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
                f"{run.id} had one invalid attempt: {self.attempts(run)[0]['reason']}\n"
                "Repair it, then start the host again with --repaired \"what you fixed\". "
                "Only one rerun is allowed.")
        entry = {"attempt": number, "status": "running", "repaired": note}
        self.data["attempts"].setdefault(run.id, []).append(entry)
        self.save()
        return f"{run.id}-a{number}"

    def finish(self, run, status, reason=None, p95=None):
        entry = self.attempts(run)[-1]
        if entry["status"] != "running":
            raise ValueError(f"{run.id} has no running attempt")
        entry.update(status=status, reason=reason, p95_ms_including_error=p95)
        self.save()

    def summary(self):
        counts = {}
        for run in self.runs:
            counts[self.status(run)] = counts.get(self.status(run), 0) + 1
        return ", ".join(f"{count} {status}" for status, count in sorted(counts.items()))
