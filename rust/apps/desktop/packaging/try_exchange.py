#!/usr/bin/env python3
"""Lets an installed app replace itself with a package, from a feed on this computer.

Usage: try_exchange.py <version> <folder with the packages> <public key> <exchange> <way>

`exchange` is the example of that name in rust/crates/client-update, which uses the same code
as the app. `way` is appimage, deb, mac or windows. The packages are signed with a key that is
made up for this. On Windows `trial-setup.exe` has to be beside `exchange`.

Three things are tried, and each time the program of the installed app has to start afterwards:

1. Packages that have to be refused: a changed one, one with the signature of another file, a
   genuine one of another kind, and an old one that calls itself new. The app stays as it was.
2. An update that ends at each of its steps, as if the power went out, and one on a full disk. Where
   an administrator is needed, also a package that is swapped while the system waits for them.
3. A good package. Nothing of the interrupted ones may be left after it.
"""

import base64
import contextlib
import functools
import hashlib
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

MAC = "aarch64" if platform.machine() in ("arm64", "aarch64") else "x86_64"
OTHER_MAC = "x86_64" if MAC == "aarch64" else "aarch64"
# What the feed calls it, its package, and a genuine one that this app must not take. That is
# the one which would do most harm: for a Mac it could be put in place all the same.
TARGETS = {
    "appimage": ("linux-x86_64", "Aulora_{}_amd64.AppImage", "Aulora_{}_amd64.deb"),
    "deb": ("linux-x86_64-deb", "Aulora_{}_amd64.deb", "Aulora_{}_amd64.AppImage"),
    "windows": ("windows-x86_64", "Aulora_{}_x64-setup.exe", "Aulora_{}_amd64.AppImage"),
    "mac": (
        f"darwin-{MAC}",
        f"Aulora_{{}}_darwin-{MAC}.app.tar.gz",
        f"Aulora_{{}}_darwin-{OTHER_MAC}.app.tar.gz",
    ),
}
# Behind the end of a program or an AppImage nobody looks at it, and both still start.
MARK = b"the old one" * 20
MB = 1 << 20
STOPPED = 9
# The steps at which `exchange` can end, and whether the app is still the old one then.
STEPS = {"copied": True, "written": True, "exchanged": False}


def fail(text):
    sys.exit(f"::error::{text}")


def run(*command, **more):
    return subprocess.run([str(part) for part in command], check=True, **more)


def ends_with(*command, stop=None, swap=None, person=None):
    """How a program ends, and what it says. `person` runs it instead of the administrator."""
    if person:
        command = ("runuser", "-u", person, "--", *command)
    trial = {"AULORA_TRIAL_STOP": stop, "AULORA_TRIAL_SWAP": swap}
    env = {**os.environ, **{name: str(value) for name, value in trial.items() if value}}
    done = subprocess.run(
        [str(part) for part in command], env=env, capture_output=True, text=True, errors="replace"
    )
    said = done.stdout + done.stderr
    print(said, end="", flush=True)
    return done.returncode, said


def must_start(program, what):
    """The one thing that has to be true at every moment."""
    env = {**os.environ, "APPIMAGE_EXTRACT_AND_RUN": "1"}
    if not Path(program).is_file():
        fail(f"{what}: there is no app any more")
    done = subprocess.run([str(program), "--build-info"], env=env, timeout=120, check=False)
    if done.returncode != 0:
        fail(f"{what}: the app doesn't start any more")


def is_marked(file):
    with open(file, "rb") as opened:
        opened.seek(-len(MARK), os.SEEK_END)
        return opened.read() == MARK


def mark(file):
    with open(file, "ab") as opened:
        opened.write(MARK)


@contextlib.contextmanager
def small_disk(place, size):
    """A disk of its own at `place`."""
    place.mkdir(exist_ok=True)
    image = place.parent / "small.image"
    if sys.platform == "linux":
        run("sudo", "mount", "-t", "tmpfs", "-o", f"size={size},mode=0777", "tmpfs", place)
        undo = lambda: run("sudo", "umount", "-l", place)
    elif sys.platform == "darwin":
        image = image.with_suffix(".dmg")
        run("hdiutil", "create", "-size", f"{size // MB}m", "-fs", "APFS", "-volname", "small", image)
        run("hdiutil", "attach", image, "-mountpoint", place, "-nobrowse")
        undo = lambda: run("hdiutil", "detach", place, "-force")
    else:
        def disk(*lines):
            script = place.parent / "disk.txt"
            script.write_text("\n".join([f'select vdisk file="{image}"', *lines, ""]))
            run("diskpart", "/s", script)

        image = image.with_suffix(".vhdx")
        script = place.parent / "new.txt"
        script.write_text(f'create vdisk file="{image}" maximum={size // MB} type=expandable\n')
        run("diskpart", "/s", script)
        disk("attach vdisk", "create partition primary", "format fs=ntfs quick label=small",
             f'assign mount="{place}"')
        undo = lambda: disk("detach vdisk")
    try:
        yield place
    finally:
        undo()


