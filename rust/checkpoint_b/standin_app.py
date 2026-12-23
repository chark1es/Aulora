"""TEST ONLY. A stand-in for the desktop on the native path. Never evidence.

Speaks the real protocol through the real ingress and prints the record types a
native desktop prints, with plausible timing. It draws nothing: its presentation
records are made up, which is why its sessions are labelled STANDIN.

`STANDIN_FAULTS` maps a run id to "trailing" (submit a frame while being
stopped) or "missing" (lose one mid-run frame's feedback) on the receiver.
"""
import asyncio
import json
import os
import re
import signal
import ssl
import time

import aiohttp

from .config import SENDS

FRAME_NS = 16_666_667
ROWS_ON_SCREEN = 15
LOST_FRAME = 300
START = time.monotonic_ns()


def now():
    return time.monotonic_ns() - START


def emit(*lines):
    os.write(2, "".join(line + "\n" for line in lines).encode())


class Window:
    def __init__(self, fault):
        self.fault = fault
        self.rows = []
        self.frame = 0
        self.dirty = True

    def insert(self, key, seq):
        emit(f"insert,{key},{len(self.rows)},{seq}")
        self.rows.append(key)
        self.dirty = True

    def submit(self):
        frame, stamp = self.frame, now()
        self.frame += 1
        emit(f"conversion,{frame},{stamp},{stamp},{stamp}", f"submit,{frame},{stamp}",
             *[f"visible,1,1,{frame},{key}" for key in self.rows[-ROWS_ON_SCREEN:]])
        return frame

    def feedback(self, frame):
        if self.fault == "missing" and frame == LOST_FRAME:
            return
        # A few dropped frames, well before the end so their rows show again.
        if frame % 211 == 210 and len(self.rows) < SENDS - ROWS_ON_SCREEN:
            emit(f"discard,{frame}")
        else:
            emit(f"present,{frame},{now()},0,{FRAME_NS}")

    async def render(self):
        emit("viewport,1440,900", "window=1 surface_generation=1",
             "scheduler-unavailable,macos")
        loop = asyncio.get_running_loop()
        while True:
            if self.dirty:
                self.dirty = False
                loop.call_later(.008, self.feedback, self.submit())
            await asyncio.sleep(1 / 60)

    def stopped(self):
        if self.fault == "trailing":
            self.submit()
        os._exit(0)


async def probes(session, origin, tls, member):
    await asyncio.sleep(2.2 if member == "mira" else 2.55)
    async with session.ws_connect(origin + "/probe", ssl=tls) as clock:
        deadline = time.monotonic()
        for burst in range(600):
            await asyncio.sleep(max(0, deadline - time.monotonic()))
            lines = []
            for sample in range(8):
                start = now()
                await clock.send_str("clock")
                host = int(await clock.receive_str(timeout=1))
                lines.append(f"probe,{burst},{sample},{start},{host},{now()}")
            emit(*lines)
            deadline += 1


class Client:
    def __init__(self, socket, window, sender):
        self.socket = socket
        self.window = window
        self.sender = sender
        self.epoch = 0
        self.unacked = set()

    async def send(self, command):
        """Retry the identical command until it is acknowledged."""
        key = command["id"]
        self.unacked.add(key)
        while key in self.unacked:
            await self.socket.send_str(json.dumps(command))
            await asyncio.sleep(.7)

    async def workload(self, flag):
        while not os.path.exists(flag):
            await asyncio.sleep(.02)
        from fixture import fixture

        tick = time.monotonic()
        async with asyncio.TaskGroup() as sends:
            for key in fixture():
                await asyncio.sleep(max(0, tick - time.monotonic()))
                tick += .1
                emit(f"entry,{key},{now()}")
                self.window.insert(key, 0)
                sends.create_task(self.send(
                    {"type": "Send", "id": key, "body": key, "epoch": self.epoch}))

    def heard(self, reply):
        kind = reply["type"]
        if kind == "Welcome":
            self.epoch = reply["epoch"]
        elif kind == "Ready":
            emit(f"ready,{reply['cursor']}")
        elif kind == "Ack" and reply["id"] in self.unacked:
            self.unacked.discard(reply["id"])
            emit(f"ack,{reply['id']},{reply['seq']}")
        elif kind == "Event":
            emit(f"delivery,{reply['id']},{reply['seq']},{now()}")
            if not self.sender:
                self.window.insert(reply["id"], reply["seq"])


def fault():
    run = re.search(r"(mac|windows|linux)-(mac|windows|linux)-r\d", os.environ["M0B_STATE"])
    return json.loads(os.environ.get("STANDIN_FAULTS", "{}")).get(run and run[0])


async def main():
    from . import harness  # noqa: F401  for the fixture

    env = os.environ
    origin, member, flag = env["M0B_ORIGIN"], env["M0B_MEMBER"], env.get("M0B_START")
    tls = ssl.create_default_context(cafile=env["M0B_CA"])
    window = Window(None if flag else fault())
    asyncio.get_running_loop().add_signal_handler(signal.SIGTERM, window.stopped)
    headers = {"Authorization": f"Bearer {env['M0B_TOKEN']}"}
    async with (aiohttp.ClientSession(headers=headers) as session,
                session.ws_connect(origin + "/v2/sync", ssl=tls) as socket,
                asyncio.TaskGroup() as tasks):
        client = Client(socket, window, bool(flag))
        client.heard(await socket.receive_json(timeout=5))
        await socket.send_str(json.dumps({"type": "Subscribe", "cursor": None}))
        tasks.create_task(window.render())
        tasks.create_task(probes(session, origin, tls, member))
        if flag:
            tasks.create_task(client.workload(flag))
        async for message in socket:
            client.heard(json.loads(message.data))


if __name__ == "__main__":
    asyncio.run(main())
