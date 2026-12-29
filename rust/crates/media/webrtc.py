"""Fetch a pinned libwebrtc and check its digest before anything links it.

The SDK's build script would download the same archive, but without checking
what it got. Prints the directory for LK_CUSTOM_WEBRTC, which makes the build
script use this copy.

    python webrtc.py linux-x64 DIRECTORY [--without-h264 | --for-tests]
    python webrtc.py --features

`--without-h264` takes Aulora's own build, and nothing else will do: a desktop app
that people get may have no other one. `--for-tests` takes it too, but LiveKit's as
long as ours has no digest in licenses/inventory.toml.

`--features` prints what the desktop's packages are built with. That is
`--features calls` once ours has a digest for each of them, and nothing before. So the
digests are the switch for calls, and there is no other.
"""

import argparse
import hashlib
import shutil
import sys
import tomllib
import urllib.request
import zipfile
from pathlib import Path

OURS = "libwebrtc-without-h264"
# What the packages of the desktop app are built for.
DESKTOPS = ("linux-x64", "win-x64", "mac-arm64", "mac-x64")


def inventory() -> dict:
    path = Path(__file__).parent / "licenses/inventory.toml"
    return tomllib.loads(path.read_text(encoding="utf-8"))


def features(known: dict) -> str:
    here = known[OURS]["archives"]
    return "--features calls" if all(target in here for target in DESKTOPS) else ""


def choose(known: dict, target: str, ours: bool, tests: bool) -> tuple[str, str]:
    """The address of the archive, and its digest."""
    name = OURS if ours or tests and target in known[OURS]["archives"] else "libwebrtc"
    digest = known[name]["archives"].get(target)
    if digest is None:
        sys.exit(f"[{name}.archives] in licenses/inventory.toml has no {target}")
    return f"{known[name]['url']}/webrtc-{target}-release.zip", digest


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("target", nargs="?")
    parser.add_argument("directory", nargs="?", type=Path)
    which = parser.add_mutually_exclusive_group()
    which.add_argument("--without-h264", action="store_true")
    which.add_argument("--for-tests", action="store_true")
    which.add_argument("--features", action="store_true")
    args = parser.parse_args()
    if args.features:
        print(features(inventory()))
        return
    if args.directory is None:
        parser.error("a target and a directory are needed")
    url, expected = choose(inventory(), args.target, args.without_h264, args.for_tests)
    root = args.directory.resolve() / expected[:16]
    ready = root / f"{args.target}-release"
    if not (root / "ready").exists():
        shutil.rmtree(root, ignore_errors=True)
        root.mkdir(parents=True)
        archive = root / "webrtc.zip"
        with (
            urllib.request.urlopen(url, timeout=60) as response,
            archive.open("wb") as file,
        ):
            shutil.copyfileobj(response, file)
        with archive.open("rb") as file:
            actual = hashlib.file_digest(file, "sha256").hexdigest()
        if actual != expected:
            sys.exit(f"{url} has digest {actual}, not {expected}")
        with zipfile.ZipFile(archive) as contents:
            contents.extractall(root)
        archive.unlink()
        (root / "ready").touch()
    if not (ready / "LICENSE.md").exists():
        sys.exit(f"{ready} has no licence notices")
    print(ready.as_posix())


if __name__ == "__main__":
    main()
