"""The Host's per-run processes: fresh database, release server and the ingress."""
import asyncio
import contextlib
import os
import secrets
import shutil
import socket
import subprocess
import sys
from urllib.parse import urlsplit, urlunsplit

from . import harness
from .children import last_line, supervised
from .config import AXUM_PORT, INGRESS_PORT
from .security import make_certificate, private_directory

SERVER = harness.RUST / "target/release/aulora-server"
PROMPT = "Press Enter."
DEFAULT_POSTGRES = "postgresql://postgres@127.0.0.1:5432/postgres"


def admin_url():
    url = os.environ.get("AULORA_CB_POSTGRES", DEFAULT_POSTGRES)
    if urlsplit(url).password:
        # psql takes the URL as an argument, where other users can read it.
        raise ValueError("put the Postgres password in PGPASSWORD or ~/.pgpass, "
                         "not in AULORA_CB_POSTGRES")
    return url


def psql(url, query):
    command = ["psql", "-d", url, "-XAt", "-v", "ON_ERROR_STOP=1", "-c", query]
    result = subprocess.run(command, capture_output=True, text=True, timeout=60)
    if result.returncode:
        raise ValueError(f"Postgres: {result.stderr.strip()[:300]}")
    return result.stdout.strip()


@contextlib.contextmanager
def fresh_database():
    """A new database per run, dropped afterwards. Its rows are already exported."""
    admin = admin_url()
    name = f"aulora_cb_{secrets.token_hex(8)}"
    psql(admin, f"CREATE DATABASE {name}")
    previous = os.environ.get("DATABASE_URL")
    os.environ["DATABASE_URL"] = urlunsplit(urlsplit(admin)._replace(path=f"/{name}"))
    try:
        yield
    finally:
        if previous is None:
            del os.environ["DATABASE_URL"]
        else:
            os.environ["DATABASE_URL"] = previous
        psql(admin, f"DROP DATABASE {name} WITH (FORCE)")


def port_free(address, port):
    with socket.socket() as probe:
        probe.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        try:
            probe.bind((address, port))
        except OSError:
            return False
    return True


class Host:
    """`hardware.py host` plus the server it expects, for one attempt.

    Every process is supervised, so a killed coordinator leaves none behind.
    """

    def __init__(self, directory, secrets_directory, bind, rehearsal):
        self.directory = directory
        self.secrets = secrets_directory
        self.bind = bind
        self.rehearsal = rehearsal
        self.processes = {}
        self.ingress = None
        self.tokens = {}
        self.ca = ""

    async def spawn(self, name, command, log, **variables):
        env = dict(os.environ, **variables)
        self.processes[name] = await supervised(command, env, self.directory / log)
        return self.processes[name]

    def check_ports(self):
        for address, port in (("127.0.0.1", AXUM_PORT), (self.bind, INGRESS_PORT)):
            if not port_free(address, port):
                raise ValueError(f"port {port} on {address} is busy. Stop the old server or "
                                 "harness that holds it.")

    async def start(self):
        import seed

        self.check_ports()
        server = await self.spawn("server", [SERVER], "server.log", M0B_MEASURE="1")
        await seed.ready(server)
        self.tokens = await asyncio.to_thread(seed.seed)
        cert, key = await asyncio.to_thread(make_certificate, private_directory(self.secrets),
                                            self.bind, "ingress")
        self.ca = cert.read_text()
        if self.rehearsal:
            # The Xvfb diagnostic probes this separate clock process, as in run.py.
            await self.spawn("clock", [sys.executable, "-B", "m0b/local_clock.py"], "clock.stderr")
        command = [sys.executable, "-B", "-u", harness.RUST / "m0b/hardware.py", "host",
                   self.directory]
        self.ingress = await self.spawn("ingress", command, "hardware-host.stderr",
                                        M0B_CERT=str(cert), M0B_KEY=str(key), M0B_BIND=self.bind)
        await self.wait_for_prompt()

    async def wait_for_prompt(self):
        async with asyncio.timeout(30):
            while not self.ingress.printed(PROMPT):
                self.check()
                await asyncio.sleep(.1)

    def check(self):
        logs = {"server": "server.log", "ingress": "hardware-host.stderr", "clock": "clock.stderr"}
        for name, process in self.processes.items():
            if process.status is not None:
                raise ValueError(f"Host {name} exited with status {process.status}: "
                                 f"{last_line(self.directory / logs[name])}")

    def proxy_counts(self):
        path = self.directory / "proxy.csv"
        lines = path.read_text().splitlines() if path.exists() else []
        tags = [line.split(",", 1)[0] for line in lines]
        return {"attempts": tags.count("attempt"), "committed": tags.count("committed-ack"),
                "dropped": tags.count("drop")}

    async def verify(self):
        """Answer the Host prompt. Call only after both desktops have stopped."""
        await self.ingress.send("enter")
        status = await self.ingress.wait(90)
        del self.processes["ingress"]
        if status:
            raise ValueError(last_line(self.directory / "hardware-host.stderr"))

    async def close(self):
        for process in reversed(self.processes.values()):
            await process.stop()
        shutil.rmtree(self.secrets, ignore_errors=True)
