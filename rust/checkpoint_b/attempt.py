"""One attempt, from a fresh database to a verdict.

Every way out names its cause (see verdict.py and the table in
test_verdict.py), because `failed` is final.
"""
import asyncio
import contextlib
import json
import os
import time

from . import gate, messages, reduction, services, verdict
from .logwatch import environment_fault
from .verdict import Stopped

# Seconds allowed for each phase's evidence to arrive.
LIMITS = {"start": 10, "during": 120, "after": 150, "stop": 60}
# Transfer and processing after the drain: ETW export, the join and the Host's checks.
PROCESSING = 420
SALVAGE = 120
PROGRESS = 15
WINDOW = {False: "1440x900", True: "1440x1800"}
ROLES = ("sender", "receiver")


class Attempt:
    def __init__(self, control, run, attempt_id, directory, secrets_directory, bind, mode,
                 inject=False):
        self.control = control
        self.run = run
        self.id = attempt_id
        self.directory = directory
        self.mode = mode
        self.rehearsal = mode == "rehearsal"
        self.inject = inject
        self.host = services.Host(directory, secrets_directory / attempt_id, bind, self.rehearsal)
        self.desks = {role: control.desks[slot] for role, slot in (
            ("sender", run.sender), ("receiver", run.receiver), ("observer", run.observer))}
        self.sending = False
        self.clocks_ready = False
        self.active = set()
        self.front = {}

    def say(self, phase):
        print(f"PHASE {self.id} {phase}", flush=True)

    async def send(self, target, action, **fields):
        try:
            await self.desks[target].send({"action": action, "attempt": self.id, **fields})
        except ConnectionError as error:
            raise Stopped("lost", str(error)) from None

    async def prepare(self, role):
        member = self.run.member(self.desks[role].slot)
        self.active.add(role)
        await self.send(role, "prepare", role=role, member=member,
                        token=self.host.tokens[member], ca=self.host.ca)

    def check(self):
        """Anything that ends the attempt before the reducer sees it."""
        self.host.check()
        for role in self.active:
            desk = self.desks[role]
            if desk.error:
                raise Stopped(desk.error["cause"], desk.error["reason"])
            if desk.socket is None:
                raise Stopped("lost", f"lost the {desk.slot} agent")
            seen = desk.desktop
            if seen and seen["interrupted"]:
                raise Stopped("instrumentation", f"trace interrupted: {seen['interrupted']} "
                                                 f"in the {desk.slot} log")
            if seen and (fault := environment_fault(seen, WINDOW[self.rehearsal])):
                raise Stopped("instrumentation", fault)

    async def until(self, ready, seconds, waiting_for, cause):
        start = told = time.monotonic()
        while True:
            self.check()
            if ready():
                return
            now = time.monotonic()
            if now - start > seconds:
                raise Stopped(cause, f"timed out after {seconds}s waiting for {waiting_for}")
            if now - told >= PROGRESS:
                told = now
                print(f"  still waiting for {waiting_for} ({now - start:.0f}s)", flush=True)
            await asyncio.sleep(.1)

    def seen(self, role):
        return (self.desks[role].observer if role == "observer"
                else self.desks[role].desktop) or {}

    def evidence(self):
        proxy = self.host.proxy_counts()
        sender, receiver, observer = (self.seen(r) for r in (*ROLES, "observer"))
        return gate.Evidence(
            observer_calibrated=observer.get("calibrated", False),
            clocks_ready=self.clocks_ready, committed=proxy["committed"],
            attempts=proxy["attempts"], dropped=proxy["dropped"],
            delivered={"sender": sender.get("delivered", 0),
                       "receiver": receiver.get("delivered", 0)},
            acked=sender.get("acked", 0), observer_done=observer.get("done", False),
            settled={"sender": sender.get("settled", False),
                     "receiver": receiver.get("settled", False)})

    def desktops_probing(self):
        return all(s.get("ready") and s["bursts"] >= 5 for s in map(self.seen, ROLES))

    async def calibrate(self):
        """Snapshot both logs until `hardware.py calibrate` accepts them."""
        folder = self.directory / "calibration"
        deadline = time.monotonic() + 60
        reason = "no calibration snapshot"
        while time.monotonic() < deadline:
            for role in ROLES:
                await self.send(role, "snapshot")
            await self.until(lambda: all((folder / m).exists() for m in ("mira", "theo")),
                             15, "calibration snapshots", "setup")
            reason = await reduction.calibrate(folder)
            if reason is None:
                return
            if "RTT" in reason or "combined clock error" in reason:
                break
            await asyncio.sleep(1)
        raise Stopped("instrumentation", f"instrumentation not ready: {reason}")

    async def in_front(self):
        """A window found behind another before sending starts spoils the run."""
        def behind():
            return [self.desks[r].slot for r in ROLES if self.seen(r).get("front") == "no"]

        deadline = time.monotonic() + 10
        while behind() and time.monotonic() < deadline:
            self.check()
            await asyncio.sleep(.2)
        self.front = {self.desks[r].slot: self.seen(r).get("front", "unreadable") for r in ROLES}
        if behind():
            raise Stopped("instrumentation", "invalid environment: the Aulora window on the "
                                             f"{behind()[0]} desktop is not in front")

    async def setup(self):
        self.say("setup")
        await self.host.start()
        await self.prepare("observer")
        await self.until(lambda: self.evidence().observer_calibrated, 40,
                         "observer calibration", "setup")
        self.say("desktops")
        for role in ROLES:
            await self.prepare(role)
        await self.until(self.desktops_probing, 60, "both desktops to connect and probe", "setup")
        self.say("calibrate")
        await self.calibrate()
        await self.in_front()
        self.clocks_ready = True

    async def enter(self, phase):
        self.say(phase)
        if phase == "start":
            self.sending = True
            await self.send("sender", "start")
        elif phase in ("during", "after"):
            await self.send("observer", phase)
        elif phase == "stop":
            for role in ROLES:
                await self.send(role, "stop")
        else:
            await self.collect()

    async def collect(self):
        await self.until(lambda: all(self.desks[r].stopped for r in ROLES), PROCESSING,
                         "both desktop logs", "collection")
        if self.inject:
            self.tamper()
        print("  checking the Host's commits and rows", flush=True)
        await self.host.verify(PROCESSING)

    def tamper(self):
        """Rehearsal's deliberate product failure: one stored body changes."""
        services.psql(os.environ["DATABASE_URL"],
                      "UPDATE messages SET body='injected' WHERE operation='m0b-v12-0001'")

    def overdue(self, phase):
        """What a phase that never got its evidence means. None means carry on."""
        evidence = self.evidence()
        reason = f"timed out waiting for the '{phase}' phase: {evidence}"
        if phase == "stop":
            if not evidence.observer_done:
                raise Stopped("collection", reason)
            # Messages drained but a desktop never settled. Its log decides.
            print("  a desktop did not settle. Collecting its log for the reducer.", flush=True)
            return
        if phase == "start" or not self.seen("sender").get("entries"):
            raise Stopped("setup", f"the workload never started. {reason}")
        raise Stopped("product", reason)  # messages should have been flowing

    async def phases(self):
        done = set()
        deadline = time.monotonic() + LIMITS["start"]
        while len(done) < len(gate.PHASES):
            self.check()
            phase = gate.next_phase(done, self.evidence())
            waiting = next(p for p in gate.PHASES if p not in done)
            if not phase and time.monotonic() > deadline:
                self.overdue(waiting)
                phase = waiting
            if not phase:
                await asyncio.sleep(.1)
                continue
            await self.enter(phase)
            done.add(phase)
            deadline = time.monotonic() + LIMITS.get(
                next((p for p in gate.PHASES if p not in done), "stop"), LIMITS["stop"])

    async def measure(self):
        with services.fresh_database():
            try:
                await self.setup()
                await self.phases()
            finally:
                await self.stop()

    async def salvage(self):
        """Collect the logs of an attempt that ended early, while the ingress is up."""
        waiting = {}
        for role in ROLES:
            desk = self.desks[role]
            if role in self.active and desk.socket is not None and not desk.stopped:
                with contextlib.suppress(Stopped):
                    # An earlier crash still has a log to send. Only a new error,
                    # from the stop itself, means none is coming.
                    waiting[desk] = desk.errors
                    await self.send(role, "stop")
        start = told = time.monotonic()
        while time.monotonic() - start < SALVAGE and not all(
                d.stopped or d.errors > before or d.socket is None
                for d, before in waiting.items()):
            if time.monotonic() - told >= PROGRESS:
                told = time.monotonic()
                print("  still collecting logs from the ended attempt", flush=True)
            await asyncio.sleep(.1)

    async def stop(self):
        await self.salvage()
        for role in list(self.active):
            with contextlib.suppress(Stopped):
                await self.send(role, "abort")
        self.active.clear()
        await self.host.close()

    async def reduce(self):
        """The harness's judgement, after ruling out damage from our own stop."""
        cut = reduction.cut_by_stop(self.directory)
        if cut:
            raise Stopped("runner", cut)
        self.say("reduce")
        sender = self.run.member(self.run.sender)
        try:
            return await asyncio.to_thread(reduction.reduce_attempt, self.directory, sender,
                                           self.mode)
        except UnicodeError as error:
            raise Stopped("runner", f"unreadable trace: {error}") from None
        except ValueError as error:
            raise Stopped(None, str(error)) from None  # the reducer's own message

    async def execute(self):
        """(status, reason, counts). Interruption propagates and stays 'running'."""
        try:
            await self.measure()
            return "passed", None, await self.reduce()
        except Stopped as error:
            reason, cause = str(error), error.cause
        except Exception as error:  # our own fault: never the product's
            reason, cause = f"{type(error).__name__}: {error}", "runner"
        try:
            reduction.sanitize_logs(self.directory)
        except (OSError, UnicodeError, ValueError) as error:
            print(f"Could not sanitize this attempt's logs: {error}", flush=True)
        reason = messages.printable(reason)
        return verdict.classify(reason, self.sending, cause), reason, {}


def write_verdict(directory, attempt, status, reason, counts, seconds, described, foreground):
    record = {"attempt": attempt.id, "status": status, "reason": reason,
              "p95_ms_including_error": counts.get("p95_ms_including_error",
                                                   reduction.measured_p95(directory)),
              "rehearsal": attempt.rehearsal, "practice": attempt.mode == "practice",
              "seconds": round(seconds, 1), "counts": counts, "foreground": foreground,
              "substitution": described["substitution"],
              "reference_evidence": described["reference_evidence"]}
    (directory / "verdict.json").write_text(json.dumps(record, indent=2) + "\n")
    return record
