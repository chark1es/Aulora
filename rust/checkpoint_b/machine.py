"""Preflight and the hardware record.

Each finding is `ok`, `fail` or `ask`. `ask` means this OS can't be read
reliably, so the operator answers and the record says a person confirmed it.
Only listed properties are recorded: never a hostname, user or MAC address.
"""
import ipaddress
import json
import os
import platform
import shutil
import socket
import subprocess
import sys
import time
from dataclasses import dataclass
from pathlib import Path

from . import foreground, harness, services
from .config import CONTROL_PORT

RTT_LIMIT_MS = 1.0
AIOHTTP = "3.14.5"
POSTGRES = "17.11"


@dataclass
class Finding:
    name: str
    status: str
    detail: str
    fix: str = ""


def judge(name, passed, detail, fix):
    """None means unreadable, which becomes a question for the operator."""
    status = "ask" if passed is None else "ok" if passed else "fail"
    return Finding(name, status, detail, fix)


def output(command):
    try:
        result = subprocess.run(command, capture_output=True, text=True, timeout=30)
    except (OSError, subprocess.TimeoutExpired):
        return None
    return result.stdout if result.returncode == 0 else None


def powershell(script):
    text = output(["powershell", "-NoProfile", "-NonInteractive", "-Command",
                   f"{script} | ConvertTo-Json -Compress"])
    try:
        value = json.loads(text) if text else None
    except ValueError:
        return None
    return [value] if isinstance(value, dict) else value


def check_bind(address, rehearsal):
    ip = ipaddress.ip_address(address)
    if ip.is_unspecified or ip.is_multicast:
        raise SystemExit("--bind takes the Host's own LAN address, never every interface")
    if ip.is_loopback != rehearsal:
        raise SystemExit("loopback is for rehearsals only" if ip.is_loopback
                         else "a rehearsal binds to loopback")


def round_trip_ms(host, port):
    """The smallest of ten TCP handshakes."""
    best = float("inf")
    for _ in range(10):
        start = time.monotonic()
        with socket.create_connection((host, port), timeout=5):
            best = min(best, (time.monotonic() - start) * 1000)
    return best


def reach_host(host):
    try:
        return round_trip_ms(host, CONTROL_PORT)
    except OSError as error:
        raise SystemExit(f"can't reach the Host at {host} port {CONTROL_PORT} ({error}). Start "
                         "`host` first, check the address and allow the port there.") from None


def read(path):
    try:
        return Path(path).read_text().strip()
    except OSError:
        return None


def linux_facts():
    release = dict(line.split("=", 1) for line in (read("/etc/os-release") or "").splitlines()
                   if "=" in line)
    cpu = next((s.split(":", 1)[1].strip() for s in (read("/proc/cpuinfo") or "").splitlines()
                if s.startswith("model name")), None)
    memory = next((int(s.split()[1]) / 1024**2 for s in (read("/proc/meminfo") or "").splitlines()
                   if s.startswith("MemTotal")), None)
    gpus = [s for s in (output(["lspci"]) or "").splitlines()
            if any(k in s for k in ("VGA", "3D controller", "Display controller"))]
    return {"os": release.get("PRETTY_NAME", "Linux").strip('"'), "kernel": platform.release(),
            "model": read("/sys/class/dmi/id/product_name"), "cpu": cpu,
            "cpus": os.cpu_count(), "memory_gib": memory and round(memory, 1),
            "gpu": [g.split(": ", 1)[-1] for g in gpus] or None, "display": None}


def mac_facts():
    profile = output(["system_profiler", "-json", "SPDisplaysDataType"])
    cards = json.loads(profile).get("SPDisplaysDataType", []) if profile else []
    memory = output(["sysctl", "-n", "hw.memsize"])
    screens = [{key: screen.get(key) for key in ("_spdisplays_resolution", "_spdisplays_pixels")}
               for card in cards for screen in card.get("spdisplays_ndrvs", [])]
    return {"os": f"macOS {platform.mac_ver()[0]}", "kernel": platform.release(),
            "model": (output(["sysctl", "-n", "hw.model"]) or "").strip() or None,
            "cpu": (output(["sysctl", "-n", "machdep.cpu.brand_string"]) or "").strip() or None,
            "cpus": os.cpu_count(), "memory_gib": memory and round(int(memory) / 1024**3, 1),
            "gpu": [c.get("sppci_model") for c in cards] or None, "display": screens or None}


