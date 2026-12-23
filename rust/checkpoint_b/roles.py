"""What one desktop machine does for one attempt: a GPUI desktop or the observer."""
import asyncio
import contextlib
import os
import sys
import time
from pathlib import Path

from . import foreground, harness
from .children import last_line, supervised
from .config import INGRESS_PORT
from .logwatch import LogWatch, calibration_snapshot
from .security import private_directory, write_secret
from .verdict import Stopped

HARNESS_VARIABLES = ("M0B_START", "M0B_XVFB", "M0B_DISPLAYS", "M0B_QUIET")


def environment(context, message, directory):
    ca = directory / "ca.pem"
    write_secret(ca, message["ca"])
    env = {k: v for k, v in os.environ.items() if k not in HARNESS_VARIABLES}
    env.update(M0B_ORIGIN=f"https://{context.host}:{INGRESS_PORT}", M0B_CA=str(ca),
               M0B_TOKEN=message["token"], M0B_MEMBER=message["member"])
    return env


class Desktop:
    def __init__(self, context, message, directory):
        self.context = context
        self.message = message
        self.directory = directory
        self.log = directory / "raw.log"
        self.child = self.capture = None
        self.watch = None
        self.stopping = False
        self.front = foreground.UNREADABLE
        self.front_read = 0
        self.activated = False

    def command(self, env):
        member = self.message["member"]
        env.update(M0B_STATE=str(private_directory(self.directory / "state")), M0B_MEASURE="1")
        if self.message["role"] == "sender":
            env["M0B_START"] = str(self.directory / "start")
        if self.context.rehearsal:
            env.update(M0B_XVFB="1", LP_NUM_THREADS="2")
            return [sys.executable, "-B", "-m", "checkpoint_b.xvfb", self.context.app]
        # The runbook's own launcher. It takes the sender's member name.
        sender = member if self.message["role"] == "sender" else {"mira": "theo", "theo": "mira"}[member]
        return [sys.executable, "-B", "m0b/run.py", "--native", self.context.app, "--sender", sender]

    async def start(self):
        env = environment(self.context, self.message, self.directory)
        command = self.command(env)
        self.capture = self.context.capture(self.directory)
        if self.capture:
            await asyncio.to_thread(self.capture.start)
        import fixture

        self.watch = LogWatch(self.log, fixture.fixture(), feedback=self.capture is None)
        self.child = await supervised(command, env, self.log)

    async def act(self, name):
        if name == "start":
            (self.directory / "start").touch()
        elif name == "snapshot":
            text = self.log.read_text(errors="replace")
            await self.context.link.upload(self.message["attempt"], "snapshot",
                                           calibration_snapshot(text).encode())
        elif name == "stop":
            await self.finish()

    async def quiet_moment(self):
        """Wait to stop between probe bursts with no frame awaiting feedback.

        A dead app or Host sends no more bursts, and a lost frame never gets
        feedback, so give up after a while and let the reducer judge the log.
        """
        bursts = self.watch.update().bursts
        with contextlib.suppress(TimeoutError):
            async with asyncio.timeout(5):
                while self.child.status is None:
                    watch = self.watch.update()
                    if watch.bursts > bursts and not (watch.feedback and watch.pending):
                        return
                    await asyncio.sleep(.02)

    async def finish(self):
        """Stop, add Windows feedback, then upload the raw log."""
        await self.quiet_moment()
        self.stopping = True
        await self.child.stop()
        try:
            if self.capture:
                print("Processing the capture. This can take a few minutes.", flush=True)
                margins = await asyncio.to_thread(self.capture.finish, self.log)
                print(f"Windows capture margins: {margins}", flush=True)
        finally:
            # The log is evidence even when the capture around it failed.
            await self.context.link.upload(self.message["attempt"], "log", self.log.read_bytes())
        await self.context.link.send({"report": "stopped", "attempt": self.message["attempt"]})

    async def reports(self):
        if self.child is None:
            return  # still launching
        counters = self.watch.update().counters()
        await self.look()
        report = {"report": "desktop", "attempt": self.message["attempt"], "front": self.front,
                  **counters}
        await self.context.link.send(report)
        if self.child.status is not None and not self.stopping:
            cause = "closed" if self.child.status == 0 else "crash"
            reason = "the app window was closed" if cause == "closed" else (
                f"app crashed with status {self.child.status}: {last_line(self.log)}")
            raise Stopped(cause, reason)

    async def look(self):
        """Once a second until messages flow, so nothing runs during the measurement."""
        watch = self.watch
        if (self.context.rehearsal or self.stopping or not watch.viewport or watch.delivered
                or time.monotonic() - self.front_read < 1):
            return
        self.front_read = time.monotonic()
        name = Path(self.context.app).name
        self.front = await asyncio.to_thread(self.context.foreground.front, name)
        if self.front == "no" and not self.activated:
            self.activated = True
            await asyncio.to_thread(self.context.foreground.activate, name)
            self.front = await asyncio.to_thread(self.context.foreground.front, name)

    async def abort(self):
        if self.child:
            await self.child.stop()
        if self.capture:
            await asyncio.to_thread(self.capture.abort)


class Observer:
    """Runs `hardware.py observer` and presses Enter when the Host says so."""

    def __init__(self, context, message, directory):
        self.context = context
        self.message = message
        self.directory = directory
        self.errors = directory / "observer.stderr"
        self.child = None
        self.uploaded = False

    async def start(self):
        env = environment(self.context, self.message, self.directory)
        command = [sys.executable, "-B", "-u", harness.RUST / "m0b/hardware.py", "observer",
                   self.directory]
        self.child = await supervised(command, env, self.errors)

    async def act(self, name):
        if name in ("during", "after"):
            await self.child.send("enter")

    async def reports(self):
        if self.child is None:
            return  # still launching
        calibrated = self.child.printed("Observer calibrated.")
        if self.child.status == 0 and not self.uploaded:
            for kind in ("observer", "observer-probes"):
                data = (self.directory / f"{kind}.csv").read_bytes()
                await self.context.link.upload(self.message["attempt"], kind, data)
            self.uploaded = True
        await self.context.link.send({"report": "observer", "attempt": self.message["attempt"],
                                      "calibrated": calibrated, "done": self.uploaded})
        if self.child.status not in (None, 0):
            # Test equipment. Its product findings are named in verdict.PRODUCT.
            raise Stopped("setup", f"observer failed: {last_line(self.errors)}")

    async def abort(self):
        if self.child:
            await self.child.stop()


def role(context, message, directory):
    kind = Observer if message["role"] == "observer" else Desktop
    return kind(context, message, directory)
