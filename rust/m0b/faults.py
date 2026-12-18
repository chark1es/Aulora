"""Exercise a real Live worker through stalled and severed TLS sessions."""
import asyncio
import io
import json
import os
import tempfile
import time
from contextlib import ExitStack
from itertools import pairwise
from pathlib import Path

from aiohttp import WSMsgType, web
from proxy import ORIGIN, UPSTREAM, Proxy, ingress, require
from run import launch, provision
from seed import sql


class FaultProxy(Proxy):
    def __init__(self, *args):
        super().__init__(*args)
        self.connections = []
        self.batch = []
        self.retries = []
        self.pongs = 0

    async def sync(self, request):
        self.connections.append(time.monotonic())
        attempt = len(self.connections)
        if attempt > 4:
            return await super().sync(request)
        socket = web.WebSocketResponse(autoping=False)
        await socket.prepare(request)
        headers = {"Authorization": request.headers["Authorization"]}
        async with self.session.ws_connect(UPSTREAM + "/v2/sync", headers=headers) as server:
            if attempt >= 2:
                await socket.send_str(await server.receive_str())
                await server.send_str(await socket.receive_str())
            if attempt >= 3:
                for _ in range(2):  # Snapshot (or replay) and Ready
                    frame = await server.receive_json()
                    await socket.send_json(frame)
                    if frame["type"] == "Ready":
                        break
            if attempt == 3:
                await self.stall(socket)
            elif attempt == 4:
                await self.cut(socket, server)
                request.transport.abort()
            else:
                # No Welcome, then no Ready.
                await asyncio.sleep(11)
        return socket

    async def stall(self, socket):
        async for msg in socket:
            if msg.type == WSMsgType.PING:
                await socket.pong(msg.data)
                self.pongs += 1
                continue
            frame = json.loads(msg.data)
            if len(self.ids) < 8 and frame["id"] not in self.ids:
                self.bodies[frame["id"]] = f"resume-{len(self.ids)}"
                self.ids.add(frame["id"])
            self.attempt(frame)

    async def cut(self, socket, server):
        self.batch = [await socket.receive_json() for _ in range(8)]
        for frame in self.batch:
            self.attempt(frame)
        for frame in self.batch[:3]:
            await server.send_json(frame)
        while True:
            frame = await server.receive_json()
            if frame["type"] == "Ack":
                self.drop(frame)
                return

    def attempt(self, frame):
        super().attempt(frame)
        if len(self.connections) >= 5:
            self.retries.append(frame)


async def test_resume(tmp, stack):
    cert, key, tokens = await provision(tmp, stack)
    env = dict(os.environ, M0B_MEMBER="mira", M0B_STATE=str(tmp), M0B_TOKEN=tokens["mira"],
               M0B_ORIGIN=ORIGIN, M0B_CA=str(cert))
    async with ingress([], io.StringIO(), cert, key, factory=FaultProxy) as proxy:
        client = launch(stack, ["target/debug/examples/resume"], env=env)
        require(await asyncio.to_thread(client.wait, timeout=35) == 0, "resume failed")
        times = proxy.connections
        require(len(times) == 5, "wrong reconnect count")
        require(all(8 <= b-a < 11 for a, b in pairwise(times[:4])), "unbounded read")
        require(time.monotonic() - times[3] < 4, "slow resume")
        proxy.verify()
        require(proxy.pongs > 0, "pending send never exercised Pong")
        batch = proxy.batch
        require(proxy.retries == batch, "retry order or payload changed")
        rows = sql("SELECT seq, operation, body FROM messages ORDER BY seq")
        require(rows == [f"{i+1}|{row['id']}|resume-{i}" for i, row in enumerate(batch)], "bad storage")

    await epoch_change(tmp, stack, env, cert, key)
    await retry_order(tmp, stack, env, cert, key, tokens["theo"])


async def epoch_change(tmp, stack, env, cert, key):
    entries = [{"cmd": {"id": name, "body": name, "epoch": 1}, "state": "Queued"}
               for name in ("old-a", "old-b", "old-c")]
    (tmp / "mira.json").write_text(json.dumps([ORIGIN, entries]))
    async with ingress([], None, cert, key, manual=True):
        client = launch(stack, ["target/debug/examples/resume"], env=env | {"M0B_RESUME_CASE": "epoch"})
        require(await asyncio.to_thread(client.wait, timeout=12) == 0, "epoch recovery failed")
    rows = sql("SELECT seq, body FROM messages WHERE seq > 8 ORDER BY seq")
    require(rows == ["9|old-a", "10|old-b", "11|old-c", "12|new-a", "13|new-b"], "epoch change reordered the journal")


class Interleave(Proxy):
    """Commit Theo's C while Mira's newly queued retry of A is in flight."""

    async def relay(self, source, target, outbound):
        async for msg in source:
            frame = json.loads(msg.data)
            if outbound and frame["type"] == "Send" and frame["body"] == "A":
                require(frame["id"] != "failed-a", "retry reused failed operation")
                await self.commit_other()
            await target.send_str(msg.data)

    async def commit_other(self):
        headers = {"Authorization": f"Bearer {self.theo}"}
        async with self.session.ws_connect(UPSTREAM + "/v2/sync", headers=headers) as peer:
            welcome = await peer.receive_json(timeout=3)
            await peer.send_json({"type": "Subscribe", "cursor": 14})
            require(await peer.receive_json(timeout=3) == {"type": "Ready", "cursor": 14}, "B missing")
            await peer.send_json({"type": "Send", "epoch": welcome["epoch"], "id": "theo-c", "body": "C"})
            while (reply := await peer.receive_json(timeout=3))["type"] == "Event":
                require(reply["body"] == "C", "unexpected interleaving")
            require(reply == {"type": "Ack", "id": "theo-c", "seq": 15}, "C missing")


async def retry_order(tmp, stack, env, cert, key, theo):
    entries = [{"cmd": {"id": "failed-a", "body": "A", "epoch": 1}, "state": "Failed"},
               {"cmd": {"id": "queued-b", "body": "B", "epoch": 0}, "state": "Queued"}]
    (tmp / "mira.json").write_text(json.dumps([ORIGIN, entries]))
    async with ingress([], None, cert, key, factory=Interleave) as proxy:
        proxy.theo = theo
        client = launch(stack, ["cargo", "test", "--locked", "-p", "aulora-ui-gpui", "--lib",
                                "server_retry_interleaving", "--", "--ignored"], env=env)
        require(await asyncio.to_thread(client.wait, timeout=300) == 0, "retry order failed")
    rows = sql("SELECT seq, author, body FROM messages WHERE seq > 13 ORDER BY seq")
    require(rows == ["14|mira|B", "15|theo|C", "16|mira|A"], "wrong server order")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as directory, ExitStack() as resources:
        asyncio.run(test_resume(Path(directory), resources))
