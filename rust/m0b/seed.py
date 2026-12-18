"""Provision only disposable M0b databases. Never print bearer credentials."""
import asyncio
import os
import secrets
import subprocess
from hashlib import sha256
from pathlib import Path

import aiohttp
from proxy import UPSTREAM, require
from quiet import SETUP


def sql(query):
    args = ["-d", os.environ["DATABASE_URL"], "-XAt", "-v", "ON_ERROR_STOP=1", "-c", query]
    if os.environ.get("M0B_QUIET") == "1":
        return subprocess.check_output(
            ["taskset", "-c", SETUP["client_cpus"], "psql", *args], text=True
        ).splitlines()
    return subprocess.check_output(["psql", *args], text=True).splitlines()


async def ready(process=None):
    try:
        async with asyncio.timeout(20), aiohttp.ClientSession() as client:
            while True:
                require(process is None or process.poll() is None, "axum exited before readiness")
                try:
                    async with client.get(UPSTREAM + "/health", allow_redirects=False) as response:
                        if response.status == 200 and await response.text() == "ready":
                            return
                except aiohttp.ClientError:
                    pass
                await asyncio.sleep(.1)
    except TimeoutError as error:
        raise RuntimeError("axum /health did not become ready within 20 seconds") from error


def seed():
    tokens = {member: secrets.token_hex(32) for member in ("mira", "theo", "observer")}
    statements = [Path(__file__).with_suffix(".sql").read_text()]
    for member, token in tokens.items():
        digest = sha256(token.encode()).hexdigest()
        statements.append("INSERT INTO sessions(token_hash, member) "
                          f"VALUES (decode('{digest}', 'hex'), '{member}');")
    sql("".join(statements))
    return tokens


if __name__ == "__main__":
    asyncio.run(ready())
    directory = Path(os.environ["M0B_STATE"])
    directory.mkdir(mode=0o700, exist_ok=False)
    for name, value in seed().items():
        with (directory / name).open("x") as credential:
            credential.write(value)
