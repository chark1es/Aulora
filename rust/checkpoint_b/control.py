"""The Host's side of the control channel: pairing, typed actions and uploads."""
import asyncio
import json
import ssl
import time

from aiohttp import WSMsgType, web

from . import messages, uploads
from .security import PairingError

PAIR_INTERVAL = 1.0


class Desk:
    """What the Host knows about one desktop."""

    def __init__(self, slot):
        self.slot = slot
        self.socket = None
        self.record = None
        self.forget_attempt()

    def forget_attempt(self):
        self.desktop = None
        self.observer = None
        self.stopped = False
        self.error = None
        self.errors = 0

    async def send(self, message):
        if self.socket is None or self.socket.closed:
            raise ConnectionError(f"the {self.slot} agent is not connected")
        await self.socket.send_str(json.dumps(messages.action(message)))


class Control:
    def __init__(self, pairing, commit, slots):
        self.pairing = pairing
        self.commit = commit
        self.desks = {slot: Desk(slot) for slot in slots}
        self.attempt = None
        self.paired_at = float("-inf")

    def begin(self, attempt_id, directory, run):
        for desk in self.desks.values():
            desk.forget_attempt()
        self.attempt = attempt_id, directory, run

    def authenticated(self, request):
        kind, _, token = request.headers.get("Authorization", "").partition(" ")
        slot = self.pairing.slot(token) if kind == "Bearer" and token else None
        if slot not in self.desks:
            raise web.HTTPUnauthorized(text="not paired")
        return self.desks[slot]

    async def pair(self, request):
        now = time.monotonic()
        if now - self.paired_at < PAIR_INTERVAL:
            return web.json_response({"error": "too fast, try again"}, status=429)
        self.paired_at = now
        try:
            body = await request.json()
            slot, secret = body["slot"], body["secret"]
            if slot not in self.desks or type(secret) is not int:
                raise PairingError("malformed pairing request")
            token = self.pairing.redeem(slot, secret)
        except (PairingError, ValueError, KeyError, TypeError) as error:
            print(f"Pairing refused from {request.remote}: {type(error).__name__}", flush=True)
            return web.json_response({"error": str(error)}, status=403)
        print(f"Paired the {slot} desktop", flush=True)
        return web.json_response({"token": token})

    async def agent(self, request):
        desk = self.authenticated(request)
        socket = web.WebSocketResponse(max_msg_size=messages.MAX_MESSAGE, heartbeat=10)
        await socket.prepare(request)
        if desk.socket is not None and not desk.socket.closed:
            await desk.socket.close()
        desk.socket, desk.record = socket, None
        try:
            async for raw in socket:
                if raw.type != WSMsgType.TEXT:
                    break
                self.heard(desk, messages.report(json.loads(raw.data)))
        except (messages.Rejected, ValueError) as error:
            print(f"Dropped the {desk.slot} agent: {error}", flush=True)
            await socket.close()
        finally:
            if desk.socket is socket:
                desk.socket = desk.record = None
        return socket

    def heard(self, desk, message):
        kind = message["report"]
        if kind == "hello":
            self.hello(desk, message)
            return
        if not self.attempt or message["attempt"] != self.attempt[0]:
            return  # a late report from an earlier attempt
        if kind == "error":
            desk.error = desk.error or message
            desk.errors += 1
        elif kind == "stopped":
            desk.stopped = True
        else:
            setattr(desk, kind, message)

    def hello(self, desk, message):
        if message["slot"] != desk.slot:
            raise messages.Rejected("credential belongs to another slot")
        if message["commit"] != self.commit:
            print(f"The {desk.slot} desktop is on {message['commit'][:8]}, the Host on "
                  f"{self.commit[:8]}. Check out the same commit there.", flush=True)
            raise messages.Rejected("wrong commit")
        desk.record = message["record"]
        print(f"The {desk.slot} desktop is ready", flush=True)

    async def upload(self, request):
        desk = self.authenticated(request)
        attempt_id, kind = request.match_info["attempt"], request.match_info["kind"]
        if not self.attempt or attempt_id != self.attempt[0]:
            raise web.HTTPConflict(text="not the current attempt")
        _, directory, run = self.attempt
        try:
            path = uploads.destination(directory, run.role(desk.slot), run.member(desk.slot), kind)
            await uploads.receive(request.content.iter_chunked(65536), path)
        except uploads.Refused as error:
            raise web.HTTPForbidden(text=str(error)) from None
        return web.Response(text="ok")

    def application(self):
        app = web.Application(client_max_size=4096)
        app.router.add_post("/pair", self.pair)
        app.router.add_get("/agent", self.agent)
        app.router.add_put("/upload/{attempt}/{kind}", self.upload)
        return app

    async def serve(self, cert, key, bind, port):
        tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        tls.load_cert_chain(cert, key)
        runner = web.AppRunner(self.application(), access_log=None, shutdown_timeout=1)
        await runner.setup()
        await web.TCPSite(runner, bind, port, ssl_context=tls).start()
        return runner

    async def close(self, runner):
        for desk in self.desks.values():
            if desk.socket is not None:
                await desk.socket.close()
        await asyncio.wait_for(runner.cleanup(), 10)
