"""What counts as a stale result, and what excuses a file from being judged."""

import math


class CannotOpen(Exception):
    pass


def of_office(error):
    """Whether LibreOffice failed, as opposed to the script using it."""
    name = type(error).__name__
    return isinstance(error, (CannotOpen, TimeoutError)) or name.startswith(
        "com.sun.star."
    )


def same_failure(error, unedited):
    """Whether the file as it was fails LibreOffice exactly as the edit did."""
    return (
        unedited is not None
        and of_office(error)
        and type(error).__name__ == type(unedited).__name__
        and str(error) == str(unedited)
    )


def differs(kept, now):
    """Whether a stored result isn't what the formula now gives. Numbers are
    compared as numbers, however the cell's format would show them. The margin
    is for the last digits two programs' arithmetic may round differently."""
    kind, text = kept
    value, error, shown = now
    if kind == "e":
        return not error or shown != text
    if error:
        return True
    if kind in ("n", "b"):
        if not isinstance(value, float):
            return True
        return not math.isclose(float(text), value, rel_tol=1e-12, abs_tol=0.0)
    return value != text
