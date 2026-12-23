"""Drive a whole session on one Linux machine: a coordinator and three agents.

The desktops run the Xvfb diagnostic path, so nothing here is Checkpoint B
evidence. The `full` scenario kills the coordinator between runs, kills an
agent during a run and injects one product failure.
"""
import json
import os
import queue
import secrets
import shutil
import signal
import sys
import tempfile
import threading
import time
from pathlib import Path

from . import harness, judge, procs
from .config import schedule_runs
from .services import SERVER

POSTGRES_IMAGE = "postgres:17.11"
BIND = "127.0.0.1"


class Process:
    """A rehearsal child whose lines arrive on one shared queue."""

    def __init__(self, name, arguments, lines, env, module="checkpoint_b"):
        self.name = name
        self.child = procs.start(
            [sys.executable, "-u", "-B", "-m", module, *arguments], cwd=harness.RUST,
            env=env, stdin=procs.PIPE, stdout=procs.PIPE, stderr=procs.STDOUT,
            start_new_session=True)
        threading.Thread(target=self.read, args=(lines,), daemon=True).start()

    def read(self, lines):
        """Lines, plus a question, which waits for its answer without a newline."""
        pending = b""
        while chunk := self.child.stdout.read1(65536):
            *complete, pending = (pending + chunk).split(b"\n")
            if pending.endswith(b"[yes/no] "):
                complete, pending = [*complete, pending], b""
            for line in complete:
                lines.put((self.name, line.decode(errors="replace")))

    def type(self, text):
        self.child.stdin.write(f"{text}\n".encode())
        self.child.stdin.flush()

    def kill(self):
        if self.child.poll() is None:
            os.killpg(self.child.pid, signal.SIGKILL)
            self.child.wait()


class Rehearsal:
    module = "checkpoint_b"

    def __init__(self, args, session, env):
        self.args = args
        self.session = session
        self.env = env
        self.lines = queue.Queue()
        self.started = time.monotonic()
        self.log = (session / "rehearsal.log").open("a")
        self.processes = {}
        self.count = 2 if args.scenario == "pair" else 4
        self.runs = schedule_runs()[:self.count]

    def say(self, name, line):
        if line.startswith("RESULT "):
            line += f" [load {os.getloadavg()[0]:.1f}]"
        entry = f"{time.monotonic() - self.started:7.1f}s {name:8} {line}"
        print(entry, flush=True)
        print(entry, file=self.log, flush=True)

    def start_host(self, *extra, directory=None):
        directory = directory or self.session / "host"
        self.spawn("host", ["host", "--bind", BIND, "--session", str(directory),
                            *self.host_options(), *extra])

    def host_options(self):
        return ["--rehearsal", "--runs", str(self.count), "--pause-between", "4"]

    def spawn(self, name, arguments):
        self.processes[name] = Process(name, arguments, self.lines, self.env, self.module)
        return self.processes[name]

    def start_agent(self, slot):
        arguments = ["join", "--rehearsal", "--host", BIND, "--slot", slot, "--app",
                     str(self.args.app), "--session", str(self.session / f"agent-{slot}")]
        return self.spawn(slot, arguments)

    def next_line(self, seconds):
        try:
            name, line = self.lines.get(timeout=seconds)
        except queue.Empty:
            return None, None
        self.say(name, line)
        if name == "host" and line.startswith("PAIR "):
            _, slot, code = line.split()
            self.start_agent(slot).type(code)
        elif name == "host":
            self.answer(line)
        return name, line

    def answer(self, line):
        """A rehearsal is never asked anything."""

    def wait_for(self, text, seconds=600):
        deadline = time.monotonic() + seconds
        while time.monotonic() < deadline:
            _, line = self.next_line(1)
            if line and text in line:
                return line
            if self.processes["host"].child.poll() is not None and self.lines.empty():
                raise RuntimeError(f"the coordinator exited before '{text}'")
        raise TimeoutError(f"no '{text}' within {seconds}s")

    def host_exit(self, seconds=600):
        host = self.processes["host"].child
        deadline = time.monotonic() + seconds
        while host.poll() is None or not self.lines.empty():
            self.next_line(1)
            if time.monotonic() > deadline:
                raise TimeoutError("the coordinator did not exit")
        return host.returncode

    def full(self):
        first, second, third, fourth = (run.id for run in self.runs)
        self.start_host()
        self.wait_for(f"RESULT {first}-a1 passed")
        self.say("driver", "killing the coordinator between runs")
        self.processes["host"].kill()
        self.start_host()
        self.kill_coordinator_mid_run(second)
        self.wait_for(f"RESULT {second}-a2 passed")
        self.wait_for(f"PHASE {third}-a1 start")
        time.sleep(20)
        victim = self.runs[2].receiver
        self.say("driver", f"killing the {victim} agent during {third}")
        self.processes[victim].kill()
        self.wait_for(f"RESULT {third}-a1 invalid")
        self.host_exit()
        self.say("driver", "restarting that agent, and the coordinator without a repair note")
        self.start_agent(victim)
        self.start_host()
        self.expect(self.host_exit() != 0, "a rerun without --repaired is refused")
        self.start_host("--repaired", "restarted the killed agent", "--inject-failure", fourth)
        self.expect(self.host_exit() == 1, "a failed run makes the session fail")
        return {first: ["passed"], second: ["invalid", "passed"], third: ["invalid", "passed"],
                fourth: ["failed"]}

    def kill_coordinator_mid_run(self, run):
        self.wait_for(f"PHASE {run}-a1 start")
        time.sleep(15)
        self.say("driver", f"killing the coordinator during {run}")
        self.processes["host"].kill()
        time.sleep(15)
        for program in (SERVER, self.args.app):
            # The whole command line: agents also carry the app path as an argument.
            found = procs.run(["pgrep", "-f", f"^{program}$"], capture_output=True)
            self.expect(found.returncode == 1, f"no {program.name} left behind")
        self.start_host("--repaired", "restarted the killed coordinator")

    def pair(self):
        self.start_host()
        self.expect(self.host_exit() == 0, "both directions pass")
        return {run.id: ["passed"] for run in self.runs}

    def expect(self, condition, what):
        self.say("driver", f"{'ok' if condition else 'WRONG'}: {what}")
        if not condition:
            raise AssertionError(what)

    def check_state(self, expected):
        state = json.loads((self.session / "host/state.json").read_text())
        actual = {run: [a["status"] for a in attempts]
                  for run, attempts in state["attempts"].items()}
        self.expect(actual == expected, f"attempt statuses {actual}")

    def passed(self, run):
        for directory in sorted((self.session / "host/runs").glob(f"{run.id}-a*")):
            verdict = directory / "verdict.json"
            if verdict.exists() and json.loads(verdict.read_text())["status"] == "passed":
                return directory
        raise AssertionError(f"no passing attempt of {run.id}")

    def check_refused(self):
        """The reference reducer and the export must both turn this output away."""
        from .export import export

        first, second = (self.passed(run) for run in self.runs[:2])
        with tempfile.TemporaryDirectory(dir=self.session) as scratch:
            copies = [shutil.copytree(path, Path(scratch) / path.name) for path in (first, second)]
            for copy in copies:
                # Give the reducer its Host counts back, so it must refuse the traces.
                shutil.copy(copy / judge.HOST_COUNTS, copy / "host.json")
            result = procs.run(
                [sys.executable, "-B", "m0b/run.py", "--reference", *map(str, copies)],
                cwd=harness.RUST, capture_output=True, text=True)
        self.expect(result.returncode != 0, "run.py --reference refuses rehearsal runs: "
                    + result.stderr.strip().splitlines()[-1][:120])
        try:
            export(self.session / "host", self.session / "exported")
        except SystemExit as error:
            self.expect(True, f"export refuses: {error}")
        else:
            self.expect(False, "export must refuse a rehearsal")

    def stop(self):
        for process in self.processes.values():
            process.kill()
        self.log.close()


