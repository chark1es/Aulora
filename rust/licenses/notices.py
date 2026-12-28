#!/usr/bin/env python3
"""Collects the licence texts of everything that is in each app, for a screen that shows them.

Usage, from anywhere:
  licenses/notices.py           writes licenses/notices/data/<system>.json again
  licenses/notices.py --check   only says whether they are current. Needs no more than Cargo's
                                downloaded packages
  licenses/notices.py --fetch   first reads the Android libraries again, whose archives come
                                from the network, by the checksums of Gradle's reviewed list

Every text comes from the package itself. If a package brings none, its licence's own text is
shown, with the authors that the package names, and a note says so. Whatever else has no text
stops this script. inventory.toml says which other parts there are, and has to agree.
"""

import hashlib
import io
import json
import os
import re
import subprocess
import sys
import tomllib
import urllib.error
import urllib.request
import xml.etree.ElementTree as ET
import zipfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

RUST = Path(__file__).resolve().parent.parent
DATA = RUST / "licenses/notices/data"
MAVEN = DATA / "maven.json"
GRADLE = RUST / "apps/mobile-android/packaging/gradle/verification-metadata.xml"

# What is compiled for each system. The names are those of Rust's `target_os`.
SYSTEMS = {
    "android": ("aulora-mobile-android", ["aarch64-linux-android", "armv7-linux-androideabi",
                                          "x86_64-linux-android"]),
    "ios": ("aulora-mobile-ios", ["aarch64-apple-ios"]),
    "linux": ("aulora-desktop", ["x86_64-unknown-linux-gnu"]),
    "macos": ("aulora-desktop", ["aarch64-apple-darwin"]),
    "windows": ("aulora-desktop", ["x86_64-pc-windows-msvc"]),
}
PHONES, DESKTOP = {"android", "ios"}, {"linux", "macos", "windows"}
EVERYWHERE = PHONES | DESKTOP

# The inventory's other parts that are in an app. Either a file has the text, or the crate
# that brings the part does.
COMPONENTS = {
    "DM Sans": ("crates/ui-gpui/assets/fonts/dmsans-OFL.txt", EVERYWHERE),
    "Space Grotesk": ("crates/ui-gpui/assets/fonts/spacegrotesk-OFL.txt", EVERYWHERE),
    "Unicode emoji data": ("crates/client-emoji/licenses/UNICODE.txt", EVERYWHERE),
    "gemoji": ("crates/client-emoji/licenses/GEMOJI.txt", EVERYWHERE),
    "GPUI input example": ("crates/ui-gpui/GPUI-LICENSE-APACHE", DESKTOP),
}
BROUGHT_BY = {
    "ring native crypto": "ring",
    "SQLite": "libsqlite3-sys",
    "FreeType": "freetype-sys",
    "Wayland logging shim": "wayland-backend",
}
# These are ours, only build an app, are in maven.json, or are only in the server's image.
ELSEWHERE = {
    "Ember Loam", "libFuzzer", "alloca shim", "Visual Studio discovery", "rav1e SIMD",
    "av-scenechange SIMD", "Windows import libraries", "winapi GNU import libraries",
    "AndroidX RecyclerView", "Firebase Cloud Messaging", "Google Play services",
    "PDFium", "Droid Sans Fallback", "Liberation Sans Regular",
}
# No app has client-emoji yet. The first one that does moves them to COMPONENTS.
ELSEWHERE |= {"Unicode emoji data", "gemoji"}

# Files with a licence, and folders whose code isn't compiled.
LICENCE = re.compile(r"(licen[cs]e|copying|copyright|notice|unlicense|ofl|patents)([-_. ].*)?|ftl\.txt",
                     re.IGNORECASE)
NO_TEXT = {".rs", ".c", ".h", ".py", ".html", ".svg", ".json", ".toml", ".sh"}
NOT_COMPILED = {"tests", "benches", "examples", "sqlcipher"}
# Both files have the licence's own words, and nobody's name.
STANDARD = {"Apache-2.0": ("serde", "LICENSE-APACHE"), "MIT": ("serde", "LICENSE-MIT")}
# ISC, the shortest that anything here has, is longer.
SHORTEST = 400
BROUGHT_NONE = "This package names its licence and brings no text, so this is the licence’s own."


def fail(what):
    sys.exit(f"notices.py: {what}")


def clean(text):
    lines = (line.rstrip() for line in text.replace("\r\n", "\n").replace("\f", "\n").split("\n"))
    return "\n".join(lines).strip("\n")


