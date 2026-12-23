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
import sys
import time
from dataclasses import dataclass
from pathlib import Path

from . import foreground, harness, procs, services
from .config import CONTROL_PORT

RTT_LIMIT_MS = 1.0
# A millisecond round trip can't be measured with a coarser clock.
CLOCK_RESOLUTION = .001
NOT_READ = "not read on Linux: see the operator's display confirmation"
NO_DISPLAY = "headless Host, no display measured"
UNREADABLE = (OSError, ValueError, KeyError, IndexError, TypeError, AttributeError)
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
        result = procs.run(command, capture_output=True, text=True, timeout=30)
    except (OSError, UnicodeError, procs.TimeoutExpired):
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
    try:
        ip = ipaddress.ip_address(address)
    except ValueError:
        raise SystemExit("--bind takes an IPv4 address") from None
    if ip.version != 4:
        raise SystemExit("--bind takes an IPv4 address. The Host's addresses, certificate and "
                         "preflight are IPv4 only.")
    if ip.is_unspecified or ip.is_multicast:
        raise SystemExit("--bind takes the Host's own LAN address, never every interface")
    if ip.is_loopback != rehearsal:
        raise SystemExit("loopback is for rehearsals only" if ip.is_loopback
                         else "a rehearsal binds to loopback")


def round_trip_ms(host, port):
    """The smallest of ten TCP handshakes."""
    best = float("inf")
    for _ in range(10):
        start = time.perf_counter()
        with socket.create_connection((host, port), timeout=5):
            best = min(best, (time.perf_counter() - start) * 1000)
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
            "gpu": [g.split(": ", 1)[-1] for g in gpus] or None, "display": NOT_READ}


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


def linux_wired(link, device):
    if device and (link / "wireless").exists():
        return False
    if device and (link / "device").exists() and read(link / "type") == "1":
        return True  # a real adapter speaking Ethernet
    return None


def linux_radio_off(root):
    radios = [p.parent.name for p in (root / "net").glob("*/wireless")]
    if any(read(root / "net" / name / "operstate") == "up" for name in radios):
        return False
    switches = [s for s in (root / "rfkill").glob("*") if read(s / "type") == "wlan"]
    blocked = [s for s in switches if "1" in (read(s / "soft"), read(s / "hard"))]
    return True if switches and len(blocked) == len(switches) else None


def linux_network(target, run=output, root=Path("/sys/class")):
    """(wired, radio off). None wherever it isn't positively identified."""
    route = run(["ip", "-j", "route", "get", target])
    device = json.loads(route)[0].get("dev") if route else None
    return linux_wired(root / "net" / str(device), device), linux_radio_off(root)


def mac_ports(listing):
    """Device to hardware port name."""
    ports = {}
    for block in listing.split("\n\n"):
        fields = dict(s.split(": ", 1) for s in block.splitlines() if ": " in s)
        if "Device" in fields:
            ports[fields["Device"]] = fields.get("Hardware Port", "")
    return ports


def mac_network(target, run=output):
    route = run(["route", "-n", "get", target]) or ""
    device = next((s.split()[-1] for s in route.splitlines() if "interface:" in s), None)
    ports = mac_ports(run(["networksetup", "-listallhardwareports"]) or "")
    name = ports.get(device, "")
    wired = False if "Wi-Fi" in name else True if "Ethernet" in name or "LAN" in name else None
    radio = next((d for d, port in ports.items() if "Wi-Fi" in port), None)
    power = (radio and run(["networksetup", "-getairportpower", radio]) or "").strip()
    return wired, True if power.endswith(": Off") else False if power.endswith(": On") else None


def windows_network(target, query=powershell):
    adapters = query("Get-NetAdapter -Physical | Select-Object ifIndex,PhysicalMediaType,Status")
    route = query(f"Find-NetRoute -RemoteIPAddress '{ipaddress.ip_address(target)}' | "
                  "Select-Object -First 1 InterfaceIndex")
    if not adapters or not route:
        return None, None
    used = next((a for a in adapters if a.get("ifIndex") == route[0].get("InterfaceIndex")), {})
    kind = str(used.get("PhysicalMediaType"))
    wired = True if kind == "802.3" else False if "802.11" in kind else None
    radios = [a.get("Status") for a in adapters if "802.11" in str(a.get("PhysicalMediaType"))]
    if "Up" in radios:
        return wired, False
    off = radios and all(status in ("Disabled", "Not Present") for status in radios)
    return wired, True if off else None


