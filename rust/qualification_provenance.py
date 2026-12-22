import hashlib
import io
import json
import os
import sys
import tarfile
import tempfile
import unittest
from contextlib import redirect_stderr
from pathlib import Path
from unittest.mock import Mock, patch

import qualification_inputs
import qualify


def publish_fixture(root, data):
    name = "gpui_renderer_wgpu"
    with qualify.qualification_directory(root), tempfile.TemporaryDirectory(dir=root, prefix=qualify.STAGE_PREFIX) as tmp:
        staged = Path(tmp) / "tree"
        (staged / name).mkdir(parents=True)
        (staged / name / "lib.rs").write_bytes(data)
        return qualify.publish_tree(root, staged, [name], qualify.tree_hash(staged, [name]))


def link_directory(link, dest):
    try:
        link.symlink_to(dest, target_is_directory=True)
    except OSError as error:
        if getattr(error, "winerror", None) == 1314:
            raise unittest.SkipTest("Windows symlink privilege unavailable") from error
        raise


class Provenance(unittest.TestCase):
    def test_inputs_are_bound_to_git_and_working_bytes(self):
        commit = "b" * 40
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            pin = root / qualification_inputs.PIN
            pin.parent.mkdir(parents=True)
            fixture = root / "controls.txt"
            fixture.write_bytes(b"initial\n")
            with (patch.object(qualification_inputs, "ROOT", root),
                  patch.object(qualification_inputs, "INPUTS", ("controls.txt",)),
                  patch.object(qualification_inputs, "git") as git):
                git.return_value = "initial\n"
                record = qualification_inputs.manifest(commit)
                git.assert_called_once_with("show", f"{commit}:rust/controls.txt")
                pin.write_bytes(record.encode())
                git.side_effect = [record, "initial\n", "", record, record, "initial\n"]
                self.assertEqual(qualification_inputs.verify_inputs(), commit)
                pin.write_bytes(record.replace(commit, "c" * 40).encode())
                with self.assertRaisesRegex(ValueError, "inputs.txt"):
                    qualification_inputs.verify_inputs()
                pin.write_bytes(record.encode())
                fixture.write_bytes(b"initial\r\n")
                with self.assertRaisesRegex(ValueError, "controls.txt"):
                    qualification_inputs.verify_inputs()

    def test_untracked_helpers_are_outside_the_pin(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            for name in ("helper.py", "crates/ui-gpui/examples/extra.rs", "crates/ui-gpui/src/trace/local.rs"):
                path = root / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.touch()
            for name in qualification_inputs.INPUTS:
                path = root / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.touch()
            with (patch.object(qualification_inputs, "ROOT", root),
                  patch.object(qualification_inputs, "git", return_value="")):
                record = qualification_inputs.manifest("a" * 40)
                self.assertEqual(len(record.splitlines()), len(qualification_inputs.INPUTS) + 1)
                self.assertNotIn("helper.py", record)
                self.assertNotIn("extra.rs", record)
                self.assertNotIn("local.rs", record)

    def test_missing_working_input_is_named(self):
        with (tempfile.TemporaryDirectory() as directory,
              patch.object(qualification_inputs, "ROOT", Path(directory)),
              patch.object(qualification_inputs, "git", return_value=""),
              self.assertRaisesRegex(ValueError, "missing qualification input: .*controls.txt")):
            qualification_inputs.manifest("a" * 40)

    def test_pin_path_changes_are_reported(self):
        with (patch.object(qualification_inputs, "INPUTS", ("controls.txt",)),
              patch.object(qualification_inputs, "git", return_value="commit=old\nhash  extra.txt\n"),
              self.assertRaisesRegex(ValueError, "Missing: .*controls.txt.*Extra: .*extra.txt")):
            qualification_inputs.verify_inputs()

    def test_gpui_report_tracks_build_sources_and_inputs(self):
        build, inputs = "a" * 40, "b" * 40
        report = f"Build commit {build}\nInputs commit {inputs}\n"
        with (patch.object(qualification_inputs, "working_bytes", return_value=report.encode()),
              patch.object(qualification_inputs, "git") as git):
            git.side_effect = [report, "", "", ""]
            qualification_inputs.verify_gpui(inputs)
            git.assert_any_call("diff", "--name-only", build, "--", *qualification_inputs.BUILD_PATHS)
            git.assert_called_with("ls-files", "--others", "--exclude-standard", "--", *qualification_inputs.BUILD_PATHS)
            for tracked, untracked in [("rust/crates/ui-gpui/src/document.rs", ""), ("", "apps/new.rs")]:
                git.side_effect = [report, "", tracked, untracked]
                with self.subTest(path=tracked or untracked):
                    with self.assertRaisesRegex(ValueError, "stale gpui.txt") as error:
                        qualification_inputs.verify_gpui(inputs)
                    self.assertIn(tracked or untracked, str(error.exception))
            git.side_effect = [report]
            with self.assertRaisesRegex(ValueError, "stale gpui.txt.*inputs commit"):
                qualification_inputs.verify_gpui("c" * 40)

    def test_gpui_report_must_match_head_even_when_working_copy_looks_current(self):
        inputs = "b" * 40
        report = f"Build commit {'a' * 40}\nInputs commit {inputs}\n"
        with (patch.object(qualification_inputs, "working_bytes", return_value=report.encode()),
              patch.object(qualification_inputs, "git", return_value=report + "committed notes\n") as git):
            with self.assertRaisesRegex(ValueError, "stale gpui.txt.*HEAD"):
                qualification_inputs.verify_gpui(inputs)
            git.assert_called_once_with("show", "HEAD:rust/evidence/m0a/gpui.txt")

    def test_minimum_python_version(self):
        with patch.object(sys, "version_info", (3, 11)), self.assertRaisesRegex(SystemExit, "Python 3.12"):
            qualify.run()
        with (patch.object(sys, "platform", "win32"), patch.object(sys, "version_info", (3, 12, 3)),
              self.assertRaisesRegex(SystemExit, "Python 3.12.4")):
            qualify.run()
        for platform, version in (("win32", (3, 12, 4)), ("linux", (3, 12, 0))):
            with (self.subTest(platform=platform), patch.object(sys, "platform", platform),
                  patch.object(sys, "version_info", version), patch.object(sys, "argv", ["qualify.py", "--check"]),
                  patch.object(qualify, "run_in_workspace") as run):
                qualify.run()
                run.assert_called_once()

    def test_reuse_and_tampering(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            renderer = publish_fixture(root, b"original")
            source = renderer / "lib.rs"
            before = renderer.parent.stat()
            file_before = source.stat()
            with source.open("rb") as reader:
                self.assertEqual(publish_fixture(root, b"original"), renderer)
                self.assertTrue(os.path.samestat(before, renderer.parent.stat()))
                self.assertTrue(os.path.samestat(file_before, source.stat()))
                self.assertEqual(reader.read(), b"original")
                self.assertEqual(source.read_bytes(), b"original")
            self.assertFalse(list(root.glob(".aulora-stage-*")))
            source.write_bytes(b"tampered")
            with self.assertRaisesRegex(ValueError, "tree changed"):
                publish_fixture(root, b"original")
            self.assertEqual(source.read_bytes(), b"tampered")

    def test_publish_preserves_empty_destination(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            dest = publish_fixture(root, b"patched").parent
            dest.rename(root / "original")
            dest.mkdir()
            before = dest.stat()
            with self.assertRaisesRegex(ValueError, "unexpected renderer tree"):
                publish_fixture(root, b"patched")
            self.assertTrue(os.path.samestat(before, dest.stat()))
            self.assertFalse(list(dest.iterdir()))

    def test_publish_preserves_linked_destination(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            dest = publish_fixture(root, b"patched").parent
            original = dest.rename(root / "original")
            link_directory(dest, original)
            with self.assertRaisesRegex(ValueError, "unexpected renderer tree"):
                publish_fixture(root, b"patched")
            self.assertTrue(dest.is_symlink())
            self.assertTrue(dest.samefile(original))
            self.assertEqual((original / "gpui_renderer_wgpu/lib.rs").read_bytes(), b"patched")

    def test_reader_survives_new_publication(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            first = publish_fixture(root, b"first")
            with (first / "lib.rs").open("rb") as reader:
                second = publish_fixture(root, b"second")
                self.assertNotEqual(first, second)
                self.assertEqual(reader.read(), b"first")
                self.assertEqual((first / "lib.rs").read_bytes(), b"first")
                self.assertEqual((second / "lib.rs").read_bytes(), b"second")
            with qualify.qualification_directory(root):
                self.assertTrue(first.exists())
                qualify.prune(root, None)
                self.assertFalse(first.exists())

    def test_prune_keeps_checkout_and_manifests(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d) / "qualification"
            obsolete = publish_fixture(root, b"obsolete")
            local = publish_fixture(root, b"local")
            owner = publish_fixture(root, b"owner")
            manifest = Path(d) / "owner.json"
            for path, renderer in ((root / "build.json", local), (manifest, owner)):
                path.write_text(json.dumps({"renderer_path": renderer.relative_to(root).as_posix()}))
            current = publish_fixture(root, b"checkout")
            digest = qualify.tree_hash(current.parent, [current.name])
            lookalike = root / ("gpui_renderer_wgpu-" + "b" * 64)
            keep = [lookalike, root / "gpui", root / ("other-" + "b" * 64),
                    root / (obsolete.parent.name + "-old"), root / ("gpui_renderer_wgpu-" + "a" * 63)]
            for path in keep:
                path.mkdir()
            with (redirect_stderr(io.StringIO()) as warnings,
                  patch.dict(qualify.EXPECTED, {current.name: ("original", "patch", digest)}),
                  patch.object(sys, "argv", ["qualify.py", "--prune", "--manifest", str(manifest)]),
                  patch.object(qualify, "run_cargo", return_value=Mock(stdout=json.dumps({"target_directory": d})))):
                qualify.run()
            self.assertIn(str(lookalike), warnings.getvalue())
            self.assertFalse(obsolete.exists())
            for path in [local, owner, current, *keep]:
                self.assertTrue(path.is_dir(), path)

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

    def test_crashed_install_cleanup(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            dest = root / "gpui_renderer_wgpu"
            backup = root / ".aulora-old-a0_b1234"
            target = root / ".aulora-target-a0_b1234"
            target.mkdir()
            backup.mkdir()
            (backup / "old").touch()
            temp = root / ".aulora-stage-a0_b1234"
            (temp / dest.name).mkdir(parents=True)
            (root / "gpui").mkdir()
            (root / "build.json").touch()
            with qualify.qualification_directory(root):
                self.assertFalse(target.exists())
                self.assertFalse(backup.exists())
                self.assertFalse(temp.exists())
                self.assertTrue((root / "gpui").is_dir())
                self.assertTrue((root / "build.json").is_file())

    def test_sweep_skips_files_and_unrelated_directories(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            files = [root / ".aulora-stage-file1234", root / ".aulora-old-file1234"]
            for path in files:
                path.write_bytes(b"keep")
            unrelated = [root / name for name in (
                "tmp12345678", ".aulora-target-12345678-extra", "gpui.tmp12345678.old", ".aulora-stage-notes",
                ".aulora-old-123456789", ".aulora-stage-1234567A", ".aulora-old-1234-678")]
            for path in unrelated:
                path.mkdir()
            with qualify.qualification_directory(root):
                for path in unrelated:
                    self.assertTrue(path.is_dir(), path)
                for path in files:
                    self.assertEqual(path.read_bytes(), b"keep")

    def test_linked_root_refused_before_cleanup_or_prune(self):
        with tempfile.TemporaryDirectory() as d:
            target = Path(d) / "target"
            target.mkdir()
            outside = Path(d) / "outside"
            renderer = publish_fixture(outside, b"keep")
            stage = outside / ".aulora-stage-a0_b1234"
            stage.mkdir()
            link_directory(target / "qualification", outside)
            metadata = json.dumps({"target_directory": str(target)})
            with (patch.object(sys, "argv", ["qualify.py", "--prune"]),
                  patch.object(qualify, "run_cargo", return_value=Mock(stdout=metadata)),
                  self.assertRaisesRegex(ValueError, "linked qualification directory")):
                qualify.run()
            self.assertTrue(stage.is_dir())
            self.assertTrue(renderer.is_dir())

    def test_linked_target_refused_before_creating_root(self):
        with tempfile.TemporaryDirectory() as d:
            outside = Path(d) / "outside"
            outside.mkdir()
            target = Path(d) / "target"
            link_directory(target, outside)
            with (self.assertRaisesRegex(ValueError, "CARGO_TARGET_DIR"),
                  qualify.qualification_directory(target / "qualification")):
                self.fail("accepted a linked target")
            self.assertFalse(list(outside.iterdir()))

    def test_sweep_skips_directory_symlinks(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            dest = root / "gpui"
            dest.mkdir()
            links = [root / ".aulora-target-link1234", root / ".aulora-stage-link1234", root / ".aulora-old-link1234",
                     root / ("gpui_renderer_wgpu-" + "a" * 64)]
            for link in links:
                link_directory(link, dest)
            with patch.object(qualify, "remove_tree") as remove, qualify.qualification_directory(root):
                remove.assert_not_called()
                qualify.prune(root, None)
                self.assertTrue(all(link.is_symlink() for link in links))

    def test_concurrent_run_preserves_live_staging(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            with qualify.qualification_directory(root):
                staged = root / ".aulora-stage-a0_b1234"
                staged.mkdir()
                with self.assertRaisesRegex(SystemExit, qualify.LOCK_BUSY), qualify.qualification_directory(root):
                    self.fail("second run acquired the lock")
                self.assertTrue(staged.is_dir())

    def test_windows_exclusive_lock(self):
        api = Mock()
        api.CreateFile.return_value = 42
        with self.assertRaisesRegex(PermissionError, "build failed"), qualify.windows_lock("lock", api):
            api.CreateFile.assert_called_once_with("lock", api.GENERIC_WRITE, 0, api.NULL, 4, 0, api.NULL)
            raise PermissionError("build failed")
        api.CloseHandle.assert_called_once_with(42)
        for code in (32, 33, 5, 3, None):
            error = PermissionError("access denied") if code == 5 else OSError("open failed")
            error.winerror = code
            api.CreateFile.side_effect = error
            expected = SystemExit if code in (32, 33) else type(error)
            with self.subTest(code=code), self.assertRaises(expected) as raised, qualify.windows_lock("lock", api):
                self.fail("unexpected lock acquisition")
            if expected is SystemExit:
                self.assertEqual(str(raised.exception), qualify.LOCK_BUSY)
            else:
                self.assertIs(raised.exception, error)
        api.CloseHandle.assert_called_once_with(42)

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
            binary = root / "app"
            renderer = publish_fixture(root, b"patched")
            binary.write_bytes(b"exe")
            hashes = {"pristine_sha256": "original", "patch_sha256": "patch", "source_revision": "a" * 40,
                      "renderer_path": renderer.relative_to(root).as_posix(),
                      "patched_sha256": qualify.tree_hash(renderer.parent, [renderer.name])}
            record = dict(hashes, executable_sha256=hashlib.sha256(b"exe").hexdigest())

            manifest = Path(d) / "owner.json"
            manifest.write_text(json.dumps(record))

            def verify(expected):
                (root / "build.json").write_text(json.dumps(expected))
                return qualify.verify_record(root, [renderer.name], hashes.copy(), binary, manifest)

            self.assertEqual(json.loads(verify(record)), record)
            for field in record:
                with self.assertRaisesRegex(ValueError, "build.json"):
                    verify({**record, field: "forged"})
            binary.write_bytes(b"changed")
            with self.assertRaisesRegex(ValueError, "build.json"):
                verify(record)
            with self.assertRaisesRegex(ValueError, "manifest"):
                verify(dict(record, executable_sha256=hashlib.sha256(b"changed").hexdigest()))
            hashes["source_revision"] = "b" * 40
            binary.write_bytes(b"exe")
            with self.assertRaisesRegex(ValueError, "manifest"):
                verify(dict(record, source_revision=hashes["source_revision"]))
            hashes["source_revision"] = record["source_revision"]
            (renderer / "lib.rs").write_bytes(b"changed")
            with self.assertRaisesRegex(ValueError, "tree changed"):
                verify(record)

    def test_manifest_location(self):
        target = Path("target")
        with self.assertRaisesRegex(ValueError, "outside target"):
            qualify.external_path(target / "release/../owner.json", target)