def fill(place, leave):
    with open(place / "filler", "wb") as filler:
        with contextlib.suppress(OSError):
            while shutil.disk_usage(place).free > leave:
                filler.write(bytes(min(MB, leave)))
                filler.flush()
                os.fsync(filler.fileno())


class AppImage:
    def __init__(self, package, folder):
        # Under the name of the version that somebody downloaded once.
        self.package, self.app = package, folder / "Aulora_1.9.2_amd64.AppImage"
        self.program, self.arguments = self.app, [self.app]
        self.size = package.stat().st_size
        self.make_old()

    def make_old(self):
        shutil.copyfile(self.package, self.app)
        self.app.chmod(0o755)
        mark(self.app)

    def is_old(self):
        return is_marked(self.app)

    def left(self):
        return [path.name for path in self.app.parent.glob("*Aulora*") if path != self.app]

    def check(self):
        if self.app.read_bytes() != self.package.read_bytes() or not os.access(self.app, os.X_OK):
            fail("the AppImage isn't the new one")


class Mac:
    def __init__(self, package, folder):
        self.package, self.app = package, folder / "Aulora.app"
        self.program = self.app / "Contents/MacOS/aulora-desktop"
        self.old = self.app / "Contents/Resources/old"
        self.arguments = [self.app]
        run("tar", "-xzf", package, "-C", folder)
        self.size = sum(path.stat().st_size for path in self.app.rglob("*") if path.is_file())
        self.make_old()

    def make_old(self):
        self.old.write_text("old")

    def is_old(self):
        return self.old.exists()

    def left(self):
        return [path.name for path in self.app.parent.glob("*Aulora*") if path != self.app]

    def check(self):
        run("codesign", "--verify", "--deep", "--strict", self.app)


class Deb:
    program = Path("/usr/bin/aulora-desktop")
    helper = Path("/usr/lib/aulora/install-update")
    arguments = []

    def __init__(self, package, folder):
        self.package = package
        # `apt` brings along what the package needs. An update couldn't.
        run("apt-get", "install", "-y", "-qq", package)
        self.make_old()

    def make_old(self):
        mark(self.program)

    def trust(self, key):
        """The helper of the package believes only our real key. Each update brings that back."""
        (self.helper.parent / "update-key").write_text(f"{key}\n")

    def is_old(self):
        return is_marked(self.program)

    def left(self):
        found = [*Path("/usr/bin").glob("aulora*.dpkg-*"), *Path("/usr/lib/aulora").glob("*.dpkg-*")]
        return [str(path) for path in found]

    def check(self):
        state = subprocess.run(
            ["dpkg-query", "-W", "-f", "${Status}", "aulora"], capture_output=True, text=True, check=True
        ).stdout
        if state != "install ok installed":
            fail(f"the package is {state}")


class Windows:
    arguments = []

    def __init__(self, package, folder):
        self.package = package
        run(package, "/S")
        self.program = Path(os.environ["LOCALAPPDATA"]) / "Aulora/aulora-desktop.exe"
        self.size = self.program.stat().st_size
        self.make_old()

    def make_old(self):
        mark(self.program)

    def is_old(self):
        return is_marked(self.program)

    def left(self):
        folder = self.program.parent
        return [path.name for ending in ("new", "old") for path in folder.glob(f"*.{ending}.exe")]

    def check(self):
        # The installer works on after `exchange` has ended, and starts the app at the end.
        for _ in range(120):
            if not self.is_old() and not self.left():
                break
            time.sleep(1)
        else:
            fail("the installer didn't bring the new program")
        if self.program.stat().st_size != self.size:
            fail("the new program isn't whole")
        time.sleep(10)
        subprocess.run(["taskkill", "/F", "/IM", "aulora-desktop.exe"], check=False)


