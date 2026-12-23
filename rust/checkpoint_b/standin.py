"""TEST ONLY. The real `host` and `join` with a stand-in desktop on one machine.

    python -B -m checkpoint_b.standin drive [scenario ...]

This module is the only seam: it replaces preflight and a few constants from
outside, then runs the ordinary commands. `python -m checkpoint_b` never imports
it, so no documented command can reach it. Everything it produces is labelled
STANDIN and is not evidence.

Each scenario runs in its own network namespace, so the harness's fixed ports
don't collide and several run at once. It takes about 15 minutes in all, which
keeps it local.
"""
import json
import os
import shutil
import signal
import sys
import tempfile
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from . import __main__ as cli
from . import agent, coordinator, export, harness, machine, procs, roles, schedule, services
from .rehearsal import BIND, Rehearsal, remove_container, start_postgres, wait_for_postgres

NOTE = coordinator.NOTES["standin"]
SLOW_SECONDS = 90
PARALLEL = 4
PRACTICE_FAULTS = {"mac-windows-r1": "trailing", "windows-linux-r1": "missing",
                   "linux-mac-r1": "slow"}
# name: faults on mac-windows-r1, the verdict, and what its reason must say.
SCENARIOS = {
    "duplicate": ("duplicate", "failed", "duplicate delivery"),
    "missing": ("missing", "failed", "missing or ambiguous presentation"),
    "late-burst": ("late-burst", "invalid", "no whole probe burst"),
    "120hz": ("120hz", "invalid", "60 Hz"),
    "over-limit": ("over-limit", "failed", "latency exceeded"),
    "contended-slow": ("over-limit,contended", "invalid", "contended"),
    "over-limit-trailing": ("over-limit,trailing", "failed", "latency exceeded"),
    "other-desktop": ("trailing,sender=duplicate", "failed", "duplicate delivery"),
    "crash-setup": ("crash-setup", "failed", "app crashed"),
    "crash-sending": ("crash-sending", "failed", "app crashed"),
    "crash-stop": ("crash-stop", "failed", "app crashed"),
    "reconnect": ("reconnect", "invalid", "lost"),
}


def fake_record():
    return {"kind": "standin", "facts": {"os": "stand-in"},
            "checks": {"hardware": "skipped, stand-in"}, "substitutions": [NOTE.strip()],
            "front_readable": False}


class SlowCapture:
    """Processing that takes longer than the old limit and the heartbeat."""

    def __init__(self, log):
        self.log = log

    def start(self):
        pass

    def finish(self, log_path):
        time.sleep(SLOW_SECONDS)
        return log_path.read_bytes()

    def artifacts(self):
        return {}

    def abort(self):
        pass


def wanted(directory_name):
    run = directory_name.rsplit("-a", 1)[0]
    return json.loads(os.environ.get("STANDIN_FAULTS", "{}")).get(run, "")


def capture(context, directory):
    return SlowCapture(directory) if "slow" in wanted(directory.name) else None


def reconnecting(reports):
    """Drop the Host connection once, mid-run. The agent comes straight back."""
    dropped = set()

    async def report(desktop):
        await reports(desktop)
        if ("reconnect" in wanted(desktop.directory.name) and desktop.message["role"] == "receiver"
                and desktop.watch and desktop.watch.delivered > 100 and not dropped):
            dropped.add(desktop)
            await desktop.context.link.socket.close()

    return report


def labelled_open(original):
    def open_session(session):
        original(session)
        (session.base / "STANDIN.txt").write_text(NOTE)

    return open_session


def host_preflight(args):
    return fake_record()


def seam(runs):
    """Everything the stand-in changes about the real commands."""
    machine.check_bind = lambda address, rehearsal: None
    machine.host_preflight = host_preflight
    machine.desktop_preflight = lambda slot, host, app, manifest: fake_record()
    agent.Context.capture = capture
    roles.Desktop.reports = reconnecting(roles.Desktop.reports)
    harness.dirty = lambda: ""
    coordinator.session_kind = lambda args: "practice" if args.practice else "standin"
    coordinator.agent_kind = lambda kind: "standin"
    coordinator.Session.open = labelled_open(coordinator.Session.open)
    # The server locks a file beside its executable: each scenario needs its own.
    services.SERVER = Path(os.environ["STANDIN_SERVER"])
    chosen = schedule.schedule_runs()[:runs]
    coordinator.schedule_runs = schedule.schedule_runs = lambda: list(chosen)
    coordinator.HOMES["practice"] = Path(os.environ["STANDIN_PRACTICE"])


