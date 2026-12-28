"""Runs both readers over every case, each in a process of its own so that one
file can't take another down. It runs inside the container `run.sh` starts."""

import concurrent.futures
import json
import os
import pathlib
import signal
import subprocess
import sys

HERE = pathlib.Path(__file__).parent
SECONDS = 120


def run(script, folder, *more):
    """The finished process, or None where it ran out of time."""
    command = [sys.executable, "-I", str(HERE / script), str(folder), *more]
    # A group of its own, so that what it forked goes with it.
    with subprocess.Popen(
        command,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        start_new_session=True,
    ) as process:
        try:
            out, errors = process.communicate(timeout=SECONDS)
        except subprocess.TimeoutExpired:
            os.killpg(process.pid, signal.SIGKILL)
            process.communicate()
            return None
    return subprocess.CompletedProcess(command, process.returncode, out, errors)


def hung_or_crashed(found):
    """The reader itself giving way, as a script's own error never does."""
    if found is None:
        return f"not read in {SECONDS} seconds"
    return f"crashed with signal {-found.returncode}" if found.returncode < 0 else None


def reader(script, folder):
    found = run(script, folder)
    failure = hung_or_crashed(found)
    if failure is None:
        if found.returncode == 0:
            return json.loads(found.stdout)
        last = found.stderr.strip().splitlines()[-1:] or ["no message"]
        return {"problems": [f"the reader failed ({found.returncode}): {last[0][:200]}"]}
    # PDFium is excused only by failing on the file as it was in the same way.
    if script == "pdfium.py" and hung_or_crashed(run(script, folder, "unedited")) == failure:
        return {"problems": [], "unjudged": f"{failure}, unedited too"}
    return {"problems": [failure]}


def one(folder):
    kind = json.loads((folder / "case.json").read_text()).get("kind")
    if kind == "text":
        # qpdf reads no text.
        return {
            "case": folder.name,
            "pdfium": reader("text.py", folder),
            "qpdf": {"problems": []},
        }
    if kind == "flat":
        return {
            "case": folder.name,
            "pdfium": reader("flat.py", folder),
            "qpdf": reader("second.py", folder),
        }
    return {
        "case": folder.name,
        "pdfium": reader("pdfium.py", folder),
        "qpdf": reader("second.py", folder),
    }


def main(root):
    folders = sorted(p.parent for p in pathlib.Path(root).glob("*/case.json"))
    with concurrent.futures.ThreadPoolExecutor(os.cpu_count() or 2) as pool:
        for line in pool.map(one, folders):
            print(json.dumps(line), flush=True)


if __name__ == "__main__":
    main(sys.argv[1])
