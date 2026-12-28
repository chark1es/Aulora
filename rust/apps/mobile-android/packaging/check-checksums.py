#!/usr/bin/env python3
"""Reviews verification-metadata.xml: downloads every file that it lists again, from Google's
Maven or Maven Central, and compares it with the list and with every checksum that is
published beside it. Run it whenever the list changes. It needs the network, and about
400 MB of traffic.

Usage: apps/mobile-android/packaging/check-checksums.py

It finds a download that was changed on its way to whoever made the list. It can't find a
file that is wrong at its publisher.
"""

import hashlib
import json
import sys
import urllib.error
import urllib.request
import xml.etree.ElementTree as ET
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

LIST = Path(__file__).resolve().parent / "gradle/verification-metadata.xml"
SPACE = {"v": "https://schema.gradle.org/dependency-verification"}
# In the order in which settings.gradle names them.
PLACES = ["https://dl.google.com/dl/android/maven2", "https://repo.maven.apache.org/maven2"]


def get(url):
    request = urllib.request.Request(url, headers={"User-Agent": "checksum-review"})
    for last in (False, False, True):
        try:
            with urllib.request.urlopen(request, timeout=120) as answer:
                return answer.read()
        except urllib.error.HTTPError as error:
            if error.code in (403, 404):
                return None
            if last:
                raise
        except OSError:
            if last:
                raise


def address(folder, name, file):
    """Where a file is. A module's description can give it a name of its own."""
    if data := get(f"{folder}/{file}"):
        return f"{folder}/{file}", data
    module = get(f"{folder}/{name}.module")
    for variant in json.loads(module)["variants"] if module else []:
        for one in variant.get("files", []):
            if one["name"] == file:
                return f"{folder}/{one['url']}", get(f"{folder}/{one['url']}")
    return None, None


def review(entry):
    group, name, version, file, wanted = entry
    where = f"{group}:{name}:{version}, {file}"
    for place in PLACES:
        folder = f"{place}/{group.replace('.', '/')}/{name}/{version}"
        url, data = address(folder, f"{name}-{version}", file)
        if data is None:
            continue
        if wanted != [hashlib.sha256(data).hexdigest()]:
            return f"{where}: the list has another checksum than {url}"
        published = 0
        for kind in ("sha1", "sha256", "sha512"):
            if text := get(f"{url}.{kind}"):
                published += 1
                if text.decode().split()[0].lower() != hashlib.new(kind, data).hexdigest():
                    return f"{where}: another {kind} is published"
        return None if published else f"{where}: no checksum is published"
    return f"{where}: nobody has it"


entries = [
    (*(component.get(key) for key in ("group", "name", "version")), artifact.get("name"),
     [sum.get("value") for sum in artifact])
    for component in ET.parse(LIST).getroot().find("v:components", SPACE)
    for artifact in component.findall("v:artifact", SPACE)
]
if len(entries) < 100:
    sys.exit(f"check-checksums.py: the list has only {len(entries)} files")
with ThreadPoolExecutor(24) as pool:
    problems = [problem for problem in pool.map(review, entries) if problem]
for problem in problems:
    print(f"check-checksums.py: {problem}", file=sys.stderr)
if problems:
    sys.exit(1)
print(f"all {len(entries)} files are as their publishers have them")
