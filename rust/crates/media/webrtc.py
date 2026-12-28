"""Fetch a pinned libwebrtc and check its digest before anything links it.

The SDK's build script would download the same archive, but without checking
what it got. Prints the directory for LK_CUSTOM_WEBRTC, which makes the build
script use this copy.

    python webrtc.py linux-x64 DIRECTORY [--without-h264]

`--without-h264` takes Aulora's own build, once its digests are recorded.
"""

import argparse
import hashlib
import shutil
import sys
import tomllib
import urllib.request
import zipfile
from pathlib import Path


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("target")
    parser.add_argument("directory", type=Path)
    parser.add_argument("--without-h264", action="store_true")
    args = parser.parse_args()
    inventory = tomllib.loads(
        (Path(__file__).parent / "licenses/inventory.toml").read_text(encoding="utf-8")
    )
    name = "libwebrtc-without-h264" if args.without_h264 else "libwebrtc"
    expected = inventory[name]["archives"].get(args.target)
    if expected is None:
        sys.exit(f"[{name}.archives] in licenses/inventory.toml has no {args.target}")
    root = args.directory.resolve() / expected[:16]
    ready = root / f"{args.target}-release"
    if not (root / "ready").exists():
        shutil.rmtree(root, ignore_errors=True)
        root.mkdir(parents=True)
        archive = root / "webrtc.zip"
        url = f"{inventory[name]['url']}/webrtc-{args.target}-release.zip"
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
