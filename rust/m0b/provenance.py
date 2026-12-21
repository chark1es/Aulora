"""Bind both diagnostic captures to the locked Cargo build and its executables."""
import argparse
import json
import math
import os
import re
import subprocess
from hashlib import sha256
from pathlib import Path
from zipfile import ZipFile

from attempts import attempts, describe, series, summarize
from contention import verify_contention
from quiet import PINNED, SETUP
from spans import REPORT, ROOT, SENDERS, TREE, git, verify_retained, verify_series_history, verify_superseded

INPUTS = (".cargo", "Cargo.toml", "Cargo.lock", "rust-toolchain.toml",
          "apps", "crates", "licenses", "m0b", "server")
BINARIES = {name: ROOT / "target/debug" / name for name in ("aulora-desktop", "aulora-server")}
BUILD_ARGS = ["build", "--workspace", "--all-targets", "--locked", "--message-format=json"]
BUILD = ["cargo", *BUILD_ARGS]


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


def build_environment():
    # Cargo's encoded form also supports checkout paths containing spaces.
    # zed-xim uses ahash's compile-time random constants. Fix only the
    # diagnostic build seed. Runtime randomness is independent.
    return os.environ | {"CARGO_INCREMENTAL": "0",
                         "CONST_RANDOM_SEED": "aulora-m0b-diagnostic-v1",
                         "CARGO_ENCODED_RUSTFLAGS": f"--remap-path-prefix={ROOT}=/aulora/rust"}


def build_executables():
    return subprocess.run(["cargo", *BUILD_ARGS], cwd=ROOT, env=build_environment(),
                          stdout=subprocess.PIPE, text=True, check=True)


def build_manifest(out):
    revision = clean_revision()
    artifacts = build_executables().stdout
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
    out = ROOT / REPORT / sender
    if local:
        root = series(clean_revision(), sender)
        runs = attempts(root)
        if not runs or not (runs[-1] / "build.json").is_file():
            raise ValueError(f"no complete local capture for {sender} in latest attempt under {root}")
        out = runs[-1]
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
        build_executables()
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


def validate_samples(gate, row, setup):
    samples = gate["samples"]
    elapsed = gate["elapsed"]
    sampled = gate.get("sampled", elapsed)
    cpu_count = len(setup["client_cpus"].split(","))
    if (not setup.items() <= gate.items() or not samples or "window" in row
            or not all(type(v) in (float, int) and 0 <= v <= cpu_count for v in samples)
            or not math.isfinite(elapsed) or not len(samples) * setup["sample_seconds"] <= sampled <= elapsed):
        raise ValueError("invalid gate samples")
    # Each interval takes at least five seconds. Bound cumulative scheduling
    # and recording overhead so even a single skipped interval is detectable.
    interval = setup["sample_seconds"]
    if sampled - len(samples) * interval > 1:
        raise ValueError("discontinuous gate samples")
    loads = host_loads(gate) if setup == SETUP else [False] * len(samples)
    eligible = [v <= setup["limit_busy_cpus"] and not busy for v, busy in zip(samples, loads, strict=True)]
    if any(eligible[:-1]):
        raise ValueError("skipped quiet window")
    return eligible[-1], loads[-1], elapsed


def host_loads(gate):
    cpus = gate.get("host_cpus")
    loads = gate.get("load1", [])
    if (type(cpus) not in (int, float) or not math.isfinite(cpus) or cpus <= 0 or len(loads) != len(gate["samples"])
            or not all(type(v) in (int, float) and math.isfinite(v) and v >= 0 for v in loads)):
        raise ValueError("invalid host load samples")
    limit = cpus * SETUP["max_load_per_cpu"]
    return [value > limit for value in loads]


def verify_gate(out, row, setup=SETUP):
    gate = json.loads((out / "gate.json").read_text())
    admitted, busy, elapsed = validate_samples(gate, row, setup)
    if not admitted:
        deadline = setup["timeout_seconds"]
        sampled = gate.get("sampled", elapsed)
        if elapsed < deadline or not deadline - setup["sample_seconds"] <= sampled <= deadline:
            raise ValueError("invalid timeout window")
        verify_rejection(out, row, "HostBusy" if busy else "TimeoutError")
    elif elapsed > setup["timeout_seconds"]:
        raise ValueError("late admission")
    elif row["complete"]:
        environment = json.loads((out / "build.json").read_text())["environment"]
        if environment != {k: v for k, v in gate.items() if k not in ("samples", "elapsed")} | {"busy_cpus": gate["samples"][-1]}:
            raise ValueError("wrong quiet-host reading")
    else:
        verify_admission_traces(out)


