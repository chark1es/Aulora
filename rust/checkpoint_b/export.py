"""Copy sanitized evidence out of a session. Raw logs and secrets stay behind."""
import json
import shutil

from .coordinator import LABELS

FILES = ("record.json", "verdict.json", "report.json", "host.json", "events.jsonl",
         "SUBSTITUTION.txt", "mira.margins.txt", "theo.margins.txt", "commits.csv",
         "database.csv", "proxy.csv", "observer.csv", "observer-probes.csv", "latency.csv",
         "stages.csv", "mira.csv", "theo.csv", "mira-display.csv", "theo-display.csv")


def not_evidence(session):
    """Why a session must never be exported, or None. The data decides, not labels."""
    try:
        state = json.loads((session / "state.json").read_text())
        records = [json.loads(path.read_text()) for path in session.glob("runs/*/record.json")]
    except (OSError, ValueError):
        return "unreadable or incomplete"
    kinds = {state.get("kind"), *(record.get("kind") for record in records)}
    labelled = {kind for kind, label in LABELS.items()
                if (session / label).exists() or (session.parent / label).exists()}
    other = (kinds | labelled) - {"real"}
    return sorted(map(str, other))[0] if other else None


def sanitize_missing(attempt, target):
    """An interrupted attempt may hold raw logs that were never sanitized."""
    import run as m0b

    for name in ("mira", "theo"):
        if (attempt / name).is_file() and not (target / f"{name}.csv").exists():
            m0b.sanitize(attempt / name, target)


def mark_substitutions(out):
    """Say at the top of an export which attempts aren't reference evidence."""
    lines = []
    for path in sorted(out.glob("*/record.json")):
        reasons = json.loads(path.read_text())["substitution_reasons"]
        if reasons:
            lines.append(f"{path.parent.name}: {'; '.join(reasons)}")
    if lines:
        (out / "SUBSTITUTIONS.txt").write_text(
            "These attempts ran on substitutes and are not reference evidence.\n"
            + "\n".join(lines) + "\n")


def mark_interrupted(out):
    """Put what the owner has to review at the top of the export."""
    state = json.loads((out / "state.json").read_text())
    reviews = {f"{run}-a{entry['attempt']}": entry["owner_review"]
               for run, entries in state.get("attempts", {}).items()
               for entry in entries if entry.get("owner_review")}
    for path in out.glob("*/verdict.json"):
        if review := json.loads(path.read_text()).get("owner_review"):
            reviews[path.parent.name] = review
    lines = [f"{name}: {review}" for name, review in sorted(reviews.items())]
    if lines:
        (out / "OWNER_REVIEW.txt").write_text("\n".join(lines) + "\n")


def export(session, out):
    session = session.expanduser().resolve()
    kind = not_evidence(session)
    if kind:
        raise SystemExit(f"this is a {kind} session. It is not reference evidence "
                         "and is not exported.")
    if out.exists() and any(out.iterdir()):
        raise SystemExit("the output directory is not empty")
    out.mkdir(parents=True, exist_ok=True)
    shutil.copy(session / "state.json", out / "state.json")
    for attempt in sorted((session / "runs").iterdir()):
        target = out / attempt.name
        target.mkdir()
        for name in FILES:
            if (attempt / name).is_file():
                shutil.copy(attempt / name, target / name)
        sanitize_missing(attempt, target)
    mark_substitutions(out)
    mark_interrupted(out)
    print(f"Exported to {out}. Review every file for private data before adding it to Git.")
    return 0
