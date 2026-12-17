"""Run the M0a focus fixture through the foreground desktop's native input queue."""
import argparse
import csv
import ctypes as ct
import queue

# Only the reviewed argument-list calls below start processes.
import subprocess  # nosec B404
import sys
import threading
import time
from collections import deque
from pathlib import Path

from qualification_inputs import verify_inputs, verify_run


def script():
    fixture = Path(__file__).parent / "crates/ui-gpui/fixtures/trace.txt"
    cycle, tail = fixture.read_text().split("[cycle]")[1].split("[tail]")
    for i in range(101):
        for line in (tail if i == 100 else cycle).strip().splitlines():
            delay, action, expected, *coords = line.split()
            x, y = (int(coords[2 * (i % 2)]), int(coords[1])) if coords else (0, 0)
            yield i, int(delay), action, expected, x, y


def screen_point(origin, x, y):
    # Quartz uses logical display points even on a 2x backing store.
    return origin[0] + x, origin[1] + y


def windows_axis(value, extent):
    if not 0 <= value < extent:
        raise ValueError("pointer outside primary display")
    # Center of the target physical pixel in the SendInput range.
    return (2 * value + 1) * 32768 // extent


def check_desktop(platform, layout, scale, input_source=""):
    layouts = {"win32": ("00000409",), "darwin": ("com.apple.keylayout.US", "com.apple.keylayout.ABC"),
               "linux": ("English (US)",)}
    if layout not in layouts[platform]:
        raise ValueError(f"select a US keyboard layout before replay (active: {layout!r})")
    if platform == "darwin" and input_source != layout:
        raise ValueError(f"active input source {input_source!r} differs from layout {layout!r}")
    expected = 2 if platform == "darwin" else 1
    if scale != expected:
        raise ValueError(f"expected {expected}x desktop scale, observed {scale}x")


class Windows:
    def __init__(self):
        from ctypes import wintypes as wt

        class Mouse(ct.Structure):
            _fields_ = [("dx", wt.LONG), ("dy", wt.LONG), ("data", wt.DWORD),
                        ("flags", wt.DWORD), ("time", wt.DWORD), ("extra", ct.c_size_t)]

        class Key(ct.Structure):
            _fields_ = [("vk", wt.WORD), ("scan", wt.WORD), ("flags", wt.DWORD),
                        ("time", wt.DWORD), ("extra", ct.c_size_t)]

        class Payload(ct.Union):
            _fields_ = [("mouse", Mouse), ("key", Key)]

        class Input(ct.Structure):
            _fields_ = [("kind", wt.DWORD), ("payload", Payload)]

        self.api = ct.WinDLL("user32", use_last_error=True)
        self.api.GetForegroundWindow.restype = wt.HWND
        self.api.GetWindowThreadProcessId.argtypes = [wt.HWND, ct.POINTER(wt.DWORD)]
        self.api.GetDpiForWindow.argtypes = [wt.HWND]
        self.api.SetThreadDpiAwarenessContext.restype = ct.c_void_p
        if not self.api.SetThreadDpiAwarenessContext(ct.c_void_p(-4)):  # per-monitor v2
            raise RuntimeError("cannot enable per-monitor DPI awareness")
        self.input = Input
        self.mouse = lambda x, y, flags: Input(0, Payload(mouse=Mouse(x, y, 0, flags)))
        self.key = lambda vk, flags: Input(1, Payload(key=Key(vk, 0, flags | (vk in (0x25, 0x27)))))
        self.size = tuple(self.api.GetSystemMetrics(i) for i in (0, 1))

    def emit(self, events):
        inputs = (self.input * len(events))(*events)
        if self.api.SendInput(len(events), inputs, ct.sizeof(self.input)) != len(events):
            raise RuntimeError("SendInput failed or was blocked by the desktop")

    def send(self, pid, action, x, y):
        owner = ct.c_ulong()
        hwnd = self.api.GetForegroundWindow()
        self.api.GetWindowThreadProcessId(hwnd, ct.byref(owner))
        if owner.value != pid:
            raise RuntimeError("Aulora lost foreground focus")
        # GetDpiForWindow alone can return a virtualized 96 for an unaware
        # target. Also check the primary display from our aware thread.
        if self.api.GetDpiForSystem() != 96 or self.api.GetDpiForWindow(hwnd) != 96:
            raise RuntimeError("Windows replay requires 100% scaling (96 DPI)")
        keys = {"tab": [0x09], "shift-tab": [0x10, 0x09], "left": [0x25], "right": [0x27],
                "f6": [0x75], "alt-shift-left": [0x12, 0x10, 0x25], "ctrl-w": [0x11, 0x57]}
        if action in keys:
            chord = keys[action]
            self.emit([self.key(vk, 0) for vk in chord] + [self.key(vk, 2) for vk in reversed(chord)])
        else:
            width, height = self.size
            events = [self.mouse(windows_axis(x, width), windows_axis(y, height), 0x8001)]
            if action in ("board", "down"):
                events.append(self.mouse(0, 0, 2))
            if action in ("board", "up"):
                events.append(self.mouse(0, 0, 4))
            self.emit(events)

    def release(self, x, y):
        self.emit([self.mouse(0, 0, 4)])


