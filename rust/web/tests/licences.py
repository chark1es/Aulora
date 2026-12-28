#!/usr/bin/env python3
"""Fails if a built client has something in it that its page of licences doesn't show.

usage, from rust/web: tests/licences.py <built client>

deploy/release/release.py collects the page from Cargo's metadata while the client is built.
This asks `cargo tree` instead, looks at the files that were built, and holds
licenses/inventory.toml to both. That lists what no package says of itself.
"""

import html
import re
import subprocess
import sys
import tomllib
from pathlib import Path

WEB = Path(__file__).resolve().parent.parent
# Every program with the files that it becomes. release.py has the same programs in WEB.
PROGRAMS = {
    "aulora-web": r"app|part-\w+",
    "aulora-web-guest": r"guest(-part-\w+)?",
    "aulora-web-quiet": "quiet",
    "aulora-web-cover": "cover",
}
# It has nothing but our own code and the weights that the inventory names.
ALONE = {"aulora-web-cover"}


def packages(program):
    tree = ["cargo", "tree", "--locked", "-p", program, "--target", "wasm32-unknown-unknown",
            "-e", "normal,no-proc-macro", "--prefix", "none", "--format", "{p}"]
    done = subprocess.run(tree, cwd=WEB, capture_output=True, text=True, check=True)
    # Ours have a path behind the version.
    return set(re.findall(r"^(\S+ )v(\S+)(?: \(\*\))?$", done.stdout, re.MULTILINE))


def same(text):
    """Lines can end differently."""
    return " ".join(text.split())


def problems(client):
    page = (client / "licences.html").read_text()
    shown = {html.unescape(name) for name in re.findall(r"<li><strong>(.*?)</strong>", page)}
    texts = {same(html.unescape(text)) for text in re.findall(r"<pre>\n(.*?)</pre>", page, re.DOTALL)}
    for program in PROGRAMS:
        found = packages(program)
        if len(found) < 5 and program not in ALONE:
            yield f"cargo tree says little about {program}"
        for name, version in sorted(found):
            if name + version not in shown:
                yield f"{program} has {name}{version}, and the page doesn't show it"
    for name in ("DM Sans", "Space Grotesk", "The Rust Standard Library"):
        if name not in shown:
            yield f"the page doesn't show {name}"
    for notice in sorted((WEB.parent / "crates/client-emoji/licenses").glob("*.txt")):
        if same(notice.read_text()) not in texts:
            yield f"the page lacks {notice.name} of the emojis"

    files = {file.name: file.read_bytes() for file in (client / "assets").glob("*.wasm")}
    own = re.compile(rf"({'|'.join(PROGRAMS.values())})\.[0-9a-f]+\.wasm")
    for name in sorted(files):
        if not own.fullmatch(name):
            yield f"nobody has said what {name} is"
    if not any(b"/licences.html" in body for body in files.values()):
        yield "nothing in the client leads to the page"
    if '"/licences.html"' not in (client / "sw.js").read_text():
        yield "the page isn't there without a connection"

    inventory = WEB / "licenses/inventory.toml"
    if not inventory.exists():
        return
    lock = tomllib.loads((WEB / "Cargo.lock").read_text())["package"]
    for one in tomllib.loads(inventory.read_text())["component"]:
        name = one["name"]
        versions = [package["version"] for package in lock if package["name"] == one["package"]]
        if versions != [one["version"]]:
            yield f"{name}: the inventory says {one['version']}, and Cargo.lock has {versions}"
        if not list((client / "assets").glob(one["built"])):
            yield f"{name}: nothing in the client is called {one['built']}"
        notices = (WEB / one["notices"]).read_text()
        # Of a crate of ours, the version says nothing about what is in it.
        ours = any(package["name"] == one["package"] and "source" not in package for package in lock)
        if one["source" if ours else "version"] not in notices:
            yield f"{name}: {one['notices']} is for another version"
        if same(notices) not in texts:
            yield f"{name}: the page doesn't have {one['notices']} as it is here"


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    found = list(problems(Path(sys.argv[1])))
    for problem in found:
        print(problem, file=sys.stderr)
    print(f"{len(found)} problems with the licences")
    sys.exit(bool(found))


if __name__ == "__main__":
    main()