def windows_facts():
    system = (powershell("Get-CimInstance Win32_ComputerSystem | "
                         "Select-Object Model,TotalPhysicalMemory") or [{}])[0]
    cpu = (powershell("Get-CimInstance Win32_Processor | Select-Object Name") or [{}])[0]
    video = powershell("Get-CimInstance Win32_VideoController | Select-Object "
                       "Name,DriverVersion,CurrentRefreshRate,CurrentHorizontalResolution,"
                       "CurrentVerticalResolution") or []
    memory = system.get("TotalPhysicalMemory")
    build = int(platform.version().split(".")[-1])
    return {"os": f"Windows {11 if build >= 22000 else platform.release()} build {build}",
            "kernel": platform.version(), "model": system.get("Model"), "cpu": cpu.get("Name"),
            "cpus": os.cpu_count(), "memory_gib": memory and round(memory / 1024**3, 1),
            "gpu": [f"{v.get('Name')} {v.get('DriverVersion')}" for v in video] or None,
            "display": video or None}


# The plan's reference machines: field, text it must contain.
REFERENCE = {
    "mac": {"os": "macOS 15.", "model": "Mac14,2", "cpu": "Apple M2"},
    "windows": {"os": "Windows 11", "model": "21CF", "cpu": "6650U"},
    "linux": {"os": "Ubuntu 24.04", "model": "Laptop 13", "cpu": "7640U"},
    "host": {"os": "Ubuntu 24.04"},
}


def substitutions(slot, facts):
    """Every way this machine differs from the reference. Unreadable counts."""
    reasons = [f"{field} is {facts.get(field) or 'unreadable'}, reference has {wanted}"
               for field, wanted in REFERENCE[slot].items()
               if wanted not in (facts.get(field) or "")]
    memory = facts.get("memory_gib")
    size = 8 if slot == "host" else 16
    # Firmware and integrated graphics reserve part of the installed memory.
    if not memory or not size - 1.5 <= memory <= size + .5:
        reasons.append(f"memory is {memory or 'unreadable'} GiB, reference has {size}")
    if slot == "host" and facts.get("cpus") != 4:
        reasons.append(f"{facts.get('cpus')} vCPU, reference has 4")
    return reasons


def linux_network(target):
    route = output(["ip", "-j", "route", "get", target])
    device = json.loads(route)[0].get("dev") if route else None
    net = Path("/sys/class/net")
    radios = [p.parent.name for p in net.glob("*/wireless")]
    up = [name for name in radios if read(net / name / "operstate") == "up"]
    return device and device not in radios, not up if net.is_dir() else None


def mac_network(target):
    route = output(["route", "-n", "get", target]) or ""
    device = next((s.split()[-1] for s in route.splitlines() if "interface:" in s), None)
    ports = (output(["networksetup", "-listallhardwareports"]) or "").split("\n\n")
    radio = next((block.split("Device: ")[1].split()[0] for block in ports
                  if "Wi-Fi" in block and "Device: " in block), None)
    power = radio and output(["networksetup", "-getairportpower", radio])
    wired = None if not (device and radio) else device != radio
    return wired, None if not power else power.strip().endswith("Off")


def windows_network(target):
    adapters = powershell("Get-NetAdapter -Physical | "
                          "Select-Object ifIndex,PhysicalMediaType,Status")
    route = powershell(f"Find-NetRoute -RemoteIPAddress '{ipaddress.ip_address(target)}' | "
                       "Select-Object -First 1 InterfaceIndex")
    if not adapters or not route:
        return None, None
    radios = [a for a in adapters if "802.11" in str(a.get("PhysicalMediaType"))]
    used = next((a for a in adapters if a.get("ifIndex") == route[0].get("InterfaceIndex")), None)
    wired = None if used is None else used not in radios
    return wired, not any(a.get("Status") == "Up" for a in radios)


