"""Local-only raw logs. Export only synthetic IDs, timings and scheduler counters."""
import asyncio
import os
import re
import time
from contextlib import asynccontextmanager
from pathlib import Path

from seed import sql

ACTIVITY = """
SELECT pid, backend_type, state, wait_event_type, wait_event
FROM pg_stat_activity WHERE pid <> pg_backend_pid() ORDER BY pid
"""
PG_TASKS = """
for task in /proc/[0-9]*/task/[0-9]*; do
  read -r name < "$task/comm" || continue
  [ "$name" = postgres ] || continue
  read -r cpu wait rest < "$task/schedstat" || continue
  echo "${task##*/},$cpu,$wait"
done
"""


def server_tasks(pid):
    for task in Path(f"/proc/{pid}/task").iterdir():
        try:
            cpu, wait, _ = (task / "schedstat").read_text().split()
            yield f"{task.name},{cpu},{wait}"
        except FileNotFoundError:
            continue


async def sample(out, pid):
    with (out / "backend.csv").open("w") as log:
        while True:
            start = time.monotonic_ns()
            print(f"{start},clock,{time.time_ns()}", file=log)
            for row in server_tasks(pid):
                print(f"{start},server,{row}", file=log)
            log.flush()
            await asyncio.sleep(.5)


async def database(out):
    with (out / "activity.csv").open("w") as log:
        while True:
            for row in await asyncio.to_thread(sql, ACTIVITY):
                print(f"{time.monotonic_ns()},activity,{row.replace('|', ',')}", file=log)
            log.flush()
            await asyncio.sleep(.5)


async def scheduler(out, container, docker):
    with (out / "pg-tasks.csv").open("w") as log:
        while True:
            data, _ = await asyncio.to_thread(docker, "exec", container, "sh", "-c", PG_TASKS)
            rows = data.decode().splitlines()
            if not rows:
                raise RuntimeError("missing Postgres scheduler counters")
            for row in rows:
                print(f"{time.monotonic_ns()},postgres,{row}", file=log)
            log.flush()
            await asyncio.sleep(.5)


async def stderr(stream, tmp, out):
    with (tmp / "server").open("wb") as commits, (out / "server.csv").open("w") as log:
        while line := await stream.readline():
            stamp = time.monotonic_ns()
            if re.fullmatch(rb"commit,m0b-v12-[0-9]{4},[0-9]+\n", line):
                commits.write(line)
                commits.flush()
                print(stamp, line.decode().strip(), sep=",", file=log, flush=True)
            else:
                print(stamp, "stderr", sep=",", file=log, flush=True)
            with (out / "server.stderr").open("ab") as raw:
                raw.write(line)


async def pg_logs(out, container, since, docker):
    data, errors = await asyncio.to_thread(docker, "logs", "--timestamps", "--since", since, container)
    (out / "postgres.log").write_bytes(data + errors)
    with (out / "postgres.csv").open("w") as log:
        for line in (out / "postgres.log").read_text().splitlines():
            match = re.search(r"duration: ([0-9.]+) ms|checkpoint (starting|complete)|"
                              r"(still waiting|acquired).* after ([0-9.]+) ms", line)
            if match:
                print(line.split()[0], *match.groups(""), sep=",", file=log)


@asynccontextmanager
async def monitoring(server, tmp, out, docker):
    container = os.environ.get("M0B_PG_CONTAINER")
    if container and not re.fullmatch(r"[a-zA-Z0-9][a-zA-Z0-9_.-]*", container):
        raise ValueError("invalid Postgres container name")
    since = str(time.time())
    stream = asyncio.StreamReader()
    transport, _ = await asyncio.get_running_loop().connect_read_pipe(
        lambda: asyncio.StreamReaderProtocol(stream), server.stderr)
    try:
        async with asyncio.TaskGroup() as tasks:
            reader = tasks.create_task(stderr(stream, tmp, out))
            monitors = [tasks.create_task(sample(out, server.pid)), tasks.create_task(database(out))]
            if container:
                monitors.append(tasks.create_task(scheduler(out, container, docker)))
            try:
                yield
            finally:
                for monitor in monitors:
                    monitor.cancel()
                reader.cancel()
    finally:
        transport.close()
        if container:
            await pg_logs(out, container, since, docker)
