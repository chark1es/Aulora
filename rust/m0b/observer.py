"""Third desktop, authenticated but outside the private channel."""
import asyncio
import ssl
import time
from contextlib import asynccontextmanager

import aiohttp
from proxy import require
from reduce import samples, write


class Observer:
    def __init__(self, ws, clock):
        self.ws = ws
        self.clock = clock
        self.log = []
        self.probes = []

    async def probe(self):
        deadline = time.monotonic()
        for burst in range(600):
            await asyncio.sleep(max(0, deadline - time.monotonic()))
            batch = []
            for sample in range(8):
                start = time.monotonic_ns()
                await self.clock.send_str("clock")
                host = int(await self.clock.receive_str(timeout=1))
                batch.append((burst, sample, start, host, time.monotonic_ns()))
            self.probes.extend(batch)
            deadline += 1

    async def denied(self, phase):
        # A complete initial burst must precede the very first denial.
        async with asyncio.timeout(5):
            while not self.probes:
                await asyncio.sleep(.01)
        for kind in ("Subscribe", "Replay"):
            start = time.monotonic_ns()
            await self.ws.send_json({"type": kind, "cursor": 0})
            reply = await self.ws.receive_json(timeout=3)
            require(reply == {"type": "Denied"}, "unauthorized delivery")
            self.log.append((phase, kind, 0, reply["type"], start, time.monotonic_ns()))

    async def finish(self, out):
        await asyncio.sleep(2)
        try:
            await self.ws.receive(timeout=.1)
        except TimeoutError:
            pass
        else:
            raise ValueError("observer received unsolicited data")
        require(len(self.log) == 6, "missing denial")
        write(out / "observer.csv", self.log)
        write(out / "observer-probes.csv", self.probes)
        samples(self.probes)


@asynccontextmanager
async def observe(origin, cert, token):
    tls = ssl.create_default_context(cafile=str(cert))
    headers = {"Authorization": f"Bearer {token}"}
    async with (
        aiohttp.ClientSession(headers=headers) as client,
        client.ws_connect(origin + "/v2/sync", ssl=tls) as ws,
        client.ws_connect(origin + "/probe", ssl=tls) as clock,
    ):
        require((await ws.receive_json(timeout=3))["author"] == "observer", "not observer")
        observer = Observer(ws, clock)
        async with asyncio.TaskGroup() as tasks:
            probe = tasks.create_task(observer.probe())
            try:
                yield observer
            finally:
                probe.cancel()
