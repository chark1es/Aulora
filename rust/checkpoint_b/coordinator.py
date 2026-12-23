"""`host`: pair the desktops, run the schedule or practice tours, keep every attempt."""
import asyncio
import contextlib
import json
import shutil
import time
from pathlib import Path

from . import evidence, harness, judge, machine, reduction, scratch, services
from .attempt import Attempt, Settings
from .config import CONTROL_PORT, SLOTS, practice_runs, schedule_runs
from .control import Control
from .schedule import FINAL, Escalation, Schedule, load_state
from .security import Pairing, make_certificate, private_directory

LABELS = {"rehearsal": "REHEARSAL.txt", "practice": "PRACTICE.txt", "standin": "STANDIN.txt"}
NOTES = {"standin": "STAND-IN desktop: made-up presentation records. Never evidence.\n",
         "rehearsal": "Rehearsal on one machine over loopback with Xvfb desktops. "
                      "Not Checkpoint B evidence.\n",
         "practice": "Practice tours. Never counted, exported or reduced as evidence.\n"}
HOMES = {"real": Path.home() / "aulora-checkpoint-b",
         "rehearsal": Path.home() / "aulora-checkpoint-b-rehearsal",
         "practice": Path.home() / "aulora-checkpoint-b-practice"}
FOREGROUND = "foreground.json"
CONFIRMED = "not readable on this OS, confirmed by the operator"
# Sessions that run the real machines' path, with publication at the end.
PAIRED = ("real", "standin")


def session_kind(args):
    """What the data will say this session is. Only standin.py adds another."""
    return "rehearsal" if args.rehearsal else "practice" if args.practice else "real"


def agent_kind(kind):
    """The kind of agent this session takes."""
    return "rehearsal" if kind == "rehearsal" else "real"


def report_published(directory):
    """Its report parses and says what the passing verdict counted."""
    try:
        report = json.loads((directory / "report.json").read_text())
        counted = judge.verdict_of(directory)["counts"]
        return all(report[key] == counted[key]
                   for key in ("sender", "receiver", "p95_ms_including_error"))
    except (OSError, ValueError, KeyError, TypeError):
        return False


