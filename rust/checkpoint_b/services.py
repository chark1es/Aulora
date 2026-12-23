"""The Host's per-run processes: fresh database, release server and the ingress."""
import asyncio
import contextlib
import os
import secrets
import shutil
import socket
import sys
from collections import Counter
from urllib.parse import parse_qsl, urlsplit, urlunsplit

from . import evidence, harness, traces
from .children import last_line, supervised
from .config import AXUM_PORT, INGRESS_PORT
from .security import make_certificate, private_directory
from . import procs
from .evidence import FAULT, UNUSABLE, Stop

SERVER = harness.RUST / "target/release/aulora-server"
PROMPT = "Press Enter."
DEFAULT_POSTGRES = "postgresql://postgres@127.0.0.1:5432/postgres"


def admin_url():
    url = os.environ.get("AULORA_CB_POSTGRES", DEFAULT_POSTGRES)
    parts = urlsplit(url)
    if parts.password or "password" in dict(parse_qsl(parts.query)):
        # psql takes the URL as an argument, where other users can read it.
        raise ValueError("put the Postgres password in PGPASSWORD or ~/.pgpass, "
                         "not in AULORA_CB_POSTGRES")
    return url


def psql(url, query):
    command = ["psql", "-d", url, "-XAt", "-v", "ON_ERROR_STOP=1", "-c", query]
    result = procs.run(command, capture_output=True, text=True, timeout=60)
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
        try:
            psql(admin, f"DROP DATABASE {name} WITH (FORCE)")
        except (ValueError, OSError, procs.TimeoutExpired) as error:
            # The run's rows are already exported. This must not change its result.
            print(f"Could not drop {name}: {error}", flush=True)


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
        # The harness may run in a staging directory inside the attempt's.
        self.attempt_directory = directory.parent if directory.name == "staging" else directory
        self.secrets = secrets_directory
        self.bind = bind
        self.rehearsal = rehearsal
        self.processes = {}
        self.ingress = None
        self.ready = False
        self.proxy_read = 0
        self.proxy_tags = Counter()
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
        self.ready = True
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
        """A dead server is the product's failure. The rest is test equipment."""
        logs = {"server": "server.log", "ingress": "hardware-host.stderr", "clock": "clock.stderr"}
        # The server first: its death is the product's, whatever else stopped.
        for name, process in sorted(self.processes.items(), key=lambda item: item[0] != "server"):
            if process.status is not None:
                said = last_line(self.directory / logs[name])
                crashed = name == "server" and (self.ready or self.panicked(process.status))
                raise Stop(FAULT if crashed else UNUSABLE,
                           f"Host {name} exited with status {process.status}: {said}")

    def panicked(self, status):
        """A startup error return is a setup problem. A panic or a signal is a crash."""
        log = self.directory / "server.log"
        text = log.read_text(errors="replace") if log.exists() else ""
        signalled = status > 128
        return signalled or status == 101 or "panicked at" in text

    def proxy_counts(self):
        """Read only what is new: this runs on the Host during the measurement."""
        path = self.directory / "proxy.csv"
        if path.exists():
            with path.open("rb") as stream:
                stream.seek(self.proxy_read)
                data = stream.read()
            complete = data[:data.rfind(b"\n") + 1]
            self.proxy_read += len(complete)
            self.proxy_tags.update(line.split(b",", 1)[0] for line in complete.splitlines())
        return {"attempts": self.proxy_tags[b"attempt"],
                "committed": self.proxy_tags[b"committed-ack"],
                "dropped": self.proxy_tags[b"drop"]}

    async def verify(self, seconds):
        """Answer the Host prompt. Call only after both desktops have stopped."""
        await self.ingress.send("enter")
        try:
            status = await self.ingress.wait(seconds)
        except TimeoutError:
            raise Stop(UNUSABLE, f"the Host's checks did not finish in {seconds}s") from None
        del self.processes["ingress"]
        if status:
            self.check_failed()

    def check_failed(self):
        """A check that named something is judged by what it says. One that only
        broke, such as psql or the disk, leaves the measurement unusable."""
        log = self.directory / "hardware-host.stderr"
        found = traces.raised(log.read_text(errors="replace")) if log.exists() else []
        said = last_line(log)
        if any(kind == "ValueError" for kind, _ in found):
            evidence.add(self.attempt_directory, "host-check-failed", "host checks")
            raise Stop("host-check", f"the Host's checks did not complete: {said}")
        raise Stop(UNUSABLE, f"the Host's checks broke: {said}")

    async def close(self):
        """Stop everything. A server that already died is still the product's."""
        try:
            self.check()
        finally:
            server = self.processes.get("server")
            for process in reversed(self.processes.values()):
                await process.stop()
            self.processes.clear()
            shutil.rmtree(self.secrets, ignore_errors=True)
        # It can also die between the check and our stop.
        if server and server.status:
            raise Stop(FAULT, f"Host server exited with status {server.status} while stopping")
