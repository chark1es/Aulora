#!/usr/bin/env python3
"""Lists what an image contains of a system and of Python, each with its version and the place
of its source. It reads what the package managers wrote down, so nobody keeps the list by hand.

  sources.py <name of the image> <folder with its files> <output folder>

The Dockerfile runs it for each image. It stops if it can't say where a source is."""
import email.parser
import pathlib
import re
import sys
from urllib.parse import quote

APORTS = "https://git.alpinelinux.org/aports/tree/?id="


class Unknown(Exception):
    pass


def paragraphs(text):
    """Of dpkg's list. Only the first line of a field is needed here."""
    for block in re.split(r"\n\s*\n", text.strip()):
        fields = re.findall(r"^([A-Za-z-]+):[ \t]*(.*)$", block, re.M)
        if fields:
            yield dict(fields)


def debian(root):
    folder = root / "var/lib/dpkg"
    files = [folder / "status"] if (folder / "status").is_file() else []
    # An image without a package manager has a file for each package.
    if (folder / "status.d").is_dir():
        files += [path for path in sorted((folder / "status.d").iterdir()) if path.suffix != ".md5sums"]
    for file in files:
        for package in paragraphs(file.read_text(encoding="utf-8")):
            # What was removed and left its settings behind isn't in the image.
            if not package.get("Status", "installed").endswith("installed"):
                continue
            name, version = package["Package"], package["Version"]
            # "glibc", or "gcc-14 (14.2.0-19)" if the version is another one.
            source = re.fullmatch(r"(\S+)(?: \((\S+)\))?", package.get("Source") or name)
            if not source:
                raise Unknown(f"{name} comes from {package['Source']}")
            origin, number = source[1], source[2] or version
            if ".pgdg" in number:
                # Those of the Postgres project. Debian doesn't have them, and this keeps old ones.
                start = origin[:4] if origin.startswith("lib") else origin[0]
                place = f"https://apt-archive.postgresql.org/pub/repos/apt/pool/main/{start}/{origin}/"
            else:
                place = f"https://snapshot.debian.org/package/{quote(origin)}/{quote(number)}/"
            yield name, version, f"/usr/share/doc/{name}/copyright", f"{origin} {number}", place


def alpine(root):
    file = root / "lib/apk/db/installed"
    if not file.is_file():
        return
    for block in file.read_text(encoding="utf-8").strip().split("\n\n"):
        package = {}
        for line in block.splitlines():
            package.setdefault(line[:1], line[2:])
        name, version, origin = package["P"], package["V"], package.get("o") or package["P"]
        nginx = re.fullmatch(r"(\d+\.\d+\.\d+).*-r(\d+)", version)
        if "@f5.com" in package.get("m", "") or "@nginx.com" in package.get("m", ""):
            if not nginx:
                raise Unknown(f"{name} {version} is by nginx, in a version of another form")
            place = f"https://github.com/nginx/pkg-oss/tree/{nginx[1]}-{nginx[2]}"
        elif re.fullmatch(r"[0-9a-f]{40}", package.get("c", "")):
            place = f"{APORTS}{package['c']}"
        else:
            raise Unknown(f"{name} {version} doesn't say from what it was built")
        yield name, version, package.get("L", ""), origin, place


def python(root):
    for file in sorted(root.glob("usr/local/lib/python3*/site-packages/*.dist-info/METADATA")):
        package = email.parser.HeaderParser().parsestr(file.read_text(encoding="utf-8"))
        name, version = package["Name"], package["Version"]
        said = package["License-Expression"] or package["License"] or ""
        # Some write the whole licence there.
        if not said or "\n" in said or len(said) > 80:
            kinds = [kind.split(" :: ")[-1] for kind in package.get_all("Classifier", [])
                     if kind.startswith("License ::")]
            said = ", ".join(kinds) or f"see {file.parent.name}"
        place = f"https://pypi.org/project/{quote(name)}/{quote(version)}/#files"
        yield name, version, said, name, place


INTRODUCTION = """\
What {image} contains of a system and of Python ({system}).
Made from the lists in the image while it was built. We changed none of these packages.

Aulora's own programs aren't here, nor the crates and fonts inside of them. Their licences are
in the files `aulora-*-licenses.txt` of the release.
"""
EXPLAINED = {
    "Debian": "The licence is the text at that place in the image.",
    "Alpine": (
        "The source is a state of Alpine's repository. In it, main/<source> or community/<source>\n"
        "has the recipe, all changes and the address of the original. Alpine keeps the originals at\n"
        "https://distfiles.alpinelinux.org/distfiles/ too."
    ),
    "Python": "The files with .tar.gz there are the source.",
}


def write(image, root, out):
    root, out = pathlib.Path(root), pathlib.Path(out)
    found = {"Debian": sorted(debian(root)), "Alpine": sorted(alpine(root)), "Python": sorted(python(root))}
    if not found["Debian"] and not found["Alpine"]:
        raise Unknown(f"{image} has no list of its packages at a known place")
    release = (root / "etc/os-release").read_text(encoding="utf-8")
    system = re.search(r'^PRETTY_NAME="?([^"\n]*)', release, re.M)[1]
    lines = [INTRODUCTION.format(image=image, system=system)]
    for kind, packages in found.items():
        if not packages:
            continue
        lines += [f"== {kind}: {len(packages)}", EXPLAINED[kind], ""]
        for name, version, licence, source, place in packages:
            lines += [f"{name} {version}", f"  licence: {licence}", f"  source:  {source}", f"  {place}", ""]
    out.mkdir(parents=True, exist_ok=True)
    (out / "packages.txt").write_text("\n".join(lines), encoding="utf-8")
    print(f"{image}: " + ", ".join(f"{len(packages)} of {kind}" for kind, packages in found.items()))


if __name__ == "__main__":
    try:
        write(*sys.argv[1:])
    except Unknown as error:
        sys.exit(f"sources.py: {error}")
