#!/usr/bin/env python3
"""Says which of the images and packages that we ship have a newer version, or a known hole.

  python3 -B rust/deploy/release/behind.py

It asks Docker Hub, Google's registry and PyPI, and changes nothing. It ends with 1 if something
is behind. docs/rust-redesign/releasing-2.md says what to do then."""
import concurrent.futures
import json
import pathlib
import re
import sys
import urllib.request

DEPLOY = pathlib.Path(__file__).resolve().parents[1]
FILES = ("Dockerfile", "compose.yaml", "compose.coolify.yaml")
PIN = re.compile(r"(?:image: |FROM (?:--platform=\S+ )?)(\S+?):([^\s@:]+)@(sha256:[0-9a-f]{64})")
# The versions of one line, where a newer one is only a repair. A step to the next line is a
# decision of its own, so nobody hears of it here.
LINES = {
    "nginx": r"1\.30\.(\d+)-alpine",
    "node": r"22\.(\d+)\.(\d+)-alpine",
    "postgres": r"17\.(\d+)",
    "python": r"3\.12\.(\d+)-slim",
    "livekit/livekit-server": r"v1\.14\.(\d+)",
    "coturn/coturn": r"4\.18\.(\d+)-r(\d+)",
    "hashicorp/vault": r"1\.21\.(\d+)",
    "sourcemation/minio": r"RELEASE\.(\d+)-(\d+)-(\d+)T\d+-\d+-\d+Z-(\d+)",
    # It has one name for all, and only its digest moves.
    "gcr.io/distroless/cc-debian13": r"nonroot",
}
# These only build, and nothing of them is in an image but Debian's list of certificates.
BUILDS = {"rust": r"\d+\.\d+\.\d+-slim-trixie", "node": r"22\.\d+\.\d+-trixie-slim"}
INDEX = "application/vnd.oci.image.index.v1+json, application/vnd.docker.distribution.manifest.list.v2+json"


def fetch(address, **headers):
    with urllib.request.urlopen(urllib.request.Request(address, headers=headers), timeout=60) as answer:
        return answer.read(), answer.headers


def pins(texts):
    """Every image that we ship, once."""
    found = set()
    for text in texts:
        for name, tag, digest in PIN.findall(text):
            if name in LINES and re.fullmatch(LINES[name], tag):
                found.add((name, tag, digest))
            elif not (name in BUILDS and re.fullmatch(BUILDS[name], tag)):
                raise SystemExit(f"behind.py doesn't know the line of {name}:{tag}. Write it into LINES")
    return sorted(found)


def newest(name, tags):
    """Of the same line, by its numbers and not by its letters."""
    line = [(tuple(map(int, found.groups())), tag, digest) for tag, digest in tags
            if (found := re.fullmatch(LINES[name], tag))]
    return max(line)[1:] if line else None


def known(name):
    if name.startswith("gcr.io/"):
        _, headers = fetch(f"https://gcr.io/v2/{name.removeprefix('gcr.io/')}/manifests/nonroot", Accept=INDEX)
        return [("nonroot", headers["Docker-Content-Digest"])]
    path = name if "/" in name else f"library/{name}"
    # What every version of the line begins with, so that there are only a few pages.
    start = re.match(r"(?:[\w]|\\\.)*", LINES[name].split("(")[0])[0].replace("\\", "")
    address = f"https://hub.docker.com/v2/repositories/{path}/tags?page_size=100&ordering=last_updated&name={start}"
    tags = []
    for _ in range(5):
        page = json.loads(fetch(address)[0])
        tags += [(tag["name"], tag.get("digest") or "") for tag in page["results"]]
        address = page.get("next")
        if not address:
            break
    return tags


def image(pin):
    name, tag, digest = pin
    found = newest(name, known(name))
    if not found:
        return f"{name}:{tag}: the registry no longer has this line"
    if found != (tag, digest):
        return f"{name}:{tag}@{digest}\n  now {name}:{found[0]}@{found[1]}"
    return None


def locked(text):
    return re.findall(r"^([a-z0-9-]+)==(\S+)", text, re.M)


def package(pin):
    name, version = pin
    about = json.loads(fetch(f"https://pypi.org/pypi/{name}/{version}/json")[0])
    holes = [hole["id"] for hole in about["vulnerabilities"] if not hole.get("withdrawn")]
    return f"{name} {version} has known holes: {', '.join(holes)}" if holes else None


def main():
    texts = [(DEPLOY / name).read_text(encoding="utf-8") for name in FILES]
    lock = (DEPLOY / "speech-requirements.txt").read_text(encoding="utf-8")
    with concurrent.futures.ThreadPoolExecutor(6) as workers:
        images = [line for line in workers.map(image, pins(texts)) if line]
        holes = [line for line in workers.map(package, locked(lock)) if line]
    for title, lines in [("Images with a newer version", images), ("Packages of the transcriber with holes", holes)]:
        print(f"{title}: {len(lines) or 'nothing'}")
        print("".join(f"  {line}\n" for line in lines), end="")
    return 1 if images or holes else 0


if __name__ == "__main__":
    sys.exit(main())
