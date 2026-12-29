#!/usr/bin/env python3
"""Gets the sources of what our images contain of others.

  collect.py archive <folder with packages.json files> <output folder> [--strict]

Everything under the GPL or LGPL, in exactly the versions of the lists, and everything in the
program that starts the AppImage, because LGPL code is linked into it. As files for a release:
aulora-sources-1.tar and so on, and aulora-sources.txt, which says what is where. If a source
can't be found, --strict stops, as for everything that becomes public. Otherwise it is only said.

  collect.py texts <folder with the files of an image of Alpine> <licenses/alpine>

The licence texts that a new version of the image needs, out of the same sources. For whoever
changes the base of `proxy` or `push`:

  docker export "$(docker create <image>)" | tar -x -C <folder> lib/apk etc

Every file is compared with the checksum that Debian, Alpine or Postgres gives for it."""
import concurrent.futures
import hashlib
import io
import json
import pathlib
import re
import subprocess
import sys
import tarfile
import tempfile
import time
import urllib.error
import urllib.request
from urllib.parse import quote

import sources

RECIPES = "https://github.com/alpinelinux/aports"
ORIGINALS = "https://distfiles.alpinelinux.org/distfiles"
SNAPSHOT = "https://snapshot.debian.org"
# GitHub takes files below 2 GiB.
LIMIT = 1_900_000_000
# Libraries inside of Python's packages, which no list names. numpy builds on AlmaLinux 8, and its
# own library says with which compiler: GCC: (GNU) 8.5.0 20210514 (Red Hat 8.5.0-28).
BUNDLED = {
    ("numpy", "2.5.4"): (
        "https://vault.almalinux.org/8.10/BaseOS/Source/Packages/gcc-8.5.0-28.el8_10.alma.1.src.rpm",
        "c94dbbd2cd6d5d01a5a6822ea18f8ce34942c25a80e17b4682d547d5e652dbd0",
    ),
}


RUNTIME = pathlib.Path(__file__).resolve().parents[2] / "apps/desktop/packaging/runtime/runtime.json"


class Missing(Exception):
    pass


def get(address):
    """These servers are busy at times, so one failure says nothing yet."""
    for wait in (2, 5, 15, 40, None):
        try:
            with urllib.request.urlopen(address, timeout=120) as answer:
                return answer.read()
        except (OSError, urllib.error.URLError) as error:
            gone = isinstance(error, urllib.error.HTTPError) and error.code in (403, 404, 410)
            if gone or wait is None:
                raise Missing(f"{address}: {error}") from error
            time.sleep(wait)


def checked(address, kind, digest):
    data = get(address)
    if hashlib.new(kind, data).hexdigest() != digest:
        raise Missing(f"{address} has another checksum than it should")
    return data


def described(text):
    """The files that a Debian source consists of, from its description."""
    block = re.search(r"^Checksums-Sha256:[ ]*\n((?: .+\n)+)", text, re.M)
    if not block:
        raise Missing("the description of the source has no checksums")
    return [(line.split()[2], line.split()[0]) for line in block[1].splitlines()]


def debian(row):
    name, version = row["source"], row["number"]
    folder = f"debian/{name}_{version.replace(':', '%3a')}"
    if ".pgdg" in version:
        file = f"{name}_{version.split(':', 1)[-1]}.dsc"
        text = get(row["place"] + quote(file))
        found = {file: text}
        for other, digest in described(text.decode()):
            found[other] = checked(row["place"] + quote(other), "sha256", digest)
    else:
        about = json.loads(get(f"{SNAPSHOT}/mr/package/{quote(name)}/{quote(version)}/srcfiles?fileinfo=1"))
        kept = {info["name"]: digest for digest, infos in about["fileinfo"].items() for info in infos}
        file = next((one for one in kept if one.endswith(".dsc")), None)
        if not file:
            raise Missing(f"{SNAPSHOT} has no description of {name} {version}")
        text = checked(f"{SNAPSHOT}/file/{kept[file]}", "sha1", kept[file])
        found = {file: text}
        for other, digest in described(text.decode()):
            if other not in kept:
                raise Missing(f"{SNAPSHOT} lacks {other} of {name} {version}")
            found[other] = checked(f"{SNAPSHOT}/file/{kept[other]}", "sha256", digest)
    return {f"{folder}/{file}": data for file, data in found.items()}


def git(folder, *args):
    done = subprocess.run(["git", "-C", str(folder), *args], capture_output=True)
    if done.returncode:
        raise Missing(f"git {args[0]}: {done.stderr.decode(errors='replace').strip()}")
    return done.stdout


def originals(recipe):
    """What a recipe of Alpine builds from, with checksums. It is read and never run."""
    block = re.search(r'^sha512sums="(.*?)"', recipe, re.M | re.S)
    return [line.split() for line in block[1].strip().splitlines()] if block else []


