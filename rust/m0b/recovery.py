"""Quit offline, restore in another process, then revoke while disconnected."""
import asyncio
from contextlib import ExitStack
import json
import os
from pathlib import Path
import tempfile

from proxy import ingress, ORIGIN, require
from run import provision
from seed import sql


async def client(env, *args):
    return await asyncio.create_subprocess_exec("target/debug/examples/recovery", *args,
                                                env=env, stdout=asyncio.subprocess.PIPE)


async def recovery(tmp, stack):
    cert, key, tokens = await provision(tmp, stack)
    env = dict(os.environ, M0B_MEMBER="mira", M0B_STATE=str(tmp), M0B_TOKEN=tokens["mira"],
               M0B_ORIGIN=ORIGIN, M0B_CA=str(cert))
    first = await client(env)
    operation = (await first.stdout.readline()).decode().strip()
    require(await first.wait() == 0 and operation, "offline submit failed")
    async with ingress([], None, cert, key, manual=True):
        second = await client(env, operation)
        require(await second.stdout.readline() == b"delivered\n", "missing echo or ack")
    require(await second.stdout.readline() == b"offline\n", "did not disconnect")
    require(sql("SELECT operation, body FROM messages") == [f"{operation}|offline"], "bad recovery")
    sql("DELETE FROM sessions WHERE member='mira'")
    async with ingress([], None, cert, key, manual=True):
        require(await second.wait() == 0, "revoked handshake did not stop worker")
    require(json.loads((tmp / "mira.json").read_text()) == [ORIGIN, []], "outbox survived denial")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as directory, ExitStack() as resources:
        asyncio.run(recovery(Path(directory), resources))