def verify_rejection(out, row, reason):
    if (row["complete"] or row.get("failure") != reason or any(out.glob("*.csv"))
            or any((out / name).exists() for name in ("traces.zip", "traces.json", "report.json"))):
        raise ValueError("invalid pre-admission failure")


# Pin the original evidence trees, including gate, cargo, window and failure
# files. These object IDs remain available in a depth-one checkout.
HISTORICAL = {
    "supplemental/1e5f7a39": "ce3cdb877bf34ba2bc2d33c494a06a34e5530e90",
    "supplemental/311bb211": "17c2042ed80edce2e9238185311ca7b02665c0fe",
    "supplemental/3650b9c8": "b8309de34d06b57b70bdaf55a0ad0dd0bf1d10bc",
    "supplemental/c8d02385": "85348e1128b17a5edc43e3f3dbae05d484ab70ae",
    "supplemental/e2301698": "72724e1cc6aa0a10a729e0774588cabb2c264ad7",
    "supplemental/interrupted": "be7ee374bb120b34bdcf950fff4f62de40c3ed92",
}
# Series from before current.txt named a build, and the controlled stress
# run, have no build span to freeze them. Their trees are pinned instead.
PREDATES_SPANS = {
    "supplemental/10b4e6c8": "1f9fa4d11c113dfec265e27d44c0f304cfc21e4c",
    "supplemental/92449f9e": "0970a7f95d4a762bbd75e24cfd287597030c5bf4",
    "supplemental/contended": "1a990cce49aa34647de3b9b960b0b3d4a98ba3b5",
}
# Display records kept before setup failures were registered.
UNREGISTERED_SETUP = {
    "xvfb/0a6990d2": "82666ac6fadd7058ed86fb368c9656d9c671bb83",
    "xvfb/1c8459db": "a6f1281f189ab61dab7da251a5b578ab0e43d0c5",
}
SETUP_DIR = "xvfb"
# The repository's *.log ignore rule kept this operator log out of the
# commit that registered its setup failures, so it was added after the
# series was superseded. It is the first launch's log, unchanged.
LATE_SETUP_LOGS = {
    f"{REPORT}/xvfb/9968cb8c/operator.log": "fc5b56ae0eeaed900990767a07ca256ff1ae0b73",
}


# Series registered before the operator's whole log was committed with them.
UNLOGGED_SERIES = {
    "10b4e6c8", "92449f9e", "311bb211", "3650b9c8", "c8d02385", "e2301698", "1e5f7a39",
    "0a6990d2", "da2906fa", "5ebc6ec2", "c7a0b2ed", "975142b7", "9c594d1a", "760470d3",
    "9968cb8c", "1d2dd34b", "9f5ab14a", "1dc6de78",
}
# The commit that registered the 9968cb8c setup failures renumbered that
# series' gated trials 3-8 while it was current, before the append-only rule.
RENUMBERED = {"9968cb8c": "af47d8c4fa471bcb91bd1d4c94e458367d412dfd"}
# This log is the first launch's only. It records its setup failures by
# exit status alone, without the phase or failure the operator now logs.
SETUP_ONLY_LOGS = {"xvfb/9968cb8c"}
PLAN = re.compile(r"\S+ plan fixed; build ([0-9a-f]{40});.*")
ATTEMPT = re.compile(r"\S+ (start|end) (mira|theo) trial ([1-9][0-9]*) (.*)")
OUTCOME = re.compile(r"exit ([0-9]+)(?:, phase (setup|gate|capture|none), failure ([A-Z][A-Za-z]*|none))?, load [0-9.]+")
FINISHED = re.compile(r"\S+ series finished: mira ([0-9]+), theo ([0-9]+)")