def cargo(*arguments):
    done = subprocess.run(["cargo", *arguments], cwd=RUST, capture_output=True, text=True)
    if done.returncode:
        fail(f"cargo {arguments[0]}: {done.stderr}")
    return done.stdout


class Crates:
    def __init__(self):
        found = json.loads(cargo("metadata", "--locked", "--format-version=1"))["packages"]
        self.all = {(one["name"], one["version"]): one for one in found}

    def files(self, package):
        """Every text that a package brings, by its name in there."""
        root = Path(package["manifest_path"]).parent
        found = {}
        for folder, inner, names in os.walk(root):
            inner[:] = sorted(set(inner) - NOT_COMPILED)
            for name in sorted(names):
                if LICENCE.fullmatch(name) and Path(name).suffix not in NO_TEXT:
                    path = Path(folder, name)
                    found[path.relative_to(root).as_posix()] = clean(path.read_text(errors="replace"))
        if named := package["license_file"]:
            found.setdefault(named, clean((root / named).read_text(errors="replace")))
        return {name: text for name, text in found.items() if text}

    def standard(self, licence):
        crate, file = STANDARD[licence]
        package = next(one for (name, _), one in self.all.items() if name == crate)
        return self.files(package)[file]

    def of(self, app, targets):
        names = set()
        for target in targets:
            tree = cargo("tree", "--locked", "-p", app, "--target", target, "-e",
                         "normal,no-proc-macro", "--prefix", "none", "--format", "{p}")
            names |= set(re.findall(r"^(\S+) v(\S+)", tree, re.MULTILINE))
        # Without a source it is ours.
        return [self.all[name] for name in sorted(names) if self.all[name]["source"]]


def sqlite(package):
    """It has no licence. Its files begin with this instead."""
    file = Path(package["manifest_path"]).parent / "sqlite3/sqlite3.c"
    text = file.read_text(errors="replace")
    version = re.search(r"^\*\* version (\S+)\.  By combining", text, re.MULTILINE)
    found = re.search(r"\*\* (The author disclaims copyright.*?)\n\*\*\n\*{10,}", text, re.DOTALL)
    if not found or not version:
        fail("sqlite3.c no longer says its version, or that nobody has a copyright on it")
    words = clean(re.sub(r"\n\*\* ?", "\n", found[1]))
    return part("SQLite", version[1], "Public domain", {"SQLite": words})


def spdx(licence):
    return licence.replace("/", " OR ")


def without_text(licence, authors, crates):
    """For a package that names its licence and brings no text."""
    choices = re.split(r" OR ", licence)
    kind = next((one for one in STANDARD if one in choices), None)
    if not kind:
        fail(f"no text for the licence {licence}")
    note = BROUGHT_NONE
    if authors:
        note += f" It names as its authors: {', '.join(authors)}."
    return {kind: crates.standard(kind)}, note


def part(name, version, licence, texts, note=None):
    out = {"name": name, "version": version, "license": licence, "texts": texts}
    return out | ({"note": note} if note else {})


def crate_parts(system, crates):
    parts = []
    for package in crates.of(*SYSTEMS[system]):
        licence, note = spdx(package["license"]), None
        texts = crates.files(package)
        # Some only point to a licence.
        if max(map(len, texts.values()), default=0) < SHORTEST:
            authors = [re.sub(r"\s*<.*?>", "", author) for author in package["authors"]]
            standard, note = without_text(licence, authors, crates)
            texts |= standard
        parts.append(part(package["name"], package["version"], licence, texts, note))
        if package["name"] == "libsqlite3-sys":
            parts.append(sqlite(package))
    return parts


def component_parts(system, inventory):
    parts = []
    for one in inventory["component"]:
        name = one["name"]
        # Older entries don't say so.
        if not one.get("included", True):
            continue
        if name in COMPONENTS:
            file, systems = COMPONENTS[name]
            if system in systems:
                text = clean((RUST / file).read_text())
                # What the inventory says of a font isn't a version.
                version = one["version"] if re.fullmatch(r"[\w.+-]+", one["version"]) else ""
                parts.append(part(name, version, one["license"], {Path(file).name: text}))
        elif name not in BROUGHT_BY and name not in ELSEWHERE:
            fail(f"inventory.toml has {name}, and nothing here says where its text is")
    return parts


# The Android libraries.

