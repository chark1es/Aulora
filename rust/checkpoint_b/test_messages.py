"""The message table covers everything the harness can raise."""
import ast
import unittest

from . import harness
from .harness_messages import FAULT, TABLE, lookup
from .traces import raised

MODULES = ("reduce", "contention", "observer", "proxy", "hardware", "run", "seed", "fixture")


def literal_head(node):
    """The leading text of a message expression, or None if it is passed in."""
    if isinstance(node, ast.Constant) and isinstance(node.value, str):
        return node.value
    if isinstance(node, ast.JoinedStr):
        first = node.values[0]
        return first.value if isinstance(first, ast.Constant) else ""
    return None


def called(node):
    return getattr(node.func, "id", getattr(node.func, "attr", ""))


def messages(module):
    tree = ast.parse((harness.RUST / f"m0b/{module}.py").read_text(encoding="utf-8"))
    for node in ast.walk(tree):
        if isinstance(node, ast.Call) and called(node) in ("require", "reject"):
            yield node.lineno, literal_head(node.args[-1])
        elif isinstance(node, ast.Raise) and isinstance(node.exc, ast.Call):
            if node.exc.args:
                yield node.lineno, literal_head(node.exc.args[0])


class Table(unittest.TestCase):
    def test_every_require_and_raise_is_in_the_table(self):
        for module in MODULES:
            for line, head in messages(module):
                if head is None:  # require() and reject() passing their argument on
                    continue
                known = any(entry.startswith(head) or head.startswith(entry) for entry in TABLE)
                self.assertTrue(head and known, f"m0b/{module}.py:{line}: {head!r}")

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
