"""Run from rust/ against a fresh disposable database."""
import asyncio
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
from contextlib import ExitStack

from access import policy_checks
from observer import observe

from fixture import fixture
from proxy import ingress, require, ORIGIN
from reduce import TAGS, records, calibrate, report, write, samples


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


def desktop(stack, tmp, name, index, token):
    env = dict(os.environ, M0B_ORIGIN=ORIGIN, M0B_MEMBER=name, M0B_TOKEN=token, M0B_CA=str(tmp / "cert.pem"),
               M0B_STATE=str(tmp), M0B_MEASURE="1", M0B_XVFB="1", LP_NUM_THREADS="2")
    env.pop("M0B_START", None)
    if index == 0:
        env["M0B_START"] = str(tmp / "start")
    env.pop("WAYLAND_DISPLAY", None)
    args = ["dbus-run-session", "--", "target/debug/aulora-desktop"]
    if "M0B_DISPLAYS" in env:
        env["DISPLAY"] = env["M0B_DISPLAYS"].split(",")[index]
    else:
        args = ["xvfb-run", "-a", "-n", str(121 + index), "-s", "-screen 0 1440x900x24", *args]
    path = tmp / name
    log = stack.enter_context(path.open("wb"))
    launch(stack, args, env=env, stderr=log)
    return path


async def wait_for(predicate, seconds):
    async with asyncio.timeout(seconds):
        while not predicate():
            await asyncio.sleep(.2)


def sanitize(path, out):
    lines = [s for s in path.read_text().splitlines() if s.split(",")[0] in TAGS]
    (out / f"{path.name}.csv").write_text("\n".join(lines) + "\n")


async def exercise(paths, tmp, proxy, observer, out):
    await observer.denied("before")
    await wait_for(lambda: all("ready,0" in p.read_text() and "probe,4,7," in p.read_text()
                               for p in paths), 25)
    samples(observer.probes)
    calibrate(*map(records, paths))
    (tmp / "start").touch()
    await wait_for(lambda: len(proxy.committed) >= 500, 65)
    await observer.denied("during")
    await wait_for(lambda: all(p.read_text().count("delivery,") >= 1000 for p in paths)
                   and paths[0].read_text().count("ack,") >= 1000, 70)
    await observer.denied("after")
    await observer.finish(out)
    for path in paths:
        sanitize(path, out)
    return {"denials": len(observer.log), "unauthorized_deliveries": 0, "attempts": proxy.verify(),
            "dropped": len(proxy.dropped)}


def check_commits(path, ids, proxy, out):
    commits = path.read_text().splitlines()
    require(commits == [f"commit,{key},{proxy.committed[key]}" for key in ids], "commit mismatch")
    write(out / "commits.csv", (r.split(",") for r in commits))


async def provision(tmp, stack):
    cert, key = tmp / "cert.pem", tmp / "key.pem"
    subprocess.run(["openssl", "req", "-newkey", "rsa:2048", "-nodes", "-x509", "-days", "1",
                    "-subj", "/CN=localhost", "-addext", "subjectAltName=IP:127.0.0.1",
                    "-addext", "basicConstraints=critical,CA:FALSE",
                    "-keyout", key, "-out", cert], check=True, stderr=subprocess.DEVNULL)
    require(sql("SELECT to_regclass('messages') IS NULL") == ["t"], "use a fresh database")
    commits = stack.enter_context((tmp / "server").open("wb"))
    server = launch(stack, ["target/debug/aulora-server"], stderr=commits, env=dict(os.environ,M0B_MEASURE="1"))
    await ready(server)
    return cert, key, seed()


async def run(tmp, stack, out):
    ids = fixture()
    cert, key, tokens = await provision(tmp, stack)
    launch(stack, [sys.executable, "-B", "m0b/local_clock.py"])
    log = stack.enter_context((out / "proxy.csv").open("w"))
    async with ingress(ids, log, cert, key) as proxy:
        paths = [desktop(stack, tmp, name, i, tokens[name]) for i, name in enumerate(("mira", "theo"))]
        async with observe(ORIGIN, cert, tokens["observer"]) as observer:
            counts = await exercise(paths, tmp, proxy, observer, out)
        check_commits(tmp / "server", ids, proxy, out)
        counts.update(verify_database(ids, proxy, out))
        counts.update(report(out, True))
        await policy_checks(cert, sql, tokens["theo"])
        summary = json.dumps(counts, indent=2)
        (out / "report.json").write_text(summary + "\n")
        print(summary)


if __name__ == "__main__":
    output = Path("target/m0b")
    output.mkdir(exist_ok=True)
    for name in ("report.json", "mira.csv", "theo.csv", "latency.csv"):
        (output / name).unlink(missing_ok=True)
    with tempfile.TemporaryDirectory() as directory, ExitStack() as resources:
        try:
            asyncio.run(run(Path(directory), resources, output))
        except Exception:
            for member in ("mira", "theo"):
                raw = Path(directory) / member
                if raw.exists() and not (output / f"{member}.csv").exists():
                    sanitize(raw, output)
                    print(f"Failed capture saved for {member}")
            raise
