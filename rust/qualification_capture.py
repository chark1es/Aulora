import errno
import hashlib
import io
import json
import os
import sys
import tarfile
import tempfile
import time
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path
from unittest.mock import Mock, patch

import qualify
from presentmon import CaptureError, join
from qualification_records import DIAGNOSTICS


class WindowsJoin(unittest.TestCase):
    def setUp(self):
        self.log = "qpc,42,100,10000000,16666667\ndxgi,1,500,123\ndxgi,4,510,321\n"
        self.events = []
        self.pm = ["ProcessID,Runtime,SwapChainAddress,Dropped,QPCTime,msUntilDisplayed"]
        for i in range(4):
            t = 200 + 100 * i
            self.log += f"submit,{i},{(t-100)*100}\nrender,{i},1.000000\n"
            self.events.extend([f"42,15,{t+1},frame={i} chain=0xabc phase=0",
                                f"42,15,{t+2},start",
                                f"42,15,{t+3},frame={i} chain=0xabc phase=1"])
            self.pm.append(f"42,DXGI,0xABC,{int(i==1)},{t+2},{10-i/100}")
        self.events.append("complete,10000000")

    def test_skipped_polls_drop_and_coalescing(self):
        report = io.StringIO()
        result = join(self.log, self.events, self.pm, report=report)
        self.assertEqual(report.getvalue(), "min_marker_to_dxgi_start_ticks=1 min_marker_to_presentmon_ticks=1 "
                         "max_abs_presentmon_dxgi_ticks=0\n")
        self.assertNotIn("0x", result)
        self.assertNotIn("dxgi", result)
        self.assertIn("discard,1", result)
        for i in (0, 2, 3):
            self.assertIn(f"present,{i},10010200,0,16666667", result)

    def test_ambiguous_or_lost(self):
        for bad in ("42,16,202,start", "42,15,201,start", "42,15,203,start"):
            with self.assertRaises(ValueError):
                join(self.log, [self.events[0], bad, *self.events[2:]], self.pm)
        for bad in (self.pm[:-1], self.pm + self.pm[1:2],
                    [self.pm[0], self.pm[1].replace("ABC", "DEF"), *self.pm[2:]],
                    [self.pm[0], self.pm[2], self.pm[1], *self.pm[3:]]):
            with self.assertRaises(ValueError):
                join(self.log, self.events, bad)

    def test_zero_margin_reported_and_rejected(self):
        for dxgi, pm in ((201, 202), (202, 201), (201, 201)):
            with self.subTest(dxgi=dxgi, pm=pm):
                events = [self.events[0], f"42,15,{dxgi},start", *self.events[2:]]
                metrics = [self.pm[0], self.pm[1].replace(",202,", f",{pm},"), *self.pm[2:]]
                report = io.StringIO()
                with self.assertRaisesRegex(CaptureError, "ambiguous marker"):
                    join(self.log, events, metrics, report=report)
                self.assertEqual(report.getvalue(), f"min_marker_to_dxgi_start_ticks={dxgi-201} "
                                 f"min_marker_to_presentmon_ticks={pm-201} "
                                 f"max_abs_presentmon_dxgi_ticks={abs(pm-dxgi)}\n")

    def test_maximum_gap_includes_drops_and_identifies_frame(self):
        events = self.events.copy()
        events[5] = "42,15,310,frame=1 chain=0xabc phase=1"
        for tick in (303, 304, 308):
            metrics = self.pm.copy()
            metrics[2] = metrics[2].replace(",302,", f",{tick},")
            report = io.StringIO()
            gap = tick - 302
            if gap == 1:
                self.assertIn("discard,1", join(self.log, events, metrics, report=report))
            else:
                with self.assertRaisesRegex(CaptureError, f"frame 1 .*gap {gap} ticks"):
                    join(self.log, events, metrics, report=report)
            self.assertIn(f"max_abs_presentmon_dxgi_ticks={gap}\n", report.getvalue())

    def test_count_failures_have_no_margins(self):
        for events, metrics in ((self.events[1:], self.pm),
                                (self.events[:1] + self.events[2:], self.pm),
                                (self.events, self.pm[:-1])):
            report = io.StringIO()
            with self.assertRaises(CaptureError):
                join(self.log, events, metrics, report=report)
            self.assertEqual(report.getvalue(), "")

    def test_windows_numeric_spelling(self):
        for index, values in (
            (0, ("+42", "042", "4_2", "４２")),
            (2, ("+0xABC", "0xA_BC", "0xＡBC", "ABC")),
            (3, ("+0", "00", "０")),
            (4, ("+202", "0202", "2_02", "２０２")),
            (5, ("1__0", "1_0", "1e0", "1.", ".5", "+1", "-1", "01", "１", "１.０", " 10")),
        ):
            for value in values:
                for row in (1, 2):  # displayed and dropped
                    metrics = self.pm.copy()
                    fields = metrics[row].split(",")
                    fields[index] = value
                    metrics[row] = ",".join(fields)
                    with self.subTest(index=index, value=value, row=row), self.assertRaises(CaptureError):
                        join(self.log, self.events, metrics)
        for field, bad in (("42,", "+42,"), (",15,", ",015,"), (",201,", ",2_01,"),
                           ("frame=0", "frame=０"), ("phase=0", "phase=00"), ("0xabc", "0xa_bc")):
            with self.subTest(bad=bad), self.assertRaises(CaptureError):
                join(self.log, [self.events[0].replace(field, bad), *self.events[1:]], self.pm)

    def test_submission_between_presents(self):
        # Frame 0 ends at tick 203 and frame 1 begins at tick 301.
        for ns in (10_100, 10_299, 20_101):
            log = self.log.replace("submit,1,20000", f"submit,1,{ns}")
            with self.subTest(ns=ns), self.assertRaisesRegex(CaptureError, "submission outside"):
                join(log, self.events, self.pm)
        for ns in (10_300, 20_000, 20_100):
            record = f"submit,1,{ns}"
            with self.subTest(ns=ns):
                self.assertIn(record, join(self.log.replace("submit,1,20000", record),
                                           self.events, self.pm))

    def test_release_capture_and_one_tick_skew(self):
        metrics = Path("crates/ui-gpui/fixtures/presentmon-2.4.1.csv").read_text().splitlines()
        log = "qpc,42,100,10000000,16666667\ncapture-start,12\n"
        events = []
        for i, tick in enumerate([31034, 364256, 697921, 14619007]):
            log += f"submit,{i},{(tick - 6 - 100) * 100}\nrender,{i},1.000000\n"
            events.extend([f"42,15,{tick-5},frame={i} chain=0xabc phase=0",
                           f"42,15,{tick+1},start",
                           f"42,15,{tick+5},frame={i} chain=0xabc phase=1"])
        events.append("complete,10000000")
        report = io.StringIO()
        result = join(log, events, metrics, report=report)
        self.assertEqual(report.getvalue(), "min_marker_to_dxgi_start_ticks=6 min_marker_to_presentmon_ticks=5 "
                         "max_abs_presentmon_dxgi_ticks=1\n")
        # The last, dropped frame alone has the smallest gaps.
        events[-4] = "42,15,14619005,frame=3 chain=0xabc phase=0"
        report = io.StringIO()
        self.assertEqual(join(log, events, metrics, report=report), result)
        self.assertEqual(report.getvalue(), "min_marker_to_dxgi_start_ticks=3 min_marker_to_presentmon_ticks=2 "
                         "max_abs_presentmon_dxgi_ticks=1\n")
        self.assertIn("capture-start,12", result)
        self.assertIn("present,0,19346500,0,16666667", result)
        self.assertIn("discard,3", result)
        for tick in (31036, 31039):
            with self.assertRaisesRegex(CaptureError, f"frame 0 .*gap {tick-31034} ticks"):
                join(log, [events[0], f"42,15,{tick},start", *events[2:]], metrics)

    def test_malformed_application_records(self):
        # Extra malformed rows must fail even alongside all valid samples.
        for bad in ("render,0,junk", "render,1,2,3", "render", "capture-start,abc",
                    "capture-start,12,34", "submit,1,1.5", "dxgi,bad", "qpc,42",
                    "render ,1,junk", "render 0,garbage", "submit;0;abc", "capture-start 12",
                    "dxgi 1,2,3", "qpc 42,100,10000000,16666667",
                    "300s · 4 app render samples · p95 1..3 ms"):
            with self.subTest(bad=bad), self.assertRaisesRegex(CaptureError, "capture-error,malformed"):
                join(self.log + bad, self.events, self.pm)

    def test_app_diagnostics(self):
        self.assertEqual(join(DIAGNOSTICS + self.log, self.events, self.pm),
                         join(self.log, self.events, self.pm))

    def test_duplicate_summary(self):
        summary = "300s · 4 app render samples · p95 1.000 ms\n"
        log = self.log + summary
        with self.assertRaisesRegex(CaptureError, "duplicate app summary"):
            join(log + summary, self.events, self.pm)

    def test_reserved_spelling_and_line_boundaries(self):
        for record in ("render,4,1", "submit,4,50000", "capture-start,12", "dxgi,1,2,3",
                       "qpc,42,100,10000000,16666667", "300s · 4 app render samples · p95 1 ms",
                       "capture-error,bad"):
            for bad in (" " + record, "\t" + record, record.upper()):
                with self.subTest(bad=bad), self.assertRaises(CaptureError):
                    join(self.log + bad, self.events, self.pm)
        for separator in ("\x1c", "\x85", "\u2028", "\r"):
            with self.subTest(separator=separator), self.assertRaises(CaptureError):
                join(self.log + "render,4,1" + separator + "GPU adapter", self.events, self.pm)
        self.assertEqual(join(self.log.replace("\n", "\r\n"), self.events, self.pm),
                         join(self.log, self.events, self.pm))

    def test_malformed_capture(self):
        for bad in ([self.pm[0].replace("Dropped", "Discarded"), *self.pm[1:]],
                    [self.pm[0], "42,DXGI,0xABC,0,202,NA", *self.pm[2:]],
                    [self.pm[0], "42,DXGI,0xABC,0,202", *self.pm[2:]]):
            with self.assertRaisesRegex(ValueError, "^capture-error,"):
                join(self.log, self.events, bad)
        with self.assertRaisesRegex(ValueError, "^capture-error,"):
            join(self.log, [], self.pm)


