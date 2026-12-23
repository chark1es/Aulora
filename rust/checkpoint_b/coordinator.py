"""`host`: pair the desktops, run the schedule, keep every attempt."""
import asyncio
import json
import shutil
import time

from . import harness, machine, reduction, services
from .attempt import Attempt, write_verdict
from .config import CONTROL_PORT, SLOTS, schedule_runs
from .control import Control
from .schedule import FINAL, Escalation, Schedule
from .security import Pairing, make_certificate, private_directory

LABEL = "REHEARSAL.txt"
REHEARSAL_NOTE = ("Rehearsal on one machine over loopback with Xvfb desktops. "
                  "Not Checkpoint B evidence.\n")


class Session:
    def __init__(self, args):
        self.args = args
        self.rehearsal = args.rehearsal
        self.root = args.session.expanduser().resolve()
        self.secrets = self.root / "secrets"
        self.control = None
        self.record = {}
        self.note = args.repaired
        self.unpublished = False

    def open(self):
        """Directories, the checkout check and the resumable schedule."""
        private_directory(self.root)
        private_directory(self.secrets)
        (self.root / "runs").mkdir(exist_ok=True)
        label = self.root / LABEL
        if self.rehearsal:
            label.write_text(REHEARSAL_NOTE)
        elif label.exists():
            raise SystemExit("this directory holds a rehearsal. Choose another --session.")
        elif harness.dirty():
            raise SystemExit("the checkout has uncommitted changes. Commit or remove them first.")
        runs = schedule_runs()[:self.args.runs] if self.rehearsal and self.args.runs else None
        self.schedule = Schedule.load(self.root / "state.json", harness.revision(),
                                      self.rehearsal, runs)

    def certificate(self):
        """Made once per session, so a resumed Host is still the one agents pinned."""
        cert, key = self.secrets / "control.pem", self.secrets / "control-key.pem"
        if not (cert.exists() and key.exists()):
            make_certificate(self.secrets, self.args.bind, "control")
        return cert, key

    def offer_codes(self, pairing, pem):
        for slot in self.args.new_code or []:
            pairing.forget(slot)
        missing = [slot for slot in SLOTS if slot not in pairing.agents]
        if missing:
            print(f"\nOn each desktop run:  python -B -m checkpoint_b join --host {self.args.bind}"
                  "\nand type its code when asked. Codes work once and expire in 15 minutes.\n")
        for slot in missing:
            print(f"PAIR {slot} {pairing.offer(slot, pem)}", flush=True)
        for slot in set(SLOTS) - set(missing):
            print(f"The {slot} desktop is already paired (--new-code {slot} revokes it).")

    async def desks_ready(self):
        waited = 0
        while True:
            missing = [s for s, d in self.control.desks.items() if d.record is None]
            if not missing:
                return
            if waited % 30 == 0:
                print(f"Waiting for: {', '.join(missing)}", flush=True)
            waited += .5
            await asyncio.sleep(.5)

    def attempt_record(self, run):
        desktops = {slot: self.control.desks[slot].record for slot in SLOTS}
        reasons = [f"{name}: {why}" for name, record in [("host", self.record), *desktops.items()]
                   for why in record.get("substitutions", [])]
        return {"run": run.id, "commit": harness.revision(), "rehearsal": self.rehearsal,
                "roles": {slot: run.role(slot) for slot in SLOTS},
                "members": {slot: run.member(slot) for slot in SLOTS},
                "substitution": bool(reasons), "substitution_reasons": reasons,
                "reference_evidence": not (self.rehearsal or reasons),
                "host": self.record, "desktops": desktops}

    async def run_one(self, run, number):
        note = self.note if number == 2 else None
        attempt_id = self.schedule.begin(run, note)
        if note:
            self.note = None  # one note repairs one rerun
        directory = self.root / "runs" / attempt_id
        directory.mkdir()  # never reuse or overwrite an attempt
        described = self.attempt_record(run)
        (directory / "record.json").write_text(json.dumps(described, indent=2) + "\n")
        print(f"\nRun {run.id}, attempt {number}: {run.sender} sends to {run.receiver}, "
              f"{run.observer} observes. Keep hands off all three desktops.", flush=True)
        attempt = Attempt(self.control, run, attempt_id, directory, self.secrets, self.args.bind,
                          self.rehearsal, inject=self.rehearsal and run.id in
                          (self.args.inject_failure or []))
        self.control.begin(attempt_id, directory, run)
        started = time.monotonic()
        status, reason, counts = await attempt.execute()
        record = write_verdict(directory, attempt, status, reason, counts,
                               time.monotonic() - started, described)
        self.schedule.finish(run, status, reason, record["p95_ms_including_error"])
        report(record)
        if status == "passed":
            self.publish(run)
        return status

    def passing_directory(self, run):
        number = next(a["attempt"] for a in self.schedule.attempts(run) if a["status"] == "passed")
        return self.root / "runs" / f"{run.id}-a{number}"

    def publish(self, run):
        """Publish a pair's reports once both of its directions have passed."""
        if self.rehearsal or any(self.schedule.status(r) != "passed"
                                 for r in (run, run.reverse())):
            return
        forward = run if run.member(run.sender) == "mira" else run.reverse()
        if (self.passing_directory(forward) / "report.json").exists():
            return
        try:
            reduction.publish_pair(self.passing_directory(forward),
                                   self.passing_directory(forward.reverse()))
            print(f"Pair published with run.py --reference: {forward.id}", flush=True)
        except ValueError as error:
            self.unpublished = True
            print(f"Pair publication failed: {error}", flush=True)

    async def runs(self):
        while pending := self.schedule.next():
            run, number = pending
            if number == 2 and not self.note:
                self.schedule.begin(run)  # raises with the repair instruction
            await self.desks_ready()
            status = await self.run_one(run, number)
            if status == "invalid":
                self.schedule.next()  # escalates a second invalid attempt
                raise SystemExit(
                    "Stopped: repair the cause above, then start the host again with "
                    "--repaired \"what you fixed\". Only one rerun is allowed.")
            if self.rehearsal:
                await asyncio.sleep(self.args.pause_between)

    def publish_outstanding(self):
        """A Host killed after a pair's second pass still owes its publication."""
        for run in self.schedule.runs:
            self.publish(run)

    async def finish(self):
        for desk in self.control.desks.values():
            if desk.record is not None:
                await desk.send({"action": "end"})
        await asyncio.sleep(1)
        shutil.rmtree(self.secrets, ignore_errors=True)
        print(f"\nSchedule complete: {self.schedule.summary()}.")
        if not self.rehearsal:
            print(f"Export for review:  python -B -m checkpoint_b export --session {self.root} "
                  "--out DIR\nThis closes no checkpoint. The owner reviews the evidence.")
        passed = all(self.schedule.status(r) == "passed" for r in self.schedule.runs)
        return 0 if passed and not self.unpublished else 1

    async def serve(self):
        cert, key = self.certificate()
        pairing = Pairing(self.secrets / "agents.json")
        self.control = Control(pairing, harness.revision(), SLOTS)
        runner = await self.control.serve(cert, key, self.args.bind, CONTROL_PORT)
        try:
            self.offer_codes(pairing, cert.read_text())
            await self.runs()
            return await self.finish()
        finally:
            await self.control.close(runner)


def report(record):
    p95 = record["p95_ms_including_error"]
    shown = f"p95 {p95:.1f} ms" if p95 is not None else "no p95"
    print(f"RESULT {record['attempt']} {record['status']} ({shown}, {record['seconds']}s)"
          + (f": {record['reason']}" if record["reason"] else ""), flush=True)
    if record["substitution"] and not record["rehearsal"]:
        print("  Substitute hardware or software: this run is not reference evidence.", flush=True)


def host(args):
    machine.check_bind(args.bind, args.rehearsal)
    session = Session(args)
    session.open()
    session.publish_outstanding()
    if all(session.schedule.status(r) in FINAL for r in session.schedule.runs):
        shutil.rmtree(session.secrets, ignore_errors=True)
        print(f"Every run already has a result: {session.schedule.summary()}. "
              "Session secrets are removed.")
        return 0 if all(session.schedule.status(r) == "passed" for r in session.schedule.runs) else 1
    session.record = machine.host_preflight(args)
    services.admin_url()
    try:
        return asyncio.run(session.serve())
    except (Escalation, ValueError) as error:
        raise SystemExit(f"Stopped: {error}") from None
