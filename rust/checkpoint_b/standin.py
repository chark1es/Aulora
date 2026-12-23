"""TEST ONLY. The real `host` and `join` with a stand-in desktop on one machine.

    python -B -m checkpoint_b.standin drive

This module is the only seam: it replaces preflight and a few constants from
outside, then runs the ordinary commands. `python -m checkpoint_b` never imports
it, so no documented command can reach it. Everything it produces is labelled
STANDIN and is not evidence.
"""
import json
import os
import shutil
import signal
import subprocess
import sys
import time
from pathlib import Path

from . import __main__ as cli
from . import agent, coordinator, export, harness, machine, schedule
from .rehearsal import BIND, Rehearsal, remove_container, start_postgres

NOTE = "STAND-IN desktop: test software with made-up presentation records. Never evidence.\n"
SLOW_SECONDS = 90
FAULTS = {"mac-windows-r1": "trailing", "windows-linux-r1": "missing", "linux-mac-r1": "slow"}


def fake_record():
    return {"facts": {"os": "stand-in"}, "checks": {"hardware": "skipped, stand-in"},
            "substitutions": [NOTE.strip()], "front_readable": False}


class SlowCapture:
    """Processing that takes longer than the old limit and the heartbeat."""

    def start(self):
        pass

    def finish(self, _):
        time.sleep(SLOW_SECONDS)
        return "stand-in slow processing"

    def abort(self):
        pass


def capture(context, directory):
    run = directory.name.rsplit("-a", 1)[0]
    slow = json.loads(os.environ.get("STANDIN_FAULTS", "{}")).get(run) == "slow"
    return SlowCapture() if slow else None


def host_preflight(args):
    machine.server_build()
    return fake_record()


def labelled_open(original):
    def open_session(session):
        original(session)
        (session.base / "STANDIN.txt").write_text(NOTE)

    return open_session


def seam():
    """Everything the stand-in changes about the real commands."""
    machine.check_bind = lambda address, rehearsal: None
    machine.host_preflight = host_preflight
    machine.desktop_preflight = lambda slot, host, app, manifest: fake_record()
    agent.Context.capture = capture
    harness.dirty = lambda: ""
    coordinator.Session.open = labelled_open(coordinator.Session.open)
    pair = schedule.schedule_runs()[:2]
    schedule.schedule_runs = lambda: list(pair)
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

    def start_host(self, directory, *extra):
        self.spawn("host", ["host", "--bind", BIND, "--session", str(directory), *extra])

    def start_agent(self, slot):
        return self.spawn(slot, ["join", "--host", BIND, "--slot", slot, "--app",
                                 str(self.args.app), "--session",
                                 str(self.session / self.agents / slot)])

    def answer(self, line):
        if "[yes/no]" in line:
            reply = "no" if "Another practice tour" in line else "yes"
            self.say("driver", f"answering {reply}")
            self.processes["host"].type(reply)

    def results(self, directory):
        found = {}
        for path in sorted(directory.glob("runs/*/verdict.json")):
            verdict = json.loads(path.read_text())
            found[verdict["attempt"]] = verdict
        return found

    def practice(self):
        """Practice tour with the three faults items 1 and 2 are about."""
        self.agents = "practice-agents"
        self.env["STANDIN_FAULTS"] = json.dumps(FAULTS)
        directory = Path(self.env["STANDIN_PRACTICE"])
        self.start_host(directory, "--practice")
        self.expect(self.host_exit(1500) == 0, "the practice tour exits cleanly")
        (tour,) = directory.glob("tour-*")
        found = self.results(tour)
        expected = {"mac-windows-r1-a1": ("invalid", "the runner stopped the app"),
                    "windows-linux-r1-a1": ("failed", "missing or ambiguous presentation"),
                    "linux-mac-r1-a1": ("passed", None)}
        for attempt, (status, reason) in expected.items():
            verdict = found[attempt]
            self.expect(verdict["status"] == status and (reason or "") in (verdict["reason"] or ""),
                        f"{attempt} {verdict['status']}: {verdict['reason']}")
        slow = found["linux-mac-r1-a1"]["seconds"]
        self.expect(slow > 100 + SLOW_SECONDS, f"the slow log was waited for ({slow}s)")
        self.refused([tour / "runs/linux-mac-r1-a1"] * 2, "practice")

    def pair(self):
        """A real-mode pair: publish with run.py --reference, then export."""
        self.agents = "agents"
        self.env.pop("STANDIN_FAULTS", None)
        directory = self.session / "host"
        self.start_host(directory)
        self.expect(self.host_exit(900) == 0, "both directions pass and publish")
        runs = [directory / "runs" / name for name in
                ("mac-windows-r1-a1", "windows-mac-r1-a1")]
        for run in runs:
            self.expect((run / "report.json").is_file(), f"run.py --reference published {run.name}")
            verdict = json.loads((run / "verdict.json").read_text())
            self.expect(not verdict["reference_evidence"], f"{run.name} is not reference evidence")
            self.say("driver", f"p95 {verdict['p95_ms_including_error']} ms, "
                               f"foreground {verdict['foreground']}")
        self.export_step(directory)
        for run in directory.glob("runs/*"):
            (run / "host.json").rename(run / "standin-host.json")
        self.refused(runs, "stand-in")

    def export_step(self, directory):
        out = self.session / "exported"
        refusal = subprocess.run(
            [sys.executable, "-B", "-m", "checkpoint_b", "export", "--session", str(directory),
             "--out", str(out)], cwd=harness.RUST, capture_output=True, text=True)
        self.expect(refusal.returncode != 0, f"the documented export refuses: {refusal.stderr.strip()}")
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
        result = subprocess.run(
            [sys.executable, "-B", "m0b/run.py", "--reference", *map(str, copies)],
            cwd=harness.RUST, capture_output=True, text=True)
        self.expect(result.returncode != 0 and "host.json" in result.stderr,
                    f"run.py --reference refuses {kind} output")


def drive(scenario):
    session = (harness.RUST / "target/checkpoint_b-standin" /
               time.strftime("%Y%m%dT%H%M%S")).resolve()
    session.mkdir(parents=True)
    (session / "STANDIN.txt").write_text(NOTE)
    args = type("Args", (), {"scenario": "pair", "app": stand_in_app(session)})()
    # A terminated driver still has to stop its children and container.
    signal.signal(signal.SIGTERM, lambda *_: sys.exit("terminated"))
    container, url = start_postgres()
    env = dict(os.environ, AULORA_CB_POSTGRES=url,
               STANDIN_PRACTICE=str(session / "practice"))
    driver = Standin(args, session, env)
    try:
        for name in ("practice", "pair") if scenario == "all" else (scenario,):
            getattr(driver, name)()
        driver.say("driver", f"STAND-IN COMPLETE, output in {session}")
        return 0
    finally:
        driver.stop()
        remove_container(container)


def main(argv):
    if argv[:1] == ["drive"]:
        return drive(argv[1] if argv[1:] else "all")
    seam()
    return cli.main(argv)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
