"""Only typed actions, only known upload kinds, only inside the attempt directory."""
import tempfile
import unittest
from pathlib import Path

import aiohttp

from . import control, messages, security, uploads
from .config import Run

PEM = "-----BEGIN CERTIFICATE-----\nMIIB\n-----END CERTIFICATE-----\n"
PREPARE = {"action": "prepare", "attempt": "mac-linux-r1-a1", "role": "sender",
           "member": "mira", "token": "a" * 64, "ca": PEM}


class Actions(unittest.TestCase):
    def test_accepts_the_fixed_set(self):
        self.assertEqual(messages.action(PREPARE), PREPARE)
        messages.action({"action": "start", "attempt": "mac-linux-r1-a1"})
        messages.action({"action": "end"})

    def test_rejects_anything_that_could_name_a_command_path_or_variable(self):
        for change in ({"action": "shell"}, {"command": "rm -rf ."}, {"env": {"PATH": "."}},
                       {"attempt": "../../etc"}, {"attempt": "mac-linux-r1-a1\n"},
                       # Not a password: an injection attempt the validator must refuse.
                       {"role": "admin"}, {"member": "observer"}, {"token": "$(id)"},  # nosec B105
                       {"ca": "/etc/passwd"}, {"ca": PEM + "x"}):
            with self.assertRaises(messages.Rejected, msg=change):
                messages.action({**PREPARE, **change})
        for message in (None, [], {"action": []}, {"action": "start"}):
            with self.assertRaises(messages.Rejected, msg=message):
                messages.action(message)

    def test_reports_are_typed_too(self):
        good = {"report": "observer", "attempt": "mac-linux-r1-a1", "calibrated": True,
                "done": False}
        messages.report(good)
        # Not a file: a field the validator must refuse.
        for change in ({"done": "yes"}, {"attempt": "x"}, {"path": "/tmp"}):  # nosec B108
            with self.assertRaises(messages.Rejected):
                messages.report({**good, **change})


class Uploads(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.directory = self.root / "attempt"
        self.directory.mkdir()

    async def chunks(self, *parts):
        for part in parts:
            yield part

    async def test_roles_reach_only_their_own_files(self):
        self.assertEqual(uploads.destination(self.directory, "sender", "mira", "log"),
                         self.directory / "mira")
        for role, kind in (("observer", "log"), ("sender", "observer"), ("sender", "../server.log"),
                           ("receiver", "host.json")):
            with self.assertRaises(uploads.Refused, msg=kind):
                uploads.destination(self.directory, role, "theo", kind)

    async def test_oversized_uploads_leave_nothing(self):
        with self.assertRaisesRegex(uploads.Refused, "too large"):
            await uploads.receive(self.chunks(b"x" * 6, b"x" * 6), self.directory / "mira", 10)
        self.assertEqual(list(self.directory.iterdir()), [])

    async def test_evidence_is_never_overwritten(self):
        path = self.directory / "mira"
        await uploads.receive(self.chunks(b"first"), path)
        with self.assertRaisesRegex(uploads.Refused, "already"):
            await uploads.receive(self.chunks(b"second"), path)
        self.assertEqual(path.read_bytes(), b"first")

    async def test_traversal_over_the_wire_writes_nothing(self):
        cert, key = security.make_certificate(self.root, "127.0.0.1")
        pairing = security.Pairing()
        code = pairing.offer("mac", cert.read_text())
        token = pairing.redeem("mac", security.decode_code(code)[1])
        server = control.Control(pairing, "a" * 40, ["mac"])
        server.begin("mac-linux-r1-a1", self.directory, Run("mac", "linux", 1))
        runner = await server.serve(cert, key, "127.0.0.1", 0)
        self.addAsyncCleanup(server.close, runner)
        base = f"https://127.0.0.1:{runner.addresses[0][1]}/upload"
        before = set(self.root.rglob("*"))
        headers = {"Authorization": f"Bearer {token}"}
        async with aiohttp.ClientSession(headers=headers) as session:
            for path in ("mac-linux-r1-a1/..%2f..%2fescape", "mac-linux-r1-a1/%2e%2e",
                         "..%2f..%2f/log", "linux-mac-r1-a1/log"):
                url = aiohttp.client.URL(f"{base}/{path}", encoded=True)
                async with session.put(url, data=b"x",
                                       ssl=security.trusting(cert.read_text())) as reply:
                    self.assertGreaterEqual(reply.status, 400, path)
        self.assertEqual(set(self.root.rglob("*")), before)


if __name__ == "__main__":
    unittest.main()
