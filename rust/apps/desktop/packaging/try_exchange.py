#!/usr/bin/env python3
"""Lets an installed app replace itself with a package, from a feed on this computer.

Usage: try_exchange.py <version> <folder with the packages> <public key> <exchange> <way>

`exchange` is the example of that name in rust/crates/client-update, which uses the same code
as the app. `way` is appimage, deb, mac or windows. The packages are signed with a key that is
made up for this. First come three that have to be refused: a changed one, one with the
signature of another file, and an old one that calls itself new. The app has to stay as it was
each time.
"""

import base64
import functools
import http.server
import json
import os
import platform
import shutil
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

TARGETS = {
    "appimage": ("linux-x86_64", "Aulora_{}_amd64.AppImage"),
    "deb": ("linux-x86_64-deb", "Aulora_{}_amd64.deb"),
    "windows": ("windows-x86_64", "Aulora_{}_x64-setup.exe"),
}
if platform.machine() in ("arm64", "aarch64"):
    TARGETS["mac"] = ("darwin-aarch64", "Aulora_{}_darwin-aarch64.app.tar.gz")
else:
    TARGETS["mac"] = ("darwin-x86_64", "Aulora_{}_darwin-x86_64.app.tar.gz")


def fail(text):
    sys.exit(f"::error::{text}")


def run(*command, **more):
    return subprocess.run([str(part) for part in command], check=True, **more)


class AppImage:
    def __init__(self, package, work):
        # Under the name of the version that somebody downloaded once.
        self.package, self.app = package, work / "Aulora_1.9.2_amd64.AppImage"
        self.app.write_text("old")
        self.app.chmod(0o755)
        self.arguments = [self.app]

    def is_old(self):
        return self.app.read_text(errors="replace") == "old"

    def check(self):
        if self.app.read_bytes() != self.package.read_bytes() or not os.access(self.app, os.X_OK):
            fail("the AppImage isn't the new one")
        if [path.name for path in self.app.parent.glob("*Aulora*")] != [self.app.name]:
            fail("something is left beside the AppImage")
        run(self.app, "--build-info", env={**os.environ, "APPIMAGE_EXTRACT_AND_RUN": "1"})


class Deb:
    program = Path("/usr/bin/aulora-desktop")
    arguments = []

    def __init__(self, package, work):
        # `apt` brings along what the package needs. An update couldn't.
        run("apt-get", "install", "-y", "-qq", package)
        self.program.unlink()

    def is_old(self):
        return not self.program.exists()

    def check(self):
        run(self.program, "--build-info")


class Mac:
    def __init__(self, package, work):
        folder = work / "Applications"
        folder.mkdir()
        run("tar", "-xzf", package, "-C", folder)
        self.app = folder / "Aulora.app"
        self.old = self.app / "Contents/Resources/old"
        self.old.write_text("old")
        self.arguments = [self.app]

    def is_old(self):
        return self.old.exists()

    def check(self):
        run("codesign", "--verify", "--deep", "--strict", self.app)
        if [path.name for path in self.app.parent.iterdir()] != ["Aulora.app"]:
            fail("something is left beside the app")
        run(self.app / "Contents/MacOS/aulora-desktop", "--build-info")


class Windows:
    arguments = []

    def __init__(self, package, work):
        run(package, "/S")
        self.program = Path(os.environ["LOCALAPPDATA"]) / "Aulora/aulora-desktop.exe"
        self.size = self.program.stat().st_size
        self.program.unlink()

    def is_old(self):
        return not self.program.exists()

    def check(self):
        # The installer works on after the app has ended.
        for _ in range(120):
            if self.program.exists() and self.program.stat().st_size == self.size:
                break
            time.sleep(1)
        else:
            fail("the installer didn't bring the new program")
        time.sleep(10)
        subprocess.run(["taskkill", "/F", "/IM", "aulora-desktop.exe"], check=False)


def main(version, packages, key, exchange, way):
    packages, exchange = Path(packages).resolve(), Path(exchange).resolve()
    target, name = TARGETS[way]
    package = packages / name.format(version)
    signature = Path(f"{package}.sig").read_text().strip()
    # The second line of the file is the key itself.
    key = base64.b64decode(Path(key).read_text()).decode().splitlines()[1]
    others = [path for path in packages.glob("*.sig") if path.name != f"{package.name}.sig"]
    with tempfile.TemporaryDirectory() as work:
        work = Path(work)
        served = work / "served"
        served.mkdir()
        shutil.copyfile(package, served / "good")
        changed = bytearray(package.read_bytes())
        changed[len(changed) // 2] ^= 1
        (served / "changed").write_bytes(changed)
        handler = functools.partial(http.server.SimpleHTTPRequestHandler, directory=str(served))
        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        address = f"http://127.0.0.1:{server.server_port}"
        app = {"appimage": AppImage, "deb": Deb, "mac": Mac, "windows": Windows}[way](package, work)

        def offer(says, file, signed, here="2.0.0-alpha.1"):
            feed = {
                "version": says,
                "notes": "A trial",
                "pub_date": "2027-01-01T00:00:00Z",
                "platforms": {target: {"url": f"{address}/{file}", "signature": signed}},
            }
            (served / "latest.json").write_text(json.dumps(feed))
            command = [exchange, f"{address}/latest.json", key, here, way, *app.arguments]
            return subprocess.run([str(part) for part in command], check=False).returncode

        newer = "2.9.9"
        for what, code, wanted in (
            ("a changed package", offer(version, "changed", signature), 1),
            ("a signature of another file", offer(version, "good", others[0].read_text().strip()), 1),
            ("an old package that calls itself new", offer(newer, "good", signature), 1),
            ("the version that is here", offer(version, "good", signature, here=version), 3),
        ):
            if code != wanted:
                fail(f"{what} ended with {code} and not {wanted}")
            if not app.is_old():
                fail(f"{what} changed the app")
            print(f"refused as it should be: {what}")
        if offer(version, "good", signature) != 0:
            fail("the good package was refused")
        app.check()
        server.shutdown()
    print(f"{way}: an installed app can become {version}")


if __name__ == "__main__":
    if len(sys.argv) != 6 or sys.argv[5] not in TARGETS:
        sys.exit(__doc__)
    main(*sys.argv[1:])
