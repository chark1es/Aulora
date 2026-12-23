"""Is the Aulora window in front? Read what the OS will say.

Windows and macOS report the foreground process. A GNOME Wayland client can't
ask, so there the operator confirms it during practice. Not yet run on Windows
or macOS.
"""
import sys

from . import procs

UNREADABLE = "unreadable"


def readable():
    return sys.platform in ("win32", "darwin")


def output(command):
    try:
        result = procs.run(command, capture_output=True, text=True, timeout=5)
    except (OSError, UnicodeError, procs.TimeoutExpired):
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


def windows_libraries():
    """With argument and return types, or handles are cut to 32 bits."""
    import ctypes
    from ctypes import wintypes

    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    user = ctypes.WinDLL("user32", use_last_error=True)
    signatures = [
        (user.GetForegroundWindow, wintypes.HWND, []),
        (user.GetWindowThreadProcessId, wintypes.DWORD,
         [wintypes.HWND, ctypes.POINTER(wintypes.DWORD)]),
        (user.IsWindowVisible, wintypes.BOOL, [wintypes.HWND]),
        (user.SetForegroundWindow, wintypes.BOOL, [wintypes.HWND]),
        (user.keybd_event, None, [wintypes.BYTE, wintypes.BYTE, wintypes.DWORD, ctypes.c_size_t]),
        (kernel.OpenProcess, wintypes.HANDLE, [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]),
        (kernel.QueryFullProcessImageNameW, wintypes.BOOL,
         [wintypes.HANDLE, wintypes.DWORD, wintypes.LPWSTR, ctypes.POINTER(wintypes.DWORD)]),
        (kernel.CloseHandle, wintypes.BOOL, [wintypes.HANDLE]),
    ]
    for function, result, arguments in signatures:
        function.restype, function.argtypes = result, arguments
    return kernel, user


def windows_image(window):
    import ctypes
    from ctypes import wintypes

    kernel, user = windows_libraries()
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
    window = windows_libraries()[1].GetForegroundWindow()
    image = window and windows_image(window)
    if not image:
        return UNREADABLE
    return "yes" if image == name.lower() else "no"


def windows_activate(name):
    import ctypes

    from ctypes import wintypes

    user = windows_libraries()[1]
    found = []
    callback = ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)
    user.EnumWindows.restype, user.EnumWindows.argtypes = wintypes.BOOL, [callback, wintypes.LPARAM]

    @callback
    def collect(window, _):
        if user.IsWindowVisible(window) and windows_image(window) == name.lower():
            found.append(window)
        return True

    user.EnumWindows(collect, 0)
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
