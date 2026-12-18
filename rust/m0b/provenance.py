"""Bind both diagnostic captures to the locked Cargo build and its executables."""
import argparse
import json
import math
import re
import subprocess
from hashlib import sha256
from pathlib import Path
from zipfile import ZipFile

from attempts import attempts, describe, series, summarize
from contention import verify_contention
from quiet import SETUP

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
    if "environment" in manifest:
        build["environment"] = manifest["environment"]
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


def archived_digest(out):
    with ZipFile(out / "traces.zip") as archive:
        names = archive.namelist()
        if len(set(names)) != len(names) or any(not re.fullmatch(r"[a-z-]+[.]csv", n) for n in names):
            raise ValueError("unexpected archive member")
        return {name: sha256(archive.read(name)).hexdigest() for name in names}


def verify_trial(out, revision, sender, current):
    build = json.loads((out / "build.json").read_text())
    manifest = json.loads((out / "cargo.json").read_text())
    check_manifest(build, manifest)
    if build["commit"] != revision or digest(out / "cargo.json") != build["manifest_sha256"]:
        raise ValueError("wrong trial build")
    if current:
        setup = build["environment"]
        if not SETUP.items() <= setup.items() or not 0 <= setup["busy_cpus"] <= SETUP["limit_busy_cpus"]:
            raise ValueError("wrong quiet-host procedure")
    report = json.loads((out / "report.json").read_text())
    if report["sender"] != sender or report["diagnostic"] is not True:
        raise ValueError("wrong trial direction")
    actual = (archived_digest(out) | {"report.json": digest(out / "report.json")}
              if (out / "traces.zip").exists() else evidence(out))
    if actual != build["evidence"]:
        raise ValueError("trial digest mismatch")
    return manifest


def verify_admission_traces(out):
    archive = out / "traces.zip"
    manifest = out / "traces.json"
    if not archive.is_file() or not manifest.is_file():
        raise ValueError("missing post-admission traces")
    if archived_digest(out) != json.loads(manifest.read_text()):
        raise ValueError("failed trial digest mismatch")
    with ZipFile(archive) as traces:
        if "backend.csv" not in traces.namelist() or not re.search(
                rb"^\d+,clock,\d+$", traces.read("backend.csv"), re.MULTILINE):
            raise ValueError("missing backend clock trace")


def validate_samples(gate, row):
    samples = gate["samples"]
    elapsed = gate["elapsed"]
    sampled = gate.get("sampled", elapsed)
    cpu_count = len(SETUP["client_cpus"].split(","))
    if (not SETUP.items() <= gate.items() or not samples or "window" in row
            or not all(type(v) in (float, int) and 0 <= v <= cpu_count
                       for v in samples)
            or not math.isfinite(elapsed) or not len(samples) * SETUP["sample_seconds"] <= sampled <= elapsed):
        raise ValueError("invalid gate samples")
    limit = SETUP["limit_busy_cpus"]
    if any(value <= limit for value in samples[:-1]):
        raise ValueError("skipped quiet window")
    return samples[-1], elapsed


def verify_gate(out, row):
    final, elapsed = validate_samples(json.loads((out / "gate.json").read_text()), row)
    if final > SETUP["limit_busy_cpus"]:
        verify_timeout(out, row, elapsed)
    elif elapsed > SETUP["timeout_seconds"]:
        raise ValueError("late admission")
    elif row["complete"]:
        build = json.loads((out / "build.json").read_text())
        if build["environment"]["busy_cpus"] != final:
            raise ValueError("wrong quiet-host reading")
    else:
        verify_admission_traces(out)


def verify_timeout(out, row, elapsed):
    if (row["complete"] or row.get("failure") != "TimeoutError"
            or elapsed < SETUP["timeout_seconds"]
            or any((out / name).exists() for name in ("traces.zip", "traces.json"))):
        raise ValueError("invalid quiet-host timeout")


def historical_timeout(revision, sender, row):
    # The old whole-host sampler could exit up to one sample early.
    # Preserve only the exact failures and hashed files already on record.
    archived = json.loads(git("show", "692e472f:rust/evidence/m0b/attempts.json"))
    original = archived.get(revision, {}).get(sender, {}).get("attempts", [])
    return row.get("failure") == "TimeoutError" and row in original


def check_archive(out, row, revision, sender, current, supplemental):
    if row["complete"]:
        if supplemental and not (out / "traces.zip").is_file():
            raise ValueError("missing supplemental archive")
        verify_trial(out, revision, sender, current)
    elif "gate" in row:
        return  # Gate verification already checked any post-admission traces.
    elif (out / "traces.zip").exists():
        if archived_digest(out) != json.loads((out / "traces.json").read_text()):
            raise ValueError("failed trial digest mismatch")
    elif row["failure"] != "TimeoutError" or (out / "traces.json").exists():
        raise ValueError("missing failed trial archive")