FACTS = {"linux": linux_facts, "darwin": mac_facts, "win32": windows_facts}
NETWORK = {"linux": linux_network, "darwin": mac_network, "win32": windows_network}
SLOT_PLATFORM = {"mac": "darwin", "windows": "win32", "linux": "linux"}


def network_findings(target):
    wired, radio_off = NETWORK[sys.platform](target)
    return [judge("wired", wired, "traffic to the other side uses a wired interface",
                  "Plug in Ethernet and make it the route to the Host."),
            judge("wifi-off", radio_off, "Wi-Fi is off",
                  "Turn Wi-Fi off (Linux: nmcli radio wifi off).")]


def software_findings():
    import aiohttp

    version = platform.python_version()
    minimum = 4 if sys.platform == "win32" else 0
    return [judge("python", sys.version_info[:2] == (3, 12) and sys.version_info[2] >= minimum,
                  f"Python {version}", "Use Python 3.12 (3.12.4 or newer on Windows)."),
            judge("aiohttp", aiohttp.__version__ == AIOHTTP, f"aiohttp {aiohttp.__version__}",
                  "python -m pip install -r m0b/requirements.txt"),
            judge("clean", not harness.dirty(), "checkout has no changes outside evidence",
                  "Commit or remove the changes, then check out the session's commit.")]


def manifest_finding(app, manifest):
    import qualify

    try:
        recorded = json.loads(manifest.read_text())
        same = (qualify.executable_hash(app) == recorded["executable_sha256"]
                and recorded["source_revision"] == harness.revision())
    except (OSError, ValueError, KeyError):
        same = False
    return judge("executable", same, "the app matches the retained build manifest",
                 "Build with qualify.py --manifest at this commit (rust/README.md section 3) and "
                 "pass --app and --manifest.")


def linux_session_findings():
    env = os.environ
    native = env.get("XDG_SESSION_TYPE") == "wayland" and bool(env.get("WAYLAND_DISPLAY"))
    return [judge("wayland", native and "microsoft" not in platform.release().lower(),
                  "native Wayland session", "Log in to 'Ubuntu' (GNOME on Wayland) and run join "
                  "from a terminal there. WSLg and X11 can't be used."),
            judge("mutter", "GNOME" in env.get("XDG_CURRENT_DESKTOP", ""), "compositor is Mutter",
                  "Use the GNOME session."),
            judge("schedstats", bool((read("/proc/self/schedstat") or "").split()[1:2]),
                  "scheduler statistics are available", "Use the stock Ubuntu kernel.")]


def windows_tool_findings():
    import ctypes

    from . import windows

    elevated = bool(ctypes.windll.shell32.IsUserAnAdmin())
    tools = [windows.PRESENTMON, "logman"]
    return [judge("elevated", elevated, "running elevated", "Start Git Bash as administrator."),
            *[judge(tool, bool(shutil.which(tool)), f"{tool} is on PATH",
                    f"Put {tool} on PATH (rust/README.md section 2).") for tool in tools],
            judge("etw.exe", windows.EXPORTER.is_file(), "the ETW exporter is built",
                  "cargo build --locked -p aulora-ui-gpui --examples"),
            judge("other-apps", windows.APP_PROCESS not in (output(["tasklist"]) or ""),
                  "no other Aulora is running", "Close every Aulora window.")]


def operator_findings():
    """What no tool reads reliably on all three systems."""
    size = "scale 2" if sys.platform == "darwin" else "100% scaling"
    return [Finding("display", "ask", f"one display, fixed 60 Hz, {size}, default text size, "
                    "no adaptive refresh, night light or HDR changes"),
            Finding("unattended", "ask", "sleep, screen blanking, notifications and updates are "
                    "off and nothing will cover the Aulora window")]


