#!/usr/bin/env python3
"""Lists what an image contains of a system and of Python, each with its version, its licence and
the place of its source. It reads what the package managers wrote down, so nobody keeps the
list by hand.

  sources.py <name of the image> <folder with its files> <licences/alpine> <output folder>

The Dockerfile runs it for each image. The build stops if a source has no known place, or if a
licence that has to be given along with a package isn't there. packages.txt is for people, and
collect.py reads packages.json."""
import email.parser
import json
import pathlib
import re
import shutil
import sys
from urllib.parse import quote

APORTS = "https://git.alpinelinux.org/aports/tree/?id="
GPL = re.compile(r"\b[AL]?GPL|General Public Licen[sc]e")
# These lie in common/ beside the list, once for all.
COMMON = {
    "GPL-1.0": "GPL-1", "GPL-2.0": "GPL-2", "GPL-3.0": "GPL-3", "LGPL-2.0": "LGPL-2", "LGPL-2.1": "LGPL-2.1",
    "LGPL-3.0": "LGPL-3", "Apache-2.0": "Apache-2.0", "MPL-2.0": "MPL-2.0",
}
# Nobody has to give these along.
FREE = {"0BSD", "Public-Domain", "Public Domain"}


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
            text = f"usr/share/doc/{name}/copyright"
            if not (root / text).is_file():
                raise Unknown(f"the licence of {name} {version} isn't in the image")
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
            yield {
                "kind": "Debian", "name": name, "version": version, "licence": "", "texts": [f"/{text}"],
                "source": origin, "number": number, "place": place,
                # Debian names no licence in its list, so this is about every part of the package.
                "gpl": bool(GPL.search((root / text).read_text(encoding="utf-8", errors="replace"))),
            }


def terms(licence):
    return re.split(r" (?:AND|OR) ", licence.replace("(", "").replace(")", ""))


def shared(term):
    return COMMON.get(re.sub(r"(-only|-or-later|\+)?( WITH .*)?$", "", term))


def alpine(root):
    file = root / "lib/apk/db/installed"
    if not file.is_file():
        return
    release = (root / "etc/alpine-release").read_text(encoding="utf-8").strip()
    for block in file.read_text(encoding="utf-8").strip().split("\n\n"):
        package = {}
        for line in block.splitlines():
            package.setdefault(line[:1], line[2:])
        name, version, licence = package["P"], package["V"], package.get("L", "")
        row = {
            "kind": "Alpine", "name": name, "version": version, "licence": licence,
            "source": package.get("o") or name, "number": version, "gpl": bool(GPL.search(licence)),
        }
        nginx = re.fullmatch(r"(\d+\.\d+\.\d+).*-r(\d+)", version)
        if "@f5.com" in package.get("m", "") or "@nginx.com" in package.get("m", ""):
            if not nginx:
                raise Unknown(f"{name} {version} is by nginx, in a version of another form")
            row["place"] = f"https://github.com/nginx/pkg-oss/tree/{nginx[1]}-{nginx[2]}"
        elif re.fullmatch(r"[0-9a-f]{40}", package.get("c", "")):
            row["place"] = f"{APORTS}{package['c']}"
            row["commit"] = package["c"]
            row["release"] = "v" + ".".join(release.split(".")[:2])
        else:
            raise Unknown(f"{name} {version} doesn't say from what it was built")
        yield row


def alpine_texts(root, row, given):
    """Where the licence of a package is. Alpine leaves most of them out of its images."""
    own = sorted((root / "usr/share/licenses" / row["name"]).glob("*"))
    if own:
        return [f"/usr/share/licenses/{row['name']}/{path.name}" for path in own], None
    if not row["licence"]:
        raise Unknown(f"{row['name']} {row['version']} names no licence")
    texts = [f"common/{shared(term)}" for term in terms(row["licence"]) if shared(term)]
    if all(shared(term) or term in FREE for term in terms(row["licence"])):
        return texts, None
    file = given / text_name(row)
    if not file.is_file():
        raise Unknown(
            f"{row['name']} {row['version']} is under {row['licence']}, and licenses/alpine/{file.name} is "
            "missing. collect.py says how to get it"
        )
    return [*texts, f"alpine/{file.name}"], file


def text_name(row):
    """A text is for one version of a source, however often Alpine has packed it."""
    return f"{row['source']}-{re.sub(r'-r[0-9]+$', '', row['version'])}.txt"