class Session:
    def __init__(self, args):
        self.args = args
        self.kind = session_kind(args)
        self.rehearsal = self.kind == "rehearsal"
        self.base = (args.session or HOMES.get(self.kind, HOMES["real"])).expanduser().resolve()
        self.root = self.base
        self.secrets = self.base / "secrets"
        self.schedule = self.control = None
        self.record = {}
        self.confirmed = {}
        self.note = args.repaired

    def refuse_other_kinds(self):
        """The data decides. A directory keeps the kind it started as."""
        state = self.base / "state.json"
        found = {kind for kind, label in LABELS.items() if (self.base / label).exists()}
        if state.exists():
            found.add(load_state(state).get("kind"))
        if found - {self.kind}:
            raise SystemExit(f"{self.base} holds a {sorted(found - {self.kind}, key=str)[0]} "
                             "session. Choose another --session.")

    def open(self):
        """Directories, the checkout check and the resumable schedule."""
        self.refuse_other_kinds()
        if not self.rehearsal and harness.dirty():
            raise SystemExit("the checkout has uncommitted changes. Commit or remove them first.")
        private_directory(self.base)
        private_directory(self.secrets)
        if self.kind in NOTES:
            (self.base / LABELS[self.kind]).write_text(NOTES[self.kind])
        if self.kind == "practice":
            return
        limited = self.rehearsal and self.args.runs
        self.load_schedule(schedule_runs()[:self.args.runs] if limited else None)

    def load_schedule(self, runs):
        (self.root / "runs").mkdir(exist_ok=True)
        self.schedule = Schedule.load(self.root / "state.json", harness.revision(), self.kind,
                                      runs)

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
        if self.kind == "practice":
            path = self.base / FOREGROUND
        try:
            return path, json.loads(path.read_text()) if path.exists() else {}
        except ValueError:
            return path, {}  # unreadable answers are simply asked again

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
        judge.write_atomic(path, answers)

    async def confirm_run(self, directory):
        """Where the OS should have said and didn't, ask about this run, as on Linux."""
        readable = [s for s in SLOTS if s not in self.unreadable_slots()]
        unsaid = {e["reason"] for e in evidence.read(directory)
                  if e["event"] == "front" and e["value"] == "unreadable"}
        answers = {}
        for slot in sorted(unsaid & set(readable)) if not self.rehearsal else ():
            if await self.ask_front(slot, "in this run"):
                answers[slot] = f"{CONFIRMED} after the run"
            else:
                evidence.add(directory, evidence.UNUSABLE, "invalid environment: the Aulora "
                             f"window on the {slot} desktop was not in front")
        return answers

    def foreground_record(self, directory, asked):
        words = {"yes": "measured: in front", "no": "measured: not in front"}
        seen = {}
        for event in evidence.read(directory):
            if event["event"] == "front" and seen.get(event["reason"]) != words["no"]:
                slot = event["reason"]
                seen[slot] = words.get(event["value"]) or asked.get(slot) or self.confirmed.get(
                    slot, "not readable, not confirmed")
        return seen

    def attempt_record(self, run):
        desktops = {slot: self.control.desks[slot].record for slot in SLOTS}
        reasons = [f"{name}: {why}" for name, record in [("host", self.record), *desktops.items()]
                   for why in record.get("substitutions", [])]
        return {"run": run.id, "commit": harness.revision(), "kind": self.kind,
                "roles": {slot: run.role(slot) for slot in SLOTS},
                "members": {slot: run.member(slot) for slot in SLOTS},
                "substitution": bool(reasons), "substitution_reasons": reasons,
                "reference_evidence": self.kind == "real" and not reasons,
                "host": self.record, "desktops": desktops}

    def open_attempt(self, run, number):
        note = self.note if number == 2 else None
        attempt_id = self.schedule.begin(run, note)
        if note:
            self.note = None  # one note repairs one rerun
        directory = self.root / "runs" / attempt_id
        directory.mkdir()  # never reuse or overwrite an attempt
        described = self.attempt_record(run)
        judge.write_atomic(directory / "record.json", described)
        if described["substitution"]:
            (directory / "SUBSTITUTION.txt").write_text(
                "Not reference evidence: this attempt ran on substitutes.\n"
                + "\n".join(described["substitution_reasons"]) + "\n")
        return directory

    async def run_one(self, run, number):
        directory = self.open_attempt(run, number)
        print(f"\nRun {run.id}, attempt {number}: {run.sender} sends to {run.receiver}, "
              f"{run.observer} observes. Keep hands off all three desktops.", flush=True)
        settings = Settings(self.args.bind, self.secrets, self.kind)
        attempt = Attempt(self.control, run, directory, settings,
                          inject=self.rehearsal and run.id in (self.args.inject_failure or []))
        self.control.begin(directory.name, directory, run)
        started = time.monotonic()
        await attempt.execute()
        self.control.attempt = None
        asked = await self.confirm_run(directory)
        record = judge.decide(directory, seconds=round(time.monotonic() - started, 1),
                              foreground=self.foreground_record(directory, asked))
        self.schedule.finish(run, record)
        report(record)
        if record["status"] == "passed":
            self.publish(run)
        return record["status"]

    def passing_directory(self, run):
        number = next(a["attempt"] for a in self.schedule.attempts(run) if a["status"] == "passed")
        return self.root / "runs" / f"{run.id}-a{number}"

    def pair_of(self, run):
        """(forward, reverse) passing directories, or None until both passed."""
        if self.kind not in PAIRED or any(self.schedule.status(r) != "passed"
                                          for r in (run, run.reverse())):
            return None
        forward = run if run.member(run.sender) == "mira" else run.reverse()
        return (self.passing_directory(forward), self.passing_directory(forward.reverse()))

    def unpublished(self):
        """Pairs that passed both ways and still lack a report."""
        pairs = dict.fromkeys(self.pair_of(run) for run in self.schedule.runs)
        return [p for p in pairs if p and not all(map(report_published, p))]

    def publish(self, run):
        """Publish a pair's reports once both of its directions have passed."""
        pair = self.pair_of(run)
        if not pair or all(map(report_published, pair)):
            return
        try:
            publish_pair(pair, self.kind)
            print(f"Pair published with run.py --reference: {pair[0].name}", flush=True)
        except (ValueError, OSError) as error:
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
        """Release the desktops. Nothing here may stop the summary or the cleanup."""
        try:
            for desk in self.control.desks.values():
                if desk.record is not None:
                    with contextlib.suppress(Exception):
                        await desk.send({"action": "end"})
            await asyncio.sleep(1)
        finally:
            shutil.rmtree(self.secrets, ignore_errors=True)

    def exit_status(self):
        passed = all(self.schedule.status(r) == "passed" for r in self.schedule.runs)
        owed = self.unpublished()
        if owed:
            print(f"NOT PUBLISHED: {', '.join(p[0].name for p in owed)}. Run the host command "
                  "again to publish.", flush=True)
        return 0 if passed and not owed else 1

    async def finish(self):
        if self.kind == "practice":
            await self.end()
            return 0
        print(f"\nSchedule complete: {self.schedule.summary()}.", flush=True)
        status = self.exit_status()
        if not self.rehearsal:
            print(f"Export for review:  python -B -m checkpoint_b export --session {self.root} "
                  "--out DIR\nThis closes no checkpoint. The owner reviews the evidence.")
        await self.end()
        return status

    async def serve(self):
        cert, key = self.certificate()
        pairing = Pairing(self.secrets / "agents.json")
        self.control = Control(pairing, harness.revision(), SLOTS, agent_kind(self.kind))
        runner = await self.control.serve(cert, key, self.args.bind, CONTROL_PORT)
        try:
            self.offer_codes(pairing, cert.read_text())
            await (self.practise() if self.kind == "practice" else self.runs())
            return await self.finish()
        finally:
            await self.control.close(runner)

    def already_complete(self):
        """Publishes what a killed Host still owed. Returns a status when nothing is left."""
        if self.kind == "practice":
            return None
        self.publish_outstanding()
        if not all(self.schedule.status(r) in FINAL for r in self.schedule.runs):
            return None
        shutil.rmtree(self.secrets, ignore_errors=True)
        print(f"Every run already has a result: {self.schedule.summary()}. "
              "Session secrets are removed.")
        return self.exit_status()


