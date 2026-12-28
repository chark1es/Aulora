"""Watches how much memory and processor each container of the installation takes,
from outside, until it is told to stop. Then it writes a table and what was lost."""
import json
import pathlib
import signal
import subprocess
import sys
import time

running = True


def end(*_):
    global running
    running = False


def docker(*args):
    return subprocess.run(["docker", *args], capture_output=True, text=True, check=True).stdout


def numbers(path):
    lines = (line.split() for line in path.read_text().splitlines())
    return {line[0]: int(line[1]) for line in lines if len(line) == 2 and line[1].isdigit()}


def main(out):
    signal.signal(signal.SIGTERM, end)
    label = "com.docker.compose.service"
    ids = docker("ps", "--no-trunc", "-q", "--filter", f"label={label}").split()
    seen = {}
    for one in ids:
        facts = json.loads(docker("inspect", one))[0]
        place = pathlib.Path(f"/sys/fs/cgroup/system.slice/docker-{one}.scope")
        seen[facts["Config"]["Labels"][label]] = {
            "place": place, "limit": facts["HostConfig"]["Memory"], "memory": 0, "processor": 0.0,
            "last": None, "killed": 0,
        }
    print("watching", flush=True)
    while running:
        for service in seen.values():
            try:
                memory = numbers(service["place"] / "memory.stat")
                used = numbers(service["place"] / "cpu.stat")["usage_usec"]
                service["killed"] = numbers(service["place"] / "memory.events")["oom_kill"]
            except OSError:
                continue  # It ended. The restarts are asked for at the end.
            service["memory"] = max(service["memory"], memory["anon"] + memory["shmem"])
            now = time.monotonic()
            if service["last"] is None:
                service["last"] = (now, used)
            elif now - service["last"][0] >= 2:
                before, spent = service["last"]
                share = (used - spent) / 1e6 / (now - before)
                service["processor"] = max(service["processor"], share)
                service["last"] = (now, used)
        time.sleep(0.25)
    lines = ["| Service | Limit | Highest | Of the limit | Processors at most |",
             "| --- | ---: | ---: | ---: | ---: |"]
    for name, service in sorted(seen.items()):
        mib = service["memory"] / 2**20
        limit = service["limit"] / 2**20
        share = f"{mib / limit:.0%}" if limit else "none"
        lines.append(f"| {name} | {limit:.0f} MB | {mib:.0f} MB | {share} | {service['processor']:.1f} |")
    pathlib.Path(out).write_text("\n".join(lines) + "\n")
    lost = [name for name, service in seen.items() if service["killed"]]
    sys.exit(f"these lost processes to their limit: {', '.join(lost)}" if lost else None)


main(sys.argv[1])