class NativeSmoke(unittest.TestCase):
    def test_platform_feedback(self):
        log = "capture-start,1\nsubmit,120,2\n10s · 121 app render samples\n"
        for platform in ("linux", "darwin", "win32"):
            with self.subTest(platform=platform):
                self.assertEqual(qualify.smoke_passed(log, platform), platform == "win32")
                self.assertEqual(qualify.smoke_passed(log + "discard,120\n", platform), platform != "linux")
                self.assertTrue(qualify.smoke_passed(log + "present,120,3,0,4\n", platform))

    def test_discard_still_requires_complete_capture(self):
        log = "capture-start,1\nsubmit,120,2\ndiscard,120\n10s · 121 app render samples\n"
        for marker in ("capture-start,", "submit,120,", "10s · "):
            with self.subTest(marker=marker):
                self.assertFalse(qualify.smoke_passed(log.replace(marker, ""), "darwin"))
        self.assertFalse(qualify.smoke_passed(log + "capture-error,bad\n", "darwin"))

    def test_failure_shows_log_ends(self):
        head, tail = b"h" * 1024, b"t" * 2048
        with patch.object(qualify.subprocess, "run") as run, self.assertRaises(RuntimeError) as failure:
            run.return_value.stderr = head + b"omit" + tail
            qualify.smoke_test("app", "darwin", {"pass_fds": (42,)})
        self.assertEqual(run.call_args.kwargs["pass_fds"], (42,))
        self.assertIn(head.decode(), str(failure.exception))
        self.assertNotIn("omit", str(failure.exception))
        self.assertTrue(str(failure.exception).endswith(tail.decode()))

    def test_failed_process_keeps_stderr(self):
        for error in (qualify.subprocess.TimeoutExpired("app", 60, stderr=b"timed out"),
                      qualify.subprocess.CalledProcessError(1, "app", stderr=b"crashed")):
            with (self.subTest(error=error), patch.object(qualify.subprocess, "run", side_effect=error),
                  self.assertRaisesRegex(RuntimeError, error.stderr.decode())):
                qualify.smoke_test("app", "darwin", {})


