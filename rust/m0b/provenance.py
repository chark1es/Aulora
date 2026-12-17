"""Tie the diagnostic to its build and refuse stale or edited evidence."""
import json
import re
import subprocess
import sys
from hashlib import sha256
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
REPORT = "evidence/m0b"
INPUTS = (".cargo", "Cargo.toml", "Cargo.lock", "rust-toolchain.toml",
          "apps", "crates", "licenses", "m0b", "server")


def git(*args):
    return subprocess.check_output(["git", *args], cwd=ROOT).decode().strip()


def digest(path):
    return sha256(path.read_bytes()).hexdigest()


def evidence(out):
    return {path.name: digest(path) for path in sorted(out.glob("*.csv"))} | {
        "report.json": digest(out / "report.json")}


def record(out):
    build = {"commit": git("rev-parse", "HEAD"),
             "binaries": {name: digest(ROOT / "target/debug" / name)
                          for name in ("aulora-desktop", "aulora-server")},
             "evidence": evidence(out)}
    (out / "build.json").write_text(json.dumps(build, indent=2) + "\n")


def verify():
    build = json.loads(git("show", f"HEAD:rust/{REPORT}/build.json"))
    revision = build["commit"]
    if not re.fullmatch("[0-9a-f]{40}", revision):
        raise ValueError("invalid build commit")
    git("merge-base", "--is-ancestor", revision, "HEAD")
    for paths, base in ((INPUTS, revision), ((REPORT,), "HEAD")):
        if (git("diff", "--name-only", base, "--", *paths)
                or git("diff", "--name-only", base, "HEAD", "--", *paths)
                or git("ls-files", "--others", "--exclude-standard", "--", *paths)):
            raise ValueError(f"stale M0b evidence since {base}")
    if build["evidence"] != evidence(ROOT / REPORT):
        raise ValueError("diagnostic evidence digest mismatch")
    print(revision)


if __name__ == "__main__":
    if sys.argv[1:] != ["--verify"]:
        sys.exit("usage: python m0b/provenance.py --verify")
    verify()
