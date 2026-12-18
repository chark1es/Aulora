"""Reproducible Linux quiet-host diagnostic setup."""
import json
import os
import secrets
import subprocess
import time
from pathlib import Path

SETUP = {"sample_seconds": 5, "limit_busy_cpus": 1.2, "timeout_seconds": 160,
         "client_cpus": "0,1", "docker_gomaxprocs": 1, "xvfb": "private mount namespace"}


def busy_ticks():
    values = Path("/proc/stat").read_text().splitlines()[0].split()
    # Guest time is already in user/nice. Idle and iowait aren't executing.
    return sum(int(values[i]) for i in (1, 2, 3, 6, 7, 8))


def quiet_window(out):
    samples = []
    start = time.monotonic()
    sampled = 0
    while time.monotonic() - start + SETUP["sample_seconds"] <= SETUP["timeout_seconds"]:
        before = busy_ticks()
        stamp = time.monotonic()
        time.sleep(SETUP["sample_seconds"])
        busy = (busy_ticks() - before) / os.sysconf("SC_CLK_TCK") / (time.monotonic() - stamp)
        print(f"Host busy CPUs {busy}", flush=True)
        samples.append(busy)
        sampled = time.monotonic() - start
        gate = SETUP | {"samples": samples, "elapsed": sampled}
        (out / "gate.json").write_text(json.dumps(gate, indent=2) + "\n")
        if busy <= SETUP["limit_busy_cpus"] and gate["elapsed"] <= SETUP["timeout_seconds"]:
            return SETUP | {"busy_cpus": busy}
    # A descheduled writer can cross the deadline after the final sample.
    # Keep that sample's timestamp separate from the actual timeout.
    gate = SETUP | {"samples": samples, "sampled": sampled, "elapsed": time.monotonic() - start}
    (out / "gate.json").write_text(json.dumps(gate, indent=2) + "\n")
    raise TimeoutError("quiet-host gate")


def docker_client(args):
    if os.environ.get("M0B_QUIET") != "1":
        return args
    prefix = ["taskset", "-c", SETUP["client_cpus"]]
    prefix.extend(["env", f"GOMAXPROCS={SETUP['docker_gomaxprocs']}"])
    return prefix + args


def displays(stack, tmp, launch):
    os.environ["M0B_QUIET"] = "1"
    os.environ["XAUTHORITY"] = str(tmp / "authority")
    (tmp / "authority").touch(mode=0o600)
    names = [":267", ":268"]
    for name in names:
        subprocess.run(["xauth", "add", name, ".", secrets.token_hex(16)], check=True)
        work = tmp / name
        work.mkdir()
        process = launch(stack, ["unshare", "-Urm", "bash", "m0b/xvfb.sh", work, name])
        for _ in range(100):
            if (work / "sockets" / f"X{name[1:]}").is_socket():
                break
            try:
                process.wait(timeout=.05)
            except subprocess.TimeoutExpired:
                continue
            raise RuntimeError("Xvfb exited")
        else:
            raise TimeoutError("Xvfb startup")
    os.environ["M0B_DISPLAYS"] = ",".join(names)
