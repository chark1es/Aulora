"""Split the same harness across the isolated reference LAN."""
import argparse
import asyncio
import json
import os
from pathlib import Path

from fixture import fixture
from observer import observe
from proxy import ingress, require
from reduce import calibrate, records, samples
from run import check_commits, reference, verify_database
from seed import ready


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


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("step", choices=["host", "manual", "observer", "calibrate", "reduce"])
    parser.add_argument("out", type=Path)
    parser.add_argument("--reverse", type=Path)
    parser.add_argument("--sender", choices=["mira", "theo"], default="mira")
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
        require(args.reverse, "supply the opposite capture with --reverse")
        reference(out, args.reverse, args.sender)


if __name__ == "__main__":
    main()