def recipe(row):
    """The recipe at the very state that the package was built from, and what it downloads."""
    with tempfile.TemporaryDirectory() as folder:
        git(folder, "init", "--quiet")
        git(folder, "fetch", "--quiet", "--depth=1", "--filter=blob:none", RECIPES, row["commit"])
        # The filter leaves the files out, and git gets those that are asked for later from here.
        git(folder, "remote", "add", "origin", RECIPES)
        git(folder, "config", "remote.origin.promisor", "true")
        found = git(folder, "ls-tree", "--name-only", row["commit"],
                    f"main/{row['source']}", f"community/{row['source']}").decode().split()
        if len(found) != 1:
            raise Missing(f"{RECIPES} has no recipe of {row['source']} at {row['commit']}")
        names = git(folder, "ls-tree", "--name-only", f"{row['commit']}:{found[0]}").decode().splitlines()
        data = git(folder, "archive", "--format=tar", row["commit"], found[0])
        text = git(folder, "show", f"{row['commit']}:{found[0]}/APKBUILD").decode()
    listed = originals(text)
    if not listed and re.search(r"^source=.*\w", text, re.M):
        raise Missing(f"the recipe of {row['source']} has no checksums")
    return data, [(digest, name) for digest, name in listed if name not in names]


def original(row, digest, name):
    return checked(f"{ORIGINALS}/{row['release']}/{quote(name)}", "sha512", digest)


def alpine(row):
    if "commit" not in row:
        raise Missing(f"{row['name']} {row['version']} isn't by Alpine")
    data, others = recipe(row)
    found = {f"alpine/{row['source']}-{row['number']}-{row['release']}.recipe.tar": data}
    for digest, name in others:
        # The same archive is often in two releases of Alpine, and then it is here once.
        found[f"alpine/originals/{name}"] = original(row, digest, name)
    return found


def appimage(row):
    """What the runtime of the AppImage is built from. All of it: whoever wants to change the
    LGPL part has to be able to build the program again."""
    file = row["place"].rsplit("/", 1)[1]
    return {f"appimage/{row['source']}-{file}": checked(row["place"], "sha256", row["sha256"])}


def runtime():
    listed = json.loads(RUNTIME.read_text(encoding="utf-8"))
    for one in listed["parts"]:
        row = {"kind": "AppImage", "source": one["name"].replace(" ", "-"), "number": one["version"],
               "place": one["source"], "sha256": one["sha256"]}
        yield row, {one["name"]: {"the AppImage"}}


def python(row):
    place = BUNDLED.get((row["source"], row["number"]))
    if ":" not in row["name"] or not place:
        raise Missing(f"nobody has written down where the source of {row['name']} {row['version']} is")
    address, digest = place
    file = address.rsplit("/", 1)[1]
    return {f"python/{row['source']}-{row['number']}/{file}": checked(address, "sha256", digest)}


def wanted(folder):
    """Each source once, and for which packages it is."""
    found = {}
    for file in sorted(pathlib.Path(folder).rglob("*.json")):
        for row in json.loads(file.read_text(encoding="utf-8")):
            if row["gpl"]:
                key = (row["kind"], row["source"], row["number"], row.get("commit", ""))
                users = found.setdefault(key, (row, {}))[1]
                users.setdefault(row["name"], set()).add(row["image"])
    if not found:
        raise Missing("the lists name nothing under the GPL, so these aren't the right lists")
    return [found[key] for key in sorted(found)]


class Archives:
    """Tar files that stay below the limit. What is in them is packed already."""

    def __init__(self, out):
        self.out, self.number, self.size, self.tar, self.places = out, 0, 0, None, {}

    def add(self, name, data):
        if name in self.places:
            if self.places[name][1] != hashlib.sha256(data).digest():
                raise Missing(f"there are two different files {name}")
            return self.places[name][0]
        # Each file has a header, and is filled up to whole blocks.
        size = len(data) + 4096
        if self.tar is None or self.size + size > LIMIT:
            self.close()
            self.number, self.size = self.number + 1, 0
            self.tar = tarfile.open(self.out / f"aulora-sources-{self.number}.tar", "w")
        info = tarfile.TarInfo(f"aulora-sources/{name}")
        info.size = len(data)
        self.tar.addfile(info, io.BytesIO(data))
        self.size += size
        self.places[name] = (self.number, hashlib.sha256(data).digest())
        return self.number

    def close(self):
        if self.tar:
            self.tar.close()


