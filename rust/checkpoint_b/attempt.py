"""One attempt, from a fresh database to a verdict."""
import asyncio
import contextlib
import json
import os
import time

from . import gate, messages, reduction, services, verdict
from .logwatch import environment_fault
from .roles import Stopped

# Seconds allowed for each phase's evidence to arrive.
LIMITS = {"start": 10, "during": 120, "after": 150, "stop": 60, "verify": 60}
WINDOW = {False: "1440x900", True: "1440x1800"}


class Attempt:
    def __init__(self, control, run, attempt_id, directory, secrets_directory, bind, rehearsal,
                 inject=False):
        self.control = control
        self.run = run
        self.id = attempt_id
        self.directory = directory
        self.rehearsal = rehearsal
        self.inject = inject
        self.host = services.Host(directory, secrets_directory / attempt_id, bind, rehearsal)
        self.desks = {role: control.desks[slot] for role, slot in (
            ("sender", run.sender), ("receiver", run.receiver), ("observer", run.observer))}
        self.sending = False
        self.clocks_ready = False
        self.active = set()

    def say(self, phase):
        print(f"PHASE {self.id} {phase}", flush=True)

    async def send(self, target, action, **fields):
        await self.desks[target].send({"action": action, "attempt": self.id, **fields})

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
                raise Stopped(None, f"trace interrupted: {seen['interrupted']} in the "
                                    f"{desk.slot} log")
            if seen and (fault := environment_fault(seen, WINDOW[self.rehearsal])):
                raise Stopped(None, fault)

    async def until(self, ready, seconds, waiting_for):
        deadline = time.monotonic() + seconds
        while True:
            self.check()
            if ready():
                return
            if time.monotonic() > deadline:
                raise Stopped(None, f"timed out after {seconds}s waiting for {waiting_for}")
            await asyncio.sleep(.1)

    def evidence(self):
        proxy = self.host.proxy_counts()
        sender = self.desks["sender"].desktop or {}
        receiver = self.desks["receiver"].desktop or {}
        observer = self.desks["observer"].observer or {}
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
        seen = [self.desks[role].desktop for role in ("sender", "receiver")]
        return all(s and s["ready"] and s["bursts"] >= 5 for s in seen)

    async def calibrate(self):
        """Snapshot both logs until `hardware.py calibrate` accepts them."""
        folder = self.directory / "calibration"
        deadline = time.monotonic() + 60
        reason = "no calibration snapshot"
        while time.monotonic() < deadline:
            for role in ("sender", "receiver"):
                await self.send(role, "snapshot")
            await self.until(lambda: all((folder / m).exists() for m in ("mira", "theo")),
                             15, "calibration snapshots")
            reason = await reduction.calibrate(folder)
            if reason is None:
                return
            if "RTT" in reason or "combined clock error" in reason:
                raise Stopped(None, reason)
            await asyncio.sleep(1)
        raise Stopped(None, f"instrumentation not ready: {reason}")

    async def setup(self):
        self.say("setup")
        await self.host.start()
        await self.prepare("observer")
        await self.until(lambda: self.evidence().observer_calibrated, 40, "observer calibration")
        self.say("desktops")
        await self.prepare("sender")
        await self.prepare("receiver")
        await self.until(self.desktops_probing, 60, "both desktops to connect and probe")
        self.say("calibrate")
        await self.calibrate()
        self.clocks_ready = True

    async def enter(self, phase):
        self.say(phase)
        if phase == "start":
            self.sending = True
            await self.send("sender", "start")
        elif phase in ("during", "after"):
            await self.send("observer", phase)
        elif phase == "stop":
            for role in ("sender", "receiver"):
                await self.send(role, "stop")
        else:
            await self.until(lambda: all(self.desks[r].stopped for r in ("sender", "receiver")),
                             LIMITS["verify"], "both desktop logs")
            if self.inject:
                self.tamper()
            await self.host.verify()

    def tamper(self):
        """Rehearsal's deliberate product failure: one stored body changes."""
        services.psql(os.environ["DATABASE_URL"],
                      "UPDATE messages SET body='injected' WHERE operation='m0b-v12-0001'")

    async def phases(self):
        done = set()
        deadline = time.monotonic() + LIMITS["start"]
        while len(done) < len(gate.PHASES):
            self.check()
            phase = gate.next_phase(done, self.evidence())
            if phase:
                await self.enter(phase)
                done.add(phase)
                following = next((p for p in gate.PHASES if p not in done), "verify")
                deadline = time.monotonic() + LIMITS[following]
            elif time.monotonic() > deadline:
                waiting = next(p for p in gate.PHASES if p not in done)
                raise Stopped(None, f"timed out waiting for the '{waiting}' phase: "
                                    f"{self.evidence()}")
            else:
                await asyncio.sleep(.1)

    async def measure(self):
        with services.fresh_database():
            try:
                await self.setup()
                await self.phases()
            finally:
                await self.stop()

    async def salvage(self):
        """Collect the logs of an attempt that ended early, while the ingress is up."""
        waiting = []
        for role in ("sender", "receiver"):
            desk = self.desks[role]
            if role in self.active and desk.socket is not None and not desk.stopped:
                with contextlib.suppress(ConnectionError):
                    await self.send(role, "stop")
                    waiting.append(desk)
        deadline = time.monotonic() + 20
        while time.monotonic() < deadline and not all(d.stopped for d in waiting):
            await asyncio.sleep(.1)

    async def stop(self):
        await self.salvage()
        for role in list(self.active):
            with contextlib.suppress(ConnectionError):
                await self.send(role, "abort")
        self.active.clear()
        await self.host.close()

    async def execute(self):
        """(status, reason, counts). Interruption propagates and stays 'running'."""
        sender = self.run.member(self.run.sender)
        try:
            await self.measure()
            self.say("reduce")
            counts = await asyncio.to_thread(reduction.reduce_attempt, self.directory, sender,
                                             self.rehearsal)
            return "passed", None, counts
        except Stopped as error:
            reason, cause = str(error), error.cause
        except Exception as error:  # every failure gets a recorded verdict
            reason = str(error) if isinstance(error, ValueError) else (
                f"{type(error).__name__}: {error}")
            cause = None
        reduction.sanitize_logs(self.directory)
        reason = messages.printable(reason)
        return verdict.classify(reason, self.sending, cause), reason, {}


def write_verdict(directory, attempt, status, reason, counts, seconds, described):
    record = {"attempt": attempt.id, "status": status, "reason": reason,
              "p95_ms_including_error": counts.get("p95_ms_including_error",
                                                   reduction.measured_p95(directory)),
              "rehearsal": attempt.rehearsal, "seconds": round(seconds, 1), "counts": counts,
              "substitution": described["substitution"],
              "reference_evidence": described["reference_evidence"]}
    (directory / "verdict.json").write_text(json.dumps(record, indent=2) + "\n")
    return record