SPACE = {"v": "https://schema.gradle.org/dependency-verification"}
PLACES = ["https://dl.google.com/dl/android/maven2", "https://repo.maven.apache.org/maven2"]
# Groups of which something is in the app. The rest of Gradle's list only builds it.
IN_THE_APP = re.compile(
    r"androidx\.(?!databinding:).*|com\.google\.(firebase|android\.(gms|datatransport)):.*"
    r"|com\.google\.errorprone:error_prone_annotations|com\.google\.guava:listenablefuture"
    r"|com\.squareup\.okio:.*|javax\.inject:.*|org\.jetbrains:annotations"
    r"|org\.jetbrains\.kotlin:kotlin-(stdlib(-jdk[78])?|(android-extensions|parcelize)-runtime)"
    r"|org\.jetbrains\.kotlinx:kotlinx-coroutines-.*")
# Where the build uses other versions than the app, or an older one lost.
CHOSEN = {
    "androidx.arch.core:core-runtime": "2.2.0",
    "androidx.collection:collection": None,  # `collection-jvm` has taken its place.
    "com.google.android.gms:play-services-basement": "18.10.0",
    "com.google.android.gms:play-services-tasks": "18.4.1",
    "com.google.errorprone:error_prone_annotations": "2.26.0",
    "com.google.guava:listenablefuture": "1.0",
    "org.jetbrains:annotations": "23.0.0",
    "org.jetbrains.kotlin:kotlin-stdlib": "2.1.21",
    "org.jetbrains.kotlin:kotlin-stdlib-jdk7": "2.1.21",
    "org.jetbrains.kotlin:kotlin-stdlib-jdk8": "2.1.21",
    "org.jetbrains.kotlinx:kotlinx-coroutines-core-jvm": "1.10.2",
}
NAMES = {
    "The Apache Software License, Version 2.0": "Apache-2.0",
    "The Apache License, Version 2.0": "Apache-2.0",
    "Apache License, Version 2.0": "Apache-2.0",
    "Apache 2.0": "Apache-2.0",
    "Apache-2.0": "Apache-2.0",
    "BSD-3-Clause": "BSD-3-Clause",
    "Android Software Development Kit License": "LicenseRef-Android-SDK",
}


def archives():
    """The files of each library that is in the app, with their checksums."""
    found, versions = {}, {}
    for component in ET.parse(GRADLE).getroot().find("v:components", SPACE):
        group, name, version = (component.get(key) for key in ("group", "name", "version"))
        files = {file.get("name"): [one.get("value") for one in file]
                 for file in component.findall("v:artifact", SPACE)}
        library = f"{group}:{name}"
        found[library, version] = files
        packed = [file for file in files if file.endswith((".aar", ".jar"))]
        if IN_THE_APP.fullmatch(library) and packed:
            versions.setdefault(library, []).append(version)
    chosen = {}
    for library, there in versions.items():
        version = CHOSEN.get(library, there[0])
        if version is None:
            continue
        if version not in there or (len(there) > 1 and library not in CHOSEN):
            fail(f"{library} is in Gradle's list as {there}. Which one is in the app?")
        chosen[library] = version
    return found, chosen


def get(url):
    request = urllib.request.Request(url, headers={"User-Agent": "license-review"})
    try:
        with urllib.request.urlopen(request, timeout=60) as answer:
            return answer.read()
    except urllib.error.HTTPError as error:
        if error.code in (403, 404):
            return None
        raise


def download(library, version, file, wanted):
    group, name = library.split(":")
    for place in PLACES:
        folder = f"{place}/{group.replace('.', '/')}/{name}/{version}"
        data = get(f"{folder}/{file}")
        # A module's description can give a file a name of its own.
        if data is None and (module := get(f"{folder}/{name}-{version}.module")):
            files = [one for variant in json.loads(module)["variants"] for one in variant.get("files", [])]
            url = next((one["url"] for one in files if one["name"] == file), None)
            data = get(f"{folder}/{url}") if url else None
        if data is not None:
            if wanted and wanted != [hashlib.sha256(data).hexdigest()]:
                fail(f"{library}:{version}, {file} isn't the one in Gradle's list")
            return data
    fail(f"nobody has {library}:{version}, {file}")


def pom_licences(library, version, found):
    """A library can leave this to its parent."""
    pom = f"{library.split(':')[1]}-{version}.pom"
    wanted = found.get((library, version), {}).get(pom)
    # Without the namespace, which an old one doesn't have.
    text = re.sub(rb'\sxmlns="[^"]*"', b"", download(library, version, pom, wanted), count=1)
    root = ET.fromstring(text)
    names = [one.text.strip() for one in root.findall("licenses/license/name")]
    parent = root.find("parent")
    if names or parent is None:
        return names
    place = [parent.findtext(key).strip() for key in ("groupId", "artifactId", "version")]
    return pom_licences(":".join(place[:2]), place[2], found)