INTRODUCTION = """\
The sources of what is in Aulora's images under the GPL or LGPL, as Debian, Alpine, the Postgres
project and AlmaLinux published them. We changed nothing. The version of each is the one in the
lists `aulora-<image>-<processor>-packages.txt`.

appimage/ has everything that the program at the beginning of the AppImage for Linux is built from.
It contains libfuse under the LGPL, changed by patches/libfuse in the source of that program, whose
scripts/ build it.

A Debian source is several files, and `dpkg-source -x` with the .dsc puts them together. Of Alpine
there is a recipe with all its changes, and what it builds from is in alpine/originals.
"""


def archive(folder, out, strict, more=()):
    out = pathlib.Path(out)
    out.mkdir(parents=True, exist_ok=True)
    how = {"Debian": debian, "Alpine": alpine, "Python": python, "AppImage": appimage}
    archives, lines, missing = Archives(out), [INTRODUCTION], []

    def one(entry):
        try:
            return entry, how[entry[0]["kind"]](entry[0]), None
        except Missing as error:
            return entry, {}, str(error)

    # Few at once, because these servers are for everybody.
    with concurrent.futures.ThreadPoolExecutor(4) as workers:
        for (row, users), files, problem in workers.map(one, [*wanted(folder), *more]):
            name = f"{row['kind']}: {row['source']} {row['number']}"
            lines.append(name)
            lines += [f"  for {package} in {', '.join(sorted(images))}" for package, images in sorted(users.items())]
            if problem:
                missing.append(f"{name}: {problem}")
                lines.append("  MISSING here. The list says where it should be")
            for file, data in files.items():
                lines.append(f"  aulora-sources-{archives.add(file, data)}.tar  {file}")
            lines.append("")
    archives.close()
    (out / "aulora-sources.txt").write_text("\n".join(lines), encoding="utf-8")
    for problem in missing:
        print(f"::{'error' if strict else 'warning'} title=A source is missing::{problem}")
    print(f"{len(archives.places)} files in {archives.number} archives, {len(missing)} sources missing")
    if not archives.number:
        raise Missing("there is no source at all")
    if missing and strict:
        raise Missing("whatever becomes public needs all of its sources")


NAMED = re.compile(r"(?:LICEN[CS]E|COPYING|COPYRIGHT|PATENTS)(?:[.-][A-Za-z0-9-]+)*|README\.ijg", re.I)
# Not at the top of their source.
DEEPER = {"docs/FTL.TXT", "Documentation/licenses/COPYING.BSD-3-Clause"}


def found_texts(data):
    with tarfile.open(fileobj=io.BytesIO(data)) as tar:
        for member in tar:
            name = member.name.removeprefix("./").split("/", 1)[-1]
            if not member.isfile() or not (name in DEEPER or "/" not in name and NAMED.fullmatch(name)):
                continue
            raw = tar.extractfile(member).read()
            try:
                text = raw.decode()
            except UnicodeDecodeError:
                text = raw.decode("latin-1")
            # The GNU texts are in common/.
            if not re.match(r"\s*GNU (LESSER )?GENERAL PUBLIC LICENSE", text):
                yield name, text.replace("\r\n", "\n").strip("\n")


def texts(root, out):
    root, out, left = pathlib.Path(root), pathlib.Path(out), []
    for row in {row["source"]: row for row in needs_text(root, out)}.values():
        name, version = row["source"], re.sub(r"-r\d+$", "", row["version"])
        parts = []
        for digest, file in recipe(row)[1]:
            if not re.search(r"\.t(ar\.|gz)", file):
                continue
            seen = {}
            try:
                data = original(row, digest, file)
            except Missing as error:
                # libyuv's server packs its archive anew each time. The recipe has a sum of the files then.
                left.append(f"{name} {version}: {error}")
                continue
            for title, text in sorted(found_texts(data)):
                seen.setdefault(text, title)
            if seen:
                parts.append(f"From {file}, the source that Alpine builds {name} {version} of.\n"
                             f"{ORIGINALS}/{row['release']}/{file}\nsha512 {digest}\n")
                parts += [f"== {title}\n\n{text}\n" for text, title in seen.items()]
        if parts:
            (out / sources.text_name(row)).write_text("\n".join(parts), encoding="utf-8")
        else:
            left.append(f"{name} {version} ({row['licence']}): {row['place']}")
    if left:
        raise Missing("somebody has to look for the text of these:\n" + "\n".join(left))


def needs_text(root, out):
    for row in sources.alpine(root):
        try:
            sources.alpine_texts(root, row, out)
        except sources.Unknown:
            yield row


def main(args):
    match args:
        case ["archive", folder, out, *strict] if strict in ([], ["--strict"]):
            archive(folder, out, bool(strict), runtime())
        case ["texts", root, out]:
            texts(root, out)
        case _:
            sys.exit(__doc__)


if __name__ == "__main__":
    try:
        main(sys.argv[1:])
    except (Missing, sources.Unknown) as error:
        sys.exit(f"collect.py: {error}")
