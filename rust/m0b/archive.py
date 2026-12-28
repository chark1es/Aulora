"""Register a finished series as evidence. Run from rust/ on the clean build.

`series.sh` leaves its attempts in target/m0b/<build>. This copies every one
of them into evidence/m0b, whatever its outcome, writes the ledger and stages
the result. It decides nothing: `attempts.py` picks the retained trials and
`provenance.py --verify --strict` judges the result once it is committed.
"""
import json
import re
import shutil
from hashlib import sha256
from pathlib import Path
from zipfile import ZIP_DEFLATED, ZipFile, ZipInfo

from attempts import attempts, capture_digest, describe, series, summarize
from provenance import INPUTS, SETUP_DIR, SETUP_FILES, clean_revision
from spans import REPORT, ROOT, SENDERS, TREE, git

RECORDS = ("build.json", "cargo.json", "gate.json", "window.json", "report.json", "failure.txt")


def contents(out):
    """Every file of an attempt. An unknown one would be lost without notice."""
    names = sorted(path.name for path in out.iterdir())
    unknown = [name for name in names if name not in RECORDS and not re.fullmatch(r"[a-z-]+[.]csv", name)]
    if unknown:
        raise ValueError(f"unexpected files in {out.parent.name} {out.name}: {unknown}")
    return names


def failed_in_setup(out):
    # The gate writes its record after every sample, so no record means that
    # nothing was sampled.
    return not (out / "build.json").is_file() and not (out / "gate.json").is_file()


def row(out):
    return describe(out, int(out.name), failed_in_setup(out))


def zip_traces(out, dest):
    """Each trace byte for byte, with fixed dates, so archiving is repeatable."""
    found = {}
    with ZipFile(dest / "traces.zip", "w") as archive:
        for path in sorted(out.glob("*.csv")):
            data = path.read_bytes()
            info = ZipInfo(path.name, (1980, 1, 1, 0, 0, 0))
            info.compress_type = ZIP_DEFLATED
            info.external_attr = 0o644 << 16
            archive.writestr(info, data)
            found[path.name] = sha256(data).hexdigest()
    return found


def archive(out, dest):
    """Archive one gated attempt, or a retained pair that is superseded."""
    names = contents(out)
    dest.mkdir(parents=True)
    for name in RECORDS:
        if name in names:
            shutil.copyfile(out / name, dest / name)
    if any(name.endswith(".csv") for name in names):
        traces = zip_traces(out, dest)
        if "build.json" not in names:
            # A complete trial lists its traces in build.json.
            (dest / "traces.json").write_text(json.dumps(traces, indent=2) + "\n")
    if capture_digest(dest) != capture_digest(out):
        raise ValueError(f"archiving changed {out.parent.name} {out.name}")


def archive_setup(out, dest):
    if set(contents(out)) != SETUP_FILES:
        raise ValueError(f"invalid setup failure in {out.parent.name} {out.name}")
    shutil.copytree(out, dest)


def supersede(evidence, ledger):
    """Move the retained pair to its series and drop its tree record."""
    paired = [build for build, senders in ledger.items() if any(TREE in trials for trials in senders.values())]
    if len(paired) != 1:
        raise ValueError("expected one retained pair")
    for sender in SENDERS:
        trials = ledger[paired[0]][sender]
        archive(evidence / sender, evidence / "supplemental" / paired[0][:8] / sender / str(trials["retained"]))
        shutil.rmtree(evidence / sender)
        del trials[TREE]


def register(root, build):
    """Write the series of `build` into the evidence below `root` and stage it."""
    evidence = root / REPORT
    ledger = json.loads((evidence / "attempts.json").read_text())
    if build in ledger:
        raise ValueError(f"{build[:8]} is already registered")
    log = root / "target/m0b" / build / "operator.log"
    lines = log.read_text().splitlines()
    if not lines or " series finished: " not in lines[-1]:
        raise ValueError("the series did not finish")
    runs = {sender: attempts(root / series(build, sender)) for sender in SENDERS}
    trials = {sender: summarize([row(out) for out in found]) for sender, found in runs.items()}
    if any(summary["total"] < 3 for summary in trials.values()):
        raise ValueError("fewer than three attempts in a direction")
    # A pair needs a clean trial in both directions.
    pair = all(summary["retained"] for summary in trials.values())
    if pair:
        supersede(evidence, ledger)
    for sender, found in runs.items():
        for out in found:
            place = Path(build[:8]) / sender / out.name
            if failed_in_setup(out):
                archive_setup(out, evidence / SETUP_DIR / place)
            elif pair and trials[sender]["retained"] == int(out.name):
                contents(out)
                shutil.copytree(out, evidence / sender)
            else:
                archive(out, evidence / "supplemental" / place)
    kept = evidence / SETUP_DIR / build[:8] / "operator.log"
    kept.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(log, kept)
    (evidence / "current.txt").write_text(build + "\n")
    trees = git("ls-tree", build, "--", *INPUTS, cwd=root)
    (evidence / "inputs.txt").write_text(f"{build}\n{trees}\n")
    if pair:
        git("add", "--", REPORT, cwd=root)
        staged = git("write-tree", cwd=root)
        for sender in SENDERS:
            path = f"{root.name}/{REPORT}/{sender}"
            trials[sender][TREE] = git("rev-parse", f"{staged}:{path}", cwd=root)
    ledger[build] = trials
    (evidence / "attempts.json").write_text(json.dumps(ledger, indent=2) + "\n")
    git("add", "--", REPORT, cwd=root)
    return trials


def report(build, trials):
    """The table for the evidence README. It holds only what was recorded."""
    lines = [f"M0b series of build `{build[:8]}`", "",
             "| Sender | Trial | Outcome | p95 (ms) | Warned | Contended |", "| --- | ---: | --- | ---: | --- | --- |"]
    for sender, summary in trials.items():
        for trial in summary["attempts"]:
            if trial["complete"]:
                result = f"complete | {trial['p95']:.3f} | {trial['warned']} | {trial['contended']}"
            else:
                result = f"{trial['failure']} | — | — | —"
            lines.append(f"| {sender.title()} | {trial['attempt']} | {result} |")
    for sender, summary in trials.items():
        retained = summary["retained"]
        chosen = f"trial {retained} is the first clean one" if retained else "no clean trial"
        lines += ["", f"{sender.title()}: {summary['completed']} of {summary['total']} complete, {chosen}, "
                      f"median p95 {summary['median_p95_ms']}."]
    pair = all(summary["retained"] for summary in trials.values())
    lines += ["", "Both directions have a clean trial, so this build has the retained pair." if pair
              else "No qualifying pair for this build. The earlier pair stays and is historical only."]
    return "\n".join(lines) + "\n"


if __name__ == "__main__":
    revision = clean_revision()
    print(report(revision, register(ROOT, revision)), end="")
