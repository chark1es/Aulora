"""Faults produced by the real harness code, judged from what it really writes."""
import asyncio
import io
import json
import os
import ssl
import sys
import tempfile
import time
import unittest
from pathlib import Path
from types import SimpleNamespace

from aiohttp import web

from . import harness, judge, procs, synthetic
from .security import make_certificate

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
    async def observe(self, leak):
        """`hardware.py observer` against a leaking server. Returns the verdict."""
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        directory = Path(temporary.name)
        cert, key = make_certificate(directory, "127.0.0.1")
        tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        tls.load_cert_chain(cert, key)
        runner = web.AppRunner(fake_server(leak), shutdown_timeout=1)
        await runner.setup()
        await web.TCPSite(runner, "127.0.0.1", 0, ssl_context=tls).start()
        self.addAsyncCleanup(runner.cleanup)
        env = dict(os.environ, M0B_CA=str(cert), M0B_TOKEN="0" * 64,
                   M0B_ORIGIN=f"https://127.0.0.1:{runner.addresses[0][1]}")
        process = await procs.spawn(
            [sys.executable, "-B", "-u", harness.RUST / "m0b/hardware.py", "observer", directory],
            cwd=harness.RUST, env=env, stdin=procs.PIPE, stdout=procs.DEVNULL, stderr=procs.PIPE)
        _, errors = await asyncio.wait_for(process.communicate(b"\n\n"), 60)
        attempt = synthetic.write(directory / "attempt", contents={}, events=("phase", "sending"))
        (attempt / "observer.stderr").write_bytes(errors)
        return judge.decide(attempt)

    async def test_a_leaked_reply_fails_the_run(self):
        record = await self.observe("reply")
        self.assertEqual((record["status"], record["reason"]), ("failed", "unauthorized delivery"))

    @unittest.skipIf(COARSE, "coarse monotonic clock (Windows before Python 3.13)")
    async def test_unsolicited_data_fails_the_run(self):
        record = await self.observe("unsolicited")
        self.assertEqual(record["status"], "failed", record)
        self.assertEqual(record["reason"], "observer received unsolicited data")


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