def python(root):
    for file in sorted(root.glob("usr/local/lib/python3*/site-packages/*.dist-info/METADATA")):
        package = email.parser.HeaderParser().parsestr(file.read_text(encoding="utf-8"))
        name, version = package["Name"], package["Version"]
        said = package["License-Expression"] or package["License"] or ""
        # Some write the whole licence there.
        if not said or "\n" in said or len(said) > 80:
            kinds = [kind.split(" :: ")[-1] for kind in package.get_all("Classifier", [])
                     if kind.startswith("License ::")]
            said = ", ".join(kinds) or "see its text"
        texts = [path for path in sorted(file.parent.rglob("*"))
                 if path.is_file() and re.search(r"licen[cs]e|copying|notice", path.name, re.I)]
        row = {
            "kind": "Python", "name": name, "version": version, "licence": said,
            "texts": [f"/{path.relative_to(root)}" for path in texts],
            "source": name, "number": version, "gpl": bool(GPL.search(said)),
            "place": f"https://pypi.org/project/{quote(name)}/{quote(version)}/#files",
        }
        yield row
        # numpy brings libraries of others along, and says so in the text of its licence.
        for text in texts:
            parts = re.findall(r"^Name: (.+)\nFiles: (.+)\n((?:.+\n)*?)License: (.+)$",
                               text.read_text(encoding="utf-8", errors="replace"), re.M)
            for part, files, _, licence in parts:
                if GPL.search(licence) and any(any(file.parent.parent.glob(f"{one}*")) for one in files.split()):
                    yield {**row, "name": f"{name}: {part}", "licence": licence, "gpl": True}


INTRODUCTION = """\
What {image} contains of a system and of Python ({system}).
Made from the lists in the image while it was built. We changed none of these packages.

Aulora's own programs aren't here, nor the crates and fonts inside of them. Their licences are
in the files `aulora-*-licenses.txt` of the release.

A place that begins with / is in the image, and any other is beside this file.
"""
EXPLAINED = {
    "Alpine": (
        "The source is a state of Alpine's repository. In it, main/<source> or community/<source>\n"
        "has the recipe, all changes and the address of the original. Alpine keeps the originals at\n"
        "https://distfiles.alpinelinux.org/distfiles/ too."
    ),
    "Python": "The files with .tar.gz there are the source.",
}


def write(image, root, given, out):
    root, given, out = pathlib.Path(root), pathlib.Path(given), pathlib.Path(out)
    rows = [*debian(root), *alpine(root), *python(root)]
    if all(row["kind"] == "Python" for row in rows):
        raise Unknown(f"{image} has no list of its packages at a known place")
    out.mkdir(parents=True, exist_ok=True)
    for row in rows:
        if row["kind"] == "Alpine":
            row["texts"], file = alpine_texts(root, row, given)
            if file:
                (out / "alpine").mkdir(exist_ok=True)
                shutil.copyfile(file, out / "alpine" / file.name)
        row["image"] = image
    system = re.search(r'^PRETTY_NAME="?([^"\n]*)', (root / "etc/os-release").read_text(encoding="utf-8"), re.M)[1]
    lines = [INTRODUCTION.format(image=image, system=system)]
    for kind in ("Debian", "Alpine", "Python"):
        packages = sorted((row for row in rows if row["kind"] == kind), key=lambda row: row["name"])
        if not packages:
            continue
        lines += [f"== {kind}: {len(packages)}", *([EXPLAINED[kind]] if kind in EXPLAINED else []), ""]
        for row in packages:
            lines += [f"{row['name']} {row['version']}"]
            lines += [f"  licence: {row['licence']}"] if row["licence"] else []
            # Alpine's packages have all that they need, or the build has stopped above.
            none = "none needed" if kind == "Alpine" else "not in the package"
            lines += [f"  text:    {text}" for text in row["texts"] or [none]]
            lines += [f"  source:  {row['source']} {row['number']}", f"  {row['place']}", ""]
    (out / "packages.txt").write_text("\n".join(lines), encoding="utf-8")
    (out / "packages.json").write_text(json.dumps(rows, indent=1) + "\n", encoding="utf-8")
    print(f"{image}: {len(rows)} packages, {sum(row['gpl'] for row in rows)} of them with parts under the GPL or LGPL")


if __name__ == "__main__":
    try:
        write(*sys.argv[1:])
    except Unknown as error:
        sys.exit(f"sources.py: {error}")