class Mac:
    def __init__(self):
        import Quartz
        from AppKit import NSWorkspace
        self.q = Quartz
        self.workspace = NSWorkspace.sharedWorkspace()
        if not Quartz.CGPreflightPostEventAccess():
            raise RuntimeError("grant the driver Accessibility access before replay")

    def post(self, event, flags=None):
        if event is None:
            raise RuntimeError("failed to create CGEvent")
        if flags is not None:
            self.q.CGEventSetFlags(event, flags)
        self.q.CGEventPost(self.q.kCGHIDEventTap, event)

    def send(self, pid, action, x, y):
        if self.workspace.frontmostApplication().processIdentifier() != pid:
            raise RuntimeError("Aulora lost foreground focus")
        q = self.q
        keys = {"tab": (48, 0), "shift-tab": (48, q.kCGEventFlagMaskShift),
                "left": (123, q.kCGEventFlagMaskSecondaryFn), "right": (124, q.kCGEventFlagMaskSecondaryFn),
                "f6": (97, q.kCGEventFlagMaskSecondaryFn),
                "alt-shift-left": (123, q.kCGEventFlagMaskAlternate | q.kCGEventFlagMaskShift),
                "ctrl-w": (13, q.kCGEventFlagMaskCommand)}
        if action in keys:
            key, flags = keys[action]
            for down in (True, False):
                event = q.CGEventCreateKeyboardEvent(None, key, down)
                self.post(event, flags)
        elif action == "move":
            self.post(q.CGEventCreateMouseEvent(None, q.kCGEventLeftMouseDragged, (x, y), 0))
        else:
            if action in ("probe", "board", "down"):
                self.post(q.CGEventCreateMouseEvent(None, q.kCGEventMouseMoved, (x, y), 0))
            if action in ("board", "down"):
                self.post(q.CGEventCreateMouseEvent(None, q.kCGEventLeftMouseDown, (x, y), 0))
            if action in ("board", "up"):
                self.release(x, y)

    def release(self, x, y):
        self.post(self.q.CGEventCreateMouseEvent(None, self.q.kCGEventLeftMouseUp, (x, y), 0))


