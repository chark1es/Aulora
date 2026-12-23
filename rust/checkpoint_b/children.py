"""Start supervised children and watch what they print."""
import asyncio
import contextlib
import subprocess
import sys

from .harness import RUST


class Child:
    """A supervised process. Its stderr goes to a file, its stdout stays here."""

    def __init__(self, process):
        self.process = process
        self.output = ""
        self.reader = asyncio.create_task(self.read())

    async def read(self):
        while chunk := await self.process.stdout.read(4096):
            self.output = (self.output + chunk.decode(errors="replace"))[-20000:]

    def printed(self, text):
        return text in self.output

    def poll(self):
        return self.process.returncode

    @property
    def status(self):
        return self.process.returncode

    async def send(self, command):
        with contextlib.suppress(ConnectionError):
            self.process.stdin.write(f"{command}\n".encode())
            await self.process.stdin.drain()

    async def wait(self, seconds):
        async with asyncio.timeout(seconds):
            status = await self.process.wait()
            await self.reader
        return status

    async def stop(self):
        if self.process.returncode is None:
            await self.send("stop")
            try:
                await self.wait(30)
            except TimeoutError:
                self.process.kill()
                await self.process.wait()
        self.reader.cancel()


async def supervised(command, env, stderr):
    """`env` carries secrets. Nothing secret goes into `command`.

    The supervisor gets its own process group, so Ctrl-C or a group kill of
    ours leaves it alive to see stdin close and stop its child.
    """
    apart = ({"creationflags": subprocess.CREATE_NEW_PROCESS_GROUP}
             if sys.platform == "win32" else {"start_new_session": True})
    with stderr.open("wb") as log:
        process = await asyncio.create_subprocess_exec(
            sys.executable, "-B", "-m", "checkpoint_b.supervise", "--", *map(str, command),
            stdin=asyncio.subprocess.PIPE, stdout=asyncio.subprocess.PIPE, stderr=log,
            env=env, cwd=RUST, **apart)
    return Child(process)


def last_line(path):
    """The reason at the end of a child's traceback."""
    if not path.exists():
        return ""
    lines = [s.strip() for s in path.read_text(errors="replace").splitlines() if s.strip()]
    return lines[-1][:400] if lines else ""
