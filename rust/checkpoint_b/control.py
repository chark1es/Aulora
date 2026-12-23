"""The Host's side of the control channel: pairing, typed actions and uploads."""
import asyncio
import json
import ssl
import time

from aiohttp import WSMsgType, web

from . import evidence, messages, uploads
from .security import PairingError

PAIR_INTERVAL = 1.0


class Desk:
    """What the Host knows about one desktop."""

    def __init__(self, slot):
        self.slot = slot
        self.socket = None
        self.record = None
        self.at_start = None
        self.forget_attempt()

    def forget_attempt(self):
        self.desktop = None
        self.observer = None
        self.stopped = False
        self.error = None
        self.lost = False

    async def send(self, message):
        if self.socket is None or self.socket.closed:
            raise ConnectionError(f"the {self.slot} agent is not connected")
        await self.socket.send_str(json.dumps(messages.action(message)))


class Control:
    def __init__(self, pairing, commit, slots, agent_kind="real"):
        self.pairing = pairing
        self.commit = commit
        self.agent_kind = agent_kind
        self.desks = {slot: Desk(slot) for slot in slots}
        self.attempt = None
        self.paired_at = {}

    def begin(self, attempt_id, directory, run):
        for desk in self.desks.values():
            desk.forget_attempt()
            desk.at_start = desk.socket  # any other connection later means it was lost
        self.attempt = attempt_id, directory, run

    def authenticated(self, request):
        kind, _, token = request.headers.get("Authorization", "").partition(" ")
        slot = self.pairing.slot(token) if kind == "Bearer" and token else None
        if slot not in self.desks:
            raise web.HTTPUnauthorized(text="not paired")
        return self.desks[slot]

    def too_soon(self, address, now):
        """One attempt a second from each address, so one can't starve another."""
        if now - self.paired_at.get(address, float("-inf")) < PAIR_INTERVAL:
            return True
        self.paired_at[address] = now
        return False

    async def pair(self, request):
        if self.too_soon(request.remote, time.monotonic()):
            return web.json_response({"error": "too fast, try again"}, status=429)
        try:
            body = await request.json()
            slot, secret = body["slot"], body["secret"]
            if slot not in self.desks or not messages.integer(secret):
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
        self.dropped(desk)  # it replaces a connection the attempt started with
        if desk.socket is not None:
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
                self.dropped(desk)
                desk.socket = desk.record = None
        return socket

    def involved(self, desk):
        """Is an attempt under way that this desk still owes something?"""
        owes = not (desk.stopped or (desk.observer or {}).get("done"))
        return bool(self.attempt) and desk.at_start is not None and owes

    def dropped(self, desk):
        if self.involved(desk) and not desk.lost:
            desk.lost = True
            evidence.add(self.attempt[1], evidence.UNUSABLE, f"lost the {desk.slot} agent")

    def note_error(self, desk, message):
        """Written as it arrives, so no later fault hides behind the first."""
        _, directory, _ = self.attempt
        reason = f"{desk.slot}: {message['reason']}"
        evidence.add(directory, message["kind"], reason)
        if "capture-error" in message["reason"]:
            evidence.add(directory, "capture-lost", desk.slot)
        desk.error = desk.error or message

    def note_front(self, desk, value, when):
        if value != "unread":
            evidence.add(self.attempt[1], "front", desk.slot, value=value, when=when)
        if value == "no" and when == "at stop":
            evidence.add(self.attempt[1], evidence.UNUSABLE, "invalid environment: the Aulora "
                         f"window on the {desk.slot} desktop was not in front when stopped")

    def heard(self, desk, message):
        kind = message["report"]
        if kind == "hello":
            self.hello(desk, message)
            return
        if not self.attempt or message["attempt"] != self.attempt[0]:
            return  # a late report from an earlier attempt
        if kind == "error":
            self.note_error(desk, message)
        elif kind == "stopped":
            self.note_front(desk, message["front"], "at stop")
            desk.stopped = True
        else:
            if kind == "desktop" and message["front"] == "unreadable" and (
                    desk.desktop or {}).get("front") != "unreadable":
                self.note_front(desk, "unreadable", "while running")
            setattr(desk, kind, message)

    def hello(self, desk, message):
        if message["slot"] != desk.slot:
            raise messages.Rejected("credential belongs to another slot")
        if message["commit"] != self.commit:
            print(f"The {desk.slot} desktop is on {message['commit'][:8]}, the Host on "
                  f"{self.commit[:8]}. Check out the same commit there.", flush=True)
            raise messages.Rejected("wrong commit")
        if message["record"]["kind"] != self.agent_kind:
            print(f"The {desk.slot} agent was started for a {message['record']['kind']} "
                  "session. Start join again without that flag.", flush=True)
            raise messages.Rejected("wrong session kind")
        desk.record = message["record"]
        print(f"The {desk.slot} desktop is ready", flush=True)

    async def upload(self, request):
        desk = self.authenticated(request)
        attempt_id, kind = request.match_info["attempt"], request.match_info["kind"]
        if not self.attempt or attempt_id != self.attempt[0]:
            raise web.HTTPConflict(text="not the current attempt")
        _, directory, run = self.attempt
        if desk.slot not in (run.sender, run.receiver, run.observer):
            raise web.HTTPForbidden(text="no role in this attempt")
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