def library_part(library, version, found):
    files = found[library, version]
    texts = {}
    for file in sorted(file for file in files if file.endswith((".aar", ".jar"))):
        if file.endswith(("-sources.jar", "-javadoc.jar")):
            continue
        archive = zipfile.ZipFile(io.BytesIO(download(library, version, file, files[file])))
        for name in sorted(archive.namelist()):
            if LICENCE.fullmatch(name.rsplit("/", 1)[-1]) and not name.endswith("/"):
                texts[name.rsplit("/", 1)[-1]] = clean(archive.read(name).decode(errors="replace"))
        # Google lists what its libraries took from others, by the place of each text.
        if "third_party_licenses.json" in archive.namelist():
            words = archive.read("third_party_licenses.txt")
            for name, at in json.loads(archive.read("third_party_licenses.json")).items():
                text = words[at["start"]:at["start"] + at["length"]]
                texts[name] = clean(text.decode(errors="replace"))
    names = pom_licences(library, version, found)
    if len(names) != 1 or names[0] not in NAMES:
        fail(f"{library}:{version} names the licences {names}")
    texts = {name: text for name, text in texts.items() if text}
    return part(library, version, NAMES[names[0]], texts)


def fetch():
    found, chosen = archives()
    with ThreadPoolExecutor(12) as pool:
        parts = list(pool.map(lambda one: library_part(*one, found), sorted(chosen.items())))
    MAVEN.write_text(write(parts))


def android_parts(crates):
    _, chosen = archives()
    data = json.loads(MAVEN.read_text())
    parts = read(data)
    if {one["name"]: one["version"] for one in parts} != chosen:
        fail("Gradle's list has other libraries than data/maven.json. Run it with --fetch.")
    for one in parts:
        own = one["license"]
        if own == "LicenseRef-Android-SDK":
            one["note"] = ("The terms are at https://developer.android.com/studio/terms.html. "
                           "The texts here are of what Google took from others.")
        elif own == "Apache-2.0" and not any("Apache License" in text for text in one["texts"].values()):
            one["texts"] |= {own: crates.standard(own)}
            one["note"] = BROUGHT_NONE
        elif own not in ("Apache-2.0",) and not one["texts"]:
            one["texts"], one["note"] = other_text(own, parts)
    return parts


def other_text(licence, parts):
    """The one library with another licence is a copy of protobuf, whose text Google's have."""
    for one in parts:
        for name, text in one["texts"].items():
            if licence == "BSD-3-Clause" and name == "Protocol Buffers for Java":
                return {name: text}, (f"This package brings no text. It is a copy of protobuf, and "
                                      f"this is protobuf’s, as {one['name']} has it.")
    fail(f"no text for the licence {licence}")


# The files. Many packages share a text, so each is there once.


def write(parts):
    texts, places = [], {}
    out = []
    for one in sorted(parts, key=lambda one: (one["name"].lower(), one["version"])):
        named = []
        for name, text in one["texts"].items():
            # The same words with other line breaks are the same text.
            same = " ".join(text.split())
            if same not in places:
                places[same] = len(texts)
                texts.append(text)
            named.append([name, places[same]])
        out.append(one | {"texts": named})
    return json.dumps({"parts": out, "texts": texts}, ensure_ascii=False, indent=1) + "\n"


def read(data):
    return [one | {"texts": {name: data["texts"][at] for name, at in one["texts"]}}
            for one in data["parts"]]


def main():
    if sys.argv[1:] not in ([], ["--check"], ["--fetch"]):
        sys.exit(__doc__)
    DATA.mkdir(exist_ok=True)
    if sys.argv[1:] == ["--fetch"]:
        fetch()
    inventory = tomllib.loads((RUST / "licenses/inventory.toml").read_text())
    crates = Crates()
    old = []
    for system in SYSTEMS:
        parts = crate_parts(system, crates)
        parts += component_parts(system, inventory)
        if system == "android":
            parts += android_parts(crates)
        text, file = write(parts), DATA / f"{system}.json"
        if sys.argv[1:] == ["--check"]:
            if not file.exists() or file.read_text() != text:
                old.append(file.name)
        else:
            file.write_text(text)
        unnamed = sum("note" in one for one in parts)
        print(f"{system}: {len(parts)} parts, {len(text) // 1024} KB, {unnamed} with a note")
    if old:
        fail(f"not current: {', '.join(old)}. Run licenses/notices.py and commit what it writes.")


main()
