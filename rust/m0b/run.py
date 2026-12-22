"""Run from rust/ against a fresh disposable database."""
import argparse
import asyncio
import json
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import time
from contextlib import ExitStack, contextmanager
from pathlib import Path

from access import policy_checks
from attempts import fresh, selection, series
from backend import monitoring
from fixture import fixture
from observer import observe
from provenance import BINARIES, build_manifest, clean_revision, record
from proxy import ORIGIN, ingress, require
from quiet import displays, docker_client, quiet_window
from reduce import TAGS, ViewportOverflow, calibrate, direction, display_joins, records, report, samples, write
from seed import ready, seed, sql


def verify_database(ids, proxy, out):
    rows = sql("SELECT operation,body,seq FROM messages ORDER BY seq")
    require(rows == [f"{key}|{key}|{proxy.committed[key]}" for key in ids], "wrong rows")
    counts = sql("SELECT count(*), count(DISTINCT operation), (SELECT count(*) FROM receipts), "
                 "(SELECT count(*) FROM events) FROM messages")
    require(counts == ["1000|1000|1000|1000"], "bad counts")
    write(out / "database.csv", (r.split("|") for r in rows))
    return {"rows": len(rows), "operations": len(set(rows))}


def launch(stack, args, **options):
    process = subprocess.Popen(args, start_new_session=True, **options)

    def cleanup():
        if process.poll() is None:
            os.killpg(process.pid, signal.SIGTERM)
        process.wait(timeout=10)

    stack.callback(cleanup)
    return process


