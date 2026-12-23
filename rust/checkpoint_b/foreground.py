"""Is the Aulora window in front? Read what the OS will say.

Windows and macOS report the foreground process. A GNOME Wayland client can't
ask, so there the operator confirms it during practice. Not yet run on Windows
or macOS.
"""
import subprocess
import sys

UNREADABLE = "unreadable"


def readable():
    return sys.platform in ("win32", "darwin")


def output(command):
    try:
        result = subprocess.run(command, capture_output=True, text=True, timeout=5)
    except (OSError, subprocess.TimeoutExpired):
        return None
    return result.stdout.strip() if result.returncode == 0 else None


def mac_front(name, run=output):
    application = run(["lsappinfo", "front"])
    info = application and run(["lsappinfo", "info", "-only", "pid", application])
    pid = info.rsplit("=", 1)[-1].strip() if info else ""
    command = pid.isdigit() and run(["ps", "-o", "comm=", "-p", pid])
    if not command:
        return UNREADABLE
    return "yes" if command.rsplit("/", 1)[-1] == name else "no"


def mac_activate(name, run=output):
    """Needs the terminal's Automation permission. A refusal changes nothing."""
    pid = (run(["pgrep", "-n", "-x", name[:15]]) or "").strip()
    if pid.isdigit():
        run(["osascript", "-e", 'tell application "System Events" to set frontmost of '
             f"(first process whose unix id is {pid}) to true"])


def windows_image(window):
    import ctypes
    from ctypes import wintypes

    kernel, user = ctypes.windll.kernel32, ctypes.windll.user32
    pid = wintypes.DWORD()
    user.GetWindowThreadProcessId(window, ctypes.byref(pid))
    process = kernel.OpenProcess(0x1000, False, pid.value)  # query limited information
    if not process:
        return None
    try:
        buffer, size = ctypes.create_unicode_buffer(32768), wintypes.DWORD(32768)
        ok = kernel.QueryFullProcessImageNameW(process, 0, buffer, ctypes.byref(size))
        return buffer.value.rsplit("\\", 1)[-1].lower() if ok else None
    finally:
        kernel.CloseHandle(process)


def windows_front(name):
    import ctypes

    window = ctypes.windll.user32.GetForegroundWindow()
    image = window and windows_image(window)
    if not image:
        return UNREADABLE
    return "yes" if image == name.lower() else "no"


def windows_activate(name):
    import ctypes

    user = ctypes.windll.user32
    found = []

    @ctypes.WINFUNCTYPE(ctypes.c_bool, ctypes.c_void_p, ctypes.c_void_p)
    def collect(window, _):
        if user.IsWindowVisible(window) and windows_image(window) == name.lower():
            found.append(window)
        return True

    user.EnumWindows(collect, None)
    if found:
        # Windows lets a process take the foreground just after it sends input.
        user.keybd_event(0x12, 0, 0, 0)  # Alt down
        user.keybd_event(0x12, 0, 2, 0)  # Alt up
        user.SetForegroundWindow(found[0])


def front(name):
    if sys.platform == "win32":
        return windows_front(name)
    return mac_front(name) if sys.platform == "darwin" else UNREADABLE


def activate(name):
    if sys.platform == "win32":
        windows_activate(name)
    elif sys.platform == "darwin":
        mac_activate(name)
