"""`join`: pair once, then carry out the Host's typed actions until the session ends."""
import asyncio
import contextlib
import json
import shutil
import ssl
import sys
import tempfile
from pathlib import Path

import aiohttp

from . import foreground, messages, roles, security, windows
from .evidence import UNUSABLE, Stop
from .config import CONTROL_PORT

TICK = .25


class Ended(Exception):
    pass


async def certificate(host, port):
    """The Host's certificate, unverified. Nothing is sent over this connection."""
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
    context.check_hostname = False
    context.verify_mode = ssl.CERT_NONE  # nosec: pinned against the typed code next
    _, writer = await asyncio.wait_for(asyncio.open_connection(host, port, ssl=context), 10)
    der = writer.get_extra_info("ssl_object").getpeercert(binary_form=True)
    writer.close()
    return ssl.DER_cert_to_PEM_cert(der)


async def pair(host, slot, code, port=CONTROL_PORT):
    try:
        return await exchange(host, slot, code, port)
    except (aiohttp.ClientError, OSError, TimeoutError, ValueError) as error:
        if isinstance(error, security.PairingError):
            raise
        raise security.PairingError(
            f"could not talk to the Host at {host} port {port} ({type(error).__name__}). "
            "Check that `host` is running and the address is right.") from None


async def exchange(host, slot, code, port):
    pem = await certificate(host, port)
    context, secret = security.pinned_context(pem, code)
    async with aiohttp.ClientSession() as session:
        for _ in range(10):
            async with session.post(f"https://{host}:{port}/pair", ssl=context,
                                    json={"slot": slot, "secret": secret}) as response:
                body = await response.json()
                if response.status == 200:
                    return {"token": body["token"], "cert": pem}
                if response.status != 429:
                    break
            # Another desktop paired within the last second.
            await asyncio.sleep(1.1)
    raise security.PairingError(body.get("error", "pairing refused"))


class Link:
    """The authenticated connection to the Host."""

    def __init__(self, session, socket, base, context):
        self.session = session
        self.socket = socket
        self.base = base
        self.context = context
        self.lock = asyncio.Lock()

    async def send(self, message):
        async with self.lock:
            await self.socket.send_str(json.dumps(message))

    async def error(self, attempt, event, reason):
        await self.send({"report": "error", "attempt": attempt, "kind": event,
                         "reason": messages.printable(reason)})

    async def upload(self, attempt, kind, data):
        url = f"{self.base}/upload/{attempt}/{kind}"
        async with self.session.put(url, data=data, ssl=self.context) as response:
            if response.status != 200:
                raise ValueError(f"upload of {kind} refused: {response.status}")


class Context:
    def __init__(self, host, slot, session, app, rehearsal, record, port=CONTROL_PORT):
        self.host = host
        self.slot = slot
        self.directory = security.private_directory(session)
        self.app = app
        self.rehearsal = rehearsal
        self.record = record
        self.port = port
        self.link = None
        self.foreground = foreground

    def capture(self, directory):
        """The OS capture around one app run. Only Windows needs one."""
        return windows.Capture(directory) if sys.platform == "win32" and not self.rehearsal else None

    async def ensure_exited(self):
        if sys.platform == "win32":
            await asyncio.to_thread(windows.ensure_exited)

    @property
    def credential(self):
        return self.directory / "credential.json"


# Only a directory carrying this file is ours to delete from.
MARKER = ".aulora-attempt"


def tidy(directory):
    """Drop per-run state and certificates from an attempt folder. Raw logs stay."""
    if not (directory / MARKER).is_file():
        return
    (directory / "ca.pem").unlink(missing_ok=True)
    shutil.rmtree(directory / "state", ignore_errors=True)


