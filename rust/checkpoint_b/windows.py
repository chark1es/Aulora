"""The runbook's ETW and PresentMon capture around one Windows desktop run.

Follows rust/README.md, "Windows". The app's own log is left as it was: the
present and discard lines go into a copy. Not yet run on Windows.
"""
import contextlib
import io
import re
import time

from . import harness, procs

PRESENTMON = "PresentMon-2.4.1-x64.exe"
SESSION = "AuloraM0b"
PRESENTMON_SESSION = "AuloraM0bPresentMon"
APP_PROCESS = "aulora-desktop.exe"
EXPORTER = harness.RUST / "target/debug/examples/etw.exe"
PROVIDERS = ("{A0102026-7EA4-49E3-B77C-F015AAEB7091} 0xffffffffffffffff 5",
             "{CA11C036-0102-4A2D-A6AD-F03CFED5D3C9} 0x8000000000000002 5")
# The runbook: check the PresentMon log for event or buffer loss.
LOSS = re.compile(r"\blost\b|\bdropped (events|buffers)\b", re.IGNORECASE)


def commands(prefix):
    """Every command as an argument list, keyed by when it runs."""
    etl = f"{prefix}.etl"
    return {
        "start": ["logman", "create", "trace", SESSION, "-ets", "-ct", "perf",
                  "-pf", f"{prefix}.providers", "-o", etl],
        "presentmon": [PRESENTMON, "--process_name", APP_PROCESS, "--v1_metrics", "--qpc_time",
                       "--output_file", f"{prefix}.pm.csv", "--no_console_stats",
                       "--session_name", PRESENTMON_SESSION, "--stop_existing_session",
                       "--terminate_on_proc_exit"],
        "stop": ["logman", "stop", SESSION, "-ets"],
        "export": [str(EXPORTER), etl],
    }


def cleanup():
    """Stop the traces a killed run left behind. Fails harmlessly when there are none."""
    for command in (["logman", "stop", SESSION, "-ets"],
                    [PRESENTMON, "--terminate_existing_session", "--session_name",
                     PRESENTMON_SESSION]):
        with contextlib.suppress(OSError):  # not installed: preflight says so
            procs.run(command, capture_output=True)


def ensure_exited():
    """The app process itself has gone, whatever its launcher did."""
    listing = ["tasklist", "/FI", f"IMAGENAME eq {APP_PROCESS}"]
    if APP_PROCESS in procs.run(listing, capture_output=True, text=True).stdout:
        procs.run(["taskkill", "/F", "/T", "/IM", APP_PROCESS], capture_output=True)
        time.sleep(1)
        if APP_PROCESS in procs.run(listing, capture_output=True, text=True).stdout:
            raise ValueError("the app is still running after it was stopped")


def checked(command):
    result = procs.run(command, capture_output=True)
    if result.returncode:
        said = (result.stderr or result.stdout).decode(errors="replace").strip()[-300:]
        raise ValueError(f"capture-error,{command[0]} exited {result.returncode}: {said}")
    return result.stdout


def append_feedback(app_log, joined):
    """The raw app log plus the join's display results, and nothing else from it."""
    feedback = [s for s in joined.splitlines() if s.startswith(("present,", "discard,"))]
    if not feedback:
        raise ValueError("capture-error,PresentMon join produced no presentations")
    if app_log and not app_log.endswith("\n"):
        app_log += "\n"
    return app_log + "\n".join(feedback) + "\n"


def check_presentmon(status, log):
    lost = next((line for line in log.splitlines() if LOSS.search(line)), None)
    if status or lost:
        said = lost or (log.strip().splitlines() or ["no output"])[-1]
        raise ValueError(f"capture-error,PresentMon exit status {status}: {said.strip()[:300]}")


class Capture:
    def __init__(self, directory):
        self.prefix = directory / "capture"
        self.commands = commands(self.prefix)
        self.presentmon = None
        self.log = self.prefix.with_name("capture.pm.log")
        self.margins = self.prefix.with_name("capture-margins.txt")

    def start(self):
        providers = self.prefix.with_name("capture.providers")
        providers.write_bytes("".join(f"{line}\n" for line in PROVIDERS).encode())
        cleanup()
        checked(self.commands["start"])
        try:
            with self.log.open("wb") as log:
                self.presentmon = procs.start(self.commands["presentmon"], stdout=log, stderr=log)
            time.sleep(2)
            if self.presentmon.poll() is not None:
                check_presentmon(self.presentmon.returncode or 1, self.said())
        except BaseException:
            self.abort()
            raise

    def said(self):
        return self.log.read_text(errors="replace") if self.log.exists() else ""

    def artifacts(self):
        """What to keep beside the logs, whether or not the join worked."""
        found = {"capture-log": self.log, "margins": self.margins}
        return {kind: path for kind, path in found.items() if path.exists()}

    def finish(self, log_path):
        """Call after the app has exited. Returns the log with its feedback."""
        try:
            return self.join(log_path)
        except BaseException:
            self.abort()  # PresentMon never outlives a failed capture
            raise

    def join(self, log_path):
        import presentmon

        status = self.presentmon.wait(120)
        checked(self.commands["stop"])
        check_presentmon(status, self.said())
        events = checked(self.commands["export"])
        metrics = self.prefix.with_name("capture.pm.csv").read_bytes().decode("utf-8-sig")
        app_log = log_path.read_bytes().decode("utf-8-sig")
        margins = io.StringIO()
        joined = presentmon.join(app_log, io.StringIO(events.decode("utf-8-sig")),
                                 io.StringIO(metrics), report=margins)
        self.margins.write_text(margins.getvalue())
        return append_feedback(app_log, joined).encode()

    def abort(self):
        if self.presentmon and self.presentmon.poll() is None:
            self.presentmon.kill()
        cleanup()