def stand_in_app(directory):
    """An executable `run.py --native` can launch."""
    path = directory / "aulora-standin"
    path.write_text(f"#!{sys.executable}\nimport runpy, sys\n"
                    f"sys.path.insert(0, {str(harness.RUST)!r})\nsys.dont_write_bytecode = True\n"
                    "runpy.run_module('checkpoint_b.standin_app', run_name='__main__')\n")
    path.chmod(0o700)
    return path


class Standin(Rehearsal):
    module = "checkpoint_b.standin"
    agents = "agents"

    def host_options(self):
        return []

    def start_agent(self, slot):
        return self.spawn(slot, ["join", "--host", BIND, "--slot", slot, "--app",
                                 str(self.args.app), "--session",
                                 str(self.session / self.agents / slot)])

    def answer(self, line):
        if "[yes/no]" in line:
            reply = "no" if "Another practice tour" in line else "yes"
            self.say("driver", f"answering {reply}")
            self.processes["host"].type(reply)

    def verdict(self, directory):
        return json.loads((directory / "verdict.json").read_text())

    def expect_verdict(self, directory, status, reason):
        found = self.verdict(directory)
        self.expect(found["status"] == status and (reason or "") in (found["reason"] or ""),
                    f"{directory.name} {found['status']}: {found['reason']}")
        self.expect(not (directory / "host.json").exists(), "no host.json is retained")
        return found

    def fault(self, name):
        """One run with one fault, through the real commands."""
        faults, status, reason = SCENARIOS[name]
        self.env.update(STANDIN_FAULTS=json.dumps({"mac-windows-r1": faults}), STANDIN_RUNS="1")
        directory = self.session / "host"
        self.start_host(directory=directory)
        self.wait_for("RESULT mac-windows-r1-a1", 600)
        self.host_exit(120)
        found = self.expect_verdict(directory / "runs/mac-windows-r1-a1", status, reason)
        self.say("driver", f"faults {found['faults']} unusable {found['unusable']} "
                           f"p95 {found['p95_ms_including_error']}")

    def practice(self):
        """A practice tour: a trailing frame, a lost one and a slow log."""
        self.agents = "practice-agents"
        self.env["STANDIN_FAULTS"] = json.dumps(PRACTICE_FAULTS)
        directory = Path(self.env["STANDIN_PRACTICE"])
        self.start_host("--practice", directory=directory)
        self.expect(self.host_exit(1500) == 0, "the practice tour exits cleanly")
        (tour,) = directory.glob("tour-*")
        runs = tour / "runs"
        self.expect_verdict(runs / "mac-windows-r1-a1", "invalid", "the runner stopped the app")
        self.expect_verdict(runs / "windows-linux-r1-a1", "failed", "missing or ambiguous")
        slow = self.expect_verdict(runs / "linux-mac-r1-a1", "passed", None)["seconds"]
        self.expect(slow > 100 + SLOW_SECONDS, f"the slow log was waited for ({slow}s)")
        self.refused([runs / "linux-mac-r1-a1"] * 2, "practice")

    def pair(self):
        """A pair on the real path: publish with run.py --reference, then export."""
        directory = self.session / "host"
        self.env["STANDIN_RUNS"] = "2"
        self.start_host(directory=directory)
        self.expect(self.host_exit(900) == 0, "both directions pass and publish")
        runs = [directory / "runs" / name for name in
                ("mac-windows-r1-a1", "windows-mac-r1-a1")]
        for run in runs:
            found = self.expect_verdict(run, "passed", None)
            self.expect((run / "report.json").is_file(), f"run.py --reference published {run.name}")
            self.expect(not found["reference_evidence"], f"{run.name} is not reference evidence")
            self.say("driver", f"p95 {found['p95_ms_including_error']} ms, {found['foreground']}")
        self.export_step(directory)
        self.refused(runs, "standin")

    def export_step(self, directory):
        out = self.session / "exported"
        refusal = procs.run(
            [sys.executable, "-B", "-m", "checkpoint_b", "export", "--session", directory,
             "--out", out], cwd=harness.RUST, capture_output=True, text=True)
        self.expect(refusal.returncode != 0,
                    f"the documented export refuses: {refusal.stderr.strip()}")
        original, export.not_evidence = export.not_evidence, lambda _: None
        try:
            export.export(directory, out)
        finally:
            export.not_evidence = original
        (out / "STANDIN.txt").write_text(NOTE)
        self.expect((out / "SUBSTITUTIONS.txt").is_file() and not list(out.glob("*/mira")),
                    "export is marked and holds no raw log")

    def refused(self, directories, kind):
        copies = [shutil.copytree(path, self.session / f"refuse-{kind}-{n}")
                  for n, path in enumerate(directories)]
        result = procs.run(
            [sys.executable, "-B", "m0b/run.py", "--reference", *copies],
            cwd=harness.RUST, capture_output=True, text=True)
        self.expect(result.returncode != 0 and "host.json" in result.stderr,
                    f"run.py --reference refuses {kind} output")