def stopped(app, step, old):
    """What has to be true after an update that ended at this step."""
    what = f"an update that ended at `{step}`"
    must_start(app.program, what)
    if app.is_old() != old:
        fail(f"{what}: it is {'the new' if old else 'still the old'} one")
    print(f"the app starts after {what}", flush=True)


def try_ours(app, update, work):
    """An AppImage and a Mac app. Our own code exchanges these."""
    for step, old in STEPS.items():
        code, _ = update(app, stop=step)
        if code != STOPPED:
            fail(f"the update didn't end at `{step}` but with {code}")
        stopped(app, step, old)
        if old and not app.left():
            fail(f"`{step}` left nothing behind, so this tried nothing")
        app.make_old()
    # There is room for one and a half, so the copy ends in the middle.
    with small_disk(work / "small", app.size * 2 + 150 * MB) as place:
        other = type(app)(app.package, place)
        fill(place, app.size // 2)
        code, _ = update(other)
        if code != 1:
            fail(f"on a full disk the update ended with {code}")
        stopped(other, "full disk", True)
        if other.left():
            fail(f"a full disk left {other.left()}")


def try_administrator(app, update, other):
    """A Mac app that belongs to an administrator. `sudo` stands for the window in which the
    system asks for a password, because nobody can enter one here."""
    run("sudo", "chown", "-R", "root:wheel", app.app)
    # A genuine app, but for another processor and so not the one that was checked.
    code, said = update(app, swap=other)
    if code != 1 or "signed by Aulora" not in said:
        fail(f"a swapped package ended with {code}")
    stopped(app, "a swapped package", True)
    if update(app)[0] != 0:
        fail("an administrator couldn't update the app")
    if app.app.stat().st_uid != 0:
        fail("the new app belongs to somebody else than the old one")
    run("sudo", "chown", "-R", f"{os.getuid()}:{os.getgid()}", app.app)
    stopped(app, "an administrator", False)
    if app.left():
        fail(f"an administrator left {app.left()}")
    app.check()
    app.make_old()


def try_dpkg(app, update, work):
    """`dpkg` exchanges each file by itself."""
    # What is missing has to stop it before the first file, because nobody fetches it.
    asks = work / "asks"
    run("dpkg-deb", "-R", app.package, asks)
    control = asks / "DEBIAN/control"
    text = control.read_text()
    if text.count("Depends: libc6 ") != 1:
        fail("the package says in another way what it needs")
    control.write_text(text.replace("Depends: libc6 ", "Depends: aulora-missing, libc6 "))
    run("dpkg-deb", "-Znone", "-b", asks, work / "asks.deb")
    if ends_with("dpkg", "-i", work / "asks.deb")[0] == 0:
        fail("a package was installed that can't start here")
    stopped(app, "something is missing", True)
    app.check()

    # A package that isn't ours, put there while the system waits for the password. It would run
    # a program of its own as an administrator.
    control.write_text(text)
    ran = work / "ran"
    script = asks / "DEBIAN/preinst"
    script.write_text(f"#!/bin/sh\ntouch '{ran}'\n")
    script.chmod(0o755)
    run("dpkg-deb", "-Znone", "-b", asks, work / "swapped.deb")
    code, said = update(app, swap=work / "swapped.deb")
    if code != 1 or "signed by Aulora" not in said or ran.exists():
        fail(f"a swapped package ended with {code}, and its script ran: {ran.exists()}")
    stopped(app, "a swapped package", True)
    app.check()

    # First to see at which step the program gets its name, and then to end right there.
    names, renames = work / "renames", "trace=rename,renameat,renameat2"
    run("strace", "-f", "-qq", "-e", renames, "-o", names, "dpkg", "-i", app.package)
    lines = [line.split(None, 1) for line in names.read_text().splitlines() if "resumed" not in line]
    maker, before = next(
        ((who, at) for at, (who, what) in enumerate(lines) if "aulora-desktop.dpkg-new" in what),
        (None, 0),
    )
    if not maker:
        fail("dpkg gives the program its name in another way")
    number = sum(who == maker for who, _ in lines[: before + 1])
    for at in (number, number + 1):
        app.make_old()
        end = f"inject=rename,renameat,renameat2:signal=KILL:when={at}"
        done = subprocess.run(
            ["strace", "-f", "-qq", "-e", renames, "-e", end, "-o", str(work / "killed"),
             "dpkg", "-i", str(app.package)],
            check=False,
        )
        if done.returncode == 0:
            fail(f"dpkg wasn't stopped at step {at}")
        must_start(app.program, f"dpkg ended at step {at}")
        # The next update has to go through as if nothing had happened.
        if update(app)[0] != 0:
            fail(f"no update works after dpkg ended at step {at}")
        app.check()

    app.make_old()
    libraries = Path("/usr/lib/aulora")
    kept = work / "libraries"
    shutil.copytree(libraries, kept)
    size = sum(path.stat().st_size + 8192 for path in kept.iterdir())
    with small_disk(libraries, size):
        shutil.copytree(kept, libraries, dirs_exist_ok=True)
        if update(app)[0] == 0:
            fail("an update went through on a full disk")
        stopped(app, "full disk", True)


def try_helper(app, update, package, signature, other_signature):
    """Our program for the administrator. Whoever starts it by hand can install nothing else."""
    with open(package, "rb") as opened:
        digest = hashlib.file_digest(opened, "sha256").hexdigest()
    # The last update has brought our real key back, and this package isn't signed with that.
    for what, given in (
        ("another key", (package, digest, signature)),
        ("another signature", (package, digest, other_signature)),
        ("no signature", (package, digest, "")),
        ("another digest", (package, "0" * 64, signature)),
        ("too little", (package, digest)),
    ):
        app.make_old()
        if ends_with(app.helper, *given)[0] == 0:
            fail(f"the helper took a package with {what}")
        stopped(app, what, True)
    # An app from before the helper, or one whose update was interrupted before it came.
    app.helper.unlink()
    if update(app)[0] != 0:
        fail("without the helper there is no update")
    stopped(app, "no helper", False)
    if not app.helper.is_file():
        fail("the update didn't bring the helper back")
    app.make_old()


def try_question(app, update):
    """What a person gets: the system asks before it starts the helper. Nobody can enter a password
    here, so a rule of the system says yes instead, and only to our own question."""
    person, action = os.environ["SUDO_USER"], "dev.spwnd.aulora.install-update"
    for _ in range(30):
        code, said = ends_with("pkaction", "--action-id", action, "--verbose")
        if code == 0:
            break
        time.sleep(1)
    else:
        fail("the system doesn't know our question")
    if "Aulora wants to install its update" not in said:
        fail("the system would ask something else")
    asks = [line.split(":")[1].strip() for line in said.splitlines() if line.strip().startswith("implicit ")]
    if asks != ["auth_admin"] * 3:
        fail(f"the system would ask for {asks}")

    code, said = update(app, person=person)
    if code != 1 or "needs your permission" not in said:
        fail(f"without a password the update ended with {code}")
    stopped(app, "no password", True)

    rule = Path("/etc/polkit-1/rules.d/00-aulora-trial.rules")
    rule.write_text(
        "polkit.addRule(function(action, subject) {\n"
        f'  if (action.id == "{action}" && subject.user == "{person}") return polkit.Result.YES;\n'
        "});\n"
    )
    rule.chmod(0o644)
    try:
        # The system needs a moment to see the rule.
        for _ in range(10):
            code, said = update(app, person=person)
            if code == 0:
                break
            time.sleep(2)
        else:
            fail(f"the system asked another question than ours: {said}")
    finally:
        rule.unlink()
    stopped(app, "a person's update", False)
    app.check()
    app.make_old()


def try_installer(app, tool, work):
    """The installer for Windows, which can be told where to end."""
    trial = tool.parent / "trial-setup.exe"
    steps = {"beside": True, "checked": True, "kept": True, "exchanged": False}
    for step, old in steps.items():
        code, _ = ends_with(trial, "/S", "/UPDATE", stop=step)
        if code != STOPPED:
            fail(f"the installer didn't end at `{step}` but with {code}")
        stopped(app, step, old)
        if not app.left():
            fail(f"`{step}` left nothing behind, so this tried nothing")
        if not old:
            app.make_old()
    # Something takes the new one away as soon as it is there. Then the old one comes back.
    if ends_with(trial, "/S", "/UPDATE", stop="taken")[0] == 0:
        fail("the installer didn't notice that the new program is gone")
    stopped(app, "taken", True)
    # An update was interrupted, and the old one can't come back either: something is in its place.
    # It has to stay, because it is the only one that starts.
    kept = app.program.with_name("aulora-desktop.old.exe")
    app.program.rename(kept)
    app.program.mkdir()
    if ends_with(trial, "/S", "/UPDATE")[0] == 0:
        fail("the installer says that it worked without a place for the program")
    must_start(kept, "a way back that didn't work")
    if not is_marked(kept):
        fail("a way back that didn't work changed the old program")
    app.program.rmdir()
    ends_with(trial, "/S", "/UPDATE", stop="beside")
    stopped(app, "beside, after a way back that didn't work", True)
    # The same with a new one that doesn't start.
    app.program.rename(kept)
    app.program.write_bytes(b"")
    ends_with(trial, "/S", "/UPDATE", stop="beside")
    stopped(app, "beside, with a program that doesn't start", True)

    with small_disk(work / "small", app.size * 2 + 150 * MB) as place:
        program = place / "Aulora/aulora-desktop.exe"
        run(app.package, "/S", "/NS", f"/D={program.parent}")
        mark(program)
        fill(place, app.size // 2)
        if ends_with(app.package, "/S", "/UPDATE", f"/D={program.parent}")[0] == 0:
            fail("the installer says that it worked on a full disk")
        must_start(program, "a full disk")
        if not is_marked(program):
            fail("a full disk changed the program")
    # The registry names the last folder. The app is in the other one.
    run(app.package, "/S", "/NS", f"/D={app.program.parent}")
    app.make_old()


def main(version, packages, key, exchange, way):
    packages, exchange = Path(packages).resolve(), Path(exchange).resolve()
    target, name, other = TARGETS[way]
    package, other = packages / name.format(version), packages / other.format(version)
    signature = Path(f"{package}.sig").read_text().strip()
    other_signature = Path(f"{other}.sig").read_text().strip()
    # The second line of the file is the key itself.
    key = base64.b64decode(Path(key).read_text()).decode().splitlines()[1]
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as work:
        work = Path(work).resolve()
        served, installed = work / "served", work / "installed"
        served.mkdir()
        installed.mkdir()
        shutil.copyfile(package, served / "good")
        shutil.copyfile(other, served / "other")
        changed = bytearray(package.read_bytes())
        changed[len(changed) // 2] ^= 1
        (served / "changed").write_bytes(changed)
        handler = functools.partial(http.server.SimpleHTTPRequestHandler, directory=str(served))
        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        address = f"http://127.0.0.1:{server.server_port}"
        kind = {"appimage": AppImage, "deb": Deb, "mac": Mac, "windows": Windows}[way]
        app = kind(package, installed)

        def offer(app, says, file, signed, here="2.0.0-alpha.1", **trial):
            feed = {
                "version": says,
                "notes": "A trial",
                "pub_date": "2027-01-01T00:00:00Z",
                "platforms": {target: {"url": f"{address}/{file}", "signature": signed}},
            }
            (served / "latest.json").write_text(json.dumps(feed))
            if way == "deb":
                app.trust(key)
            command = [exchange, f"{address}/latest.json", key, here, way, *app.arguments]
            return ends_with(*command, **trial)

        def update(app, **trial):
            return offer(app, version, "good", signature, **trial)

        forged = "signed by Aulora"
        for what, (code, said), wanted, why in (
            ("a changed package", offer(app, version, "changed", signature), 1, forged),
            ("a signature of another file", offer(app, version, "good", other_signature), 1, forged),
            ("a genuine package of another kind", offer(app, version, "other", other_signature), 1, forged),
            ("an old package that calls itself new", offer(app, "2.9.9", "good", signature), 1, forged),
            ("the version that is here", offer(app, version, "good", signature, here=version), 3, ""),
        ):
            if code != wanted or why not in said:
                fail(f"{what} ended with {code}: {said}")
            print(f"refused as it should be: {what}", flush=True)
        must_start(app.program, "refused packages")
        if not app.is_old():
            fail("a refused package changed the app")

        if way == "windows":
            try_installer(app, exchange, work)
        elif way == "deb":
            try_dpkg(app, update, work)
            try_helper(app, update, package, signature, other_signature)
            try_question(app, update)
        else:
            try_ours(app, update, work)
            if way == "mac":
                try_administrator(app, update, other)

        if update(app)[0] != 0:
            fail("the good package was refused")
        app.check()
        must_start(app.program, "a good update")
        if app.is_old():
            fail("a good update changed nothing")
        if app.left():
            fail(f"a good update left {app.left()}")
        server.shutdown()
    print(f"{way}: an installed app can become {version}")


if __name__ == "__main__":
    if len(sys.argv) != 6 or sys.argv[5] not in TARGETS:
        sys.exit(__doc__)
    # Windows can't print every letter.
    sys.stdout.reconfigure(errors="replace")
    main(*sys.argv[1:])
