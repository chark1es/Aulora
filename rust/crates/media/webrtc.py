"""Fetch the pinned libwebrtc and check its digest before anything links it.

The SDK's build script would download the same archive, but without checking
what it got. Prints the directory for LK_CUSTOM_WEBRTC, which makes the build
script use this copy.

    python webrtc.py linux-x64 DIRECTORY
"""

import hashlib
import shutil
import sys
import tomllib
import urllib.request
import zipfile
from pathlib import Path

RELEASES = "https://github.com/livekit/rust-sdks/releases/download"


def main(target: str, directory: str) -> None:
    inventory = tomllib.loads(
        (Path(__file__).parent / "licenses/inventory.toml").read_text(encoding="utf-8")
    )["libwebrtc"]
    expected = inventory["archives"][target]
    root = Path(directory).resolve() / expected[:16]
    ready = root / f"{target}-release"
    if not (root / "ready").exists():
        shutil.rmtree(root, ignore_errors=True)
        root.mkdir(parents=True)
        archive = root / "webrtc.zip"
        url = f"{RELEASES}/{inventory['tag']}/webrtc-{target}-release.zip"
        with urllib.request.urlopen(url, timeout=60) as response, archive.open("wb") as file:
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
    main(*sys.argv[1:])
