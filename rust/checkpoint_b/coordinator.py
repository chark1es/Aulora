"""`host`: pair the desktops, run the schedule or practice tours, keep every attempt."""
import asyncio
import json
import shutil
import time
from pathlib import Path

from . import harness, machine, reduction, services
from .attempt import Attempt, write_verdict
from .config import CONTROL_PORT, SLOTS, practice_runs, schedule_runs
from .control import Control
from .schedule import FINAL, Escalation, Schedule
from .security import Pairing, make_certificate, private_directory

LABELS = {"rehearsal": "REHEARSAL.txt", "practice": "PRACTICE.txt", "standin": "STANDIN.txt"}
NOTES = {"rehearsal": "Rehearsal on one machine over loopback with Xvfb desktops. "
                      "Not Checkpoint B evidence.\n",
         "practice": "Practice tours. Never counted, exported or reduced as evidence.\n"}
HOMES = {"real": Path.home() / "aulora-checkpoint-b",
         "rehearsal": Path.home() / "aulora-checkpoint-b-rehearsal",
         "practice": Path.home() / "aulora-checkpoint-b-practice"}
FOREGROUND = "foreground.json"
CONFIRMED = "not readable on this OS, confirmed by the operator"


class Session:
    def __init__(self, args):
        self.args = args
        self.mode = ("rehearsal" if args.rehearsal
                     else "practice" if args.practice else "real")
        self.rehearsal = self.mode == "rehearsal"
        self.base = (args.session or HOMES[self.mode]).expanduser().resolve()
        self.root = self.base
        self.secrets = self.base / "secrets"
        self.schedule = self.control = None
        self.record = {}
        self.confirmed = {}
        self.note = args.repaired
        self.unpublished = False

    def refuse_other_kinds(self):
        """A directory keeps the kind it started as."""
        for kind, label in LABELS.items():
            if kind != self.mode and (self.base / label).exists():
                raise SystemExit(f"{self.base} holds a {kind} session. Choose another --session.")
        if self.mode != "real" and (self.base / "state.json").exists() and not (
                self.base / LABELS[self.mode]).exists():
            raise SystemExit(f"{self.base} holds a real session. Choose another --session.")

    def open(self):
        """Directories, the checkout check and the resumable schedule."""
        self.refuse_other_kinds()
        if self.mode != "rehearsal" and harness.dirty():
            raise SystemExit("the checkout has uncommitted changes. Commit or remove them first.")
        private_directory(self.base)
        private_directory(self.secrets)
        if self.mode in NOTES:
            (self.base / LABELS[self.mode]).write_text(NOTES[self.mode])
        if self.mode == "practice":
            return
        limited = self.rehearsal and self.args.runs
        self.load_schedule(schedule_runs()[:self.args.runs] if limited else None)

    def load_schedule(self, runs):
        (self.root / "runs").mkdir(exist_ok=True)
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

    def unreadable_slots(self):
        """Desktops whose OS can't say whether the window is in front."""
        return [slot for slot, desk in self.control.desks.items()
                if desk.record and desk.record.get("front_readable") is False]

    def practice_answers(self):
        path = HOMES["practice"] / FOREGROUND
        if self.mode == "practice":
            path = self.base / FOREGROUND
        return path, json.loads(path.read_text()) if path.exists() else {}

    async def ask_front(self, slot, when):
        question = (f"Did the Aulora window on the {slot} desktop open in front and stay "
                    f"uncovered {when}? [yes/no] ")
        return (await asyncio.to_thread(input, question)).strip().lower() == "yes"

    async def confirm_practised(self):
        """Before a real run: a confirmation from practice on this commit, or ask."""
        _, answers = self.practice_answers()
        for slot in self.unreadable_slots():
            known = answers.get(slot) == harness.revision()
            if not known and not await self.ask_front(slot, "in a practice tour on this commit"):
                raise SystemExit(f"Practise first (host --practice) until the {slot} window "
                                 "opens in front and stays there.")
            self.confirmed[slot] = f"{CONFIRMED} " + (
                "during practice" if known else "at the start of the session")

    async def confirm_tour(self):
        path, answers = self.practice_answers()
        for slot in self.unreadable_slots():
            if await self.ask_front(slot, "in every run of this tour"):
                answers[slot] = harness.revision()
            else:
                answers.pop(slot, None)
        path.write_text(json.dumps(answers, indent=2) + "\n")

    def foreground_record(self, attempt):
        words = {"yes": "measured: in front before sending",
                 "no": "measured: not in front before sending"}
        return {slot: words.get(seen) or self.confirmed.get(slot, "not readable, not confirmed")
                for slot, seen in attempt.front.items()}

    def attempt_record(self, run):
        desktops = {slot: self.control.desks[slot].record for slot in SLOTS}
        reasons = [f"{name}: {why}" for name, record in [("host", self.record), *desktops.items()]
                   for why in record.get("substitutions", [])]
        return {"run": run.id, "commit": harness.revision(), "rehearsal": self.rehearsal,
                "practice": self.mode == "practice",
                "roles": {slot: run.role(slot) for slot in SLOTS},
                "members": {slot: run.member(slot) for slot in SLOTS},
                "substitution": bool(reasons), "substitution_reasons": reasons,
                "reference_evidence": not (self.mode != "real" or reasons),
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
                          self.mode, inject=self.rehearsal and run.id in
                          (self.args.inject_failure or []))
        self.control.begin(attempt_id, directory, run)
        started = time.monotonic()
        status, reason, counts = await attempt.execute()
        record = write_verdict(directory, attempt, status, reason, counts,
                               time.monotonic() - started, described,
                               self.foreground_record(attempt))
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
        if self.mode != "real" or any(self.schedule.status(r) != "passed"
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
            if not self.rehearsal and not self.confirmed:
                await self.confirm_practised()
            status = await self.run_one(run, number)
            if status == "invalid":
                self.schedule.next()  # escalates a second invalid attempt
                raise SystemExit(
                    "Stopped: repair the cause above, then start the host again with "
                    "--repaired \"what you fixed\". Only one rerun is allowed.")
            if self.rehearsal:
                await asyncio.sleep(self.args.pause_between)

    async def tour(self):
        """Every desktop sends, receives and observes once. Nothing here counts."""
        self.root = self.base / time.strftime("tour-%Y%m%dT%H%M%S")
        self.root.mkdir()
        self.load_schedule(practice_runs())
        for run in self.schedule.runs:
            await self.desks_ready()
            await self.run_one(run, 1)
        print(f"\nPractice tour finished: {self.schedule.summary()}. Results are in "
              f"{self.root}. Practise until the instrumentation works (no invalid runs), "
              "not until the latency looks good.", flush=True)
        await self.confirm_tour()

    async def practise(self):
        while True:
            await self.tour()
            answer = await asyncio.to_thread(input, "Another practice tour? [yes/no] ")
            if answer.strip().lower() != "yes":
                return

    def publish_outstanding(self):
        """A Host killed after a pair's second pass still owes its publication."""
        for run in self.schedule.runs:
            self.publish(run)

    async def end(self):
        for desk in self.control.desks.values():
            if desk.record is not None:
                await desk.send({"action": "end"})
        await asyncio.sleep(1)
        shutil.rmtree(self.secrets, ignore_errors=True)

    async def finish(self):
        await self.end()
        if self.mode == "practice":
            return 0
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
            await (self.practise() if self.mode == "practice" else self.runs())
            return await self.finish()
        finally:
            await self.control.close(runner)

    def already_complete(self):
        """Publishes what a killed Host still owed. Returns a status when nothing is left."""
        if self.mode == "practice":
            return None
        self.publish_outstanding()
        statuses = [self.schedule.status(r) for r in self.schedule.runs]
        if not all(status in FINAL for status in statuses):
            return None
        shutil.rmtree(self.secrets, ignore_errors=True)
        print(f"Every run already has a result: {self.schedule.summary()}. "
              "Session secrets are removed.")
        return 0 if all(status == "passed" for status in statuses) else 1


def report(record):
    p95 = record["p95_ms_including_error"]
    shown = f"p95 {p95:.1f} ms" if p95 is not None else "no p95"
    print(f"RESULT {record['attempt']} {record['status']} ({shown}, {record['seconds']}s)"
          + (f": {record['reason']}" if record["reason"] else ""), flush=True)
    if record["practice"]:
        print("  Practice: not counted and not evidence.", flush=True)
    elif record["substitution"] and not record["rehearsal"]:
        print("  Substitute hardware or software: this run is not reference evidence.", flush=True)


def host(args):
    machine.check_bind(args.bind, args.rehearsal)
    session = Session(args)
    session.open()
    status = session.already_complete()
    if status is not None:
        return status
    session.record = machine.host_preflight(args)
    services.admin_url()
    try:
        return asyncio.run(session.serve())
    except (Escalation, ValueError) as error:
        raise SystemExit(f"Stopped: {error}") from None
