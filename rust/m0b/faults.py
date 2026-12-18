"""Exercise a real Live worker through stalled and severed TLS sessions."""
import asyncio
import json
import os
import tempfile
import time
from contextlib import ExitStack
from itertools import pairwise
from pathlib import Path

from aiohttp import web
from proxy import ORIGIN, UPSTREAM, Proxy, ingress, require
from run import provision
from seed import sql


class FaultProxy(Proxy):
    def __init__(self, *args):
        super().__init__(*args)
        self.connections = []
        self.batch = []
        self.retries = []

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
            if attempt == 4:
                await self.cut(socket, server)
                request.transport.abort()
            else:
                # No Welcome, no Ready, then no session frames (even Pong).
                await asyncio.sleep(11)
        return socket

    async def cut(self, socket, server):
        self.batch = [await socket.receive_str() for _ in range(8)]
        for text in self.batch[:3]:
            await server.send_str(text)
        while (await server.receive_json())["type"] != "Ack":
            pass

    def attempt(self, frame):
        self.retries.append(frame)

    def drop(self, frame):
        return False


async def test_resume(tmp, stack):
    cert, key, tokens = await provision(tmp, stack)
    env = dict(os.environ, M0B_MEMBER="mira", M0B_STATE=str(tmp), M0B_TOKEN=tokens["mira"],
               M0B_ORIGIN=ORIGIN, M0B_CA=str(cert))
    async with ingress([], None, cert, key, factory=FaultProxy) as proxy:
        client = await asyncio.create_subprocess_exec("target/debug/examples/resume", env=env)
        try:
            require(await asyncio.wait_for(client.wait(), 35) == 0, "resume failed")
        finally:
            if client.returncode is None:
                client.kill()
                await client.wait()
        times = proxy.connections
        require(len(times) == 5, "wrong reconnect count")
        require(all(8 <= b-a < 11 for a, b in pairwise(times[:4])), "unbounded read")
        require(time.monotonic() - times[3] < 4, "slow resume")
        batch = list(map(json.loads, proxy.batch))
        require(proxy.retries == batch, "retry order or payload changed")
        rows = sql("SELECT seq, operation, body FROM messages ORDER BY seq")
        require(rows == [f"{i+1}|{row['id']}|resume-{i}" for i, row in enumerate(batch)], "bad storage")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as directory, ExitStack() as resources:
        asyncio.run(test_resume(Path(directory), resources))
