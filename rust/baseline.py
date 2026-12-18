"""Freeze or independently recheck both D10 inputs from Git."""
import re

# Only the reviewed argument-list calls below start processes.
import subprocess  # nosec B404
import sys
from hashlib import sha256
from pathlib import Path

DOC = "docs/rust-redesign/architecture.md"
ROOT = Path(__file__).resolve().parent
RECORD = ROOT / "evidence/m0a/baseline.txt"


def inputs(doc):
    mapping = re.search(r"^\| Work row \| Frozen shares and multipliers \|\n(?:\|[^\n]+\n)+", doc, re.MULTILINE)[0]
    packages = doc.split("| Package and deliverable |", 1)[1].split("\n\n", 1)[0]
    milestones = doc.split("### Milestones through release", 1)[1].split("\n\n", 2)[1]
    weeks = []
    for table, names, column in (
        (packages, ["Drive gate"] + ["M0" + c for c in "abcdefg"], -2),
        (milestones, [f"M{i}" for i in range(11)], 2),
    ):
        rows = [s.split("|") for s in table.splitlines() if s.startswith("| ")]
        selected = [(r[1].split(" · ")[0].strip(), r[column].strip()) for r in rows]
        selected = [(k, v) for k, v in selected if k in names]
        if [k for k, _ in selected] != names:
            raise ValueError("missing or reordered week ranges")
        weeks.extend(v + "\n" for _, v in selected)
    weeks = "".join(weeks)
    result = ""
    for key, data in (("mapping", mapping), ("week ranges", weeks)):
        expected, = re.findall(r"\*\*Revision [0-9]+ " + key + r"\*\* · `([a-f0-9]{64})`", doc)
        actual = sha256(data.encode()).hexdigest()
        if actual != expected:
            raise ValueError(f"D10 {key} mismatch: {actual}")
        result += f"{key} sha256={actual}\n"
    return result + "\n" + mapping + "\nWeeks in D10 order\n" + weeks


def git(*args):
    try:
        # Git receives fixed commands and validated or Git-derived revisions as separate arguments.
        # nosemgrep: python_exec_rule-subprocess-call-array
        return subprocess.check_output(["git", *args], cwd=ROOT).decode()  # nosec B603, B607
    except subprocess.CalledProcessError as error:
        raise ValueError(f"git {' '.join(args)} failed. Check the file and Git history") from error


def main(mode):
    local = inputs((ROOT.parent / DOC).read_text(encoding="utf-8"))
    if mode == "--draft":
        print("commit=UNCOMMITTED (blocked)\n" + local, end="")
        return
    head = git("rev-parse", "HEAD").strip()
    # Git checks a fixed documentation path at the resolved HEAD.
    if subprocess.run(["git", "cat-file", "-e", head + ":" + DOC], cwd=ROOT, check=False, stderr=subprocess.DEVNULL).returncode:  # nosec B603, B607
        sys.exit("D10 architecture is absent from HEAD. Qualification blocked.")
    frozen = inputs(git("show", head + ":" + DOC))
    if frozen != local:
        sys.exit("D10 working tree changed")
    old = RECORD.read_text(encoding="utf-8") if RECORD.exists() else ""
    if mode == "--freeze":
        if old and not old.startswith("commit=UNCOMMITTED "):
            sys.exit("baseline already frozen")
        RECORD.write_bytes((f"commit={head}\n" + frozen).encode())
    elif mode == "--verify":
        commit = re.match(r"commit=([0-9a-f]{40})\n", old)
        if not commit:
            sys.exit("missing baseline commit")
        sha = commit[1]
        # Git compares a validated 40-hex revision and the resolved HEAD.
        subprocess.run(["git", "merge-base", "--is-ancestor", sha, head], cwd=ROOT, check=True)  # nosec B603, B607
        if inputs(git("show", sha + ":" + DOC)) != frozen or old != f"commit={sha}\n" + frozen:
            sys.exit("D10 baseline changed")
    else:
        sys.exit("usage: python baseline.py --draft|--freeze|--verify")
    print(RECORD.read_text(encoding="utf-8").split("\n\n", 1)[0])


if __name__ == "__main__":
    main(sys.argv[1])
