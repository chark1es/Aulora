"""One attempt, from a fresh database to collected evidence.

Nothing here decides a result. It records what happened; judge.py decides.
"""
import asyncio
import contextlib
import json
import os
import shutil
import time
from dataclasses import dataclass
from pathlib import Path

from . import evidence, gate, judge, reduction, services
from .config import Run
from .evidence import CLEANUP, FAULT, UNUSABLE, Stop
from .logwatch import environment_fault

# Seconds allowed for each phase's evidence to arrive.
LIMITS = {"start": 10, "during": 120, "after": 150, "stop": 60}
# Transfer and processing after the drain: ETW export, the join and the Host's checks.
PROCESSING = 420
PROGRESS = 15
COUNTERS_EVERY = 5
ROLES = ("sender", "receiver")
STAGING = "staging"
HARNESS_FILES = ("proxy.csv", "server.log", "commits.csv", "database.csv",
                 "hardware-host.stderr", "clock.stderr")


def unstage(directory):
    """Bring the Host harness's files home. A non-real `host.json` never comes."""
    staging = directory / STAGING
    if not staging.exists():
        return
    for name in HARNESS_FILES:
        if (staging / name).exists():
            os.replace(staging / name, directory / name)
    if (staging / "host.json").exists():
        os.replace(staging / "host.json", directory / judge.HOST_COUNTS)
    shutil.rmtree(staging)


@dataclass
class Settings:
    """What every attempt of a session shares."""

    bind: str
    secrets: Path
    kind: str

    @property
    def rehearsal(self):
        return self.kind == "rehearsal"


