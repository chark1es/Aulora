"""The runbook's ETW and PresentMon capture around one Windows desktop run.

Follows rust/README.md, "Windows". Only the present and discard lines are
appended to the app's own log. Not yet run on Windows.
"""
import io
import subprocess
import time

from . import harness

PRESENTMON = "PresentMon-2.4.1-x64.exe"
SESSION = "AuloraM0b"
APP_PROCESS = "aulora-desktop.exe"
EXPORTER = harness.RUST / "target/debug/examples/etw.exe"
PROVIDERS = ("{A0102026-7EA4-49E3-B77C-F015AAEB7091} 0xffffffffffffffff 5",
             "{CA11C036-0102-4A2D-A6AD-F03CFED5D3C9} 0x8000000000000002 5")


def commands(prefix):
    """Every command as an argument list, keyed by when it runs."""
    etl = f"{prefix}.etl"
    return {
        "start": ["logman", "create", "trace", SESSION, "-ets", "-ct", "perf",
                  "-pf", f"{prefix}.providers", "-o", etl],
        "presentmon": [PRESENTMON, "--process_name", APP_PROCESS, "--v1_metrics", "--qpc_time",
                       "--output_file", f"{prefix}.pm.csv", "--no_console_stats",
                       "--terminate_on_proc_exit"],
        "stop": ["logman", "stop", SESSION, "-ets"],
        "export": [str(EXPORTER), etl],
    }


def append_feedback(app_log, joined):
    """The raw app log plus the join's display results, and nothing else from it."""
    feedback = [s for s in joined.splitlines() if s.startswith(("present,", "discard,"))]
    if not feedback:
        raise ValueError("capture-error,PresentMon join produced no presentations")
    if app_log and not app_log.endswith("\n"):
        app_log += "\n"
    return app_log + "\n".join(feedback) + "\n"


class Capture:
    def __init__(self, directory):
        self.prefix = directory / "capture"
        self.commands = commands(self.prefix)
        self.presentmon = None

    def start(self):
        providers = self.prefix.with_name("capture.providers")
        providers.write_bytes("".join(f"{line}\n" for line in PROVIDERS).encode())
        subprocess.run(self.commands["start"], check=True, capture_output=True)
        with self.prefix.with_name("capture.pm.log").open("wb") as log:
            self.presentmon = subprocess.Popen(self.commands["presentmon"], stdout=log, stderr=log)
        time.sleep(2)
        if self.presentmon.poll() is not None:
            self.abort()
            raise ValueError("capture-error,PresentMon exited at start, see capture.pm.log")

    def finish(self, log_path):
        """Call after the app has exited. Rewrites the log with its feedback."""
        import presentmon

        try:
            self.presentmon.wait(30)
        finally:
            subprocess.run(self.commands["stop"], check=True, capture_output=True)
        events = subprocess.run(self.commands["export"], check=True, capture_output=True).stdout
        metrics = self.prefix.with_name("capture.pm.csv").read_bytes().decode("utf-8-sig")
        app_log = log_path.read_bytes().decode("utf-8-sig")
        margins = io.StringIO()
        joined = presentmon.join(app_log, io.StringIO(events.decode("utf-8-sig")),
                                 io.StringIO(metrics), report=margins)
        self.prefix.with_name("capture-margins.txt").write_text(margins.getvalue())
        log_path.write_bytes(append_feedback(app_log, joined).encode())
        return margins.getvalue().strip()

    def abort(self):
        if self.presentmon and self.presentmon.poll() is None:
            self.presentmon.kill()
        subprocess.run(self.commands["stop"], capture_output=True)