def logged_attempts(log, revision, name, whole=True):
    """Each attempt the operator log records, keyed by sender and number,
    with its exit status, phase and failure.

    Every plan line names the build and the log starts with one. Attempts
    run one at a time, numbered from 1 per sender, each start followed by
    its end. A whole log records each end's phase and failure, and ends
    with the operator's count of attempts in each direction.
    """
    lines = log.splitlines()
    if not lines or not PLAN.fullmatch(lines[0]):
        raise ValueError(f"operator log does not start with its plan in {name}")
    attempts, open_, finished = {}, None, None
    counts = dict.fromkeys(SENDERS, 0)
    for line in lines:
        plan, attempt, done = PLAN.fullmatch(line), ATTEMPT.fullmatch(line), FINISHED.fullmatch(line)
        if plan and plan[1] != revision or finished and (attempt or plan or done):
            raise ValueError(f"operator log continues past its series in {name}")
        if done:
            if open_ or tuple(map(int, done.groups())) != (counts["mira"], counts["theo"]):
                raise ValueError(f"operator log miscounts its attempts in {name}")
            finished = done
        elif attempt:
            kind, sender, number, rest = attempt[1], attempt[2], int(attempt[3]), attempt[4]
            if kind == "start" and open_ is None and number == counts[sender] + 1:
                open_ = (sender, number)
                counts[sender] = number
                continue
            outcome = OUTCOME.fullmatch(rest) if kind == "end" else None
            if open_ != (sender, number) or not outcome or whole == (outcome[2] is None):
                raise ValueError(f"operator log out of order at {sender} {number} in {name}")
            attempts[open_] = (int(outcome[1]), outcome[2], outcome[3])
            open_ = None
        elif " trial " in line:
            raise ValueError(f"malformed operator log line in {name}")
    if open_ or whole and not finished:
        raise ValueError(f"operator log has an unfinished series in {name}")
    return attempts


def logged_as(entry, row):
    """Whether a logged outcome is the registered attempt's. Exit 0 is a
    complete capture. A setup failure failed in the setup phase and a gated
    failure after the gate began, each with the failure its record names.
    A gate rejection is never logged past the gate."""
    status, phase, failure = entry
    if row["complete"] or status == 0:
        return row["complete"] and status == 0 and phase in (None, "capture") and failure in (None, "none")
    if phase is None:
        return row.get("setup") is True
    if failure != (row["failure"] if row["failure"] != "interrupted" else "none"):
        return False
    if row.get("setup"):
        return phase == "setup"
    return "gate" in row and (phase == "gate" or phase == "capture" and row["failure"] not in ("HostBusy", "TimeoutError"))


def reconcile(log, revision, series, name, setup_only=False):
    """Match the operator log and the registered attempts both ways. Each
    logged attempt is exactly one registered attempt with its number,
    sender and outcome, and each registered attempt is logged. A setup-only
    log accounts for the setup failures alone."""
    logged = logged_attempts(log, revision, name, not setup_only)
    registered = {(sender, row["attempt"]): row for sender, trials in series.items() for row in trials["attempts"]}
    for sender, number in sorted(registered):
        if (sender, number) not in logged and (registered[sender, number].get("setup") or not setup_only):
            raise ValueError(f"operator log lacks {sender} {number} in {name}")
    for (sender, number), entry in sorted(logged.items()):
        row = registered.get((sender, number))
        if row is None or setup_only and not row.get("setup") or not logged_as(entry, row):
            raise ValueError(f"operator log disagrees on {sender} {number} in {name}")


def verify_setup_logs(root, ledger):
    """Each series keeps its operator log, and any setup failures, under
    xvfb/<build>. The log must account for every registered attempt."""
    for path in sorted((root / SETUP_DIR).iterdir()):
        name = f"{SETUP_DIR}/{path.name}"
        if name in UNREGISTERED_SETUP:
            continue
        revision = next((rev for rev in ledger if rev[:8] == path.name), None)
        entries = {entry.name for entry in path.iterdir()}
        senders = sorted(entries - {"operator.log"})
        if (revision is None or "operator.log" not in entries or not set(senders) <= set(SENDERS)
                or name in SETUP_ONLY_LOGS and not senders):
            raise ValueError(f"unregistered setup records in {name}")
        log = (path / "operator.log").read_text()
        if f"build {revision}" not in log:
            raise ValueError(f"operator log does not name its build in {name}")
        reconcile(log, revision, ledger[revision], name, name in SETUP_ONLY_LOGS)
    for revision in ledger:
        if revision[:8] not in UNLOGGED_SERIES and not (root / SETUP_DIR / revision[:8] / "operator.log").is_file():
            raise ValueError(f"missing operator log for {revision[:8]}")