def start_postgres(*options):
    """A throwaway Postgres. Returns its name and its admin URL."""
    name = f"aulora-cb-rehearsal-{secrets.token_hex(4)}"
    procs.run(["docker", "run", "-d", "--name", name, "-e", "POSTGRES_HOST_AUTH_METHOD=trust",
               *(options or ["-p", "127.0.0.1::5432"]), POSTGRES_IMAGE],
              check=True, capture_output=True)
    if options:
        return name, None
    port = procs.run(["docker", "port", name, "5432/tcp"], check=True, capture_output=True,
                     text=True).stdout
    url = f"postgresql://postgres@127.0.0.1:{port.split(':')[-1].strip()}/postgres"
    wait_for_postgres(name, url)
    return name, url


def wait_for_postgres(name, url):
    for _ in range(60):
        time.sleep(1)
        # Ask over TCP: the image's first, temporary server only listens locally.
        if procs.run(["psql", "-d", url, "-c", "SELECT 1"], capture_output=True).returncode == 0:
            return
    remove_container(name)
    raise TimeoutError("Postgres did not start")


def remove_container(name):
    # A stop first, so Postgres removes its own socket.
    procs.run(["docker", "stop", "-t", "10", name], capture_output=True)
    procs.run(["docker", "rm", "-f", "-v", name], capture_output=True)


def rehearse(args):
    if sys.platform != "linux":
        raise SystemExit("the rehearsal needs Linux with Xvfb")
    missing = [t for t in ("Xvfb", "xkbcomp", "xauth", "unshare", "dbus-run-session",
                                "docker", "psql", "openssl")
               if not shutil.which(t)]
    if missing or not args.app.is_file():
        raise SystemExit(f"missing: {', '.join(missing) or args.app}. See the README.")
    args.app = args.app.resolve()
    session = (args.session or harness.RUST / "target/checkpoint_b-rehearsal"
               / time.strftime("%Y%m%dT%H%M%S")).resolve()
    session.mkdir(parents=True)
    # A terminated driver still has to stop its children and container.
    signal.signal(signal.SIGTERM, lambda *_: sys.exit("terminated"))
    container, url = start_postgres()
    env = dict(os.environ, AULORA_CB_POSTGRES=url, LP_NUM_THREADS="2")
    rehearsal = Rehearsal(args, session, env)
    try:
        expected = getattr(rehearsal, args.scenario)()
        rehearsal.check_state(expected)
        rehearsal.check_refused()
        rehearsal.say("driver", f"REHEARSAL COMPLETE, output in {session}")
        return 0
    finally:
        rehearsal.stop()
        remove_container(container)