class Attempt:
    def __init__(self, control, run: Run, directory, settings, inject=False):
        self.control = control
        self.run = run
        self.id = directory.name
        self.directory = directory
        self.settings = settings
        self.inject = inject
        harness_directory = directory
        if settings.kind != "real":
            harness_directory = directory / STAGING
            harness_directory.mkdir()
        self.host = services.Host(harness_directory, settings.secrets / self.id, settings.bind,
                                  settings.rehearsal)
        self.desks = {role: control.desks[slot] for role, slot in (
            ("sender", run.sender), ("receiver", run.receiver), ("observer", run.observer))}
        self.clocks_ready = False
        self.counted_at = 0
        self.active = set()

    def record(self, event, reason="", **details):
        evidence.add(self.directory, event, reason, **details)

    def say(self, phase):
        self.record("phase", phase)
        print(f"PHASE {self.id} {phase}", flush=True)

    async def send(self, target, action, **fields):
        try:
            await self.desks[target].send({"action": action, "attempt": self.id, **fields})
        except ConnectionError as error:
            raise Stop(UNUSABLE, f"lost: {error}") from None

    async def prepare(self, role):
        member = self.run.member(self.desks[role].slot)
        self.active.add(role)
        await self.send(role, "prepare", role=role, member=member,
                        token=self.host.tokens[member], ca=self.host.ca)

    def check(self):
        """Anything that makes going on pointless."""
        self.host.check()
        for role in self.active:
            self.check_desk(self.desks[role])

    def check_desk(self, desk):
        if desk.error:
            raise Stop(desk.error["kind"], f"{desk.slot}: {desk.error['reason']}")
        if desk.socket is None or desk.lost:
            raise Stop(UNUSABLE, f"lost the {desk.slot} agent")
        seen = desk.desktop
        if not seen:
            return
        if seen["interrupted"] == "driver-error":
            raise Stop(FAULT, f"{desk.slot}: the app's workload driver failed (driver-error)")
        if seen["interrupted"]:
            raise Stop(UNUSABLE, f"{desk.slot}: {seen['interrupted']} in the log")
        if fault := environment_fault(seen, judge.WINDOW[self.settings.rehearsal]):
            raise Stop(UNUSABLE, f"{desk.slot}: {fault}")

    async def until(self, ready, seconds, waiting_for, event=UNUSABLE):
        start = told = time.monotonic()
        while True:
            self.check()
            if ready():
                return
            now = time.monotonic()
            if now - start > seconds:
                raise Stop(event, f"timed out after {seconds}s waiting for {waiting_for}")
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
            for member in ("mira", "theo"):
                (folder / member).unlink(missing_ok=True)  # never judge a stale snapshot
            for role in ROLES:
                await self.send(role, "snapshot")
            await self.until(lambda: all((folder / m).exists() for m in ("mira", "theo")),
                             15, "calibration snapshots")
            reason = await reduction.calibrate(folder)
            if reason is None:
                return
            if "RTT" in reason or "combined clock error" in reason:
                break
            await asyncio.sleep(1)
        raise Stop(UNUSABLE, f"instrumentation not ready: {reason}")

    async def in_front(self):
        """A window found behind another before sending starts spoils the run."""
        def behind():
            return [self.desks[r].slot for r in ROLES if self.seen(r).get("front") == "no"]

        deadline = time.monotonic() + 10
        while behind() and time.monotonic() < deadline:
            self.check()
            await asyncio.sleep(.2)
        for role in ROLES:
            self.record("front", self.desks[role].slot,
                        value=self.seen(role).get("front", "unread"), when="before sending")
        if behind():
            raise Stop(UNUSABLE, "invalid environment: the Aulora window on the "
                                 f"{behind()[0]} desktop is not in front")

    async def setup(self):
        self.say("setup")
        await self.host.start()
        await self.prepare("observer")
        await self.until(lambda: self.evidence().observer_calibrated, 40, "observer calibration")
        self.say("desktops")
        for role in ROLES:
            await self.prepare(role)
        await self.until(self.desktops_probing, 60, "both desktops to connect and probe")
        self.say("calibrate")
        await self.calibrate()
        await self.in_front()
        self.clocks_ready = True

    async def enter(self, phase):
        self.count(force=True)
        self.say(phase)
        if phase == "start":
            self.record("sending")
            await self.send("sender", "start")
        elif phase in ("during", "after"):
            if phase == "after" and gate.drained(self.evidence()):
                self.record("drained")
            await self.send("observer", phase)
        elif phase == "stop":
            for role in ROLES:
                await self.send(role, "stop")
        else:
            await self.collect()

    async def collect(self):
        await self.until(lambda: all(self.desks[r].stopped for r in ROLES), PROCESSING,
                         "both desktop logs")
        if self.inject:
            self.tamper()
        print("  checking the Host's commits and rows", flush=True)
        await self.host.verify(PROCESSING)
        self.check()
        self.record("collected")

    def tamper(self):
        """Rehearsal's deliberate product failure: one stored body changes."""
        services.psql(os.environ["DATABASE_URL"],
                      "UPDATE messages SET body='injected' WHERE operation='m0b-v12-0001'")

    def count(self, force=False):
        if force or time.monotonic() - self.counted_at >= COUNTERS_EVERY:
            self.counted_at = time.monotonic()
            self.record("counters", str(self.evidence()))

    def overdue(self, phase):
        """What a phase that never got its evidence means. Returning carries on."""
        state = self.evidence()
        reason = f"timed out waiting for the '{phase}' phase: {state}"
        if phase == "stop":
            if not state.observer_done:
                raise Stop(UNUSABLE, reason)
            # Messages drained but a desktop never settled. Its log decides.
            print("  a desktop did not settle. Collecting its log for the judge.", flush=True)
            return
        if phase == "start" or not self.seen("sender").get("entries"):
            raise Stop(UNUSABLE, f"the workload never started. {reason}")
        raise Stop(FAULT, f"messages stopped flowing: {reason}")

    async def phases(self):
        done = set()
        deadline = time.monotonic() + LIMITS["start"]
        while len(done) < len(gate.PHASES):
            self.check()
            self.count()
            phase = gate.next_phase(done, self.evidence())
            if not phase and time.monotonic() > deadline:
                phase = next(p for p in gate.PHASES if p not in done)
                self.overdue(phase)
            if not phase:
                await asyncio.sleep(.1)
                continue
            await self.enter(phase)
            done.add(phase)
            following = next((p for p in gate.PHASES if p not in done), "stop")
            deadline = time.monotonic() + LIMITS.get(following, LIMITS["stop"])

    async def salvage(self):
        """Collect the logs of an attempt that ended early, while the ingress is up."""
        waiting = []
        for role in ROLES:
            desk = self.desks[role]
            if role in self.active and desk.socket is not None and not desk.stopped:
                await self.send(role, "stop")
                waiting.append(desk)
        start = told = time.monotonic()
        while time.monotonic() - start < PROCESSING and not all(
                d.stopped or d.socket is None for d in waiting):
            if time.monotonic() - told >= PROGRESS:
                told = time.monotonic()
                print("  still collecting logs from the ended attempt", flush=True)
            await asyncio.sleep(.1)

    async def abort_desks(self):
        for role in list(self.active):
            with contextlib.suppress(Stop):
                await self.send(role, "abort")
        self.active.clear()

    async def stop(self):
        """Tidy up. A problem here is noted and never replaces the first one."""
        for step in (self.salvage, self.abort_desks, self.host.close):
            try:
                await step()
            except Stop as error:
                self.record(error.event, str(error))
            except Exception as error:
                self.record(CLEANUP, f"{type(error).__name__}: {error}")
        try:
            unstage(self.directory)
        except OSError as error:
            self.record(CLEANUP, f"could not unstage: {error}")

    async def execute(self):
        """Measure and collect. Interruption propagates and leaves no verdict."""
        try:
            with services.fresh_database():
                try:
                    await self.setup()
                    await self.phases()
                except Stop as error:
                    self.record(error.event, str(error))
                except Exception as error:  # our own fault: never the product's
                    self.record(UNUSABLE, f"runner: {type(error).__name__}: {error}")
                finally:
                    await self.stop()
        except Exception as error:  # the database itself
            self.record(UNUSABLE, f"runner: {type(error).__name__}: {error}")
            unstage(self.directory)
        try:
            reduction.sanitize_logs(self.directory)
        except (OSError, UnicodeError, ValueError) as error:
            self.record(CLEANUP, f"could not sanitize the logs: {error}")
