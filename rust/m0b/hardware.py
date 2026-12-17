"""Split the same harness across the isolated reference LAN."""
import argparse
import asyncio
import json
import os
from pathlib import Path

from fixture import fixture
from observer import observe
from proxy import ingress, require
from reduce import calibrate, records, report, samples
from seed import ready
from run import check_commits, sanitize, verify_database


async def pause(message):
    await asyncio.to_thread(input, message + " Press Enter. ")


async def host(out, manual):
    await ready()
    ids = fixture()
    with (out / "proxy.csv").open("w") as log:
        async with ingress(ids, log, os.environ["M0B_CERT"], os.environ["M0B_KEY"],
                           os.environ["M0B_BIND"], manual) as proxy:
            if manual:
                await pause("Stop the manual ingress.")
                return
            await pause("Wait for 1,000 deliveries on both desktops and 1,000 sender acks.")
            counts = {"attempts": proxy.verify(), "dropped": len(proxy.dropped)}
            check_commits(out / "server.log", ids, proxy, out)
            counts.update(verify_database(ids, proxy, out))
            (out / "host.json").write_text(json.dumps(counts) + "\n")


async def observer(out):
    async with observe(os.environ["M0B_ORIGIN"], os.environ["M0B_CA"], os.environ["M0B_TOKEN"]) as peer:
        await peer.denied("before")
        while len(peer.probes) < 40:
            await asyncio.sleep(.1)
        samples(peer.probes)
        await pause("Observer calibrated. Wait until sends are underway.")
        await peer.denied("during")
        await pause("Wait until all sends and retries have drained.")
        await peer.denied("after")
        await peer.finish(out)


def reduce(out):
    counts = json.loads((out / "host.json").read_text())
    expected = [(stage, kind, "0", "Denied") for stage in ("before", "during", "after")
                for kind in ("Subscribe", "Replay")]
    replies = (out / "observer.csv").read_text().splitlines()
    require([tuple(s.split(",")[:-1]) for s in replies] == expected, "observer evidence")
    samples([s.split(",") for s in (out / "observer-probes.csv").read_text().splitlines()])
    counts.update(denials=len(replies), unauthorized_deliveries=0)
    counts.update(report(out, False))
    (out / "report.json").write_text(json.dumps(counts, indent=2) + "\n")
    print(counts)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("step", choices=["host", "manual", "observer", "calibrate", "reduce"])
    parser.add_argument("out", type=Path)
    args = parser.parse_args()
    out = args.out
    out.mkdir(parents=True, exist_ok=True)
    if args.step in ("host", "manual"):
        asyncio.run(host(out, args.step == "manual"))
    elif args.step == "observer":
        asyncio.run(observer(out))
    elif args.step == "calibrate":
        logs = [records(out / name) for name in ("mira", "theo")]
        require(all(log["ready"] == [["0"]] and not log["entry"] for log in logs), "fresh run")
        calibrate(*logs)
        print("Desktop clocks ready")
    else:
        for name in ("mira", "theo"):
            sanitize(out / name, out)
        reduce(out)


if __name__ == "__main__":
    main()
