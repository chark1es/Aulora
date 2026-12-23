"""Faults produced by the real harness code, judged from what it really writes."""
import asyncio
import io
import json
import ssl
import tempfile
import time
import unittest
from pathlib import Path
from types import SimpleNamespace

import aiohttp
from aiohttp import web

from . import agent, control, judge, roles, security, synthetic
from .config import Run

DENIED = {"type": "Denied"}
LEAK = {"type": "Event", "id": "x", "body": "x", "seq": 1, "author": "mira"}


def fake_server(leak):
    """What a broken product would answer the observer."""

    async def sync(request):
        socket = web.WebSocketResponse()
        await socket.prepare(request)
        await socket.send_json({"type": "Welcome", "author": "observer", "epoch": 1})
        answered = 0
        async for _ in socket:
            answered += 1
            await socket.send_json(LEAK if leak == "reply" else DENIED)
            if leak == "unsolicited" and answered == 6:
                await socket.send_json(LEAK)
            if leak == "close" and answered == 6:
                await socket.close()
        return socket

    async def probe(request):
        socket = web.WebSocketResponse()
        await socket.prepare(request)
        async for _ in socket:
            await socket.send_str(str(time.monotonic_ns()))
        return socket

    app = web.Application()
    app.router.add_get("/v2/sync", sync)
    app.router.add_get("/probe", probe)
    return app


# The harness's observer can't calibrate on a clock that ticks in milliseconds.
COARSE = time.get_clock_info("monotonic").resolution > .001


class Observer(unittest.IsolatedAsyncioTestCase):
    """The real observer, run by the agent's role, uploaded to the real control."""

    async def serve(self, application, tls):
        runner = web.AppRunner(application, shutdown_timeout=1)
        await runner.setup()
        await web.TCPSite(runner, "127.0.0.1", 0, ssl_context=tls).start()
        self.addAsyncCleanup(runner.cleanup)
        return runner.addresses[0][1]

    async def agent_link(self, directory, tls, cert):
        """A paired agent's connection to a Host running this attempt."""
        pairing = security.Pairing()
        token = pairing.redeem("linux", security.decode_code(
            pairing.offer("linux", cert.read_text()))[1])
        host = control.Control(pairing, "a" * 40, ["linux"])
        port = await self.serve(host.application(), tls)
        session = aiohttp.ClientSession(headers={"Authorization": f"Bearer {token}"})
        self.addAsyncCleanup(session.close)
        base = f"https://127.0.0.1:{port}"
        trust = security.trusting(cert.read_text())
        socket = await session.ws_connect(base + "/agent", ssl=trust)
        host.begin(directory.name, directory, Run("mac", "windows", 1))
        return agent.Link(session, socket, base, trust)

    async def observe(self, leak):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        root = Path(temporary.name)
        cert, key = security.make_certificate(root, "127.0.0.1")
        tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        tls.load_cert_chain(cert, key)
        port = await self.serve(fake_server(leak), tls)
        self.addCleanup(setattr, roles, "INGRESS_PORT", roles.INGRESS_PORT)
        roles.INGRESS_PORT = port
        attempt = synthetic.write(root / "mac-windows-r1-a1", contents={},
                                  events=("phase", "sending"))
        context = SimpleNamespace(host="127.0.0.1",
                                  link=await self.agent_link(attempt, tls, cert))
        message = {"attempt": attempt.name, "role": "observer", "member": "observer",
                   "token": "0" * 64, "ca": cert.read_text()}
        folder = security.private_directory(root / "agent")
        role = roles.role(context, message, folder)
        await role.start()
        self.addAsyncCleanup(role.abort)
        for _ in range(2):
            await role.act("during")
        async with asyncio.timeout(60):
            while role.child.status is None:
                await asyncio.sleep(.1)
        if role.child.status == 0:
            await role.reports()
        else:
            await role.failed()
        await asyncio.sleep(.3)  # the report travels
        return judge.decide(attempt)

    async def test_a_leaked_reply_fails_the_run(self):
        record = await self.observe("reply")
        self.assertEqual(record["status"], "failed", record)
        self.assertIn("unauthorized delivery", record["reason"])

    @unittest.skipIf(COARSE, "coarse monotonic clock (Windows before Python 3.13)")
    async def test_unsolicited_data_fails_the_run(self):
        record = await self.observe("unsolicited")
        self.assertEqual(record["status"], "failed", record)
        self.assertIn("observer received unsolicited data", record["reason"])
        self.assertNotIn("could not tell", record["reason"])

    @unittest.skipIf(COARSE, "coarse monotonic clock (Windows before Python 3.13)")
    async def test_a_normal_close_is_not_a_leak(self):
        record = await self.observe("close")
        self.assertEqual(record["status"], "invalid", record)
        self.assertIn("closed or dropped", " ".join(record["unusable"]))


class Frames:
    def __init__(self, *frames):
        self.frames = [SimpleNamespace(data=json.dumps(frame)) for frame in frames]
        self.sent = []

    async def __aiter__(self):
        for frame in self.frames:
            yield frame

    async def send_str(self, data):
        self.sent.append(data)


class Proxy(unittest.IsolatedAsyncioTestCase):
    async def rejected(self, *steps):
        """Run frames through the real proxy and judge its own trace."""
        import proxy

        log = io.StringIO()
        relay = proxy.Proxy(None, ["m0b-v12-0001"], log, False)
        for frames, outbound in steps:
            try:
                await relay.relay(Frames(*frames), Frames(), outbound)
            except ValueError:
                pass
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        attempt = synthetic.write(Path(temporary.name) / "attempt", contents={},
                                  events=("phase", "sending"))
        (attempt / "proxy.csv").write_text(log.getvalue())
        return judge.decide(attempt)

    async def test_a_changed_retry_fails_the_run(self):
        send = {"type": "Send", "id": "m0b-v12-0001", "body": "m0b-v12-0001", "epoch": 1}
        record = await self.rejected(([send, {**send, "epoch": 2}], True))
        self.assertEqual(record["status"], "failed", record)
        self.assertIn("changed retry", record["reason"])

    async def test_a_non_idempotent_ack_fails_the_run(self):
        send = {"type": "Send", "id": "m0b-v12-0001", "body": "m0b-v12-0001", "epoch": 1}
        acks = [{"type": "Ack", "id": "m0b-v12-0001", "seq": seq} for seq in (1, 2)]
        record = await self.rejected(([send], True), (acks, False))
        self.assertIn("non-idempotent ack", record["reason"])


if __name__ == "__main__":
    unittest.main()
