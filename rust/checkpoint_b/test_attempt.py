"""The causes the Host's own code gives, on fake desks and processes."""
import asyncio
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace

from . import attempt, services, verdict
from .config import Run
from .control import Desk
from .verdict import Stopped

DESKTOP = {"ready": True, "bursts": 5, "delivered": 0, "acked": 0, "settled": False,
           "entries": 1, "interrupted": "", "viewport": "1440x900", "periods": [],
           "front": "yes"}


class Fixture(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.directory = Path(directory.name)
        control = SimpleNamespace(desks={s: Desk(s) for s in ("mac", "windows", "linux")})
        self.attempt = attempt.Attempt(control, Run("mac", "windows", 1), "mac-windows-r1-a1",
                                       self.directory, self.directory, "127.0.0.1", "real")
        for role in ("sender", "receiver"):
            self.attempt.desks[role].desktop = dict(DESKTOP)
        self.attempt.desks["observer"].observer = {"calibrated": True, "done": True}

    def stopped(self, call, *arguments):
        with self.assertRaises(Stopped) as raised:
            call(*arguments)
        return raised.exception.cause


class Overdue(Fixture):
    async def test_flowing_messages_that_stall_are_the_products_fault(self):
        for phase in ("during", "after"):
            self.assertEqual(self.stopped(self.attempt.overdue, phase), "product", phase)

    async def test_a_workload_that_never_began_is_not(self):
        self.attempt.desks["sender"].desktop["entries"] = 0
        self.assertEqual(self.stopped(self.attempt.overdue, "during"), "setup")

    async def test_an_unsettled_desktop_leaves_the_judgement_to_its_log(self):
        self.attempt.overdue("stop")  # carries on to collect the logs
        self.attempt.desks["observer"].observer["done"] = False
        self.assertEqual(self.stopped(self.attempt.overdue, "stop"), "collection")

    async def test_a_window_behind_before_sending_is_invalid(self):
        self.attempt.host.check = lambda: None
        self.attempt.desks["receiver"].desktop["front"] = "no"
        # Patch the module's clock only. asyncio keeps the real one.
        clock = SimpleNamespace(monotonic=iter(range(0, 99, 6)).__next__)
        self.addCleanup(setattr, attempt, "time", attempt.time)
        attempt.time = clock
        with self.assertRaisesRegex(Stopped, "windows desktop is not in front") as raised:
            await self.attempt.in_front()
        self.assertEqual(verdict.classify(str(raised.exception), False,
                                          raised.exception.cause), "invalid")


class Collection(Fixture):
    async def test_a_lost_connection_is_not_an_unnamed_failure(self):
        with self.assertRaises(Stopped) as raised:
            await self.attempt.send("receiver", "stop")
        self.assertEqual(raised.exception.cause, "lost")

    async def verify(self, status, last_line, seconds=1):
        host = services.Host(self.directory, self.directory, "127.0.0.1", False)

        class Ingress:
            async def send(self, _):
                pass

            async def wait(self, limit):
                if status is None:
                    async with asyncio.timeout(.01):
                        await asyncio.sleep(1)
                return status

        host.ingress = host.processes["ingress"] = Ingress()
        (self.directory / "hardware-host.stderr").write_text(last_line)
        with self.assertRaises(Stopped) as raised:
            await host.verify(seconds)
        return raised.exception.cause

    async def test_the_hosts_checks_fail_only_on_what_they_require(self):
        self.assertEqual(await self.verify(1, "ValueError: missing sends"), "product")
        self.assertEqual(await self.verify(1, "subprocess.CalledProcessError: psql"), "collection")
        self.assertEqual(await self.verify(None, ""), "collection")

    async def test_the_runners_own_exception_is_invalid_even_after_sending(self):
        async def broken():
            self.attempt.sending = True
            raise KeyError("a bug in the runner")

        self.attempt.measure = broken
        status, reason, _ = await self.attempt.execute()
        self.assertEqual(status, "invalid")
        self.assertIn("KeyError", reason)

    async def test_a_crashed_desktops_log_is_still_waited_for(self):
        desk = self.attempt.desks["receiver"]
        desk.error, desk.errors = {"cause": "crash", "reason": "app crashed"}, 1
        sent = []

        async def send(message):
            sent.append(message["action"])
            asyncio.get_running_loop().call_later(.3, setattr, desk, "stopped", True)

        desk.socket, desk.send = object(), send
        self.attempt.active = {"receiver"}
        await self.attempt.salvage()
        self.assertEqual((sent, desk.stopped), (["stop"], True))

    async def test_the_proxy_log_is_counted_as_it_grows(self):
        path = self.directory / "proxy.csv"
        path.write_bytes(b"attempt,a,1,2\ncommitted-ack,a,1,2\nattem")
        counts = self.attempt.host.proxy_counts
        self.assertEqual(counts(), {"attempts": 1, "committed": 1, "dropped": 0})
        with path.open("ab") as log:
            log.write(b"pt,b,1,2\ndrop,b,2,3\n")
        self.assertEqual(counts(), {"attempts": 2, "committed": 1, "dropped": 1})


if __name__ == "__main__":
    unittest.main()
