"""Exercise qualification process lifetimes using real OS children."""
import json
import os
import signal
import sys
import tempfile
import time
import unittest
from contextlib import ExitStack
from pathlib import Path

import qualify


def fixture(root, role):
    return [sys.executable, "-B", str(Path(__file__).resolve()), str(root), role]


def wait_for(predicate):
    deadline = time.monotonic() + 15
    while not predicate():
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            raise TimeoutError("qualification fixture did not reach expected state")
        time.sleep(min(0.05, remaining))


def wait_for_release(root, role):
    (root / role).write_text(str(os.getpid()), encoding="ascii")
    (root / "ready").touch()
    wait_for((root / "release").exists)


def detached_daemon(root, inherit):
    # Fork like a compiler cache server. The inherited case deliberately keeps
    # *all* open descriptors, including any lock that reached the build.
    with (root / "inherited").open("wb") as stream:
        if os.fork():
            wait_for((root / "ready").exists)
            return
        os.setsid()
        if inherit:
            stream.write(b"open")
            stream.flush()
        else:
            stream.close()
            os.closerange(0, os.sysconf("SC_OPEN_MAX"))
        wait_for_release(root, "daemon")
        (root / "done").touch()


def run_fixture(root, role):
    if role == "parent":
        with qualify.qualification_directory(root):
            qualify.run_build(root, fixture(root, "child"))
    elif role == "child" and (root / "spawn").exists():
        (root / "child").write_text(str(os.getpid()), encoding="ascii")
        qualify.run_native(fixture(root, "grandchild"), check=True)
    elif role in ("detached", "inherited"):
        detached_daemon(root, role == "inherited")
    else:
        wait_for_release(root, role)


class BuildProcesses(unittest.TestCase):
    def setUp(self):
        directory = self.enterContext(tempfile.TemporaryDirectory())
        self.root = Path(directory)

    def start_parent(self):
        parent = self.enterContext(qualify.subprocess.Popen(
            fixture(self.root, "parent"), cwd=Path(__file__).parent))
        self.addCleanup((self.root / "release").touch)
        wait_for((self.root / "ready").exists)
        return parent

    def available(self):
        try:
            with qualify.qualification_directory(self.root):
                return True
        except SystemExit:
            return False

    @unittest.skipIf(sys.platform == "win32", "POSIX sessions")
    def test_cancel_before_group_publication(self):
        launcher = Path(qualify.__file__).with_name("qualification_child.py")
        command = [sys.executable, "-B", launcher, *fixture(self.root, "cancelled")]
        (self.root / "release").touch()
        result = qualify.run_native(command, input=b"", start_new_session=True, check=False)
        self.assertNotEqual(result.returncode, 0)
        self.assertFalse((self.root / "ready").exists())

    @unittest.skipIf(sys.platform == "win32", "POSIX process groups")
    def test_killed_parent_and_leaderless_group(self):
        parent = self.start_parent()
        record = self.root / ".build-pgid"
        pgid, _ = json.loads(record.read_bytes())
        parent.kill()
        parent.wait(timeout=10)
        staged = self.root / ".aulora-stage-abcdefgh"
        staged.mkdir()
        for leader in (True, False):
            if not leader:
                os.kill(pgid, signal.SIGKILL)
                wait_for(lambda: pgid not in qualify.group_members(pgid))
            with (self.subTest(leader=leader),
                  self.assertRaisesRegex(SystemExit, f"previous build is still running .*{pgid}"),
                  qualify.qualification_directory(self.root)):
                self.fail("swept a live build")
            self.assertTrue(staged.exists())
        (self.root / "release").touch()
        wait_for(self.available)
        self.assertFalse(record.exists())
        self.assertFalse(staged.exists())

    @unittest.skipIf(sys.platform == "win32", "POSIX process groups")
    def test_reused_pgid(self):
        with qualify.subprocess.Popen(fixture(self.root, "unrelated"), start_new_session=True) as process:
            try:
                wait_for((self.root / "ready").exists)
                record = self.root / ".build-pgid"
                record.write_text(json.dumps([process.pid, "different start time"]), encoding="ascii")
                self.assertTrue(self.available())
                self.assertFalse(record.exists())
                self.assertIsNone(process.poll())
            finally:
                (self.root / "release").touch()

    @unittest.skipIf(sys.platform == "win32", "POSIX sessions")
    def test_detached_daemons_do_not_keep_lock(self):
        for role in ("detached", "inherited"):
            with self.subTest(role=role), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                try:
                    with qualify.qualification_directory(root):
                        qualify.run_build(root, fixture(root, role))
                    self.assertFalse((root / ".build-pgid").exists())
                    self.assertEqual((root / "inherited").read_bytes(), b"open" if role == "inherited" else b"")
                    with qualify.qualification_directory(root):
                        self.assertFalse((root / "done").exists())
                finally:
                    (root / "release").touch()
                    wait_for((root / "done").exists)

    def assert_job_exit(self, *roles):
        import _winapi
        parent = self.start_parent()
        with ExitStack() as stack:
            handles = []
            for role in roles:
                pid = int((self.root / role).read_bytes())
                handle = _winapi.OpenProcess(0x100000, False, pid)  # SYNCHRONIZE
                stack.callback(_winapi.CloseHandle, handle)
                self.assertEqual(_winapi.WaitForSingleObject(handle, 0), _winapi.WAIT_TIMEOUT)
                handles.append(handle)
            parent.kill()
            parent.wait(timeout=10)
            for handle in handles:
                self.assertEqual(_winapi.WaitForSingleObject(handle, 5000), _winapi.WAIT_OBJECT_0)
        wait_for(self.available)

    @unittest.skipUnless(sys.platform == "win32", "Windows job objects")
    def test_windows_job_kills_child(self):
        self.assert_job_exit("child")

    @unittest.skipUnless(sys.platform == "win32", "Windows job objects")
    def test_windows_job_kills_grandchild(self):
        (self.root / "spawn").touch()
        self.assert_job_exit("child", "grandchild")


if __name__ == "__main__":
    run_fixture(Path(sys.argv[1]), sys.argv[2])
