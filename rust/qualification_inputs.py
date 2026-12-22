"""Bind native M0a runs to reviewed fixtures independently of the build SHA."""
import re
import sys
from hashlib import sha256
from pathlib import Path

from baseline import git

ROOT = Path(__file__).resolve().parent
PIN = "evidence/m0a/inputs.txt"
# Changes to this reviewed set require a new inputs record.
INPUTS = (
    "crates/ui-gpui/fixtures/controls.txt",
    "crates/ui-gpui/fixtures/focus.txt",
    "crates/ui-gpui/fixtures/trace.txt",
    "crates/ui-gpui/fixtures/reader.md",
    "crates/ui-gpui/fixtures/messages.sha256",
    "crates/ui-gpui/fixtures/ime.txt",
    "baseline.py",
    "os_replay.py",
    "presentmon.py",
    "qualification_build.py",
    "qualification_capture.py",
    "qualification_compiler.py",
    "qualification_input.py",
    "qualification_inputs.py",
    "qualification_provenance.py",
    "qualification_records.py",
    "qualify.py",
    "test_qualification.py",
    "crates/ui-gpui/src/chat.rs",
    "crates/ui-gpui/src/replay.rs",
    "crates/ui-gpui/src/trace.rs",
    "crates/ui-gpui/src/trace/macos.rs",
    "crates/ui-gpui/src/trace/presentation.rs",
    "crates/ui-gpui/src/trace/windows.rs",
    "crates/ui-gpui/examples/etw.rs",
    "crates/ui-gpui/examples/summarize.rs",
    "crates/ui-gpui/examples/summarize/outcome.rs",
    "crates/ui-gpui/examples/summarize/records.rs",
    "crates/ui-gpui/examples/summarize/tests.rs",
)
GPUI = "evidence/m0a/gpui.txt"
BUILD_PATHS = (".cargo", "Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "apps", "crates", "licenses")


def working_bytes(name):
    path = ROOT / name
    if not path.is_file():
        raise ValueError(f"missing qualification input: {name}")
    return path.read_bytes()


def manifest(commit):
    if not re.fullmatch("[0-9a-f]{40}", commit):
        raise ValueError("invalid qualification inputs commit")
    lines = [f"commit={commit}"]
    for name in INPUTS:
        data = git("show", f"{commit}:rust/{name}").encode()
        if working_bytes(name) != data:
            raise ValueError(f"qualification input differs from {commit}: {name}")
        lines.append(f"{sha256(data).hexdigest()}  {name}")
    return "\n".join(lines) + "\n"


def verify_inputs():
    record = git("show", f"HEAD:rust/{PIN}")
    header, _, body = record.partition("\n")
    commit = header.removeprefix("commit=")
    names = {line.partition("  ")[2] for line in body.splitlines()}
    missing = sorted(set(INPUTS) - names)
    extra = sorted(names - set(INPUTS))
    if missing or extra:
        raise ValueError(f"qualification inputs.txt needs a new pin. Missing: {missing}. Extra: {extra}")
    if working_bytes(PIN) != record.encode() or record != manifest(commit):
        raise ValueError("qualification inputs.txt differs from committed inputs")
    git("merge-base", "--is-ancestor", commit, "HEAD")
    return commit


def verify_gpui(inputs):
    report = git("show", f"HEAD:rust/{GPUI}")
    if working_bytes(GPUI) != report.encode():
        raise ValueError("stale gpui.txt: working copy differs from HEAD")
    builds = re.findall(r"^Build commit ([0-9a-f]{40})$", report, re.MULTILINE)
    if len(builds) != 1 or f"Inputs commit {inputs}" not in report.splitlines():
        raise ValueError("stale gpui.txt: expected one build revision and the current inputs commit")
    build = builds[0]
    try:
        git("merge-base", "--is-ancestor", build, "HEAD")
    except ValueError as error:
        raise ValueError(f"stale gpui.txt: cannot verify build ancestor {build}") from error
    changed = git("diff", "--name-only", build, "--", *BUILD_PATHS).splitlines()
    changed.extend(git("ls-files", "--others", "--exclude-standard", "--", *BUILD_PATHS).splitlines())
    if changed:
        raise ValueError(f"stale gpui.txt: build inputs changed since {build}: {', '.join(changed)}")


def verify_run(directory, commit):
    path = directory / "commit.txt"
    if not path.is_file() or path.read_bytes() != f"{commit}\n".encode():
        raise ValueError(f"{path} must record the qualification inputs commit {commit}")


def main():
    if sys.argv[1:] == ["--draft"]:
        sys.stdout.buffer.write(manifest(git("rev-parse", "HEAD").strip()).encode())
    elif sys.argv[1:] == ["--verify"]:
        commit = verify_inputs()
        verify_gpui(commit)
        print(commit)
    else:
        sys.exit("usage: python qualification_inputs.py --draft|--verify")


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError) as error:
        sys.exit(f"Qualification verification failed: {error}")
