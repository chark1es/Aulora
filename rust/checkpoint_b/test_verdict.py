"""Every way an attempt can end once messages are sending, and why.

`failed` is final and blocks the checkpoint. It is reserved for what the
product did. Each row is (what happened, cause, message, verdict, why).
"""
import unittest

from . import verdict

TABLE = (
    # The product.
    ("the Host server exited", "product", "Host server exited with status 101", "failed",
     "the axum server is the product"),
    ("the app crashed", "crash", "app crashed with status 101: panicked", "failed",
     "nothing of ours kills the app without setting `stopping`"),
    ("deliveries or acks never drained", "product", "timed out waiting for the 'after' phase",
     "failed", "messages should have been flowing"),
    ("500 commits never arrived", "product", "timed out waiting for the 'during' phase",
     "failed", "the sender had started its workload"),
    ("Host checks: rows, commits or sends wrong", "product", "ValueError: wrong rows", "failed",
     "`require` in hardware.py host names a product fault"),
    ("observer saw data", "setup", "observer failed: ValueError: unauthorized delivery",
     "failed", "a leak, whoever reports it"),
    # The harness's reducer decides by its message.
    ("reducer: over the limit", None, "reference latency exceeded 200 ms", "failed", "plan"),
    ("reducer: a real ID never presented", None, "missing or ambiguous presentation", "failed",
     "plan: fail missing joins"),
    ("reducer: join, order or count", None, "missing presentations 3", "failed", "plan"),
    ("reducer: extra retries", None, "incomplete Host capture", "failed",
     "the plan fixes 1,100 attempts"),
    ("reducer: unrecognised message", None, "something new", "failed",
     "an unknown judgement can't buy a rerun"),
    ("reducer: clocks", None, "instrumentation not ready, combined clock error", "invalid",
     "plan"),
    ("reducer: trace lost", None, "trace interrupted", "invalid", "plan: trace loss"),
    ("reducer: observer timing", None, "outside send window", "invalid",
     "the runner's phase timing"),
    ("reducer: load generator", None, "wrong send cadence", "invalid",
     "the workload was not the specified one"),
    # No measurement.
    ("an agent or its socket went away", "lost", "lost the mac agent", "invalid", "ours"),
    ("the app window was closed", "closed", "the app window was closed", "invalid", "operator"),
    ("disconnect or capture error in a live log", "instrumentation",
     "trace interrupted: disconnect", "invalid", "trace loss"),
    ("window size or refresh rate wrong", "instrumentation", "invalid environment", "invalid",
     "environment"),
    ("the workload never began", "setup", "the workload never started", "invalid",
     "no send was measured"),
    ("an agent step raised", "setup", "ValueError: upload of log refused", "invalid", "ours"),
    ("ETW or PresentMon", "capture", "capture-error,extra or missing PresentMon row", "invalid",
     "instrumentation"),
    ("desktop logs never arrived", "collection", "timed out waiting for both desktop logs",
     "invalid", "transfer after the drain"),
    ("the observer never finished", "collection", "timed out waiting for the 'stop' phase",
     "invalid", "test equipment, after the drain"),
    ("the Host's checks hung or broke", "collection", "CalledProcessError: psql", "invalid",
     "the check failed, not the product"),
    ("the observer script failed otherwise", "setup", "observer failed: TimeoutError",
     "invalid", "test equipment, no named finding"),
    ("the stop cut the last frames", "runner", "the runner stopped the app before 1 frame",
     "invalid", "our stop"),
    ("test ingress or clock process exited", "runner", "Host ingress exited", "invalid",
     "test equipment"),
    ("any unnamed exception in the runner", "runner", "KeyError: 'x'", "invalid", "ours"),
)


class Table(unittest.TestCase):
    def test_every_row(self):
        for what, cause, message, expected, why in TABLE:
            with self.subTest(what, why=why):
                self.assertEqual(verdict.classify(message, True, cause), expected)