def run_lock_parent():
    # The grandchild signals readiness and waits for EOF from the test.
    with qualify.qualification_directory(Path(sys.argv[1])) as child_options:
        qualify.subprocess.run(
            [sys.executable, "-B", "-c", "import sys; print('ready', flush=True); sys.stdin.read()"],
            stdin=sys.stdin, stdout=sys.stdout, check=True, **child_options)


class Provenance(unittest.TestCase):
    def test_archive_layout(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            archive = root / "cache/index/test-1.crate"
            archive.parent.mkdir(parents=True)
            package = {"name": "test", "version": "1", "source": "registry",
                       "manifest_path": root / "src/index/test-1/Cargo.toml"}

            def unpack(*members):
                with tarfile.open(archive, "w:gz") as tar:
                    for member in members:
                        tar.addfile(member)
                checksum = hashlib.sha256(archive.read_bytes()).hexdigest()
                qualify.extract(package, {"package": [dict(package, checksum=checksum)]}, root)

            unpack(tarfile.TarInfo("test-1/src/lib.rs"))
            original = root / "test/src/lib.rs"
            self.assertTrue(original.is_file())
            link = tarfile.TarInfo("test-1/link")
            link.type = tarfile.SYMTYPE
            link.linkname = "src/lib.rs"
            for member in (tarfile.TarInfo("test-1/../other"), tarfile.TarInfo("test-1/src/../other"),
                           tarfile.TarInfo(r"test-1/..\other"), tarfile.TarInfo("test-1/C:/other"),
                           tarfile.TarInfo("/test-1/file"), tarfile.TarInfo("other/file"), link):
                with self.subTest(member=member.name), self.assertRaisesRegex(ValueError, "invalid archive"):
                    unpack(tarfile.TarInfo("test-1/ok"), member)
                self.assertTrue(original.is_file())
            directory = tarfile.TarInfo("test-1/src")
            directory.type = tarfile.DIRTYPE
            for members in ((), (directory,)):
                with self.subTest(members=members), self.assertRaisesRegex(ValueError, "empty archive"):
                    unpack(*members)
                self.assertTrue(original.is_file())
            unpack(directory, tarfile.TarInfo("test-1/src/new.rs"))
            self.assertFalse(original.exists())
            self.assertTrue((root / "test/src/new.rs").is_file())

    def test_exchange_fallback(self):
        for platform, error in (("linux", errno.EINVAL), ("darwin", errno.ENOTSUP),
                                ("linux", errno.ENOSYS), ("linux", errno.EXDEV), ("linux", None)):
            with (self.subTest(platform=platform, error=error), tempfile.TemporaryDirectory() as d,
                  patch.object(sys, "platform", platform), patch.object(qualify.ctypes, "CDLL") as libc,
                  patch.object(qualify.ctypes, "get_errno", return_value=error)):
                if error is None:
                    libc.return_value = object()
                else:
                    libc.return_value.renameat2.return_value = -1
                    libc.return_value.renamex_np.return_value = -1
                root = Path(d)
                dest = root / "renderer"
                dest.mkdir()
                (dest / "old").touch()
                staged = root / ".aulora-stage-test/renderer"
                staged.mkdir(parents=True)
                (staged / "new").touch()
                qualify.install_tree(staged, dest)
                if error is not None:
                    if platform == "darwin":
                        libc.return_value.renamex_np.assert_called_once_with(os.fsencode(staged), os.fsencode(dest), 2)
                        libc.return_value.renameat2.assert_not_called()
                    else:
                        libc.return_value.renameat2.assert_called_once_with(
                            -100, os.fsencode(staged), -100, os.fsencode(dest), 2)
                        libc.return_value.renamex_np.assert_not_called()
                self.assertEqual(list(dest.iterdir()), [dest / "new"])
                self.assertFalse(list(root.glob(".aulora-old-*")))

    def test_exchange_permission_error_propagates(self):
        with (patch.object(sys, "platform", "linux"), patch.object(qualify.ctypes, "CDLL") as libc,
              patch.object(qualify.ctypes, "get_errno", return_value=errno.EACCES),
              self.assertRaises(PermissionError)):
            libc.return_value.renameat2.return_value = -1
            qualify.exchange_trees(Path("staged"), Path("dest"))

    def test_crashed_install_cleanup(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            dest = root / "gpui_renderer_wgpu"
            backup = root / ".aulora-old-gpui_renderer_wgpu-test"
            backup.mkdir()
            (backup / "old").touch()
            temp = root / ".aulora-stage-test"
            (temp / dest.name).mkdir(parents=True)
            (root / "gpui").mkdir()
            (root / "build.json").touch()
            with qualify.qualification_directory(root):
                self.assertFalse(backup.exists())
                self.assertFalse(temp.exists())
                self.assertTrue((root / "gpui").is_dir())
                self.assertTrue((root / "build.json").is_file())
                staged = root / ".aulora-stage-new" / dest.name
                staged.mkdir(parents=True)
                (staged / "new").touch()
                qualify.install_tree(staged, dest)
                self.assertTrue((dest / "new").is_file())

    def test_crash_after_exchange_preserves_installed_tree(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            name = "gpui_renderer_wgpu"
            staging = root / ".aulora-stage-interrupted"
            for base, data in ((root, b"patched"), (staging, b"old")):
                (base / name / "src").mkdir(parents=True)
                (base / name / "src/lib.rs").write_bytes(data)
            before = qualify.tree_hash(root, [name])
            with qualify.qualification_directory(root):
                self.assertFalse(staging.exists())
                self.assertEqual(qualify.tree_hash(root, [name]), before)

    def test_sweep_skips_files_and_unrelated_directories(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            files = [root / ".aulora-stage-file", root / ".aulora-old-file"]
            for path in files:
                path.write_bytes(b"keep")
            unrelated = root / "tmp12345678"
            unrelated.mkdir()
            with qualify.qualification_directory(root):
                self.assertTrue(unrelated.is_dir())
                for path in files:
                    self.assertEqual(path.read_bytes(), b"keep")

    def test_sweep_skips_directory_symlinks(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            dest = root / "gpui"
            dest.mkdir()
            links = [root / ".aulora-stage-link", root / ".aulora-old-link"]
            for link in links:
                try:
                    link.symlink_to(dest, target_is_directory=True)
                except OSError as error:
                    if getattr(error, "winerror", None) == 1314:
                        self.skipTest("Windows symlink privilege unavailable")
                    raise
            with patch.object(qualify, "remove_tree") as remove, qualify.qualification_directory(root):
                remove.assert_not_called()

    def test_locked_backup_after_install(self):
        with tempfile.TemporaryDirectory() as d:
            dest = Path(d) / "gpui"
            dest.mkdir()
            staged = Path(d) / ".aulora-stage-test/gpui"
            staged.mkdir(parents=True)
            (staged / "new").touch()
            errors = io.StringIO()
            with (patch.object(sys, "platform", "win32"), redirect_stderr(errors),
                  patch.object(qualify.shutil, "rmtree", side_effect=PermissionError("busy"))):
                qualify.install_tree(staged, dest)
            self.assertIn("busy", errors.getvalue())
            self.assertEqual(len(list(Path(d).glob(".aulora-old-*"))), 1)
            self.assertTrue((dest / "new").is_file())

    def test_concurrent_run_preserves_live_staging(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            with qualify.qualification_directory(root):
                staged = root / ".aulora-stage-test"
                staged.mkdir()
                with self.assertRaisesRegex(SystemExit, qualify.LOCK_BUSY), qualify.qualification_directory(root):
                    self.fail("second run acquired the lock")
                self.assertTrue(staged.is_dir())

    def test_lock_outlives_killed_parent(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            command = [sys.executable, "-B", "-c", "import qualification_capture as q; q.run_lock_parent()", d]
            pipe = qualify.subprocess.PIPE
            with qualify.subprocess.Popen(command, stdin=pipe, stdout=pipe) as parent:
                try:
                    self.assertEqual(parent.stdout.readline().strip(), b"ready")
                    parent.kill()
                    parent.wait(timeout=10)
                    with self.assertRaisesRegex(SystemExit, qualify.LOCK_BUSY), qualify.qualification_directory(root):
                        self.fail("second run acquired the child's lock")
                finally:
                    # Close stdin to release the child, then drain stdout to EOF.
                    parent.communicate(timeout=10)

            # The OS can close stdout just before closing the lock handle.
            deadline = time.monotonic() + 5
            while True:
                try:
                    with qualify.qualification_directory(root):
                        return
                except SystemExit:
                    if time.monotonic() >= deadline:
                        self.fail("lock still held after child exit")

    def test_windows_lock_inheritance_and_release(self):
        api = Mock()
        api.CreateFile.return_value = 42
        with (tempfile.TemporaryDirectory() as d, patch.object(sys, "platform", "win32"),
              patch.dict(sys.modules, {"_winapi": api}),
              patch.object(os, "set_handle_inheritable", create=True) as inherit,
              patch.object(qualify.subprocess, "STARTUPINFO", create=True) as startup):
            root = Path(d)
            with (self.assertRaisesRegex(PermissionError, "build failed"),
                  qualify.qualification_directory(root) as options):
                api.CreateFile.assert_called_once_with(
                    str(root / ".lock"), api.GENERIC_WRITE, 0, api.NULL, 4, 0, api.NULL)
                inherit.assert_called_once_with(42, True)
                startup.assert_called_once_with(lpAttributeList={"handle_list": [42]})
                self.assertEqual(options, {"startupinfo": startup.return_value})
                raise PermissionError("build failed")
            api.CloseHandle.assert_called_once_with(42)
            api.CreateFile.side_effect = PermissionError()
            with self.assertRaisesRegex(SystemExit, qualify.LOCK_BUSY), qualify.qualification_directory(root):
                self.fail("second run acquired the lock")
            api.CloseHandle.assert_called_once_with(42)

    def test_windows_install_failure_restores_previous_tree(self):
        with tempfile.TemporaryDirectory() as d:
            dest = Path(d) / "renderer"
            dest.mkdir()
            (dest / "lib.rs").write_bytes(b"original")
            with tempfile.TemporaryDirectory(dir=d) as temp:
                staged = Path(temp) / "renderer"
                staged.mkdir()
                with (patch.object(sys, "platform", "win32"),
                      patch.object(Path, "replace", side_effect=PermissionError("busy")),
                      self.assertRaisesRegex(PermissionError, "busy")):
                    qualify.install_tree(staged, dest)
            self.assertEqual((dest / "lib.rs").read_bytes(), b"original")

    def test_locked_archive(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            archive = root / "cache/index/test-1.crate"
            archive.parent.mkdir(parents=True)
            archive.write_bytes(b"corrupt")
            package = {"name": "test", "version": "1", "source": "registry",
                       "manifest_path": root / "src/index/test-1/Cargo.toml"}
            with self.assertRaisesRegex(ValueError, "differs from Cargo.lock"):
                qualify.extract(package, {"package": [dict(package, checksum="wrong")]}, root)

    def test_record_checks_all_inputs(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d) / "target/qualification"
            fresh = root / "fresh"
            binary = root / "release/app"
            binary.parent.mkdir(parents=True)
            for base in (root, fresh):
                (base / "renderer").mkdir(parents=True)
                (base / "renderer/lib.rs").write_bytes(b"patched")
            binary.write_bytes(b"exe")
            (root / "app").write_bytes(b"exe")
            hashes = dict(pristine_sha256="original", patch_sha256="patch", source_revision="a" * 40)
            record = dict(hashes, executable_sha256=hashlib.sha256(b"exe").hexdigest())

            manifest = Path(d) / "owner.json"
            manifest.write_text(json.dumps(record))

            def verify(expected):
                (root / "build.json").write_text(json.dumps(expected))
                return qualify.verify_record(root, fresh, ["renderer"], hashes.copy(), binary, manifest)

            self.assertEqual(json.loads(verify(record)), record)
            for field in record:
                with self.assertRaisesRegex(ValueError, "build.json"):
                    verify({**record, field: "forged"})
            binary.write_bytes(b"changed")
            with self.assertRaisesRegex(ValueError, "binary changed"):
                verify(dict(record, executable_sha256=hashlib.sha256(b"changed").hexdigest()))
            (root / "app").write_bytes(b"changed")
            with self.assertRaisesRegex(ValueError, "manifest"):
                verify(dict(record, executable_sha256=hashlib.sha256(b"changed").hexdigest()))
            hashes["source_revision"] = "b" * 40
            binary.write_bytes(b"exe")
            (root / "app").write_bytes(b"exe")
            with self.assertRaisesRegex(ValueError, "manifest"):
                verify(dict(record, source_revision=hashes["source_revision"]))
            (root / "renderer/lib.rs").write_bytes(b"changed")
            with self.assertRaisesRegex(ValueError, "tree changed"):
                verify(record)

    def test_native_build_and_record(self):
        with tempfile.TemporaryDirectory() as d:
            target = Path(d) / "target"
            run = Path(d) / "run"
            run.mkdir()
            manifest = Path(d) / "owner.json"
            binary = target / "release" / ("aulora-desktop.exe" if sys.platform == "win32" else "aulora-desktop")
            binary.parent.mkdir(parents=True)
            binary.write_bytes(b"release")

            def prepare(metadata, root, platform, check):
                renderer = root / "renderer"
                renderer.mkdir()
                (renderer / "lib.rs").write_bytes(b"patched")
                return ["renderer"], renderer, [], dict(pristine_sha256="original", patch_sha256="patch")

            argv = ["qualify.py", "--manifest", str(manifest)]
            with (patch.object(sys, "argv", argv), redirect_stdout(io.StringIO()),
                  patch.object(qualify, "source_revision", return_value="a" * 40) as revision,
                  patch.object(qualify, "prepare", side_effect=prepare),
                  patch.object(qualify.subprocess, "check_output", return_value=json.dumps({"target_directory": str(target)})),
                  patch.object(qualify.subprocess, "run") as cargo):
                qualify.run()
                self.assertIn("startupinfo" if sys.platform == "win32" else "pass_fds", cargo.call_args.kwargs)
                self.assertEqual(json.loads(manifest.read_bytes())["source_revision"], "a" * 40)
                argv.extend(["--record", str(run)])
                qualify.run()
                self.assertEqual((run / "build.json").read_bytes(), manifest.read_bytes())
                revision.return_value = "b" * 40
                with self.assertRaisesRegex(ValueError, "build.json"):
                    qualify.run()

    def test_manifest_location(self):
        target = Path("target")
        with self.assertRaisesRegex(ValueError, "outside target"):
            qualify.external_path(target / "release/../owner.json", target)
