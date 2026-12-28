#!/usr/bin/env python3
"""Which files does the desktop app of 1.x leave on a computer? Starts the published one twice.

Usage: files-of-1x.py <appimage|deb|mac|windows|webkit> <folder with the packages>

It prints names, sizes and times, and never what is in a file. Nobody signs in. `webkit` is
Linux without the app: the system's own WebKitGTK, set up as the app does it, and a page that
uses every kind of storage. .github/workflows/files-of-1x.yml runs it.
"""

import os
import signal
import subprocess
import sys
import tarfile
import time
from pathlib import Path

IDENTIFIER = "dev.spwnd.aulora"
VERSION = "1.9.1"
SECONDS = 30
MARK = "files-of-1x-was-here"
MOST_LINES = 400
STORES = f"""
  localStorage.setItem("aulora.files-of-1x", "{MARK}");
  document.cookie = "files-of-1x={MARK}; max-age=86400";
  const opened = indexedDB.open("aulora-files-of-1x", 1);
  opened.onupgradeneeded = () => opened.result.createObjectStore("all");
  opened.onsuccess = () => {{
    opened.result.transaction("all", "readwrite").objectStore("all").put("{MARK}", "one");
  }};
"""


def say(text=""):
    print(text, flush=True)


def run(*command, **more):
    return subprocess.run([str(part) for part in command], check=True, **more)


def folders(home):
    if sys.platform == "win32":
        return [Path(os.environ[name]) / IDENTIFIER for name in ("LOCALAPPDATA", "APPDATA")]
    if sys.platform == "darwin":
        library = home / "Library"
        plain = [library / name / IDENTIFIER for name in ("WebKit", "Caches", "Application Support")]
        more = [(library / name).glob(f"{IDENTIFIER}*") for name in ("HTTPStorages", "Preferences", "Saved Application State")]
        return plain + [path for found in more for path in sorted(found)]
    return [home / name / IDENTIFIER for name in (".local/share", ".config", ".cache")]


def has_mark(path):
    try:
        content = path.read_bytes()
    except OSError:
        return False
    return MARK.encode() in content or MARK.encode("utf-16-le") in content


def show(home, title):
    say(f"\n## {title}")
    for folder in folders(home):
        if not folder.exists():
            say(f"\n{folder}: isn't there")
            continue
        if folder.is_file():
            say(f"\n{folder}: a file of {folder.stat().st_size} bytes")
            continue
        say(f"\n{folder}")
        say("  at its top: " + (", ".join(sorted(path.name for path in folder.iterdir())) or "nothing"))
        lines = 0
        for path in sorted(folder.rglob("*")):
            lines += 1
            if lines > MOST_LINES:
                say("  and more")
                break
            try:
                about = path.lstat()
            except OSError:
                continue
            when = time.strftime("%H:%M:%S", time.gmtime(about.st_mtime))
            size = "folder" if path.is_dir() else about.st_size
            mark = "  <- the stored text is in here" if path.is_file() and has_mark(path) else ""
            say(f"  {when} {size:>10}  {path.relative_to(folder)}{mark}")


class Linux:
    def __init__(self, way, packages):
        self.home = Path(os.environ["RUNNER_TEMP"]) / f"home-{way}"
        self.home.mkdir()
        if way == "appimage":
            program = packages / f"Aulora_{VERSION}_amd64.AppImage"
            program.chmod(0o755)
        else:
            run("sudo", "apt-get", "install", "-y", "-qq", packages / f"Aulora_{VERSION}_amd64.deb", stdout=subprocess.DEVNULL)
            program = Path("/usr/bin/aulora-desktop")
        self.command = [str(program)]
        self.process = None

    def start(self):
        kept = {name: value for name, value in os.environ.items() if not name.startswith("XDG_")}
        # The machine has neither FUSE nor a graphics card.
        more = {"HOME": str(self.home), "APPIMAGE_EXTRACT_AND_RUN": "1", "WEBKIT_DISABLE_DMABUF_RENDERER": "1"}
        self.process = subprocess.Popen(self.command, env=kept | more, start_new_session=True)

    def runs(self):
        return self.process.poll() is None

    def window(self):
        tree = subprocess.run(["xwininfo", "-root", "-tree"], capture_output=True, text=True, check=False).stdout
        return any("aulora" in line.lower() for line in tree.splitlines())

    def stop(self):
        for how in (signal.SIGTERM, signal.SIGKILL):
            try:
                os.killpg(self.process.pid, how)
                self.process.wait(10)
            except (ProcessLookupError, subprocess.TimeoutExpired):
                pass

    def store(self):
        """Nothing here can write into the page of the app. See `webkit`."""


class Mac:
    def __init__(self, _way, packages):
        self.home = Path.home()
        work = Path(os.environ["RUNNER_TEMP"]) / "app"
        with tarfile.open(packages / f"Aulora_{VERSION}_darwin-aarch64.app.tar.gz") as tar:
            tar.extractall(work, filter="tar")
        self.app = next(work.glob("*.app"))
        run("codesign", "--verify", "--deep", "--strict", self.app)

    def start(self):
        run("open", "-n", self.app)

    def runs(self):
        found = ["pgrep", "-f", f"{self.app}/Contents/MacOS/"]
        return subprocess.run(found, stdout=subprocess.DEVNULL, check=False).returncode == 0

    def window(self):
        # Asking for the windows of another app needs a permission that nobody can give here.
        return "unknown"

    def stop(self):
        for how in ("-TERM", "-KILL"):
            subprocess.run(["pkill", how, "-f", f"{self.app}/Contents/MacOS/"], check=False)
            time.sleep(5)

    store = Linux.store


