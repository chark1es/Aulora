"""Capture sanitized Identity-100 results on Linux."""

import argparse
import json
import platform
import subprocess
import tempfile
from hashlib import sha256
from pathlib import Path

from fixture import HERE, NOW, canonical, verified
from reference import Reference
from seed import seed
from snapshot import answers, check, export
from source import ROOT, source
from validate import verify_run

RUST = HERE.parent
BINARY = RUST / "target/release/aulora-import"
BUILD = ["cargo", "build", "--locked", "--release", "-p", "aulora-import"]
INPUTS = [
    "rust/" + part
    for part in (
        "Cargo.lock",
        "Cargo.toml",
        "rust-toolchain.toml",
        ".cargo",
        "import",
        "m0c",
        "server",
        "crates/protocol",
    )
]


def git(*args):
    return subprocess.check_output(["git", *args], cwd=ROOT, text=True).strip()


def provenance():
    check(
        not git("status", "--porcelain", "--untracked-files=all"),
        "commit inputs before recording",
    )
    return {
        "commit": git("rev-parse", "HEAD"),
        "binary": sha256(BINARY.read_bytes()).hexdigest(),
        "command": BUILD,
        "compiler": subprocess.check_output(["rustc", "-Vv"], cwd=RUST, text=True),
        "platform": platform.system(),
        "kernel": platform.release(),
    }


def run_import(stack, mode, *, mismatch=False):
    result = subprocess.run(
        [BINARY, mode],
        cwd=stack.path,
        env={"DATABASE_URL": stack.db},
        text=True,
        capture_output=True,
        check=False,
    )
    entries = [json.loads(line) for line in result.stdout.splitlines()]
    if mismatch:
        check(
            result.returncode and "input digest mismatch" in result.stderr,
            "accepted changed input",
        )
    elif result.returncode:
        raise ValueError(f"{mode} failed after {len(entries)} log entries")
    return entries


def exercise(stack, fixture, oracle):
    path = stack.path
    (path / "keys.json").write_bytes(canonical(stack.keys))
    # Feed the measured Convex transaction timestamp to the Rust evaluator.
    cases = [row["case"] | {"at": row["source"]} for row in oracle]
    (path / "cases.json").write_bytes(canonical({"clock": NOW, "cases": cases}))
    interrupted = run_import(stack, "interrupt")
    count = stack.compose(
        "exec",
        "-T",
        "pg",
        "psql",
        "-U",
        "postgres",
        "-d",
        "postgres",
        "-Atc",
        "SELECT count(*) FROM identities",
    )
    check(count == "50", "interruption was not durable")
    payload = path / "export.json"
    original = payload.read_bytes()
    try:
        payload.write_bytes(original + b" ")
        mismatch = run_import(stack, "resume", mismatch=True)
    finally:
        payload.write_bytes(original)
    logs = [
        interrupted,
        run_import(stack, "resume"),
        run_import(stack, "resume"),
        run_import(stack, "verify"),
    ]
    return {
        "logs": logs,
        "rejectedInput": mismatch,
        "interrupted": int(count),
        "rejects": json.loads((path / "rejects.json").read_text()),
        "target": json.loads((path / "verified.json").read_text()),
        "sourceDigests": [
            item | {"digest": stack.digests[item["id"]]}
            for item in fixture["bodies"] + fixture["files"]
        ],
    }


def capture(build, reference):
    fixture, digest = verified()
    with tempfile.TemporaryDirectory() as tmp, source(Path(tmp), reference) as stack:
        refs = seed(stack, fixture)
        manifest = export(stack, refs, digest)
        oracle = answers(stack, refs, fixture)
        report = exercise(stack, fixture, oracle)
        report.update(
            export=manifest,
            answers=oracle,
            build=build,
            hardware=reference.evidence if reference else None,
            clocks={
                "source": "libfaketime",
                "target": "injected milliseconds",
                "reset": stack.reset,
            },
        )
    check(provenance() == build, "build changed during capture")
    verify_run(report)
    return report


def verify_bundle(bundle, strict):
    check(len(bundle) == (3 if strict else 1), "wrong run count")
    check(
        len({r["export"]["sha256"] for r in bundle}) == len(bundle), "repeated export"
    )
    for report in bundle:
        verify_run(report)
        build = report["build"]
        check(build == bundle[0]["build"] and build["command"] == BUILD, "wrong build")
        check(
            build["platform"] == "Linux"
            and build["compiler"].startswith("rustc 1.100.0 "),
            "wrong platform",
        )
        if strict:
            Reference.validate(report["hardware"])
        else:
            check(report["hardware"] is None, "misclassified capture")
        git("merge-base", "--is-ancestor", build["commit"], "HEAD")
        check(
            not git("diff", "--name-only", build["commit"], "--", *INPUTS),
            "stale capture",
        )
    print(
        f"{len(bundle)} run(s), 200 policy matches each", bundle[0]["target"]["counts"]
    )


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument(
        "--strict", action="store_true", help="three owner runs against M0C_HOST"
    )
    parser.add_argument(
        "--verify", action="store_true", help="verify archived evidence"
    )
    args = parser.parse_args()
    name = "reference" if args.strict else "diagnostic"
    if args.verify:
        path = RUST / "evidence/m0c" / name
        data = (path / "runs.json").read_bytes()
        check(
            sha256(data).hexdigest() == (path / "runs.sha256").read_text().strip(),
            "archive mismatch",
        )
        verify_bundle(json.loads(data), args.strict)
        return
    subprocess.run(BUILD, cwd=RUST, check=True)
    build = provenance()
    bundle = [
        capture(build, Reference() if args.strict else None)
        for _ in range(3 if args.strict else 1)
    ]
    verify_bundle(bundle, args.strict)
    path = RUST / "target/m0c" / name
    path.mkdir(exist_ok=True, parents=True)
    data = json.dumps(bundle, sort_keys=True, indent=2).encode() + b"\n"
    (path / "runs.json").write_bytes(data)
    (path / "runs.sha256").write_text(sha256(data).hexdigest() + "\n")


if __name__ == "__main__":
    main()
