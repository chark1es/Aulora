"""Test-only HTTPS and WSS ingress to loopback axum."""
import asyncio
import json
import ssl
import time
from contextlib import asynccontextmanager

from aiohttp import ClientSession, WSServerHandshakeError, web

UPSTREAM = "http://127.0.0.1:38124"
ORIGIN = "https://127.0.0.1:38443"


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


class Proxy:
    def __init__(self, session, ids, log, manual):
        self.manual = manual
        self.session = session
        self.ids = set(ids)
        self.bodies = {key: key for key in ids}
        self.loss = set(ids[9::10])
        self.attempts = {}
        self.committed = {}
        self.dropped = set()
        self.log = log
        self.rejections = []

    async def public(self, request):
        async with self.session.get(UPSTREAM + request.path) as response:
            return web.Response(body=await response.read(), status=response.status,
                                content_type="application/json")

    async def sync(self, request):
        headers = {"Authorization": request.headers.get("Authorization", "")}
        try:
            upstream = await self.session.ws_connect(UPSTREAM + "/v2/sync", headers=headers)
        except WSServerHandshakeError as error:
            reason = error.headers.get("x-aulora-auth-reason")
            headers = {"x-aulora-auth-reason": reason} if reason else {}
            return web.Response(status=error.status if error.status in (401, 403) else 502,
                                headers=headers)
        async with upstream as server:
            socket = web.WebSocketResponse(max_msg_size=32768)
            await socket.prepare(request)
            tasks = [asyncio.create_task(self.forward(socket, server, True)),
                     asyncio.create_task(self.forward(server, socket, False))]
            try:
                await asyncio.wait(tasks, return_when=asyncio.FIRST_COMPLETED)
            finally:
                for task in tasks:
                    task.cancel()
                results = await asyncio.gather(*tasks, return_exceptions=True)
                errors = [error for error in results if isinstance(error, Exception)]
                if errors:
                    raise ExceptionGroup("proxy forwarding failed", errors)
            return socket

    async def forward(self, source, target, outbound):
        try:
            await self.relay(source, target, outbound)
        except Exception as error:
            if not isinstance(error, ValueError):
                self.record("error", "out" if outbound else "in", type(error).__name__)
            raise

    async def relay(self, source, target, outbound):
        async for msg in source:
            if self.manual:
                await target.send_str(msg.data)
                continue
            try:
                frame = json.loads(msg.data)
                require(isinstance(frame, dict) and "type" in frame, "invalid frame")
            except (TypeError, ValueError):
                self.reject("invalid frame")
            if outbound and frame["type"] == "Send":
                self.attempt(frame)
            if not outbound and frame["type"] == "Ack" and self.drop(frame):
                continue
            await target.send_str(msg.data)

    def record(self, event, key, value):
        print(event, key, value, time.monotonic_ns(), sep=",", file=self.log, flush=True)

    def reject(self, reason):
        self.rejections.append(reason)
        self.record("reject", "-", reason)
        raise ValueError(reason)

    def attempt(self, frame):
        key = frame.get("id")
        if not isinstance(key, str) or key not in self.ids or self.bodies[key] != frame.get("body"):
            self.reject("wrong fixture")
        attempts = self.attempts.setdefault(key, [])
        if attempts and attempts[0] != frame:
            self.reject("changed retry")
        attempts.append(frame)
        self.record("attempt", key, len(attempts))

    def drop(self, frame):
        key, seq = frame.get("id"), frame.get("seq")
        if not isinstance(key, str) or key not in self.attempts or type(seq) is not int:
            self.reject("invalid ack")
        if key not in self.committed:
            self.committed[key] = seq
            self.record("committed-ack", key, seq)
        if self.committed[key] != seq:
            self.reject("non-idempotent ack")
        if key in self.loss and key not in self.dropped:
            self.dropped.add(key)
            self.record("drop", key, seq)
            return True
        return False

    def verify(self):
        require(not self.rejections, "proxy rejected frames")
        require(self.committed.keys() == self.ids == self.attempts.keys(), "missing sends")
        require(self.dropped == self.loss, "wrong dropped set")
        for key, attempts in self.attempts.items():
            require(len(attempts) >= 1 + (key in self.loss), "wrong attempt count")
        return sum(map(len, self.attempts.values()))


async def probe(request):
    socket = web.WebSocketResponse(max_msg_size=16)
    await socket.prepare(request)
    async for msg in socket:
        require(msg.data == "clock", "invalid probe")
        await socket.send_str(str(time.monotonic_ns()))
    return socket


@asynccontextmanager
async def ingress(ids, log, cert, key, host="127.0.0.1", manual=False, factory=Proxy):
    tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    tls.load_cert_chain(cert, key)
    async with ClientSession() as session:
        proxy = factory(session, ids, log, manual)
        app = web.Application()
        for path in ("/.well-known/aulora-v2.json", "/v2/config"):
            app.router.add_get(path, proxy.public)
        app.router.add_get("/v2/sync", proxy.sync)
        app.router.add_get("/probe", probe)
        runner = web.AppRunner(app, access_log=None, shutdown_timeout=1)
        await runner.setup()
        await web.TCPSite(runner, host, 38443, ssl_context=tls).start()
        try:
            yield proxy
        finally:
            await runner.cleanup()
