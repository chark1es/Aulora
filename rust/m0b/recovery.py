"""Quit offline, restore in another process, then revoke while disconnected."""
import asyncio
import json
import os
import tempfile
from contextlib import ExitStack
from pathlib import Path

from proxy import ORIGIN, ingress, require
from run import provision
from seed import sql


async def client(env):
    return await asyncio.create_subprocess_exec("target/debug/examples/recovery",
                                                env=env, stdout=asyncio.subprocess.PIPE)


async def recovery(tmp, stack):
    cert, key, tokens = await provision(tmp, stack)
    env = dict(os.environ, M0B_MEMBER="mira", M0B_STATE=str(tmp), M0B_TOKEN=tokens["mira"],
               M0B_ORIGIN=ORIGIN, M0B_CA=str(cert))
    first = await client(env)
    operation = (await first.stdout.readline()).decode().strip()
    require(await first.wait() == 0 and operation, "offline submit failed")
    env["M0B_EXPECTED_OPERATION"] = operation
    sql("UPDATE sessions SET expires=now()-interval '1 minute' WHERE member='mira'")
    async with ingress([], None, cert, key, manual=True):
        expired = await client(env)
        require(await expired.stdout.readline() == b"sign-in\n" and await expired.wait() == 0,
                "expired credentials did not request sign-in")
        require(operation in (tmp / "mira.json").read_text(), "expiry purged pending operation")
        sql("UPDATE sessions SET expires=now()+interval '1 day' WHERE member='mira'")
        second = await client(env)
        require(await second.stdout.readline() == b"delivered\n", "missing echo or ack")
    require(await second.stdout.readline() == b"offline\n", "did not disconnect")
    require(sql("SELECT operation, body FROM messages") == [f"{operation}|offline"], "bad recovery")
    sql("""DO $$ DECLARE credential bytea;
           BEGIN
             SELECT token_hash INTO STRICT credential FROM sessions WHERE member='mira';
             CALL revoke_access('mira','session',credential);
           END $$""")
    async with ingress([], None, cert, key, manual=True):
        require(await second.wait() == 0, "revoked handshake did not stop worker")
    require(json.loads((tmp / "mira.json").read_text()) == [ORIGIN, None], "outbox survived denial")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as directory, ExitStack() as resources:
        asyncio.run(recovery(Path(directory), resources))
