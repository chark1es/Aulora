"""The evidence the Host's own code records, on fake desks and processes."""
import asyncio
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace

from . import attempt, evidence, judge, services, synthetic
from .config import Run
from .control import Control, Desk
from .evidence import FAULT, UNUSABLE, Stop
from .security import Pairing

DESKTOP = {"ready": True, "bursts": 5, "delivered": 0, "acked": 0, "settled": False,
           "entries": 1, "interrupted": "", "viewport": "1440x900", "periods": [],
           "front": "yes"}


class Fixture(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.directory = Path(directory.name) / "mac-windows-r1-a1"
        self.directory.mkdir()
        control = SimpleNamespace(desks={s: Desk(s) for s in ("mac", "windows", "linux")})
        settings = attempt.Settings("127.0.0.1", self.directory / "secrets", "real")
        self.attempt = attempt.Attempt(control, Run("mac", "windows", 1), self.directory, settings)
        for role in ("sender", "receiver"):
            self.attempt.desks[role].desktop = dict(DESKTOP)
        self.attempt.desks["observer"].observer = {"calibrated": True, "done": True}

    def stopped(self, call, *arguments):
        with self.assertRaises(Stop) as raised:
            call(*arguments)
        return raised.exception.event


class Overdue(Fixture):
    async def test_flowing_messages_that_stall_are_the_products_fault(self):
        for phase in ("during", "after"):
            self.assertEqual(self.stopped(self.attempt.overdue, phase), FAULT, phase)

    async def test_a_workload_that_never_began_is_not(self):
        self.attempt.desks["sender"].desktop["entries"] = 0
        self.assertEqual(self.stopped(self.attempt.overdue, "during"), UNUSABLE)

    async def test_an_unsettled_desktop_leaves_the_judgement_to_its_log(self):
        self.attempt.overdue("stop")  # carries on to collect the logs
        self.attempt.desks["observer"].observer["done"] = False
        self.assertEqual(self.stopped(self.attempt.overdue, "stop"), UNUSABLE)

    async def test_a_window_behind_before_sending_is_unusable(self):
        self.attempt.host.check = lambda: None
        self.attempt.desks["receiver"].desktop["front"] = "no"
        # Patch the module's clock only. asyncio keeps the real one.
        clock = SimpleNamespace(monotonic=iter(range(0, 99, 6)).__next__)
        self.addCleanup(setattr, attempt, "time", attempt.time)
        attempt.time = clock
        with self.assertRaisesRegex(Stop, "windows desktop is not in front") as raised:
            await self.attempt.in_front()
        self.assertEqual(raised.exception.event, UNUSABLE)


class Collection(Fixture):
    async def test_a_lost_connection_is_recorded_as_lost(self):
        with self.assertRaisesRegex(Stop, "lost") as raised:
            await self.attempt.send("receiver", "stop")
        self.assertEqual(raised.exception.event, UNUSABLE)

    async def host(self, status, server_status=None):
        host = services.Host(self.directory, self.directory / "secrets", "127.0.0.1", False)

        class Process:
            def __init__(self, result):
                self.status = result

            async def send(self, _):
                pass

            async def wait(self, limit):
                if self.status is None:
                    async with asyncio.timeout(.01):
                        await asyncio.sleep(1)
                return self.status

            async def stop(self):
                pass

        host.ingress = host.processes["ingress"] = Process(status)
        host.processes["server"] = Process(server_status)
        (self.directory / "hardware-host.stderr").write_text("ValueError: wrong rows\n")
        (self.directory / "server.log").write_text("")
        return host

    async def checked(self, said):
        """`Host.verify` on a failing check, recorded as an attempt would, then judged."""
        host = await self.host(1)
        (self.directory / "hardware-host.stderr").write_text(f"Traceback:\n{said}\n")
        synthetic.write(self.directory, contents={}, events=("phase", "sending"))
        with self.assertRaises(Stop) as raised:
            await host.verify(1)
        self.attempt.record(raised.exception.event, str(raised.exception))
        return judge.decide(self.directory)

    async def test_a_host_check_that_names_the_product_fails_the_run(self):
        record = await self.checked("ValueError: missing sends")
        self.assertEqual((record["status"], record["reason"]), ("failed", "missing sends"))

    async def test_a_host_check_that_only_broke_is_unusable(self):
        record = await self.checked("subprocess.CalledProcessError: psql")
        self.assertEqual(record["status"], "invalid", record)

    async def test_host_checks_that_hang_are_unusable(self):
        with self.assertRaisesRegex(Stop, "did not finish"):
            await (await self.host(None)).verify(.01)

    async def test_a_server_that_could_not_start_is_not_the_products_fault(self):
        for status, expected in ((1, UNUSABLE), (101, FAULT)):
            host = await self.host(None, server_status=status)
            with self.assertRaises(Stop) as raised:
                host.check()
            self.assertEqual(raised.exception.event, expected, status)

    async def test_a_server_that_died_before_we_stopped_it_is_the_products_fault(self):
        host = await self.host(0, server_status=1)
        host.ready = True
        with self.assertRaises(Stop) as raised:
            await host.close()
        self.assertEqual(raised.exception.event, FAULT)
        self.assertEqual(host.processes, {}, "everything is still stopped")

    async def test_a_cleanup_error_is_kept_apart_from_the_first_problem(self):
        async def broken():
            raise OSError("disk full")

        async def quiet():
            return None

        self.attempt.salvage = self.attempt.abort_desks = quiet
        self.attempt.host.close = broken
        evidence.add(self.directory, FAULT, "the first problem")
        await self.attempt.stop()
        events = [(e["event"], e["reason"]) for e in evidence.read(self.directory)]
        self.assertEqual(events, [(FAULT, "the first problem"),
                                  (evidence.CLEANUP, "OSError: disk full")])

    async def test_a_practice_attempt_never_keeps_host_json(self):
        settings = attempt.Settings("127.0.0.1", self.directory / "secrets", "practice")
        directory = self.directory.with_name("practice")
        directory.mkdir()
        attempt.Attempt(self.attempt.control, Run("mac", "windows", 1), directory, settings)
        (directory / "staging/host.json").write_text("{}")
        (directory / "staging/proxy.csv").write_text("reject,-,changed retry,1\n")
        attempt.unstage(directory)
        self.assertEqual(sorted(p.name for p in directory.iterdir()),
                         ["host-counts.json", "proxy.csv"])

    async def test_the_proxy_log_is_counted_as_it_grows(self):
        path = self.directory / "proxy.csv"
        path.write_bytes(b"attempt,a,1,2\ncommitted-ack,a,1,2\nattem")
        counts = self.attempt.host.proxy_counts
        self.assertEqual(counts(), {"attempts": 1, "committed": 1, "dropped": 0})
        with path.open("ab") as log:
            log.write(b"pt,b,1,2\ndrop,b,2,3\n")
        self.assertEqual(counts(), {"attempts": 2, "committed": 1, "dropped": 1})


class Connections(Fixture):
    async def asyncSetUp(self):
        await super().asyncSetUp()
        synthetic.write(self.directory, contents={}, events=())
        self.control = Control(Pairing(), "a" * 40, ["windows"])
        self.desk = self.control.desks["windows"]
        self.desk.socket = SimpleNamespace(closed=False)  # connected when it started
        self.control.begin(self.directory.name, self.directory, Run("mac", "windows", 1))
        self.desk.desktop = dict(DESKTOP)

    async def test_a_dropped_desktop_is_lost_even_if_it_is_back_at_once(self):
        self.control.dropped(self.desk)
        self.desk.socket = SimpleNamespace(closed=False)  # reconnected before the next look
        self.assertTrue(self.desk.lost)
        with self.assertRaisesRegex(Stop, "lost the windows agent"):
            self.attempt.check_desk(self.desk)
        self.assertEqual([e["reason"] for e in evidence.read(self.directory)],
                         ["lost the windows agent"])

    async def test_a_reconnect_before_the_first_report_is_lost_too(self):
        self.control.dropped(self.desk)  # no report has arrived yet
        self.desk.desktop = None
        self.assertTrue(self.desk.lost)

    async def test_a_finished_desktop_may_disconnect(self):
        self.desk.stopped = True
        self.control.dropped(self.desk)
        self.assertFalse(self.desk.lost)

    async def test_every_report_of_a_fault_is_written_as_it_arrives(self):
        for reason in ("app crashed (status 101): boom", "capture-error: lost events"):
            self.control.note_error(self.desk, {"kind": FAULT, "reason": reason})
        self.assertEqual([e["event"] for e in evidence.read(self.directory)],
                         [FAULT, FAULT, "capture-lost"])


if __name__ == "__main__":
    unittest.main()