class Wayland:
    def __init__(self, width, height):
        from evdev import AbsInfo, UInput
        from evdev import ecodes as e
        self.e = e
        self.keys = {"tab": [e.KEY_TAB], "shift-tab": [e.KEY_LEFTSHIFT, e.KEY_TAB],
                     "left": [e.KEY_LEFT], "right": [e.KEY_RIGHT],
                     "f6": [e.KEY_F6], "alt-shift-left": [e.KEY_LEFTALT, e.KEY_LEFTSHIFT, e.KEY_LEFT],
                     "ctrl-w": [e.KEY_LEFTCTRL, e.KEY_W]}
        self.keyboard = UInput({e.EV_KEY: list(range(e.KEY_ESC, e.KEY_COMPOSE + 1))},
                               name="M0a keyboard")
        self.size = width, height
        self.pointer = UInput({
            e.EV_KEY: [e.BTN_LEFT, e.BTN_RIGHT, e.BTN_MIDDLE],
            e.EV_ABS: [(e.ABS_X, AbsInfo(0, 0, width - 1, 0, 0, 0)),
                       (e.ABS_Y, AbsInfo(0, 0, height - 1, 0, 0, 0))],
        }, name="M0a absolute mouse", input_props=[e.INPUT_PROP_POINTER])

    def send(self, pid, action, x, y):
        e = self.e
        if action in self.keys:
            chord = self.keys[action]
            for down, keys in [(1, chord), (0, reversed(chord))]:
                for key in keys:
                    self.keyboard.write(e.EV_KEY, key, down)
                    self.keyboard.syn()
        else:
            if not (0 <= x < self.size[0] and 0 <= y < self.size[1]):
                raise ValueError("pointer outside Wayland output")
            self.pointer.write(e.EV_ABS, e.ABS_X, x)
            self.pointer.write(e.EV_ABS, e.ABS_Y, y)
            self.pointer.syn()
            if action in ("board", "down"):
                self.pointer.write(e.EV_KEY, e.BTN_LEFT, 1)
                self.pointer.syn()
            if action in ("board", "up"):
                self.release(x, y)

    def release(self, x, y):
        self.pointer.write(self.e.EV_KEY, self.e.BTN_LEFT, 0)
        self.pointer.syn()


def matches(x, y, target):
    return abs(float(x) - target[0]) <= 0.5 and abs(float(y) - target[1]) <= 0.5


def check(row, step, sent_us):
    cycle, delay, action, expected, x, y = step
    if ((int(row["cycle"]), int(row["delay_ms"]), row["action"], row["expected"]) != step[:4]
            or not matches(row["x"], row["y"], (x, y))):
        raise ValueError("unexpected observation")
    if row["ok"] != "true" or row["focus"] != expected:
        raise ValueError("focus, width or tab mismatch")
    if row["timing_ok"] != "true" or any(abs(t - delay * 1000) > 8000
                                        for t in (sent_us, int(row["actual_us"]))):
        raise ValueError(f"timing deviation exceeds 8 ms in cycle {cycle} at {action}")


def observation_stream(app):
    lines = queue.Queue()
    eof = object()

    def read():
        try:
            for line in app.stdout:
                lines.put((line.strip(), time.perf_counter_ns()))
        finally:
            lines.put((eof, 0))

    def receive(stage):
        try:
            line, timestamp = lines.get(timeout=5)
        except queue.Empty:
            raise ValueError(f"timed out waiting for {stage}") from None
        if line is eof:
            raise ValueError(f"app closed during {stage}")
        if not line:
            raise ValueError(f"blank line during {stage}")
        return line, timestamp

    threading.Thread(target=read, daemon=True).start()
    return lines, eof, receive


def preflight(app, driver, origin, receive):
    ready, _ = receive("preflight")
    kind, scale, x, y, layout = ready.split(",", 4)
    target = int(x), int(y)
    if kind != "ready" or target not in ((573, 513), (605, 513)):
        raise ValueError("invalid preflight request")
    input_source = ""
    if sys.platform == "darwin":
        layout, _, input_source = layout.partition(",")
    check_desktop(sys.platform, layout, float(scale), input_source)
    probe_sent = time.perf_counter_ns()
    driver.send(app.pid, "probe", *screen_point(origin, *target))
    probe, received = receive("pointer preflight (check content origin, scale and input access)")
    if received < probe_sent:
        raise ValueError("pointer preflight response preceded injection")
    kind, x, y = probe.split(",")
    if kind != "probe" or not matches(x, y, target):
        raise ValueError(f"pointer preflight expected {target}, got ({x}, {y})")
    header, _ = receive("observation header")
    if not header.startswith("cycle,delay_ms,actual_us,"):
        raise ValueError("missing app observation header")
    print(header + ",sent_us,send_jitter_us,round_trip_us,layout,scale,probe_x,probe_y,input_source", flush=True)
    metadata = f"{layout},{scale},{x},{y},{input_source}"
    return header, metadata


