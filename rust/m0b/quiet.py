"""Reproducible Linux quiet-host diagnostic setup."""
import json
import os
import secrets
import subprocess
import time
from pathlib import Path

PINNED = {"sample_seconds": 5, "limit_busy_cpus": 1.2, "timeout_seconds": 160,
          "client_cpus": "0,1", "sampler": "client CPU tick fractions",
          "docker_gomaxprocs": 1, "xvfb": "private mount namespace"}
SETUP = PINNED | {"max_load_per_cpu": 0.5}


class HostBusy(RuntimeError):
    """Whole-host load vetoed admission before the clients started."""


def cpu_ticks():
    # Derive both numerator and denominator from each CPU's own row.
    # guest and guest_nice are already included in user and nice.
    names = ["cpu" + cpu for cpu in SETUP["client_cpus"].split(",")]
    rows = {}
    for line in Path("/proc/stat").read_text().splitlines():
        name, *values = line.split()
        if name in names:
            ticks = list(map(int, values[:8]))
            idle = ticks[3] + ticks[4]
            rows[name] = (sum(ticks) - idle, idle)
    return [rows[name] for name in names]


def busy_cpus(before, after):
    busy = 0.0
    for (a, idle_a), (b, idle_b) in zip(before, after, strict=True):
        # Linux iowait accounting can go backwards. Never credit negative idle.
        active = b - a
        total = active + max(0, idle_b - idle_a)
        if active < 0 or total <= 0:
            raise ValueError("invalid CPU tick delta")
        busy += active / total
    return busy


def cpu_capacity(root=Path("/sys/fs/cgroup"), membership=Path("/proc/self/cgroup")):
    # Affinity includes cpusets. The tightest ancestor quota also applies
    # when this process's cgroup has an unlimited cpu.max.
    capacity = len(os.sched_getaffinity(0))
    group = next((s[3:] for s in membership.read_text().splitlines() if s.startswith("0::")), "/")
    directory = root / group.lstrip("/")
    while directory.is_relative_to(root):
        limit = directory / "cpu.max"
        if limit.is_file():
            quota, period = limit.read_text().split()
            if quota != "max":
                capacity = min(capacity, int(quota) / int(period))
        directory = directory.parent
    return capacity


def quiet_window(out):
    samples = []
    loads = []
    cpus = cpu_capacity()
    config = SETUP | {"host_cpus": cpus, "load1": loads}
    start = time.monotonic()
    deadline = start + SETUP["timeout_seconds"]
    sampled = 0
    while time.monotonic() + SETUP["sample_seconds"] <= deadline:
        before = cpu_ticks()
        time.sleep(SETUP["sample_seconds"])
        busy = busy_cpus(before, cpu_ticks())
        end = time.monotonic()
        if end > deadline:
            break
        sampled = end - start
        samples.append(busy)
        load = os.getloadavg()[0]
        loads.append(load)
        print(f"Client CPUs busy {busy}, host load {load} on {cpus} CPUs", flush=True)
        gate = config | {"samples": samples, "elapsed": sampled}
        (out / "gate.json").write_text(json.dumps(gate, indent=2) + "\n")
        if busy <= SETUP["limit_busy_cpus"] and load <= cpus * SETUP["max_load_per_cpu"]:
            return config | {"busy_cpus": busy}
    time.sleep(max(0, deadline - time.monotonic()))
    gate = config | {"samples": samples, "sampled": sampled, "elapsed": time.monotonic() - start}
    (out / "gate.json").write_text(json.dumps(gate, indent=2) + "\n")
    if loads and loads[-1] > cpus * SETUP["max_load_per_cpu"]:
        raise HostBusy("whole-host load exceeds admission limit after 160 s")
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
