"""Make the unchanged M0b harness importable. Its modules use bare sibling names."""
import subprocess
import sys
from pathlib import Path

RUST = Path(__file__).resolve().parents[1]

for _path in (RUST, RUST / "m0b"):
    if str(_path) not in sys.path:
        sys.path.append(str(_path))


def revision():
    return subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=RUST, text=True).strip()


def dirty():
    """Recorded evidence and the retained manifest may be untracked. Nothing else may."""
    return subprocess.check_output(
        ["git", "status", "--porcelain", "--untracked-files=all", "--", ".", ":(exclude)evidence"],
        cwd=RUST, text=True).strip()
