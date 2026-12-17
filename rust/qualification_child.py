"""POSIX session leader. EOF before the parent's go-ahead cancels the build."""
import sys

from qualify import run_native

if __name__ == "__main__":
    if sys.stdin.buffer.read(1) != b"1":
        sys.exit(1)
    sys.exit(run_native(sys.argv[1:], check=False).returncode)
