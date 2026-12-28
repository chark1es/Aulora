"""What counts as a stale result, and what excuses a file from being judged."""

import math
import pathlib
import traceback


class CannotOpen(Exception):
    pass


def of_office(error):
    """Whether LibreOffice failed, as opposed to the script using it."""
    name = type(error).__name__
    return isinstance(error, (CannotOpen, TimeoutError)) or name.startswith(
        "com.sun.star."
    )


def went_away(error):
    """Whether LibreOffice ended while it was asked. That says nothing yet of the
    file: it can be the file that ends it, or chance."""
    return type(error).__name__ in (
        "com.sun.star.lang.DisposedException",
        "com.sun.star.connection.NoConnectException",
    )


def read_twice(read, renew):
    """What `read` gives, and what the first reading failed with if LibreOffice
    went away in it. Then `renew` starts another one, which gets the same file
    once more. A second failure is the file's, whatever it is."""
    try:
        return read(), None
    except Exception as error:
        if not went_away(error):
            raise
        gone = told(error)
    renew()
    return read(), gone


def told(error):
    """An error in a line, with the place in the script if the fault is its own."""
    said = f"{type(error).__name__}: {error}"[:200]
    steps = [] if of_office(error) else traceback.extract_tb(error.__traceback__)
    if steps:
        last = steps[-1]
        said += f" ({pathlib.Path(last.filename).name}:{last.lineno}, {last.name})"
    return said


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
