"""Own one child tree and take it down with us.

    python -m checkpoint_b.supervise [--mark] -- COMMAND...

A line "enter" presses Enter in the child. A line "stop", or the end of stdin
because the agent died, stops the whole tree. With `--mark`, stderr (the app's
log) gets `M0B_RUNNER_STOP` before we signal anything and `M0B_RUNNER_KILL`
before we force it, so our stop is never read as the app's own exit.

The exit status is the child's own, with a signal as 128 + its number, when it
ended by itself or ended differently from what we asked. Else it is 0.
"""
import os
import signal
import sys
import threading
import time

from . import procs

GRACE_SECONDS = 5
# Display servers are stopped by whoever started them, after the app has gone.
LEFT_RUNNING = ("Xvfb",)


class Tree:
    def __init__(self, child, mark):
        self.child = child
        self.mark = mark
        self.forced = False

    def note(self, marker):
        if self.mark:
            os.write(2, f"{marker}\n".encode())

    def group_alive(self):
        try:
            os.killpg(self.child.pid, 0)
        except (ProcessLookupError, PermissionError):  # macOS: only zombies are left
            return False
        return True

    def signal_group(self, number):
        try:
            os.killpg(self.child.pid, number)
        except (ProcessLookupError, PermissionError):
            pass

    def members(self):
        """The group without its launcher, which stays to report how the app ended."""
        listing = procs.run(["ps", "-A", "-o", "pid=,pgid=,comm="], capture_output=True,
                            text=True).stdout.split("\n")
        rows = [line.split(None, 2) for line in listing]
        return [int(pid) for pid, group, name in (row for row in rows if len(row) == 3)
                if int(group) == self.child.pid and int(pid) != self.child.pid
                and name not in LEFT_RUNNING]

    def terminate(self):
        targets = self.members()
        if not targets:
            self.signal_group(signal.SIGTERM)
        for pid in targets:
            try:
                os.kill(pid, signal.SIGTERM)
            except ProcessLookupError:
                pass

    def stop_windows(self):
        # Without /F the app gets WM_CLOSE and quits between frames.
        taskkill = ["taskkill", "/PID", self.child.pid, "/T"]
        procs.run(taskkill, capture_output=True)
        try:
            self.child.wait(GRACE_SECONDS)
        except procs.TimeoutExpired:
            self.force(lambda: procs.run([*taskkill, "/F"], capture_output=True))

    def force(self, kill):
        self.forced = True
        self.note("M0B_RUNNER_KILL")
        kill()

    def gone(self, seconds):
        deadline = time.monotonic() + seconds
        while time.monotonic() < deadline:
            self.child.poll()  # reap the launcher, so it leaves the group
            if not self.group_alive():
                return True
            time.sleep(.02)
        return False

    def stop(self):
        """Every process in the tree, not only the launcher."""
        self.note("M0B_RUNNER_STOP")
        if sys.platform == "win32":
            self.stop_windows()
            return
        self.terminate()
        if not self.gone(GRACE_SECONDS):
            self.force(lambda: self.signal_group(signal.SIGKILL))


def listen(tree, stopping):
    child = tree.child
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
        tree.stop()


def exit_status(returncode):
    if returncode < 0:
        return 128 - returncode
    return returncode if returncode < 256 else 1


def stopped_status(tree):
    """0 for the end we asked for. Anything else is the child's own.

    With a marked log the child is a launcher, and the log says how the app ended.
    """
    asked = {0, -signal.SIGTERM}
    if tree.mark or tree.forced or tree.child.returncode in asked:
        return 0
    return exit_status(tree.child.returncode)


def main(command, mark):
    child = procs.start(command, stdin=procs.PIPE, start_new_session=True)
    tree, stopping = Tree(child, mark), threading.Event()
    listener = threading.Thread(target=listen, args=(tree, stopping), daemon=True)
    listener.start()
    child.wait()
    if stopping.is_set():
        listener.join()  # it finishes off whatever the launcher left behind
        return stopped_status(tree)
    if sys.platform != "win32":
        tree.signal_group(signal.SIGKILL)
    return exit_status(child.returncode)


if __name__ == "__main__":
    split = sys.argv.index("--")
    sys.exit(main(sys.argv[split + 1:], "--mark" in sys.argv[1:split]))