def settle(findings, ask=input):
    """Stop on failures, then put each open question to the operator."""
    failed = [f for f in findings if f.status == "fail"]
    for finding in findings:
        if finding.status != "ask":
            print(f"  {finding.status.upper():4} {finding.name}: {finding.detail}")
    if failed:
        fixes = "\n".join(f"  {f.name}: {f.fix}" for f in failed)
        raise SystemExit(f"Preflight failed. Fix these and run again:\n{fixes}")
    results = {f.name: "measured" for f in findings if f.status == "ok"}
    for finding in (f for f in findings if f.status == "ask"):
        answer = ask(f"Please check: {finding.detail}. Is this true? [yes/no] ")
        if answer.strip().lower() != "yes":
            raise SystemExit(f"Not confirmed: {finding.detail}. {finding.fix}")
        results[finding.name] = "confirmed by the operator, not measured"
    return results


def record(slot, checks, rehearsal):
    if rehearsal:
        return {"facts": {"os": platform.system()}, "checks": {"hardware": "skipped, rehearsal"},
                "substitutions": ["rehearsal on one machine"]}
    facts = FACTS[sys.platform]()
    return {"facts": facts, "checks": checks, "substitutions": substitutions(slot, facts),
            "front_readable": foreground.readable()}


def desktop_preflight(slot, host, app, manifest):
    if SLOT_PLATFORM[slot] != sys.platform:
        raise SystemExit(f"this machine is not the {slot} desktop")
    round_trip = reach_host(host)
    findings = [*software_findings(), manifest_finding(app, manifest), *network_findings(host),
                judge("round-trip", round_trip <= RTT_LIMIT_MS,
                      f"round trip to the Host {round_trip:.3f} ms",
                      "Use wired Ethernet on the same switch as the Host.")]
    if sys.platform == "linux":
        findings += linux_session_findings()
    if sys.platform == "win32":
        findings += windows_tool_findings()
    result = record(slot, settle([*findings, *operator_findings()]), False)
    result["round_trip_ms"] = round(round_trip, 3)
    result["build"] = json.loads(manifest.read_text())
    return result


def port_findings(bind):
    ports = [("127.0.0.1", services.AXUM_PORT), (bind, services.INGRESS_PORT), (bind, CONTROL_PORT)]
    return [judge(f"port-{port}", services.port_free(address, port), f"port {port} is free",
                  f"Stop whatever listens on {port}.") for address, port in ports]


def postgres_finding():
    try:
        version = services.psql(services.admin_url(), "SHOW server_version")
    except (ValueError, OSError, subprocess.TimeoutExpired) as error:
        return judge("postgres", False, str(error), "Start Postgres and set AULORA_CB_POSTGRES "
                     "and PGPASSWORD (rust/checkpoint_b/README.md).")
    return judge("postgres", version.split()[0] == POSTGRES, f"Postgres {version}",
                 f"Use Postgres {POSTGRES}.")


def server_build():
    """The plan requires release builds. Building here ties it to this commit."""
    command = ["cargo", "build", "--release", "--locked", "-p", "aulora-server"]
    subprocess.run(command, cwd=harness.RUST, check=True)


def host_findings(bind):
    tools = [judge(tool, bool(shutil.which(tool)), f"{tool} is on PATH", f"Install {tool}.")
             for tool in ("openssl", "psql", "cargo")]
    linux = judge("linux", sys.platform == "linux", "the Host runs Linux", "Use the Ubuntu VM.")
    return [linux, *tools, *port_findings(bind)]


def host_preflight(args):
    if args.rehearsal:
        server_build()
        return record("host", {}, True)
    import qualify

    findings = [*host_findings(args.bind), *software_findings(), postgres_finding(),
                *network_findings(str(peer_address(args.bind))),
                Finding("host-load", "ask", "this Host is the dedicated SSD-backed VM, its "
                        "physical machine is wired with Wi-Fi off, and nothing else loads it")]
    checks = settle(findings)
    server_build()
    result = record("host", checks, False)
    result["server_sha256"] = qualify.executable_hash(services.SERVER)
    return result


def peer_address(bind):
    """Some other address on the Host's LAN, to ask which interface reaches it."""
    ip = ipaddress.ip_address(bind)
    return ip + 1 if int(ip) % 256 != 254 else ip - 1
