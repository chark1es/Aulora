"""The only things either side of the control channel accepts.

Every message is a flat object with exactly the listed fields. Nothing here
names a program, a path or an environment variable.
"""
import re
from pathlib import Path

ATTEMPT = re.compile(r"(mac|windows|linux)-(mac|windows|linux)-r[1-3]-a[12]")
TOKEN = re.compile(r"[0-9a-f]{64}")
PEM = re.compile(r"-----BEGIN CERTIFICATE-----\n(?:[A-Za-z0-9+/=]{1,76}\n){1,80}"
                 r"-----END CERTIFICATE-----\n")
MAX_MESSAGE = 64 * 1024


class Rejected(ValueError):
    pass


def matches(pattern):
    return lambda value: isinstance(value, str) and bool(pattern.fullmatch(value))


def one_of(*choices):
    return lambda value: isinstance(value, str) and value in choices


def integer(value):
    """An int that isn't a bool, which Python otherwise counts as one."""
    return isinstance(value, int) and not isinstance(value, bool)


def count(value):
    return integer(value) and 0 <= value < 10**12


def flag(value):
    return isinstance(value, bool)


def text(limit):
    return lambda value: isinstance(value, str) and len(value) <= limit and (
        not value or value.isprintable())


def mapping(value):
    return isinstance(value, dict)


def names_to_text(value):
    return isinstance(value, dict) and all(
        isinstance(k, str) and isinstance(v, str) for k, v in value.items())


def texts(value):
    return isinstance(value, list) and all(isinstance(item, str) for item in value)


def number(value):
    return type(value) in (int, float)


def record(value):
    """A desktop's preflight record, checked before it is used or stored."""
    fields = {"kind": one_of("real", "rehearsal", "standin"), "facts": mapping,
              "checks": names_to_text, "substitutions": texts, "front_readable": flag,
              "round_trip_ms": number, "build": mapping}
    required = {"kind", "facts", "checks", "substitutions"}
    if not isinstance(value, dict) or not required <= value.keys() <= fields.keys():
        return False
    return all(fields[key](item) for key, item in value.items())


def counts(value):
    return isinstance(value, list) and len(value) <= 8 and all(map(count, value))


attempt = matches(ATTEMPT)

ACTIONS = {
    "prepare": {"attempt": attempt, "role": one_of("sender", "receiver", "observer"),
                "member": one_of("mira", "theo", "observer"), "token": matches(TOKEN),
                "ca": matches(PEM)},
    **{name: {"attempt": attempt}
       for name in ("start", "during", "after", "snapshot", "stop", "abort")},
    "end": {},
}

REPORTS = {
    "hello": {"slot": one_of("mac", "windows", "linux"), "commit": matches(re.compile("[0-9a-f]{40}")),
              "record": record},
    "desktop": {"attempt": attempt, "ready": flag, "bursts": count, "delivered": count,
                "entries": count, "front": one_of("yes", "no", "unreadable", "unread"),
                "acked": count, "painted": count, "settled": flag, "interrupted": text(20),
                "viewport": text(20), "periods": counts},
    "observer": {"attempt": attempt, "calibrated": flag, "done": flag},
    "stopped": {"attempt": attempt, "front": one_of("yes", "no", "unreadable", "unread")},
    "error": {"attempt": attempt, "kind": one_of("fault", "unusable"), "reason": text(500)},
}


def check(message, table, key):
    if not isinstance(message, dict):
        raise Rejected("not an object")
    name = message.get(key)
    if not isinstance(name, str) or name not in table:
        raise Rejected("unknown message")
    fields = table[name]
    if set(message) != {key, *fields}:
        raise Rejected(f"wrong fields for {name}")
    for field, valid in fields.items():
        if not valid(message[field]):
            raise Rejected(f"bad {field} for {name}")
    if name == "prepare" and (message["role"] == "observer") != (message["member"] == "observer"):
        raise Rejected("member does not fit role")
    return message


def action(message):
    return check(message, ACTIONS, "action")


def report(message):
    return check(message, REPORTS, "report")


def printable(reason):
    """An exception message reduced to what a report field accepts.

    Verdicts get checked in, so the home directory is not spelled out.
    """
    text = str(reason).replace(str(Path.home()), "~")
    return "".join(c if c.isprintable() else " " for c in text)[:500]
