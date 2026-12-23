"""Run Checkpoint B's M0b sessions on four machines. See README.md."""
# The one place that puts the unchanged M0b harness, whose modules use bare
# sibling names, on sys.path. Every module of this package gets it from here.
from . import harness  # noqa: F401