class Windows:
    PORT = "9222"

    def __init__(self, _way, packages):
        self.home = Path.home()
        run(packages / f"Aulora_{VERSION}_x64-setup.exe", "/S", timeout=300)
        import winreg

        place = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Aulora"
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, place) as key:
            folder = winreg.QueryValueEx(key, "InstallLocation")[0].strip('"')
        self.program = Path(folder) / "aulora-desktop.exe"
        self.process = None

    def start(self):
        more = {"WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS": f"--remote-debugging-port={self.PORT}"}
        self.process = subprocess.Popen([str(self.program)], env=os.environ | more)

    def runs(self):
        return self.process.poll() is None

    def window(self):
        asked = f"(Get-Process -Id {self.process.pid}).MainWindowHandle -ne 0"
        said = subprocess.run(["powershell", "-Command", asked], capture_output=True, text=True, check=False)
        return said.stdout.strip() == "True"

    def stop(self):
        for more in ([], ["/F", "/T"]):
            subprocess.run(["taskkill", "/IM", "aulora-desktop.exe", *more], capture_output=True, check=False)
            time.sleep(5)

    def store(self):
        """Node.js 22 can speak to the debugger of the web view without anything else."""
        script = """
          const pages = await (await fetch(`http://127.0.0.1:${process.argv[1]}/json`)).json();
          const page = pages.find((page) => page.type === "page");
          const socket = new WebSocket(page.webSocketDebuggerUrl);
          await new Promise((done, failed) => { socket.onopen = done; socket.onerror = failed; });
          const answer = new Promise((done) => { socket.onmessage = done; });
          const params = { expression: process.argv[2] };
          socket.send(JSON.stringify({ id: 1, method: "Runtime.evaluate", params }));
          const said = JSON.parse((await answer).data);
          if (said.result?.exceptionDetails !== undefined) throw new Error("the page refused it");
          console.log(`stored at ${new URL(page.url).origin}`);
          process.exit(0);
        """
        command = ["node", "--input-type=module", "-e", script, self.PORT, f"{{{STORES}}}"]
        done = subprocess.run(command, timeout=30, check=False).returncode == 0
        if not done:
            say("::warning::nothing could be stored in the page")


def start_and_look(app):
    works = True
    for time_ in ("the first start", "the second start, with something stored if that is possible"):
        app.start()
        time.sleep(SECONDS)
        runs = app.runs()
        works &= runs
        say(f"\n{time_}: the app {'runs' if runs else 'has ended by itself'}, window: {app.window()}")
        if runs and time_ != "the first start":
            app.store()
            # The web view writes a little later.
            time.sleep(10)
            show(app.home, "While it runs")
        app.stop()
        show(app.home, f"After {time_.split(',')[0]}")
    if not works:
        sys.exit("::error::1.x didn't stay open here, so the list may lack names")


def only_webkit():
    """What wry 0.57 sets: one folder for data and cache, and a text file for cookies."""
    import gi

    gi.require_version("Gtk", "3.0")
    gi.require_version("WebKit2", "4.1")
    from gi.repository import Gio, GLib, Gtk, WebKit2

    home = Path(os.environ["RUNNER_TEMP"]) / "home-webkit"
    folder = home / ".local/share" / IDENTIFIER
    folder.mkdir(parents=True)
    data = WebKit2.WebsiteDataManager(base_data_directory=str(folder), base_cache_directory=str(folder))
    data.get_cookie_manager().set_persistent_storage(str(folder / "cookies"), WebKit2.CookiePersistentStorage.TEXT)
    context = WebKit2.WebContext.new_with_website_data_manager(data)
    # As Tauri serves the page of the app.
    context.get_security_manager().register_uri_scheme_as_secure("tauri")
    page = f"<!doctype html><title>1.x</title><script>{STORES}</script>".encode()

    def answer(request):
        stream = Gio.MemoryInputStream.new_from_bytes(GLib.Bytes.new(page))
        request.finish(stream, len(page), "text/html")

    context.register_uri_scheme("tauri", answer)
    window, view = Gtk.Window(), WebKit2.WebView.new_with_context(context)
    window.add(view)
    window.show_all()
    view.load_uri("tauri://localhost")
    GLib.timeout_add_seconds(15, Gtk.main_quit)
    Gtk.main()
    say(f"WebKitGTK {WebKit2.get_major_version()}.{WebKit2.get_minor_version()}.{WebKit2.get_micro_version()}")
    show(home, "Only the web view, with something stored")


def main():
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    way, packages = sys.argv[1], Path(sys.argv[2]).resolve()
    if way == "webkit":
        only_webkit()
        return
    kinds = {"appimage": Linux, "deb": Linux, "mac": Mac, "windows": Windows}
    start_and_look(kinds[way](way, packages))


if __name__ == "__main__":
    main()