def legacy_timeout(out, row):
    gate = json.loads((out / "gate.json").read_text())
    setup = {key: value for key, value in PINNED.items() if key != "sampler"}
    samples = gate["samples"]
    elapsed = gate["elapsed"]
    if "window" in row:
        window = json.loads((out / "window.json").read_text())
        elapsed = (window["last_write_ns"] - window["created_ns"]) / 1e9
    # This sampler divided aggregate ticks by wall time and could exceed
    # the CPU count. It stopped when another sample would miss the deadline.
    if (not setup.items() <= gate.items() or not samples
            or not all(math.isfinite(v) and v > setup["limit_busy_cpus"] for v in samples)
            or not len(samples) * setup["sample_seconds"] <= gate.get("sampled", gate["elapsed"]) <= elapsed
            or elapsed + setup["sample_seconds"] < setup["timeout_seconds"]):
        raise ValueError("invalid historical timeout")
    verify_rejection(out, row, "TimeoutError")


def check_gate(out, revision, row):
    name = "supplemental/" + revision[:8]
    if name not in HISTORICAL:
        verify_gate(out, row)
    elif name == "supplemental/1e5f7a39":
        # This tree is pinned above. Its gate aborted on the first busy load.
        verify_rejection(out, row, "HostBusy")
    elif name == "supplemental/e2301698":
        verify_gate(out, row, PINNED)
    else:
        legacy_timeout(out, row)


# What a pre-gate setup failure holds. The gate writes gate.json after
# every sample, and only an admitting sample starts the clients. An attempt
# with no gate record therefore failed before any sample and was never
# admitted. Its record holds only the Cargo manifest and the failure.
SETUP_FILES = {"cargo.json", "failure.txt"}


def verify_setup(out, revision, row):
    """Check a setup failure's record rather than trust its classification."""
    entries = list(out.iterdir())
    raw = (out / "failure.txt").read_text() if (out / "failure.txt").is_file() else ""
    if ({path.name for path in entries} != SETUP_FILES or not all(path.is_file() for path in entries)
            or not re.fullmatch(r"[A-Z][A-Za-z]*Error\n", raw) or row.get("failure") != raw.strip()):
        raise ValueError("invalid setup failure record")
    data = (out / "cargo.json").read_bytes()
    cargo = json.loads(data)
    check_manifest({"commit": revision, "binaries": cargo["binaries"]}, cargo)
    if row.get("setup") is not True or row.get("cargo") != sha256(data).hexdigest():
        raise ValueError("invalid setup failure record")
    return cargo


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


def numbered(directory):
    found = {int(path.name): path for path in attempts(directory)}
    if directory.exists() and set(directory.iterdir()) != {directory / str(n) for n in found}:
        raise ValueError("unexpected trial directory")
    return found


def trial_paths(root, revision, sender, ledger, current, paired):
    directory = root / "supplemental" / revision[:8] / sender
    by_number = numbered(directory)
    setup = numbered(root / SETUP_DIR / revision[:8] / sender)
    if set(setup) & set(by_number):
        raise ValueError("duplicate trial")
    by_number |= setup
    if current and ledger["total"] < 3:
        raise ValueError("incomplete trial registration")
    retained = ledger["retained"]
    if paired:
        if retained in by_number or retained is None:
            raise ValueError("invalid retained trial")
        by_number[retained] = root / sender
    return directory, by_number, set(setup)


def verify_series(root, revision, sender, ledger, current, paired=False):
    directory, by_number, setup = trial_paths(root, revision, sender, ledger, current, paired)
    rows = []
    manifest = None
    setup_manifests = []
    for number, out in sorted(by_number.items()):
        if number != len(rows) + 1:
            raise ValueError("missing trial")
        row = describe(out, number, number in setup)
        if number in setup:
            setup_manifests.append(verify_setup(out, revision, row))
        elif current or "gate" in row:
            check_gate(out, revision, row)
            cargo = json.loads((out / "cargo.json").read_text())
            check_manifest({"commit": revision, "binaries": cargo["binaries"]}, cargo)
            if manifest and cargo != manifest:
                raise ValueError("different trial binaries")
            manifest = cargo
        if number not in setup:
            check_archive(out, row, revision, sender, current, out.parent == directory)
        rows.append(row)
    if any(cargo != (manifest or setup_manifests[0]) for cargo in setup_manifests):
        raise ValueError("different trial binaries")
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


