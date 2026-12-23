"""Pairing codes, certificate pinning and the control channel over real TLS."""
import asyncio
import shutil
import ssl
import tempfile
import unittest
from pathlib import Path

import aiohttp

from . import agent, control, security


class Codes(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.directory = Path(directory.name)
        self.now = 0
        self.pairing = security.Pairing(clock=lambda: self.now)
        self.pem = security.make_certificate(self.directory, "127.0.0.1")[0].read_text()

    def offer(self, slot="mac"):
        return security.decode_code(self.pairing.offer(slot, self.pem, lifetime=60))[1]

    def test_a_code_buys_one_credential_for_its_own_slot(self):
        secret = self.offer()
        token = self.pairing.redeem("mac", secret)
        self.assertEqual(self.pairing.slot(token), "mac")
        self.assertIsNone(self.pairing.slot("0" * 64))
        with self.assertRaisesRegex(security.PairingError, "used"):
            self.pairing.redeem("mac", secret)

    def test_wrong_guesses_are_refused_and_never_lock_the_real_desktop_out(self):
        secret = self.offer()
        for attempt in (("windows", secret), *[("mac", secret + 1)] * 50):
            with self.assertRaises(security.PairingError):
                self.pairing.redeem(*attempt)
        self.assertEqual(self.pairing.slot(self.pairing.redeem("mac", secret)), "mac")

    def test_an_expired_code_is_refused(self):
        secret = self.offer()
        self.now = 61
        with self.assertRaisesRegex(security.PairingError, "expired"):
            self.pairing.redeem("mac", secret)

    def test_a_code_names_one_certificate(self):
        code = self.pairing.offer("mac", self.pem)
        other = security.make_certificate(self.directory, "127.0.0.1", "other")[0].read_text()
        with self.assertRaisesRegex(security.PairingError, "Check the code first"):
            security.pinned_context(other, code)
        security.pinned_context(self.pem, code.lower().replace("-", " "))
        with self.assertRaisesRegex(security.PairingError, "not a pairing code"):
            security.decode_code("12345")


class Channel(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self):
        directory = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, directory, ignore_errors=True)
        self.directory = Path(directory)
        cert, key = security.make_certificate(self.directory, "127.0.0.1")
        self.pem = cert.read_text()
        self.pairing = security.Pairing()
        self.server = control.Control(self.pairing, "a" * 40, ["mac"])
        runner = await self.server.serve(cert, key, "127.0.0.1", 0)
        self.addAsyncCleanup(self.server.close, runner)
        self.port = runner.addresses[0][1]
        self.base = f"https://127.0.0.1:{self.port}"
        self.tls = security.trusting(self.pem)

    async def request(self, method, path, token=None, **options):
        headers = {"Authorization": f"Bearer {token}"} if token else {}
        async with (aiohttp.ClientSession(headers=headers) as session,
                    session.request(method, self.base + path, ssl=self.tls, **options) as reply):
            return reply.status

    async def test_pairing_over_tls_with_the_typed_code(self):
        code = self.pairing.offer("mac", self.pem)
        credential = await agent.pair("127.0.0.1", "mac", code, self.port)
        self.assertEqual(self.pairing.slot(credential["token"]), "mac")
        self.assertEqual(credential["cert"], self.pem)

    async def test_an_impostor_certificate_gets_no_secret(self):
        cert = security.make_certificate(self.directory, "127.0.0.1", "impostor")[0].read_text()
        code = self.pairing.offer("mac", cert)
        with self.assertRaisesRegex(security.PairingError, "does not match"):
            await agent.pair("127.0.0.1", "mac", code, self.port)
        self.assertIn("mac", self.pairing.codes, "the code was never sent")

    async def test_one_address_cannot_starve_another(self):
        now = 1000.0
        self.assertFalse(self.server.too_soon("10.0.0.1", now))
        self.assertTrue(self.server.too_soon("10.0.0.1", now + .5))
        self.assertFalse(self.server.too_soon("10.0.0.2", now + .5))

    async def test_an_unreachable_host_is_a_message_not_a_traceback(self):
        with self.assertRaisesRegex(security.PairingError, "could not talk to the Host"):
            await agent.pair("127.0.0.1", "mac", self.pairing.offer("mac", self.pem), 1)

    async def test_unpaired_clients_are_rejected(self):
        for token in (None, "0" * 64):
            self.assertEqual(await self.request("GET", "/agent", token), 401)
            status = await self.request("PUT", "/upload/mac-linux-r1-a1/log", token, data=b"x")
            self.assertEqual(status, 401)

    async def test_pairing_attempts_are_rate_limited(self):
        # Not a password: a wrong guess.
        body = {"slot": "mac", "secret": 1}  # nosec B105
        first = await self.request("POST", "/pair", json=body)
        second = await self.request("POST", "/pair", json=body)
        self.assertEqual((first, second), (403, 429))

    async def test_a_client_that_does_not_trust_the_session_fails_tls(self):
        with self.assertRaises(aiohttp.ClientError):
            self.tls = ssl.create_default_context()
            await asyncio.wait_for(self.request("GET", "/agent"), 10)


if __name__ == "__main__":
    unittest.main()
