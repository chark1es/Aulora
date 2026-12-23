"""Rehearsal only: one private Xvfb screen around the diagnostic desktop.

Reuses `m0b/xvfb.sh`, which supplies Xvfb's fixed xkbcomp path and a private
socket directory. The app reaches the server over its abstract socket.
"""
import os
import random
import secrets
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from .harness import RUST

DISPLAYS = range(300, 400)


def start(work, env):
    """Another agent may take a number first, so try a few."""
    free = [n for n in DISPLAYS if not Path(f"/tmp/.X{n}-lock").exists()]
    for number in random.sample(free, 5):
        directory = work / str(number)
        directory.mkdir()
        subprocess.run(["xauth", "add", f":{number}", ".", secrets.token_hex(16)],
                       env=env, check=True, capture_output=True)
        server = subprocess.Popen(
            ["unshare", "-Urm", "bash", "m0b/xvfb.sh", str(directory), f":{number}"],
            cwd=RUST, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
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
            return subprocess.run(["dbus-run-session", "--", app], env=env).returncode
        finally:
            server.terminate()
            server.wait(10)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1]))
