#!/usr/bin/env python3
"""Holds licenses/inventory.toml to Cargo.lock and to a built client.

usage, from rust/web: tests/licences.py <built client>
"""

import json
import re
import sys
import tomllib
from pathlib import Path

# Files that the client itself is made of. Any other Wasm needs an entry.
OWN = re.compile(r"(app|part-\w+|guest|guest-part-\w+)\.[0-9a-f]+\.wasm")


def problems(web, client):
    inventory = tomllib.loads((web / "licenses/inventory.toml").read_text())["component"]
    lock = tomllib.loads((web / "Cargo.lock").read_text())["package"]
    assets = client / "assets"
    index = (client / "index.html").read_text()
    texts = {file.name: file.read_text() for file in assets.glob("*.txt")}
    listed = set()
    if not inventory:
        yield "the inventory is empty"
    for one in inventory:
        name = one["name"]
        versions = [package["version"] for package in lock if package["name"] == one["package"]]
        if versions != [one["version"]]:
            yield f"{name}: the inventory says {one['version']}, and Cargo.lock has {versions}"
        built = [file.name for file in assets.glob(one["built"])]
        listed.update(built)
        if not built:
            yield f"{name}: nothing in the client is called {one['built']}"
        notices = (web / one["notices"]).read_text()
        if one["version"] not in notices:
            yield f"{name}: {one['notices']} is for another version"
        shipped = [file for file, text in texts.items() if text == notices]
        if not shipped:
            yield f"{name}: {one['notices']} isn't in the client as it is here"
        elif not any(f"/assets/{file}" in index for file in shipped):
            yield f"{name}: the client has {shipped[0]}, and its page doesn't name it"
    for file in sorted(assets.glob("*.wasm")):
        if file.name not in listed and not OWN.fullmatch(file.name):
            yield f"{file.name} isn't in the inventory"


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    found = list(problems(Path(__file__).resolve().parent.parent, Path(sys.argv[1])))
    for problem in found:
        print(problem, file=sys.stderr)
    print(json.dumps({"problems": len(found)}))
    sys.exit(bool(found))


if __name__ == "__main__":
    main()