def publish_pair(pair, kind):
    """`run.py --reference` on the attempts, or on copies where host.json may not stay."""
    if kind == "real":
        reduction.publish_pair(*pair)
        return
    with scratch.directory(pair[0]) as temporary:
        copies = [temporary / path.name for path in pair]
        for path, copy in zip(pair, copies, strict=True):
            shutil.copytree(path, copy)
            shutil.copy(path / judge.HOST_COUNTS, copy / "host.json")
        reduction.publish_pair(*copies)
        for path, copy in zip(pair, copies, strict=True):
            shutil.copy(copy / "report.json", path / "report.json")


def report(record):
    p95 = record["p95_ms_including_error"]
    shown = "no p95" if p95 is None else f"p95 {p95:.1f} ms"
    if p95 is not None and record["status"] == "invalid":
        shown += ", not a result"
    print(f"RESULT {record['attempt']} {record['status']} ({shown}, {record.get('seconds')}s)"
          + (f": {record['reason']}" if record["reason"] else ""), flush=True)
    for other in (record["faults"] + record["unusable"])[1:]:
        print(f"  also: {other}", flush=True)
    if record["kind"] == "practice":
        print("  Practice: not counted and not evidence.", flush=True)
    elif record["substitution"] and record["kind"] == "real":
        print("  Substitute hardware or software: this run is not reference evidence.", flush=True)


def host(args):
    machine.check_bind(args.bind, args.rehearsal)
    session = Session(args)
    session.open()
    scratch.sweep(session.base)  # copies a killed Host was still working on
    status = session.already_complete()
    if status is not None:
        return status
    session.record = machine.host_preflight(args)
    services.admin_url()
    try:
        return asyncio.run(session.serve())
    except (Escalation, ValueError) as error:
        raise SystemExit(f"Stopped: {error}") from None