def scenario(name, session):
    """One scenario, already inside its own network namespace."""
    session.mkdir(parents=True)
    (session / "STANDIN.txt").write_text(NOTE)
    args = type("Args", (), {"scenario": "pair", "app": stand_in_app(session)})()
    signal.signal(signal.SIGTERM, lambda *_: sys.exit("terminated"))
    shutil.copy2(services.SERVER, session / "aulora-server")
    env = dict(os.environ, STANDIN_PRACTICE=str(session / "practice"), STANDIN_RUNS="2",
               STANDIN_SERVER=str(session / "aulora-server"))
    driver = Standin(args, session, env)
    try:
        if name in SCENARIOS:
            driver.fault(name)
        else:
            getattr(driver, name)()
        return 0
    finally:
        driver.stop()


def isolated(name, output):
    """Start one scenario in a fresh network namespace. Returns (name, status, seconds)."""
    started = time.monotonic()
    command = ["unshare", "-Urn", "sh", "-c", 'ip link set lo up && exec "$@"', "sh",
               sys.executable, "-B", "-m", "checkpoint_b.standin", "scenario", name,
               output / name]
    with (output / f"{name}.log").open("w") as log:
        status = procs.run(command, cwd=harness.RUST, stdout=log, stderr=procs.STDOUT).returncode
    return name, status, time.monotonic() - started


def drive(names):
    output = (harness.RUST / "target/checkpoint_b-standin" /
              time.strftime("%Y%m%dT%H%M%S")).resolve()
    output.mkdir(parents=True)
    machine.server_build()
    # Postgres over a Unix socket, which every network namespace can reach.
    sockets = Path(tempfile.mkdtemp(prefix="cbpg-"))
    sockets.chmod(0o777)
    container, _ = start_postgres("--network", "none", "-v", f"{sockets}:/var/run/postgresql")
    url = f"postgresql://postgres@localhost/postgres?host={sockets}"
    try:
        wait_for_postgres(container, url)
        os.environ["AULORA_CB_POSTGRES"] = url
        with ThreadPoolExecutor(PARALLEL) as pool:
            results = list(pool.map(lambda n: isolated(n, output), names))
    finally:
        remove_container(container)
    for name, status, seconds in results:
        print(f"{'ok   ' if status == 0 else 'WRONG'} {name} ({seconds:.0f}s)")
    failed = [name for name, status, _ in results if status]
    print(f"STAND-IN {'FAILED: ' + ', '.join(failed) if failed else 'COMPLETE'}, "
          f"output in {output}")
    return 1 if failed else 0


def main(argv):
    if argv[:1] == ["drive"]:
        return drive(argv[1:] or ["practice", "pair", *SCENARIOS])
    if argv[:1] == ["scenario"]:
        return scenario(argv[1], Path(argv[2]))
    seam(int(os.environ.get("STANDIN_RUNS", "2")))
    return cli.main(argv)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
