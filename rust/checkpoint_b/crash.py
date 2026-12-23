"""What an app process that ended by itself means, in the app's own words."""
from .evidence import FAULT, UNUSABLE

# run.py --native raises this when the app fails. The rehearsal prints the other.
APP_RAN = ("CalledProcessError", "M0B_APP_EXIT")


def is_record(line):
    import reduce

    return line.split(",")[0] in reduce.TAGS or line.startswith("window=")


def own_words(text):
    """The app's panic, or its last line before anything a launcher printed."""
    lines = text.splitlines()
    for number in reversed(range(len(lines))):
        if "panicked at" in lines[number]:
            return " ".join(lines[number:number + 2]).strip()
    for launcher in ("Traceback (most recent call last):", "M0B_APP_EXIT"):
        cut = next((n for n, s in enumerate(lines) if s.startswith(launcher)), None)
        if cut is not None:
            lines = lines[:cut]
    said = [s.strip() for s in lines if s.strip() and not is_record(s)]
    return said[-1] if said else "no message"


def app_exit(text, status):
    """(event, reason) for an app that exited without being asked to."""
    if status == 0:
        return UNUSABLE, "the app window was closed"
    if not any(marker in text for marker in APP_RAN):
        lines = [s.strip() for s in text.splitlines() if s.strip()]
        return UNUSABLE, f"the app did not start: {lines[-1] if lines else status}"
    return FAULT, f"app crashed (status {status}): {own_words(text)}"
