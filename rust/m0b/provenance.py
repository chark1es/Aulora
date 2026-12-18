"""Bind both diagnostic captures to the locked Cargo build and its executables."""
import argparse
import json
import re
import subprocess
from hashlib import sha256
from pathlib import Path

from attempts import attempts, series
from contention import verify_contention

ROOT = Path(__file__).resolve().parents[1]
REPORT = "evidence/m0b"
INPUTS = (".cargo", "Cargo.toml", "Cargo.lock", "rust-toolchain.toml",
          "apps", "crates", "licenses", "m0b", "server")
BINARIES = {name: ROOT / "target/debug" / name for name in ("aulora-desktop", "aulora-server")}
BUILD = ["cargo", "build", "--workspace", "--all-targets", "--locked", "--message-format=json"]


def git(*args):
    return subprocess.check_output(["git", *args], cwd=ROOT).decode().strip()


def clean_revision():
    if git("status", "--porcelain", "--untracked-files=all"):
        raise ValueError("dirty worktree, commit or remove changes before recording")
    return git("rev-parse", "HEAD")


def digest(path):
    with path.open("rb") as stream:
        result = sha256()
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            result.update(chunk)
        return result.hexdigest()


def evidence(out):
    return {path.name: digest(path) for path in sorted(out.glob("*.csv"))} | {
        "report.json": digest(out / "report.json")}


def executables():
    return {name: digest(path) for name, path in BINARIES.items()}


def build_manifest(out):
    revision = clean_revision()
    artifacts = subprocess.check_output(BUILD, cwd=ROOT, text=True)
    emitted = {Path(item["executable"]) for item in map(json.loads, artifacts.splitlines())
               if item.get("executable") and item["target"]["kind"] == ["bin"]}
    if not emitted.issuperset(BINARIES.values()):
        raise ValueError("unexpected Cargo executable paths")
    manifest = {"commit": revision, "command": BUILD, "binaries": executables(),
                "compiler": subprocess.check_output(["rustc", "-Vv"], cwd=ROOT, text=True)}
    (out / "cargo.json").write_text(json.dumps(manifest, indent=2) + "\n")
    return manifest


def record(out, manifest=None):
    revision = clean_revision()
    actual = executables()
    if not manifest or manifest["commit"] != revision or actual != manifest["binaries"]:
        raise ValueError("build changed during capture")
    build = {"commit": revision, "binaries": actual, "evidence": evidence(out),
             "manifest_sha256": digest(out / "cargo.json")}
    (out / "build.json").write_text(json.dumps(build, indent=2) + "\n")


def check_manifest(build, manifest):
    binaries = build["binaries"]
    if (set(binaries) != set(BINARIES)
            or not all(re.fullmatch("[0-9a-f]{64}", value) for value in binaries.values())
            or manifest["binaries"] != binaries or manifest["command"] != BUILD
            or manifest["commit"] != build["commit"] or not manifest["compiler"].startswith("rustc ")):
        raise ValueError("diagnostic executable manifest mismatch")


def verify_run(sender, local=False, strict=False):
    out = attempts(series(clean_revision(), sender))[-1] if local else ROOT / REPORT / sender
    source = ((out / "build.json").read_text() if local
              else git("show", f"HEAD:rust/{REPORT}/{sender}/build.json"))
    build = json.loads(source)
    if local and build["commit"] != clean_revision():
        raise ValueError("local diagnostic from another revision")
    manifest = json.loads((out / "cargo.json").read_text())
    check_manifest(build, manifest)
    if digest(out / "cargo.json") != build["manifest_sha256"] or evidence(out) != build["evidence"]:
        raise ValueError("diagnostic evidence digest mismatch")
    report = json.loads((out / "report.json").read_text())
    if report["sender"] != sender or report["diagnostic"] is not True:
        raise ValueError("wrong diagnostic direction or classification")
    receiver = "theo" if sender == "mira" else "mira"
    verify_contention(out, receiver, report, strict)
    if strict and (report["contention"]["warned"] or report["attempts"] != 1100):
        raise ValueError("diagnostic warning or unexpected retries")
    return manifest


def verify_executables(expected, strict=False):
    missing = [name for name, path in BINARIES.items() if not path.is_file()]
    if missing:
        if strict:
            raise ValueError(f"missing diagnostic executables: {missing}")
        subprocess.run(BUILD, cwd=ROOT, stdout=subprocess.DEVNULL, check=True)
    if executables() != expected:
        raise ValueError("diagnostic executable digest mismatch")


def verify(strict=False, local_capture=None):
    manifest = verify_run("mira", strict=strict)
    if manifest != verify_run("theo", strict=strict):
        raise ValueError("directions used different builds")
    revision = manifest["commit"]
    if not re.fullmatch("[0-9a-f]{40}", revision):
        raise ValueError("invalid build commit")
    git("merge-base", "--is-ancestor", revision, "HEAD")
    for paths, base in ((INPUTS, revision), ((REPORT,), "HEAD")):
        if (git("diff", "--name-only", base, "--", *paths)
                or git("diff", "--name-only", base, "HEAD", "--", *paths)
                or git("ls-files", "--others", "--exclude-standard", "--", *paths)):
            raise ValueError(f"stale M0b evidence since {base}")
    if local_capture:
        # A different build host cannot reproduce path-dependent debug binaries.
        manifest = verify_run(local_capture, local=True, strict=False)
    verify_executables(manifest["binaries"], strict)
    print(f"archived build {revision}, verified executables for {manifest['commit']}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--verify", action="store_true", required=True)
    parser.add_argument("--strict", action="store_true", help="fail instead of building missing executables")
    parser.add_argument("--local-capture", choices=("mira", "theo"),
                        help="compare executables against a fresh diagnostic on this build host")
    options = parser.parse_args()
    verify(options.strict, options.local_capture)