def retained_trees(ledger, paired):
    """Split the recorded retained-pair trees from the trial summaries."""
    trees, summaries = {}, {}
    for revision, directions in ledger.items():
        summaries[revision] = {}
        for sender, trials in directions.items():
            if (TREE in trials) != (revision == paired):
                raise ValueError("retained pair tree must be recorded only for the paired build")
            summaries[revision][sender] = {k: v for k, v in trials.items() if k != TREE}
            if revision == paired:
                trees[sender] = trials[TREE]
    if set(trees) != {"mira", "theo"} or not all(
            type(tree) is str and re.fullmatch("[0-9a-f]{40}", tree) for tree in trees.values()):
        raise ValueError("invalid retained pair tree record")
    return trees, summaries


def verify_ledger(root, current, paired, history=True):
    ledger = json.loads((root / "attempts.json").read_text())
    if current not in ledger or paired not in ledger:
        raise ValueError("missing capture revision")
    trees, summaries = retained_trees(ledger, paired)
    verify_retained(trees, paired, history)
    series = {path.split("/")[1] for path in HISTORICAL | PREDATES_SPANS}
    predates = {path.split("/")[1] for path in PREDATES_SPANS} - {"contended"}
    verify_superseded(ledger, current, history, predates=predates, pinned=series, late=LATE_SETUP_LOGS)
    verify_series_history(history, predates=predates, unregistered={path.split("/")[1] for path in UNREGISTERED_SETUP},
                          renumbered=RENUMBERED)
    ledger = summaries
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
    verify_setup_logs(root, ledger)
    for path, blob in LATE_SETUP_LOGS.items():
        if git("rev-parse", f"HEAD:rust/{path}") != blob:
            raise ValueError(f"historical evidence changed in {path}")
    for path, tree in (HISTORICAL | PREDATES_SPANS | UNREGISTERED_SETUP).items():
        if git("rev-parse", f"HEAD:rust/{REPORT}/{path}") != tree:
            raise ValueError(f"historical evidence changed in {path}")
    return verify_directions(root, ledger, current, paired)


def verify_inputs(revision, strict=False):
    shallow = git("rev-parse", "--is-shallow-repository") == "true"
    if shallow and strict:
        raise ValueError("strict provenance requires full Git history; fetch --unshallow first")
    if not shallow:
        git("merge-base", "--is-ancestor", revision, "HEAD")
    else:
        print("Shallow checkout. Checking archived input trees, ancestry unavailable.")
    inputs = git("ls-tree", "HEAD", "--", *INPUTS)
    if (ROOT / REPORT / "inputs.txt").read_text() != f"{revision}\n{inputs}\n":
        raise ValueError("stale M0b input trees")
    for paths, base in ((INPUTS, "HEAD" if shallow else revision), ((REPORT,), "HEAD")):
        if (git("diff", "--name-only", base, "--", *paths)
                or git("diff", "--name-only", base, "HEAD", "--", *paths)
                or git("ls-files", "--others", "--exclude-standard", "--", *paths)):
            raise ValueError(f"stale M0b evidence since {base}")
    return not shallow


def verify(strict=False, local_capture=None, require_retained=False):
    manifest = verify_run("mira", strict=strict)
    if manifest != verify_run("theo", strict=strict):
        raise ValueError("directions used different builds")
    paired = manifest["commit"]
    revision = (ROOT / REPORT / "current.txt").read_text().strip()
    if not re.fullmatch("[0-9a-f]{40}", revision):
        raise ValueError("invalid build commit")
    history = verify_inputs(revision, strict)
    manifest = verify_ledger(ROOT / REPORT, revision, paired, history)
    if require_retained and paired != revision:
        raise ValueError("no qualifying pair for the current build")
    if local_capture:
        # A different host may use a different native toolchain or system libraries.
        manifest = verify_run(local_capture, local=True, strict=False)
    verify_executables(manifest["binaries"], strict)
    print(f"archived build {revision}, verified executables for {manifest['commit']}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--verify", action="store_true", required=True)
    parser.add_argument("--build", action="store_true",
                        help="run the path-remapped locked build before verification")
    parser.add_argument("--strict", action="store_true", help="require full history and existing executables")
    parser.add_argument("--require-retained", action="store_true",
                        help="require a qualifying pair for the current build")
    parser.add_argument("--local-capture", choices=("mira", "theo"),
                        help="compare executables against a fresh diagnostic on this build host")
    options = parser.parse_args()
    try:
        if options.build:
            build_executables()
        verify(options.strict, options.local_capture, options.require_retained)
    except ValueError as error:
        parser.error(str(error))
