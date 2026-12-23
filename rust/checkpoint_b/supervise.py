"""Own one child tree and take it down with us.

    python -m checkpoint_b.supervise -- COMMAND...

A line "enter" presses Enter in the child. A line "stop", or the end of stdin
because the agent died, stops the whole tree. The exit status is the child's
own when it ended by itself, and 0 when we stopped it.
"""
import os
import signal
import sys
import threading
import time

from . import procs

GRACE_SECONDS = 5


def group_alive(group):
    try:
        os.killpg(group, 0)
    except (ProcessLookupError, PermissionError):  # macOS: only zombies are left
        return False
    return True


def signal_group(group, number):
    try:
        os.killpg(group, number)
    except (ProcessLookupError, PermissionError):
        pass


def stop_windows(child):
    # Without /F the app gets WM_CLOSE and quits between frames.
    taskkill = ["taskkill", "/PID", child.pid, "/T"]
    procs.run(taskkill, capture_output=True)
    try:
        child.wait(GRACE_SECONDS)
    except procs.TimeoutExpired:
        procs.run([*taskkill, "/F"], capture_output=True)


def stop_tree(child):
    """Every process in the tree, not only the launcher."""
    if sys.platform == "win32":
        stop_windows(child)
        return
    signal_group(child.pid, signal.SIGTERM)
    deadline = time.monotonic() + GRACE_SECONDS
    while time.monotonic() < deadline:
        child.poll()  # reap the launcher, so it leaves the group
        if not group_alive(child.pid):
            return
        time.sleep(.02)
    signal_group(child.pid, signal.SIGKILL)


def listen(child, stopping):
    for line in sys.stdin:
        if line.strip() == "stop":
            break
        if line.strip() == "enter" and child.stdin:
            try:
                child.stdin.write(b"\n")
                child.stdin.flush()
            except OSError:
                pass
    if child.poll() is None:  # a child that already exited keeps its status
        stopping.set()
        stop_tree(child)


def main(command):
    child = procs.start(command, stdin=procs.PIPE, start_new_session=True)
    stopping = threading.Event()
    listener = threading.Thread(target=listen, args=(child, stopping), daemon=True)
    listener.start()
    status = child.wait()
    if stopping.is_set():
        listener.join()  # it finishes off whatever the launcher left behind
        return 0
    if sys.platform != "win32":
        signal_group(child.pid, signal.SIGKILL)
    return status if 0 <= status < 256 else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[sys.argv.index("--") + 1:]))
