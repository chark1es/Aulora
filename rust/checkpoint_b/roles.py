"""What one desktop machine does for one attempt: a GPUI desktop or the observer."""
import asyncio
import contextlib
import os
import sys
import time
from pathlib import Path

from . import traces
from .children import supervised
from .config import INGRESS_PORT
from .crash import app_exit
from .evidence import FAULT, UNUSABLE
from .logwatch import LogWatch, calibration_snapshot
from .security import private_directory, write_secret

HARNESS_VARIABLES = ("M0B_START", "M0B_XVFB", "M0B_DISPLAYS", "M0B_QUIET")


def environment(context, message, directory):
    ca = directory / "ca.pem"
    write_secret(ca, message["ca"])
    env = {k: v for k, v in os.environ.items() if k not in HARNESS_VARIABLES}
    env.update(M0B_ORIGIN=f"https://{context.host}:{INGRESS_PORT}", M0B_CA=str(ca),
               M0B_TOKEN=message["token"], M0B_MEMBER=message["member"])
    return env


class Role:
    def __init__(self, context, message, directory):
        self.context = context
        self.message = message
        self.directory = directory
        self.child = None
        self.reported = False

    async def upload(self, kind, data):
        await self.context.link.upload(self.message["attempt"], kind, data)

    async def error(self, event, reason):
        """Tell the Host now. It writes it down as it arrives."""
        await self.context.link.error(self.message["attempt"], event, reason)


class Desktop(Role):
    def __init__(self, context, message, directory):
        super().__init__(context, message, directory)
        self.log = directory / "raw.log"
        self.capture = self.watch = None
        self.stopping = False
        self.front = "unread"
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
        other = {"mira": "theo", "theo": "mira"}[member]
        sender = member if self.message["role"] == "sender" else other
        return [sys.executable, "-B", "m0b/run.py", "--native", self.context.app,
                "--sender", sender]

    async def start(self):
        env = environment(self.context, self.message, self.directory)
        command = self.command(env)
        self.capture = self.context.capture(self.directory)
        if self.capture:
            await asyncio.to_thread(self.capture.start)
        import fixture

        self.watch = LogWatch(self.log, fixture.fixture(), feedback=self.capture is None)
        self.child = await supervised(command, env, self.log, mark=True)

    async def act(self, name):
        if name == "start":
            (self.directory / "start").touch()
        elif name == "snapshot":
            text = self.log.read_text(errors="replace")
            await self.upload("snapshot", calibration_snapshot(text).encode())
        elif name == "stop":
            await self.finish()

    async def quiet_moment(self):
        """Wait to stop between probe bursts with no frame awaiting feedback.

        A dead app or Host sends no more bursts, and a lost frame never gets
        feedback, so give up after a while and let the judge read the log.
        """
        bursts = self.watch.update().bursts
        with contextlib.suppress(TimeoutError):
            async with asyncio.timeout(5):
                while self.child.status is None:
                    watch = self.watch.update()
                    if watch.bursts > bursts and not (watch.feedback and watch.pending):
                        return
                    await asyncio.sleep(.02)

    async def read_front(self):
        if self.context.rehearsal:
            return "unread"
        return await asyncio.to_thread(self.context.foreground.front, Path(self.context.app).name)

    async def exited(self, status):
        """Report an app that ended by itself, once."""
        if self.reported:
            return
        self.reported = True
        await self.error(*app_exit(self.log.read_text(errors="replace"), status))

    async def stop_app(self):
        """Stop the app, noticing whether it had already died on its own."""
        already = self.child.status is not None
        self.stopping = True
        await self.child.stop()
        log = traces.Log(self.log.read_bytes())
        if already or traces.app_crashed(log):
            await self.exited(self.child.status or 1)
        if self.child.forced or log.forced():
            await self.error(UNUSABLE, "the app would not stop and was force-killed")
        if self.capture:
            await self.context.ensure_exited()

    async def joined_log(self):
        """The raw log, plus Windows' presentation feedback from a copy."""
        original = self.log.read_bytes()
        await self.upload("original", original)
        if not self.capture:
            return original
        print("Processing the capture. This can take a few minutes.", flush=True)
        try:
            return await asyncio.to_thread(self.capture.finish, self.log)
        except Exception as error:  # the log is evidence even when its capture fails
            await self.error(UNUSABLE, f"capture-error: {type(error).__name__}: {error}")
            return original
        finally:
            for kind, path in self.capture.artifacts().items():
                await self.upload(kind, path.read_bytes())

    async def finish(self):
        """Stop, add any capture feedback, then upload the logs."""
        front = "unread"
        try:
            await self.quiet_moment()
            front = await self.read_front()
            await self.stop_app()
            await self.upload("log", await self.joined_log())
        finally:
            # Always, so the Host never waits out its budget for a failed step.
            await self.context.link.send(
                {"report": "stopped", "attempt": self.message["attempt"], "front": front})

    async def reports(self):
        if self.child is None:
            return  # still launching
        counters = self.watch.update().counters()
        await self.look()
        await self.context.link.send({"report": "desktop", "attempt": self.message["attempt"],
                                      "front": self.front, **counters})
        if self.child.status is not None and not self.stopping:
            await self.exited(self.child.status)

    async def look(self):
        """Once a second until messages flow, so nothing runs during the measurement."""
        watch = self.watch
        if (self.context.rehearsal or self.stopping or not watch.viewport or watch.delivered
                or time.monotonic() - self.front_read < 1):
            return
        self.front_read = time.monotonic()
        self.front = await self.read_front()
        if self.front == "no" and not self.activated:
            self.activated = True
            name = Path(self.context.app).name
            await asyncio.to_thread(self.context.foreground.activate, name)
            self.front = await self.read_front()

    async def abort(self):
        if self.child:
            if self.child.status is not None and not self.stopping:
                await self.exited(self.child.status)
            self.stopping = True
            await self.child.stop()
        if self.capture:
            await asyncio.to_thread(self.capture.abort)


class Observer(Role):
    """Runs `hardware.py observer` and presses Enter when the Host says so."""

    def __init__(self, context, message, directory):
        super().__init__(context, message, directory)
        self.errors = directory / "observer.stderr"
        self.uploaded = False

    async def start(self):
        env = environment(self.context, self.message, self.directory)
        command = [sys.executable, "-B", "-u", "-m", "checkpoint_b.observer_wrap",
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
                await self.upload(kind, (self.directory / f"{kind}.csv").read_bytes())
            self.uploaded = True
        await self.context.link.send({"report": "observer", "attempt": self.message["attempt"],
                                      "calibrated": calibrated, "done": self.uploaded})
        await self.failed()

    async def failed(self):
        """Send the harness's own traceback: a leak is in there, inside a group."""
        if self.reported or self.child is None or self.child.status in (None, 0):
            return
        self.reported = True
        data = self.errors.read_bytes()
        await self.upload("observer-log", data)
        found = traces.observer_findings(data.decode(errors="replace"))
        leak = next((reason for category, reason in found if category == FAULT), None)
        other = found[-1][1] if found else "no message"
        await self.error(FAULT if leak else UNUSABLE, f"observer failed: {leak or other}")

    async def abort(self):
        if self.child:
            await self.failed()
            await self.child.stop()


def role(context, message, directory):
    kind = Observer if message["role"] == "observer" else Desktop
    return kind(context, message, directory)
