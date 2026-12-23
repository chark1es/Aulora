"""Make the unchanged M0b harness importable. Its modules use bare sibling names."""
import sys
from pathlib import Path

from . import procs

RUST = Path(__file__).resolve().parents[1]

for _path in (RUST, RUST / "m0b"):
    if str(_path) not in sys.path:
        sys.path.append(str(_path))


def revision():
    return procs.run(["git", "rev-parse", "HEAD"], cwd=RUST, check=True, capture_output=True,
                     text=True).stdout.strip()


def dirty():
    """Recorded evidence and the retained manifest may be untracked. Nothing else may."""
    return procs.run(
        ["git", "status", "--porcelain", "--untracked-files=all", "--", ".", ":(exclude)evidence"],
        cwd=RUST, check=True, capture_output=True, text=True).stdout.strip()