def interface_of(address, run=output):
    """The Linux interface that owns this address, or None."""
    listing = run(["ip", "-j", "addr", "show"])
    for link in json.loads(listing) if listing else []:
        if any(info.get("local") == address for info in link.get("addr_info", [])):
            return link.get("ifname")
    return None


def host_network(bind, run=output, root=Path("/sys/class")):
    device = interface_of(bind, run)
    return linux_wired(root / "net" / str(device), device), linux_radio_off(root)


def host_network_findings(bind):
    wired, radio_off = readable(host_network, bind, fallback=(None, None))
    return [judge("wired", wired, f"the interface that owns {bind} is wired",
                  "Bind the address of the wired interface."),
            judge("wifi-off", radio_off, "Wi-Fi is off",
                  "Turn Wi-Fi off (Linux: nmcli radio wifi off).")]


def readable(reader, *arguments, fallback):
    """Unexpected tool output becomes a question, never a traceback."""
    try:
        return reader(*arguments)
    except UNREADABLE:
        return fallback


FACTS = {"linux": linux_facts, "darwin": mac_facts, "win32": windows_facts}
NETWORK = {"linux": linux_network, "darwin": mac_network, "win32": windows_network}
SLOT_PLATFORM = {"mac": "darwin", "windows": "win32", "linux": "linux"}


def network_findings(target):
    wired, radio_off = readable(NETWORK[sys.platform], target, fallback=(None, None))
    return [judge("wired", wired, "traffic to the other side uses a wired interface",
                  "Plug in Ethernet and make it the route to the Host."),
            judge("wifi-off", radio_off, "Wi-Fi is off",
                  "Turn Wi-Fi off (Linux: nmcli radio wifi off).")]


def software_findings():
    import aiohttp

    version = platform.python_version()
    # Before 3.13, Windows' monotonic clock ticks every 15.6 ms, and the
    # harness's observer times its probes with it.
    minimum = (3, 13) if sys.platform == "win32" else (3, 12)
    resolution = time.get_clock_info("monotonic").resolution
    return [judge("python", sys.version_info[:2] >= minimum, f"Python {version}",
                  f"Use Python {minimum[0]}.{minimum[1]} or newer."),
            judge("clock", resolution <= CLOCK_RESOLUTION,
                  f"monotonic clock resolution {resolution * 1000:.4f} ms",
                  "Use Python 3.13 or newer, which reads the performance counter on Windows."),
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

    shell = ctypes.WinDLL("shell32")
    shell.IsUserAnAdmin.restype, shell.IsUserAnAdmin.argtypes = ctypes.c_int, []
    elevated = bool(shell.IsUserAnAdmin())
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
        return {"kind": "rehearsal", "facts": {"os": platform.system()},
                "checks": {"hardware": "skipped, rehearsal"},
                "substitutions": ["rehearsal on one machine"]}
    facts = readable(FACTS[sys.platform], fallback={})
    if slot == "host":
        facts["display"] = NO_DISPLAY
    return {"kind": "real", "facts": facts, "checks": checks,
            "substitutions": substitutions(slot, facts), "front_readable": foreground.readable()}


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
    except (ValueError, OSError, procs.TimeoutExpired) as error:
        return judge("postgres", False, str(error), "Start Postgres and set AULORA_CB_POSTGRES "
                     "and PGPASSWORD (rust/checkpoint_b/README.md).")
    return judge("postgres", version.split()[0] == POSTGRES, f"Postgres {version}",
                 f"Use Postgres {POSTGRES}.")


def server_build():
    """The plan requires release builds. Building here ties it to this commit."""
    command = ["cargo", "build", "--release", "--locked", "-p", "aulora-server"]
    procs.run(command, cwd=harness.RUST, check=True)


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
                *host_network_findings(args.bind),
                Finding("host-load", "ask", "this Host is the dedicated SSD-backed VM, its "
                        "physical machine is wired with Wi-Fi off, and nothing else loads it")]
    server_build()
    checks = settle(findings)
    result = record("host", checks, False)
    result["server_sha256"] = qualify.executable_hash(services.SERVER)
    return result
