"""Temporary copies of an attempt's files, labelled so nobody takes one for it."""
import contextlib
import shutil
import tempfile
from pathlib import Path

MARKER = "NOT-EVIDENCE.txt"
FOLDER = "scratch"


def parent(attempt):
    """The session's scratch folder, or the system's when there is no session."""
    if attempt.parent.name != "runs":
        return None
    folder = attempt.parent.parent / FOLDER
    folder.mkdir(exist_ok=True)
    return folder


@contextlib.contextmanager
def directory(attempt):
    with tempfile.TemporaryDirectory(dir=parent(attempt)) as temporary:
        path = Path(temporary)
        (path / MARKER).write_text("A temporary copy for judging or publishing. Not evidence.\n")
        yield path


def sweep(session):
    """Remove what a killed Host left behind, in the session and its practice tours."""
    for folder in (session / FOLDER, *session.glob(f"*/{FOLDER}")):
        shutil.rmtree(folder, ignore_errors=True)
