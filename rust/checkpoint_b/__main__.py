"""python -B -m checkpoint_b host|join|rehearse|export, from rust/."""
import argparse
import asyncio
import sys
from pathlib import Path

from . import harness
from .config import SLOTS

HOME = Path.home()
TARGET = harness.RUST / "target"


def default_app():
    name = "aulora-desktop.exe" if sys.platform == "win32" else "aulora-desktop"
    return TARGET / "qualification" / name


def default_manifest():
    system = {"darwin": "macos", "win32": "windows", "linux": "linux-wayland"}[sys.platform]
    return harness.RUST / f"evidence/m0a/{system}/build-{harness.revision()}.json"


def default_slot():
    return {"darwin": "mac", "win32": "windows"}.get(sys.platform, "linux")


def parser():
    root = argparse.ArgumentParser(prog="python -B -m checkpoint_b")
    commands = root.add_subparsers(dest="command", required=True)
    host = commands.add_parser("host", help="run the session on the Host")
    host.add_argument("--bind", required=True, help="the Host's LAN address")
    host.add_argument("--session", type=Path, help="default: ~/aulora-checkpoint-b[-practice]")
    host.add_argument("--practice", action="store_true",
                      help="a short tour on the real machines that never counts")
    host.add_argument("--repaired", help="what you fixed, to allow the one rerun")
    host.add_argument("--new-code", action="append", choices=SLOTS, help="re-pair a desktop")
    host.add_argument("--rehearsal", action="store_true", help=argparse.SUPPRESS)
    host.add_argument("--runs", type=int, help=argparse.SUPPRESS)
    host.add_argument("--inject-failure", action="append", help=argparse.SUPPRESS)
    host.add_argument("--pause-between", type=float, default=0, help=argparse.SUPPRESS)
    join = commands.add_parser("join", help="run one desktop")
    join.add_argument("--host", required=True, help="the Host's LAN address")
    join.add_argument("--slot", choices=SLOTS, default=default_slot())
    join.add_argument("--app", type=Path, help="qualified desktop executable")
    join.add_argument("--manifest", type=Path, help="its retained build manifest")
    join.add_argument("--session", type=Path, default=HOME / "aulora-checkpoint-b-agent")
    join.add_argument("--rehearsal", action="store_true", help=argparse.SUPPRESS)
    rehearse = commands.add_parser("rehearse", help="rehearse on one Linux machine")
    rehearse.add_argument("--session", type=Path, help="default: a new directory under target/")
    rehearse.add_argument("--app", type=Path, default=TARGET / "debug/aulora-desktop")
    rehearse.add_argument("--scenario", choices=("pair", "full"), default="full")
    export = commands.add_parser("export", help="copy sanitized evidence for review")
    export.add_argument("--session", type=Path, default=HOME / "aulora-checkpoint-b")
    export.add_argument("--out", type=Path, required=True)
    return root


def join(args):
    from . import agent, machine

    app = (args.app or default_app()).resolve()
    if not app.is_file():
        raise SystemExit(f"no desktop executable at {app}. Pass --app.")
    session = args.session.expanduser().resolve()
    if args.rehearsal:
        record = machine.record(args.slot, {}, True)
    else:
        manifest = args.manifest or default_manifest()
        record = machine.desktop_preflight(args.slot, args.host, app, manifest)
    context = agent.Context(args.host, args.slot, session, str(app), args.rehearsal,
                            {"commit": harness.revision(), "record": record})
    asyncio.run(agent.join(context, credential(context)))
    return 0


def credential(context):
    """Reuse the stored credential, or pair with a typed code."""
    import json

    from . import agent, security

    if context.credential.exists():
        return json.loads(context.credential.read_text())
    while True:
        code = input("Type this desktop's pairing code from the Host: ")
        try:
            paired = asyncio.run(agent.pair(context.host, context.slot, code))
        except security.PairingError as error:
            print(f"Not paired: {error}")
            continue
        security.write_secret(context.credential, json.dumps(paired))
        print("Paired.", flush=True)
        return paired


def main(argv=None):
    args = parser().parse_args(argv)
    if args.command == "host":
        from .coordinator import host

        return host(args)
    if args.command == "join":
        return join(args)
    if args.command == "rehearse":
        from .rehearsal import rehearse

        return rehearse(args)
    from .export import export

    return export(args.session, args.out.resolve())


if __name__ == "__main__":
    try:
        sys.exit(main())
    except KeyboardInterrupt:
        sys.exit("interrupted")
