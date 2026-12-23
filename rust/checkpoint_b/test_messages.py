"""The message table covers everything the harness can raise."""
import ast
import unittest

from . import harness
from .harness_messages import FAULT, lookup
from .traces import raised

MODULES = ("reduce", "contention", "observer", "proxy", "hardware", "run", "seed", "fixture")


# f-strings whose fixed head is not a whole entry: what they actually raise.
EXPANSIONS = {"bad ": ("bad delivery", "bad insert"), "Docker ": ("Docker run failed",)}


def concrete(node):
    """The messages a message expression can produce, or None if it is passed in."""
    if isinstance(node, ast.Constant) and isinstance(node.value, str):
        return [node.value]
    if not isinstance(node, ast.JoinedStr):
        return None
    head = node.values[0].value if isinstance(node.values[0], ast.Constant) else ""
    if head in EXPANSIONS:
        return list(EXPANSIONS[head])
    return ["".join(part.value if isinstance(part, ast.Constant) else "7" for part in node.values)]


def called(node):
    return getattr(node.func, "id", getattr(node.func, "attr", ""))


def messages(module):
    tree = ast.parse((harness.RUST / f"m0b/{module}.py").read_text(encoding="utf-8"))
    for node in ast.walk(tree):
        if isinstance(node, ast.Call) and called(node) in ("require", "reject"):
            yield node.lineno, concrete(node.args[-1])
        elif isinstance(node, ast.Raise) and isinstance(node.exc, ast.Call) and node.exc.args:
            yield node.lineno, concrete(node.exc.args[0])


class Table(unittest.TestCase):
    def test_every_require_and_raise_is_looked_up(self):
        for module in MODULES:
            for line, produced in messages(module):
                for message in produced or ():
                    self.assertIsNotNone(lookup(message), f"m0b/{module}.py:{line}: {message!r}")

    def test_a_new_variant_on_a_shared_prefix_is_not_swallowed(self):
        for message in ("bad something", "invalid thing", "missing nothing"):
            self.assertIsNone(lookup(message), message)

    def test_matching_starts_at_the_beginning(self):
        self.assertIsNone(lookup("thread panicked in the scheduler"))
        self.assertIsNone(lookup("something: trace interrupted"))
        self.assertEqual(lookup("instrumentation not ready, burst 3 RTT 9"), "unusable")
        self.assertEqual(lookup("observer order"), "unusable")
        self.assertEqual(lookup("missing or inconsistent viewport"), "unusable")

    def test_a_grouped_traceback_is_opened(self):
        text = ("  | ExceptionGroup: unhandled errors in a TaskGroup (1 sub-exception)\n"
                "  +-+---------------- 1 ----------------\n"
                "    | Traceback (most recent call last):\n"
                "    | ValueError: unauthorized delivery\n"
                "    +------------------------------------\n")
        self.assertEqual(raised(text), [("ValueError", "unauthorized delivery")])
        self.assertEqual(lookup(raised(text)[0][1]), FAULT)


if __name__ == "__main__":
    unittest.main()
