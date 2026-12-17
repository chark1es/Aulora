"""Bind native M0a runs to reviewed fixtures independently of the build SHA."""
import re
import sys
from hashlib import sha256
from pathlib import Path

from baseline import git

ROOT = Path(__file__).resolve().parent
PIN = "evidence/m0a/inputs.txt"
UI = "crates/ui-gpui"
FIXTURES = ("controls.txt", "focus.txt", "trace.txt", "reader.md", "messages.sha256", "ime.txt")


def paths():
    yield from (f"{UI}/fixtures/{name}" for name in FIXTURES)
    yield from sorted(p.name for p in ROOT.glob("*.py"))
    yield from (f"{UI}/src/{name}.rs" for name in ("chat", "replay", "trace"))
    yield from sorted(p.relative_to(ROOT).as_posix() for p in (ROOT / UI / "src/trace").rglob("*.rs"))
    yield from sorted(p.relative_to(ROOT).as_posix() for p in (ROOT / UI / "examples").rglob("*.rs"))


def manifest(commit):
    if not re.fullmatch("[0-9a-f]{40}", commit):
        raise ValueError("invalid qualification inputs commit")
    lines = [f"commit={commit}"]
    for name in paths():
        data = git("show", f"{commit}:rust/{name}").encode()
        if (ROOT / name).read_bytes() != data:
            raise ValueError(f"qualification input differs from {commit}: {name}")
        lines.append(f"{sha256(data).hexdigest()}  {name}")
    return "\n".join(lines) + "\n"


def verify_inputs():
    record = git("show", f"HEAD:rust/{PIN}")
    commit = record.splitlines()[0].removeprefix("commit=")
    if (ROOT / PIN).read_bytes() != record.encode() or record != manifest(commit):
        raise ValueError("qualification inputs.txt differs from committed inputs")
    git("merge-base", "--is-ancestor", commit, "HEAD")
    return commit


def verify_run(directory, commit):
    path = directory / "commit.txt"
    if not path.is_file() or path.read_bytes() != f"{commit}\n".encode():
        raise ValueError(f"{path} must record the qualification inputs commit {commit}")


if __name__ == "__main__":
    if sys.argv[1:] == ["--draft"]:
        sys.stdout.buffer.write(manifest(git("rev-parse", "HEAD").strip()).encode())
    elif sys.argv[1:] == ["--verify"]:
        print(verify_inputs())
    else:
        sys.exit("usage: python qualification_inputs.py --draft|--verify")
