"""Rehearsal only: one private Xvfb screen around the diagnostic desktop.

Reuses `m0b/xvfb.sh`, which supplies Xvfb's fixed xkbcomp path and a private
socket directory. The app reaches the server over its abstract socket.
"""
import os
import secrets
import sys
import tempfile
import time
from pathlib import Path

from . import procs
from .harness import RUST

DISPLAYS = range(300, 400)


def start(work, env):
    """Another agent may take a number first, so try a few."""
    # The X server's own fixed lock path, only read.
    free = [n for n in DISPLAYS if not Path(f"/tmp/.X{n}-lock").exists()]  # nosec B108
    for number in secrets.SystemRandom().sample(free, 5):
        directory = work / str(number)
        directory.mkdir()
        procs.run(["xauth", "add", f":{number}", ".", secrets.token_hex(16)],
                       env=env, check=True, capture_output=True)
        server = procs.start(
            ["unshare", "-Urm", "bash", "m0b/xvfb.sh", directory, f":{number}"],
            cwd=RUST, env=env, stdout=procs.DEVNULL, stderr=procs.DEVNULL)
        for _ in range(100):
            if (directory / "sockets" / f"X{number}").is_socket():
                return server, number
            if server.poll() is not None:
                break
            time.sleep(.05)
        server.kill()
    raise SystemExit("Xvfb did not start")


def main(app):
    with tempfile.TemporaryDirectory() as directory:
        work = Path(directory)
        authority = work / "authority"
        authority.touch(mode=0o600)
        env = dict(os.environ, XAUTHORITY=str(authority))
        env.pop("WAYLAND_DISPLAY", None)
        server, number = start(work, env)
        try:
            env["DISPLAY"] = f":{number}"
            status = procs.run(["dbus-run-session", "--", app], env=env).returncode
            if status:
                print(f"M0B_APP_EXIT {status}", file=sys.stderr, flush=True)
            return status
        finally:
            server.terminate()
            server.wait(10)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1]))