def docker(*args):
    binary = shutil.which("docker")
    require(binary, "Docker unavailable")
    with ExitStack() as stack:
        process = launch(stack, docker_client([binary, *args]), stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        result = process.communicate(timeout=20)
        require(process.returncode == 0, f"Docker {args[0]} failed")
        return result


def desktop(stack, tmp, name, index, token):
    env = dict(os.environ, M0B_ORIGIN=ORIGIN, M0B_MEMBER=name, M0B_TOKEN=token, M0B_CA=str(tmp / "cert.pem"),
               M0B_STATE=str(tmp), M0B_MEASURE="1", M0B_XVFB="1", LP_NUM_THREADS="2")
    env.pop("M0B_START", None)
    if index == 0:
        env["M0B_START"] = str(tmp / "start")
    env.pop("WAYLAND_DISPLAY", None)
    args = ["dbus-run-session", "--", BINARIES["aulora-desktop"]]
    if "M0B_DISPLAYS" in env:
        env["DISPLAY"] = env["M0B_DISPLAYS"].split(",")[index]
    else:
        args = ["xvfb-run", "-a", "-n", str(121 + index), "-s", "-screen 0 1440x1800x24", *args]
    path = tmp / name
    log = stack.enter_context(path.open("wb"))
    launch(stack, args, env=env, stderr=log)
    return path


async def wait_for(predicate, seconds, sender):
    async with asyncio.timeout(seconds):
        while not predicate():
            if "driver-error," in sender.read_text():
                raise RuntimeError("workload driver failed, see sender trace")
            await asyncio.sleep(.2)


def sanitize(path, out):
    lines = [s for s in path.read_text().splitlines() if s.split(",")[0] in TAGS]
    (out / f"{path.name}.csv").write_text("\n".join(lines) + "\n")


def missing_screens(path, ids):
    log = records(path, live=True)
    missing = ids - display_joins(log, True).keys()
    if not missing:
        return {}
    # Restrict diagnostics to synthetic IDs. A visible marker is emitted by
    # the row's paint callback, independently of Xvfb screen sampling.
    painted = {key: frame for _, _, frame, key in log["visible"] if key in missing}
    inserted = {row[0] for row in log["insert"]}
    return {key: painted.get(key, "unpainted" if key in inserted else "not inserted")
            for key in sorted(missing)}


async def drain_screens(paths, ids, seconds=8):
    pending = {}
    try:
        async with asyncio.timeout(seconds):
            while True:
                pending = {p.name: missing_screens(p, ids) for p in paths}
                if not any(pending.values()):
                    return
                await asyncio.sleep(.1)
    except TimeoutError as error:
        for name, rows in pending.items():
            skipped = [key for key, status in rows.items() if status == "unpainted"]
            if skipped:
                raise ViewportOverflow(f"invalid environment, {name} unpainted IDs {skipped[:10]}") from error
        sample = {name: list(rows.items())[:10] for name, rows in pending.items()}
        raise TimeoutError(f"Missing screen joins (last visible frame per ID) {sample}") from error


async def exercise(paths, tmp, proxy, observer, out):
    await observer.denied("before")
    await wait_for(lambda: all("ready,0" in p.read_text() and "probe,4,7," in p.read_text()
                               for p in paths), 25, paths[0])
    samples(observer.probes)
    calibrate(*map(records, paths))
    (tmp / "start").touch()
    await wait_for(lambda: len(proxy.committed) >= 500, 65, paths[0])
    await observer.denied("during")
    await wait_for(lambda: all(p.read_text().count("delivery,") >= 1000 for p in paths)
                   and paths[0].read_text().count("ack,") >= 1000, 70, paths[0])
    await observer.denied("after")
    # Delivery and Ack come from the sync worker, ahead of GPUI paint.
    # Leave the final probe bursts after the last presentation for correct().
    await drain_screens(paths, set(fixture()))
    await observer.finish(out)
    for path in paths:
        sanitize(path, out)
    return {"denials": len(observer.log), "unauthorized_deliveries": 0, "attempts": proxy.verify(),
            "dropped": len(proxy.dropped)}


def check_commits(path, ids, proxy, out):
    commits = path.read_text().splitlines()
    require(commits == [f"commit,{key},{proxy.committed[key]}" for key in ids], "commit mismatch")
    write(out / "commits.csv", (r.split(",") for r in commits))


async def provision(tmp, stack, diagnostic=False):
    cert, key = tmp / "cert.pem", tmp / "key.pem"
    await asyncio.to_thread(subprocess.run, ["openssl", "req", "-newkey", "rsa:2048", "-nodes", "-x509", "-days", "1",
                    "-subj", "/CN=localhost", "-addext", "subjectAltName=IP:127.0.0.1",
                    "-addext", "basicConstraints=critical,CA:FALSE",
                    "-keyout", key, "-out", cert], check=True, stderr=subprocess.DEVNULL)
    require(sql("SELECT to_regclass('messages') IS NULL") == ["t"], "use a fresh database")
    commits = subprocess.PIPE if diagnostic else stack.enter_context((tmp / "server").open("wb"))
    server = launch(stack, [BINARIES["aulora-server"]], stderr=commits, env=dict(os.environ, M0B_MEASURE="1"))
    if diagnostic:
        return cert, key, server
    await ready(server)
    return cert, key, seed()


async def run(tmp, stack, out, sender, manifest):
    cert, key, server = await provision(tmp, stack, diagnostic=True)
    async with monitoring(server, tmp, out, docker):
        await ready(server)
        await capture(tmp, stack, out, sender, cert, key)
    record(out, manifest)


async def capture(tmp, stack, out, sender, cert, key):
    ids = fixture()
    tokens = seed()
    launch(stack, [sys.executable, "-B", "m0b/local_clock.py"])
    log = stack.enter_context((out / "proxy.csv").open("w"))
    async with ingress(ids, log, cert, key) as proxy:
        paths = [desktop(stack, tmp, name, i, tokens[name]) for i, name in enumerate(direction(sender))]
        async with observe(ORIGIN, cert, tokens["observer"]) as observer:
            try:
                counts = await exercise(paths, tmp, proxy, observer, out)
            finally:
                write(out / "observer.csv", observer.log)
                write(out / "observer-probes.csv", observer.probes)
        check_commits(tmp / "server", ids, proxy, out)
        counts.update(verify_database(ids, proxy, out))
        counts.update(report(out, True, sender))
        await policy_checks(cert, sql, tokens["theo"], sender)
        summary = json.dumps(counts, indent=2)
        (out / "report.json").write_text(summary + "\n")
        print(summary)


def reference(forward, reverse, sender):
    require(forward.resolve() != reverse.resolve(), "two independent captures required")
    for out in (forward, reverse):
        (out / "report.json").unlink(missing_ok=True)
    pair = [reduce_run(out, name) for out, name in zip((forward, reverse), direction(sender))]
    for out, counts in zip((forward, reverse), pair):
        summary = json.dumps(counts, indent=2)
        (out / "report.json").write_text(summary + "\n")
        print(summary)


def reduce_run(out, sender):
    counts = json.loads((out / "host.json").read_text())
    require(counts == {"attempts": 1100, "dropped": 100, "rows": 1000, "operations": 1000},
            "incomplete Host capture")
    for name in direction(sender):
        sanitize(out / name, out)
    counts.update(report(out, False, sender))
    counts.update(denials=6, unauthorized_deliveries=0)
    return counts


def native(binary, sender):
    env = dict(os.environ, M0B_MEASURE="1")
    env.pop("M0B_XVFB", None)
    require(env["M0B_MEMBER"] in direction(sender), "wrong subscriber")
    if env["M0B_MEMBER"] == sender:
        require(not Path(env["M0B_START"]).exists(), "stale start flag")
    else:
        env.pop("M0B_START", None)
    subprocess.run([binary.resolve(strict=True)], env=env, check=True)


@contextmanager
def isolated_display(timeout=180):
    # The Linux GPUI test process holds a shared lock on this same directory.
    # Wait before touching any output or starting the diagnostic clocks.
    import fcntl

    directory = Path(__file__).resolve().parents[1] / "crates/ui-gpui"
    descriptor = os.open(directory, os.O_RDONLY | os.O_DIRECTORY)
    try:
        deadline = time.monotonic() + timeout
        while True:
            try:
                fcntl.flock(descriptor, fcntl.LOCK_EX | fcntl.LOCK_NB)
                break
            except BlockingIOError as error:
                if time.monotonic() >= deadline:
                    raise TimeoutError(
                        f"GPUI lock timed out after {timeout}s. Stop aulora-ui-gpui tests "
                        "or another m0b/run.py in this checkout."
                    ) from error
                time.sleep(.1)
        yield
    finally:
        os.close(descriptor)


def phase(name):
    """Tell the operator which phase starts, before it starts. The operator
    log records the last phase of each attempt, apart from its record."""
    print(f"M0B phase {name}", flush=True)


@isolated_display()
def diagnostic(sender, quiet=False):
    root = series(clean_revision(), sender)
    output = fresh(root)
    print(f"Attempt directory {output}", flush=True)
    try:
        phase("setup")
        manifest = build_manifest(output)
        with tempfile.TemporaryDirectory() as directory, ExitStack() as resources:
            try:
                if quiet:
                    displays(resources, Path(directory), launch)
                    phase("gate")
                    manifest["environment"] = quiet_window(output)
                phase("capture")
                asyncio.run(run(Path(directory), resources, output, sender, manifest))
            except Exception:
                for member in ("mira", "theo"):
                    raw = Path(directory) / member
                    if raw.exists():
                        sanitize(raw, output)
                raise
    except Exception as error:
        print(f"M0B failure {type(error).__name__}", flush=True)
        (output / "failure.txt").write_text(type(error).__name__ + "\n")
        raise
    finally:
        print(json.dumps(selection(root)))


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--reference", type=Path, nargs=2, metavar=("FORWARD", "REVERSE"))
    mode.add_argument("--native", type=Path, metavar="INSTRUMENTED_DESKTOP")
    mode.add_argument("--diagnostic", action="store_true", help="local Xvfb only (default)")
    parser.add_argument("--sender", choices=["mira", "theo"], default="mira")
    parser.add_argument("--quiet-host", action="store_true")
    args = parser.parse_args()
    if args.native:
        native(args.native, args.sender)
    elif args.reference:
        reference(*args.reference, args.sender)
    else:
        diagnostic(args.sender, args.quiet_host)
