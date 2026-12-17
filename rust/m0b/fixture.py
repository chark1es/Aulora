"""Generate or verify the frozen private-stream workload."""
from hashlib import sha256
from pathlib import Path
import sys

PATH = Path(__file__).with_name("ids.txt")
DIGEST = "a11a3e21d7ed05e06334cdc3afcfe9c5a1f4928f2e21b1b87064523a0f1855dc"


def fixture(write=False):
    data = "".join(f"m0b-v12-{i:04d}\n" for i in range(1, 1001)).encode()
    if sha256(data).hexdigest() != DIGEST:
        raise ValueError("generator drift")
    if write:
        PATH.write_bytes(data)
    if PATH.read_bytes() != data:
        raise ValueError("fixture drift")
    return data.decode().splitlines()


if __name__ == "__main__":
    fixture(sys.argv[1:] == ["--write"])
    print(DIGEST)
