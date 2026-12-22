"""Owner-only Linux client with a separate Docker Host over SSH."""

import os
import platform
import re
import subprocess
import time
from pathlib import Path


def require(condition):
    if not condition:
        raise ValueError("reference hardware or connection requirements not met")


class Reference:
    def __init__(self):
        self.host = os.environ["M0C_HOST"]
        require(re.fullmatch(r"[a-zA-Z0-9][a-zA-Z0-9.-]*", self.host))
        self.tunnel = None
        hardware = self.remote(""" . /etc/os-release
        echo "$ID" "$VERSION_ID" "$(nproc)" "$(awk '/MemTotal/ {print $2}' /proc/meminfo)" """)
        probes = subprocess.check_output(
            ["ping", "-n", "-c", "5", self.host], text=True
        )
        self.evidence = {
            "client": platform.freedesktop_os_release()["PRETTY_NAME"],
            "framework": "Framework"
            in Path("/sys/class/dmi/id/sys_vendor").read_text(),
            "cpu": "7640U" in Path("/proc/cpuinfo").read_text(),
            "wayland": os.getenv("XDG_SESSION_TYPE") == "wayland",
            "memory": int(Path("/proc/meminfo").read_text().split()[1]),
            "host": hardware.split(),
            "rtt": [float(x) for x in re.findall(r"time=([0-9.]+) ms", probes)],
        }
        self.validate(self.evidence)

    @staticmethod
    def validate(info):
        require(info["client"].startswith("Ubuntu 24.04") and info["framework"])
        require(
            info["cpu"] and info["wayland"] and 13 * 2**20 < info["memory"] < 17 * 2**20
        )
        require(info["host"][:3] == ["ubuntu", "24.04", "4"])
        require(7 * 2**20 < int(info["host"][3]) < 9 * 2**20)
        require(len(info["rtt"]) == 5 and all(0 < x <= 5 for x in info["rtt"]))

    def remote(self, script, body=None):
        return subprocess.check_output(
            ["ssh", "-oBatchMode=yes", self.host, script], input=body, text=True
        ).strip()

    def prepare(self, stack):
        self.directory = self.remote("mktemp -d /tmp/identity.XXXXXXXXXX")
        require(re.fullmatch("/tmp/identity[.][a-zA-Z0-9]{10}", self.directory))
        self.remote(
            f"cp /usr/lib/x86_64-linux-gnu/faketime/libfaketimeMT.so.1 {self.directory}/"
        )
        self.set_clock(stack.clock.read_text())
        stack.env.update(DOCKER_HOST="ssh://" + self.host, CLOCK_DIR=self.directory)

    def set_clock(self, value):
        self.remote(f"cd {self.directory} && cat > next && mv next time", value)

    def forward(self, addresses):
        cmd = ["ssh", "-oBatchMode=yes", "-oExitOnForwardFailure=yes", "-N"]
        for addr in addresses:
            require(re.fullmatch(r"127[.]0[.]0[.]1:[0-9]+", addr))
            cmd.extend(["-L", addr + ":" + addr])
        self.tunnel = subprocess.Popen([*cmd, self.host])
        time.sleep(1)
        require(self.tunnel.poll() is None)

    def close(self):
        if self.tunnel:
            self.tunnel.terminate()
            self.tunnel.wait(timeout=10)
        self.remote(
            f"cd {self.directory} && rm -f time next libfaketimeMT.so.1 && rmdir {self.directory}"
        )
