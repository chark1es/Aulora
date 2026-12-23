"""Own one child tree and take it down with us.

    python -m checkpoint_b.supervise -- COMMAND...

A line "enter" presses Enter in the child. A line "stop", or the end of stdin
because the agent died, stops the whole tree.
"""
import os
import signal
import subprocess
import sys
import threading

GRACE_SECONDS = 5


def stop_tree(child):
    if child.poll() is not None:
        return
    if sys.platform == "win32":
        # Without /F the app gets WM_CLOSE and quits between frames.
        taskkill = ["taskkill", "/PID", str(child.pid), "/T"]
        subprocess.run(taskkill, capture_output=True)
        try:
            child.wait(GRACE_SECONDS)
        except subprocess.TimeoutExpired:
            subprocess.run([*taskkill, "/F"], capture_output=True)
        return
    os.killpg(child.pid, signal.SIGTERM)
    try:
        child.wait(GRACE_SECONDS)
    except subprocess.TimeoutExpired:
        os.killpg(child.pid, signal.SIGKILL)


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
    stopping.set()
    stop_tree(child)


def main(command):
    child = subprocess.Popen(command, stdin=subprocess.PIPE, start_new_session=True)
    stopping = threading.Event()
    threading.Thread(target=listen, args=(child, stopping), daemon=True).start()
    status = child.wait()
    # A stop we asked for is not the child's failure.
    return 0 if stopping.is_set() else status if 0 <= status < 256 else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[sys.argv.index("--") + 1:]))