class Agent:
    def __init__(self, context):
        self.context = context
        self.role = None
        self.attempt = None
        self.failed = False
        self.job = None

    async def fail(self, attempt, event, reason):
        self.failed = True
        await self.context.link.error(attempt, event, reason)

    async def prepare(self, message):
        await self.clear()
        attempt = message["attempt"]
        # A fresh directory every time. Nothing from an earlier attempt is reused.
        directory = Path(tempfile.mkdtemp(prefix=f"{attempt}-", dir=self.context.directory))
        (directory / MARKER).touch()
        self.attempt, self.failed = attempt, False
        self.role = roles.role(self.context, message, directory)
        print(f"Attempt {attempt}: starting as {message['role']}. Don't touch this machine.",
              flush=True)
        await self.role.start()

    async def clear(self):
        if self.job:
            self.job.cancel()
            with contextlib.suppress(asyncio.CancelledError):
                await self.job
            self.job = None
        if self.role:
            await self.role.abort()
            tidy(self.role.directory)
        self.role = self.attempt = None

    async def handle(self, message):
        name = message["action"]
        if name == "end":
            raise Ended
        if name == "prepare":
            await self.prepare(message)
        elif message["attempt"] != self.attempt:
            return
        elif name == "abort":
            await self.clear()
            print("Attempt stopped by the Host. Waiting.", flush=True)
        elif name == "stop":
            # Processing can take minutes. Keep reading the socket meanwhile,
            # or the heartbeat drops the connection.
            if not self.job:
                self.job = asyncio.create_task(
                    self.guarded(self.role.act(name), self.attempt))
        else:
            await self.role.act(name)

    async def guarded(self, step, attempt):
        try:
            await step
        except Ended:
            raise
        except Stop as error:
            await self.fail(attempt, error.event, str(error))
        except Exception as error:  # a problem with our own equipment
            await self.fail(attempt, UNUSABLE, f"{type(error).__name__}: {error}")

    async def watch(self):
        while True:
            await asyncio.sleep(TICK)
            if self.role and not self.failed:
                await self.guarded(self.role.reports(), self.attempt)

    async def serve(self):
        async for raw in self.context.link.socket:
            if raw.type != aiohttp.WSMsgType.TEXT:
                break
            try:
                message = messages.action(json.loads(raw.data))
            except ValueError as error:
                print(f"Refused a message from the Host: {error}", flush=True)
                break
            attempt = message.get("attempt", self.attempt)
            await self.guarded(self.handle(message), attempt)


async def connected(agent, credential):
    """One connection. Returns when it drops and raises Ended at session end."""
    context = agent.context
    base = f"https://{context.host}:{context.port}"
    tls = security.trusting(credential["cert"])
    headers = {"Authorization": f"Bearer {credential['token']}"}
    async with (aiohttp.ClientSession(headers=headers) as session,
                session.ws_connect(base + "/agent", ssl=tls, heartbeat=10,
                                   max_msg_size=messages.MAX_MESSAGE) as socket):
        context.link = Link(session, socket, base, tls)
        await context.link.send({"report": "hello", "slot": context.slot, **context.record})
        print("Connected to the Host. Waiting for work.", flush=True)
        watcher = asyncio.create_task(agent.watch())
        try:
            await agent.serve()
        finally:
            watcher.cancel()
            await agent.clear()


async def join(context, credential):
    """Stay with the Host across its restarts until it says the session ended."""
    agent = Agent(context)
    if sys.platform == "win32" and not context.rehearsal:
        await asyncio.to_thread(windows.cleanup)  # a trace a killed run left running
    for left_over in context.directory.iterdir():
        if left_over.is_dir():
            tidy(left_over)  # from an agent that was killed mid-attempt
    waiting = False
    while True:
        try:
            await connected(agent, credential)
            waiting = False
        except Ended:
            context.credential.unlink(missing_ok=True)
            print("Session finished. This machine's credential is removed.", flush=True)
            return
        except aiohttp.WSServerHandshakeError as error:
            if error.status == 401:
                context.credential.unlink(missing_ok=True)
                raise SystemExit("The Host no longer knows this machine. Run join again "
                                 "with the new code.") from None
        except aiohttp.ClientConnectorCertificateError:
            # Kept: an impostor must not be able to make this machine forget the Host.
            raise SystemExit(
                "The certificate at that address is not the one this desktop paired with. If "
                "the Host started a new session, delete this file and run join again: "
                f"{context.credential}\nIf it did not, something may be intercepting.") from None
        except (aiohttp.ClientError, OSError, TimeoutError):
            pass
        if not waiting:
            print("Waiting for the Host. Leave this running.", flush=True)
            waiting = True
        with contextlib.suppress(asyncio.CancelledError):
            await asyncio.sleep(2)
