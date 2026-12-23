"""Preflight says what it measured, and asks about everything else."""
import json
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace

from . import machine, messages, services

ROUTE = json.dumps([{"dev": "eth0"}])


class Linux(unittest.TestCase):
    def network(self, wireless=False, device=True, rfkill=None):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        root = Path(directory.name)
        link = root / "net/eth0"
        link.mkdir(parents=True)
        (link / "type").write_text("1\n")
        if device:
            (link / "device").mkdir()
        if wireless:
            (link / "wireless").mkdir()
        if rfkill is not None:
            switch = root / "rfkill/rfkill0"
            switch.mkdir(parents=True)
            for name, value in {"type": "wlan", "soft": rfkill, "hard": "0"}.items():
                (switch / name).write_text(value + "\n")
        return machine.linux_network("192.0.2.1", lambda _: ROUTE, root)

    def test_only_a_positive_identification_is_an_answer(self):
        self.assertEqual(self.network(rfkill="1"), (True, True))
        self.assertEqual(self.network(device=False), (None, None), "a tunnel, no radio seen")
        self.assertEqual(self.network(wireless=True, rfkill="0"), (False, None))

    def test_unreadable_output_becomes_a_question(self):
        found = machine.readable(machine.linux_network, "192.0.2.1", lambda _: "not json",
                                 fallback=(None, None))
        self.assertEqual(found, (None, None))


class HostNetwork(unittest.TestCase):
    def test_the_interface_that_owns_the_bind_address_is_the_one_checked(self):
        addresses = json.dumps([{"ifname": "eth0", "addr_info": [{"local": "10.0.0.5"}]},
                                {"ifname": "eth1", "addr_info": [{"local": "192.0.2.1"}]}])
        self.assertEqual(machine.interface_of("192.0.2.1", lambda _: addresses), "eth1")
        self.assertIsNone(machine.interface_of("198.51.100.9", lambda _: addresses))


class OtherSystems(unittest.TestCase):
    def test_mac_names_the_port_and_the_radio_state(self):
        ports = ("Hardware Port: USB 10/100/1000 LAN\nDevice: en7\n\n"
                 "Hardware Port: Wi-Fi\nDevice: en0")
        answers = {"route": "  interface: en7", "-listallhardwareports": ports,
                   "-getairportpower": "Wi-Fi Power (en0): Off"}
        run = lambda command: answers.get(command[0], answers.get(command[1]))  # noqa: E731
        self.assertEqual(machine.mac_network("192.0.2.1", run), (True, True))
        answers["route"] = "  interface: utun3"
        answers["-getairportpower"] = "?"
        self.assertEqual(machine.mac_network("192.0.2.1", run), (None, None))

    def test_windows_needs_802_3_and_a_disabled_radio(self):
        def query(adapter, radio):
            adapters = [{"ifIndex": 3, "PhysicalMediaType": adapter, "Status": "Up"},
                        {"ifIndex": 4, "PhysicalMediaType": "Native 802.11", "Status": radio}]
            return lambda script: adapters if "Adapter" in script else [{"InterfaceIndex": 3}]

        read = machine.windows_network
        self.assertEqual(read("192.0.2.1", query("802.3", "Disabled")), (True, True))
        self.assertEqual(read("192.0.2.1", query("Unspecified", "Disconnected")), (None, None))
        self.assertEqual(read("192.0.2.1", query("802.3", "Up")), (True, False))


class Refusals(unittest.TestCase):
    def test_python_and_clock_floors(self):
        for platform_name, version, resolution, expected in (
                ("win32", (3, 12, 9), .015625, ["fail", "fail"]),
                ("win32", (3, 13, 0), 1e-7, ["ok", "ok"]),
                ("linux", (3, 12, 0), 1e-9, ["ok", "ok"])):
            self.addCleanup(setattr, machine, "sys", machine.sys)
            self.addCleanup(setattr, machine, "time", machine.time)
            machine.sys = SimpleNamespace(platform=platform_name, version_info=version)
            machine.time = SimpleNamespace(
                get_clock_info=lambda _, r=resolution: SimpleNamespace(resolution=r))
            found = [f.status for f in machine.software_findings()[:2]]
            self.assertEqual(found, expected, (platform_name, version))

    def test_ipv6_and_a_password_in_the_query_are_refused(self):
        with self.assertRaisesRegex(SystemExit, "IPv4"):
            machine.check_bind("2001:db8::1", False)
        self.addCleanup(services.os.environ.pop, "AULORA_CB_POSTGRES", None)
        for url in ("postgresql://u:pw@h/db", "postgresql://u@h/db?password=pw"):
            services.os.environ["AULORA_CB_POSTGRES"] = url
            with self.assertRaisesRegex(ValueError, "PGPASSWORD"):
                services.admin_url()

    def test_a_desktops_record_is_typed(self):
        good = {"kind": "real", "facts": {}, "checks": {"wired": "measured"},
                "substitutions": [], "front_readable": True}
        self.assertTrue(messages.record(good))
        for change in ({"substitutions": "none"}, {"kind": "other"}, {"checks": {"a": 1}},
                       {"front_readable": "yes"}, {"extra": 1}):
            self.assertFalse(messages.record({**good, **change}), change)


if __name__ == "__main__":
    unittest.main()
