"""Watches how much memory and processor each container of the installation takes,
from outside, until it is told to stop. Then it writes a table and what was lost.

    measure.py <table> [<file with the name of the present step>]

Containers that start later count too: `auloractl backup` runs in one of its own. Memory is
what the kernel can't give back by itself: that of processes, files in a tmpfs, and its own.
What it only keeps of files on a disk stands beside it."""
import json
import pathlib
import signal
import subprocess
import sys
import time

LABEL = "com.docker.compose.service"
MIB = 2**20
running = True


def end(*_):
    global running
    running = False


def docker(*args, check=True):
    return subprocess.run(["docker", *args], capture_output=True, text=True, check=check).stdout


def numbers(path):
    lines = (line.split() for line in path.read_text().splitlines())
    return {line[0]: int(line[1]) for line in lines if len(line) == 2 and line[1].isdigit()}


def held(memory):
    """Bytes of a memory.stat, by who has them. Older kernels don't name their own as one."""
    own = memory.get("kernel", memory.get("slab", 0) + memory.get("kernel_stack", 0))
    own = max(0, own - memory.get("slab_reclaimable", 0)) + memory.get("sock", 0)
    return {"processes": memory["anon"], "tmpfs": memory.get("shmem", 0), "kernel": own}


class Container:
    def __init__(self, facts):
        self.service = facts["Config"]["Labels"][LABEL]
        self.limit = facts["HostConfig"]["Memory"]
        self.place = pathlib.Path(f"/sys/fs/cgroup/system.slice/docker-{facts['Id']}.scope")
        self.parts, self.cache, self.during = {}, 0, ""
        self.processor, self.last, self.killed = 0.0, None, 0

    @property
    def memory(self):
        return sum(self.parts.values())

    def look(self, step):
        try:
            memory = numbers(self.place / "memory.stat")
            used = numbers(self.place / "cpu.stat")["usage_usec"]
            self.killed = max(self.killed, numbers(self.place / "memory.events")["oom_kill"])
        except OSError:
            return  # It ended. The restarts are asked for at the end.
        parts = held(memory)
        if sum(parts.values()) > self.memory:
            self.parts, self.during = parts, step
            self.cache = max(0, memory.get("file", 0) - parts["tmpfs"])
        now = time.monotonic()
        if self.last is None:
            self.last = (now, used)
        elif now - self.last[0] >= 2:
            before, spent = self.last
            self.processor = max(self.processor, (used - spent) / 1e6 / (now - before))
            self.last = (now, used)


def find(seen):
    new = set(docker("ps", "--no-trunc", "-q", "--filter", f"label={LABEL}").split()) - set(seen)
    for one in new:
        # A short one can be gone already, and then there is nothing to read.
        for facts in json.loads(docker("inspect", one, check=False) or "[]"):
            seen[one] = Container(facts)


def table(seen):
    lines = ["| Service | Limit | Highest | Of the limit | Processes, tmpfs, kernel | Files kept beside it | During "
             "| Processors at most |",
             "| --- | ---: | ---: | ---: | ---: | ---: | --- | ---: |"]
    services = {}
    for one in seen.values():
        services.setdefault(one.service, []).append(one)
    for name, all in sorted(services.items()):
        # One that was started again, or for one command, has a limit of its own each time.
        most = max(all, key=lambda one: one.memory)
        share = f"{most.memory / most.limit:.0%}" if most.limit else "none"
        parts = " + ".join(f"{part / MIB:.0f}" for part in most.parts.values()) or "nothing seen"
        lines.append(
            f"| {name} | {most.limit / MIB:.0f} MB | {most.memory / MIB:.0f} MB | {share} | {parts} MB "
            f"| {most.cache / MIB:.0f} MB | {most.during} | {max(one.processor for one in all):.1f} |")
    return "\n".join(lines) + "\n"


def main(out, step=None):
    signal.signal(signal.SIGTERM, end)
    seen = {}
    find(seen)
    print("watching", flush=True)
    looked = time.monotonic()
    while running:
        if time.monotonic() - looked >= 1:
            find(seen)
            looked = time.monotonic()
        try:
            now = pathlib.Path(step).read_text().strip() if step else ""
        except OSError:
            now = ""
        for one in list(seen.values()):
            one.look(now)
        time.sleep(0.1)
    pathlib.Path(out).write_text(table(seen))
    lost = sorted({one.service for one in seen.values() if one.killed})
    sys.exit(f"these lost processes to their limit: {', '.join(lost)}" if lost else None)


if __name__ == "__main__":
    main(*sys.argv[1:])