def finish_stream(app, lines, eof):
    status = app.wait(timeout=10)
    try:
        extra, _ = lines.get(timeout=2)
    except queue.Empty:
        raise ValueError("missing end of app observation stream") from None
    if status != 0 or extra is not eof:
        raise ValueError("app failure or extra observations")


def release_pointer(driver, position):
    original = sys.exception()
    try:
        if position is not None:
            driver.release(*position)
    except Exception as error:
        if original is None:
            raise
        print(f"capture-error,pointer release failed: {error}", file=sys.stderr)


class Observations:
    def __init__(self, receive, header, metadata):
        self.receive = receive
        self.header = header
        self.metadata = metadata
        self.pending = deque()
        self.output = []

    def collect(self):
        step, sent, interval = self.pending.popleft()
        line, received = self.receive("app observation")
        latency = "" if sent is None else (received - sent) // 1000
        jitter = interval - step[1] * 1000
        self.output.append(f"{line},{interval},{jitter},{latency},{self.metadata}")
        if sent is not None and received < sent:
            raise ValueError("observation preceded injection")
        check(dict(zip(self.header.split(","), next(csv.reader([line])), strict=True)), step, interval)
        return received

    def drain_available(self, lines):
        # Only this thread consumes the queue, so collect cannot block here.
        while self.pending and not lines.empty():
            self.collect()


def inject(app, driver, origin, lines, observations):
    steps = script()
    observations.pending.append((next(steps), None, 0))
    held = False
    try:
        due = last = observations.collect()  # Initial focus is part of the handshake.
        for step in steps:
            _, delay, action, _, x, y = step
            due += delay * 1_000_000
            if action == "start":
                observations.pending.append((step, None, 0))
                continue
            observations.drain_available(lines)
            if app.poll() is not None:
                raise ValueError("app exited during replay")
            position = screen_point(origin, x, y)
            # Arm cleanup before a potentially partial click or failed up.
            if action in ("down", "board"):
                held = True
            time.sleep(max(0, due - time.perf_counter_ns()) / 1e9)
            now = time.perf_counter_ns()
            driver.send(app.pid, action, *position)
            observations.pending.append((step, now, (now - last) // 1000))
            last = now
            if action in ("up", "board"):
                held = False
        while observations.pending:
            observations.collect()
    finally:
        release_pointer(driver, position if held else None)


def replay(app, driver, origin):
    lines, eof, receive = observation_stream(app)
    header, metadata = preflight(app, driver, origin, receive)
    observations = Observations(receive, header, metadata)
    try:
        inject(app, driver, origin, lines, observations)
        finish_stream(app, lines, eof)
    finally:
        for row in observations.output:
            print(row)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("app", type=Path)
    parser.add_argument("--run", type=Path, required=True)
    parser.add_argument("--origin", type=int, nargs=2, required=True, metavar=("LEFT", "TOP"))
    parser.add_argument("--screen", type=int, nargs=2, metavar=("WIDTH", "HEIGHT"))
    args = parser.parse_args()
    verify_run(args.run, verify_inputs())
    if sys.platform == "win32":
        driver = Windows()
    elif sys.platform == "darwin":
        driver = Mac()
    elif sys.platform == "linux" and args.screen:
        driver = Wayland(*args.screen)
    else:
        parser.error("requires Windows, macOS or Wayland with --screen WIDTH HEIGHT")
    # The operator selects a local app. Only two fixed flags follow its resolved path.
    # nosemgrep: python.lang.security.audit.dangerous-subprocess-use-audit.dangerous-subprocess-use-audit, python.lang.security.audit.dangerous-subprocess-use-tainted-env-args.dangerous-subprocess-use-tainted-env-args
    with subprocess.Popen([args.app.resolve(), "--focus-observe", "--focus-preflight"], stdout=subprocess.PIPE,  # nosec B603
                          text=True, encoding="utf-8") as app:
        try:
            replay(app, driver, args.origin)
        finally:
            if app.poll() is None:
                app.terminate()


if __name__ == "__main__":
    try:
        main()
    except (ValueError, RuntimeError, OSError, ImportError, subprocess.TimeoutExpired) as error:
        sys.exit(f"capture-error,{error}")