def trial_paths(root, revision, sender, ledger, current, paired):
    directory = root / "supplemental" / revision[:8] / sender
    by_number = {int(path.name): path for path in attempts(directory)}
    if directory.exists() and set(directory.iterdir()) != {directory / str(n) for n in by_number}:
        raise ValueError("unexpected trial directory")
    if current and ledger["total"] < 3:
        raise ValueError("incomplete trial registration")
    retained = ledger["retained"]
    if paired:
        if retained in by_number or retained is None:
            raise ValueError("invalid retained trial")
        by_number[retained] = root / sender
    return directory, by_number


def verify_series(root, revision, sender, ledger, current, paired=False):
    directory, by_number = trial_paths(root, revision, sender, ledger, current, paired)
    rows = []
    manifest = None
    for number, out in sorted(by_number.items()):
        if number != len(rows) + 1:
            raise ValueError("missing trial")
        row = describe(out, number)
        if current or "gate" in row:
            if current or not historical_timeout(revision, sender, row):
                verify_gate(out, row)
            cargo = json.loads((out / "cargo.json").read_text())
            check_manifest({"commit": revision, "binaries": cargo["binaries"]}, cargo)
            if manifest and cargo != manifest:
                raise ValueError("different trial binaries")
            manifest = cargo
        check_archive(out, row, revision, sender, current, out.parent == directory)
        rows.append(row)
    if summarize(rows) != ledger:
        raise ValueError("trial ledger mismatch")
    return manifest


def verify_directions(root, ledger, current, paired):
    manifests = []
    for revision, directions in ledger.items():
        if not re.fullmatch("[0-9a-f]{40}", revision) or set(directions) != {"mira", "theo"}:
            raise ValueError("invalid trial series")
        for sender, trials in directions.items():
            manifest = verify_series(root, revision, sender, trials, revision == current, revision == paired)
            if revision == current:
                manifests.append(manifest)
    if manifests[0] != manifests[1]:
        raise ValueError("different direction binaries")
    complete_pair = all(series["retained"] for series in ledger[current].values())
    if complete_pair != (current == paired):
        raise ValueError("wrong retained pair")
    if not complete_pair:
        print("No qualifying pair for this build. Retained captures are historical only.")
    return manifests[0]


def verify_ledger(root, current, paired):
    ledger = json.loads((root / "attempts.json").read_text())
    if current not in ledger or paired not in ledger:
        raise ValueError("missing capture revision")
    folders = {p.name for p in (root / "supplemental").iterdir() if p.is_dir()}
    for rev in ledger:
        directory = root / "supplemental" / rev[:8]
        senders = {name for name, trials in ledger[rev].items() if trials["total"]}
        if {p.name for p in directory.iterdir()} != senders:
            raise ValueError("unexpected supplemental directions")
    if folders != {"contended", "interrupted"} | {rev[:8] for rev in ledger}:
        raise ValueError("unregistered supplemental series")
    stress = root / "supplemental/contended"
    verify_trial(stress, json.loads((stress / "build.json").read_text())["commit"], "theo", False)
    if git("diff", "--name-only", "f2b66c39", "--", REPORT + "/supplemental/interrupted"):
        raise ValueError("historical partial traces changed")
    return verify_directions(root, ledger, current, paired)


def verify(strict=False, local_capture=None, require_retained=False):
    manifest = verify_run("mira", strict=strict)
    if manifest != verify_run("theo", strict=strict):
        raise ValueError("directions used different builds")
    paired = manifest["commit"]
    revision = (ROOT / REPORT / "current.txt").read_text().strip()
    if not re.fullmatch("[0-9a-f]{40}", revision):
        raise ValueError("invalid build commit")
    git("merge-base", "--is-ancestor", revision, "HEAD")
    for paths, base in ((INPUTS, revision), ((REPORT,), "HEAD")):
        if (git("diff", "--name-only", base, "--", *paths)
                or git("diff", "--name-only", base, "HEAD", "--", *paths)
                or git("ls-files", "--others", "--exclude-standard", "--", *paths)):
            raise ValueError(f"stale M0b evidence since {base}")
    if paired != revision:
        paths = [f"{REPORT}/{sender}" for sender in ("mira", "theo")]
        if git("diff", "--name-only", "e3666bbf", "--", *paths):
            raise ValueError("historical pair changed")
    manifest = verify_ledger(ROOT / REPORT, revision, paired)
    if require_retained and paired != revision:
        raise ValueError("no qualifying pair for the current build")
    if local_capture:
        # A different build host cannot reproduce path-dependent debug binaries.
        manifest = verify_run(local_capture, local=True, strict=False)
    verify_executables(manifest["binaries"], strict)
    print(f"archived build {revision}, verified executables for {manifest['commit']}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--verify", action="store_true", required=True)
    parser.add_argument("--strict", action="store_true", help="fail instead of building missing executables")
    parser.add_argument("--require-retained", action="store_true",
                        help="require a qualifying pair for the current build")
    parser.add_argument("--local-capture", choices=("mira", "theo"),
                        help="compare executables against a fresh diagnostic on this build host")
    options = parser.parse_args()
    verify(options.strict, options.local_capture, options.require_retained)
