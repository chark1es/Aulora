"""Append-only local trial sequence. Selection never looks at latency."""
import json
import sys
from hashlib import sha256
from pathlib import Path
from statistics import median
from zipfile import ZipFile


def series(revision, sender):
    return Path("target/m0b") / revision / sender


def attempts(root):
    return sorted((p for p in root.glob("*") if p.name.isdecimal()), key=lambda p: int(p.name))


def fresh(root):
    root.mkdir(parents=True, exist_ok=True)
    previous = attempts(root)
    out = root / str(int(previous[-1].name) + 1 if previous else 1)
    out.mkdir(mode=0o700)
    return out


def describe(out, number=None, setup=False):
    """One attempt's ledger row. A setup failure, archived apart from the
    gated trials, also records the digest of its Cargo manifest."""
    row = {"attempt": number or int(out.name), "complete": (out / "build.json").is_file()}
    if row["complete"]:
        report = json.loads((out / "report.json").read_text())
        signal = report["contention"]
        row.update(extra_retries=report["attempts"] - 1100,
                   p95=report["p95_ms_including_error"], warned=signal["warned"],
                   contended=signal["contended"], ready=signal["instrumentation_ready"])
    else:
        failure = out / "failure.txt"
        row.update(failure=failure.read_text().strip() if failure.exists() else "interrupted")
        if setup:
            row.update(setup=True, cargo=sha256((out / "cargo.json").read_bytes()).hexdigest())
    if (out / "gate.json").exists():
        for name in ("gate", "cargo"):
            row[name] = sha256((out / f"{name}.json").read_bytes()).hexdigest()
        if (out / "window.json").exists():
            row["window"] = sha256((out / "window.json").read_bytes()).hexdigest()
    return row


def selection(root):
    return summarize(list(map(describe, attempts(root))))


def summarize(rows):
    completed = [r for r in rows if r["complete"]]
    clean = [r for r in completed if r["ready"] and not any((r["warned"], r["contended"], r["extra_retries"]))]
    latencies = [r["p95"] for r in completed]
    return {"retained": clean[0]["attempt"] if clean else None, "attempts": rows,
            "completed": len(completed), "total": len(rows),
            "p95_ms": latencies, "median_p95_ms": median(latencies) if latencies else None}


def captured(out):
    """Name and SHA-256 of every CSV trace and the report an attempt holds.
    Once archived, the traces are read from traces.zip, so the map is the
    same before and after archiving."""
    found = {path.name: sha256(path.read_bytes()).hexdigest() for path in sorted(out.glob("*.csv"))}
    if (out / "traces.zip").is_file():
        with ZipFile(out / "traces.zip") as archive:
            names = archive.namelist()
            if found or len(set(names)) != len(names):
                raise ValueError(f"ambiguous traces in {out.name}")
            found = {name: sha256(archive.read(name)).hexdigest() for name in sorted(names)}
    if (out / "report.json").is_file():
        found["report.json"] = sha256((out / "report.json").read_bytes()).hexdigest()
    return found


def capture_digest(out):
    """One digest of an attempt's traces and report, or `none` without any.
    The operator logs it as each attempt ends."""
    found = captured(out) if out is not None and out.is_dir() else {}
    return sha256(json.dumps(found, sort_keys=True).encode()).hexdigest() if found else "none"


if __name__ == "__main__":
    print(capture_digest(Path(sys.argv[1])))
