import hashlib
import io
import json
import sys
import tempfile
import unittest
from contextlib import redirect_stdout
from pathlib import Path
from unittest.mock import Mock, patch

import qualify


def artifact(binary, fresh=True, kind="bin"):
    message = {"reason": "compiler-artifact", "fresh": fresh,
               "target": {"name": "aulora-desktop", "kind": [kind]},
               "executable": str(binary) if binary else None}
    return (json.dumps(message) + "\n").encode()


class CargoArtifacts(unittest.TestCase):
    def test_requires_one_bin_executable(self):
        valid = artifact("app")
        for output in (b"", artifact(None), artifact("app", kind="example"), valid * 2,
                       valid + artifact(None)):
            with (self.subTest(output=output), patch.object(qualify, "run_native", return_value=Mock(stdout=output)),
                  self.assertRaisesRegex(ValueError, "exactly one")):
                qualify.cargo_artifact(["cargo", "build"])

    def test_rebuild_or_replacement_invalidates_copy(self):
        with tempfile.TemporaryDirectory() as d:
            binary = Path(d) / "app"
            stage = Path(d) / "stage"
            stage.mkdir()
            other = Path(d) / "other"
            other.write_bytes(b"release")

            def builds(path, fresh, data):
                yield Mock(stdout=artifact(binary))
                binary.write_bytes(data)
                yield Mock(stdout=artifact(path, fresh))

            for path, fresh, data in ((binary, False, b"release"), (binary, True, b"changed"),
                                      (other, True, b"release"), (binary, None, b"release")):
                binary.write_bytes(b"release")
                with (self.subTest(path=path, fresh=fresh, data=data),
                      patch.object(qualify, "run_native", side_effect=builds(path, fresh, data)),
                      self.assertRaisesRegex(ValueError, "binary changed")):
                    qualify.copy_artifact(["cargo", "build"], stage)

    def test_copy_mismatch(self):
        with tempfile.TemporaryDirectory() as d:
            binary = Path(d) / "app"
            binary.write_bytes(b"release")
            stage = Path(d) / "stage"
            stage.mkdir()
            with (patch.object(qualify, "run_native", return_value=Mock(stdout=artifact(binary))),
                  patch.object(qualify.shutil, "copyfile", side_effect=lambda src, dst, **kw: dst.write_bytes(b"short")),
                  self.assertRaisesRegex(ValueError, "binary changed")):
                qualify.copy_artifact(["cargo", "build"], stage)


def prepare(metadata, root, platform, check):
    name = "gpui_renderer_wgpu"
    (root / name).mkdir()
    (root / name / "lib.rs").write_bytes(b"patched")
    digest = qualify.tree_hash(root, [name])
    return [name], [], {"pristine_sha256": "original", "patch_sha256": "patch",
                        "patched_sha256": digest, "renderer_path": f"{name}-{digest}/{name}"}


class NativeRelease(unittest.TestCase):
    def setUp(self):
        directory = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        target = directory / "target"
        self.root = target / "qualification"
        self.run_dir = directory / "run"
        self.run_dir.mkdir()
        self.manifest = directory / "owner.json"
        exe = "aulora-desktop.exe" if sys.platform == "win32" else "aulora-desktop"
        self.binary = target / "x86_64-unknown-linux-gnu" / "release" / exe
        self.binary.parent.mkdir(parents=True)
        self.binary.write_bytes(b"release")
        (target / "release").mkdir()
        (target / "release" / exe).write_bytes(b"stale")
        self.saved = self.root / exe
        self.report = b"build,debug_assertions=0\n"
        self.writes = []
        open_path = Path.open

        def checked_open(path, mode="r", *args, **kwargs):
            if path.suffix == ".json" and mode in ("wb", "xb"):
                self.check_locked()
                self.writes.append(path)
            return open_path(path, mode, *args, **kwargs)

        self.enterContext(redirect_stdout(io.StringIO()))
        self.revision = self.enterContext(patch.object(qualify, "source_revision", return_value="a" * 40))
        self.enterContext(patch.object(qualify, "prepare", side_effect=prepare))
        self.enterContext(patch.object(qualify.subprocess, "check_output",
                                       return_value=json.dumps({"target_directory": str(target)})))
        self.enterContext(patch.object(Path, "open", checked_open))
        self.native = self.enterContext(patch.object(qualify, "run_native", side_effect=self.launch))
        self.invoke()

    def check_locked(self):
        with self.assertRaisesRegex(SystemExit, qualify.LOCK_BUSY), qualify.qualification_directory(self.root):
            self.fail("second run acquired the lock")

    def launch(self, command, **options):
        self.check_locked()
        if command[0] == "cargo":
            self.assertIn("--message-format=json-render-diagnostics", command)
            return Mock(stdout=artifact(None, kind="lib") + artifact(self.binary) + b'{"reason":"build-finished"}\n')
        return Mock(stdout=self.report)

    def invoke(self, *args):
        with patch.object(sys, "argv", ["qualify.py", "--manifest", str(self.manifest), *args]):
            qualify.run()

    def test_build_and_record_from_configured_target(self):
        record = json.loads(self.manifest.read_bytes())
        renderer = self.root / record["renderer_path"]
        first, second, info = self.native.call_args_list
        self.assertEqual(first, second)
        self.assertIn("paths=" + json.dumps([str(renderer)]), first.args[0])
        self.assertNotEqual(info.args[0][0], self.binary)
        self.assertEqual(record["source_revision"], "a" * 40)
        self.assertEqual(record["executable_sha256"], hashlib.sha256(b"release").hexdigest())
        self.binary.write_bytes(b"overwritten")
        self.invoke("--record", str(self.run_dir))
        self.assertEqual(self.native.call_args.args[0], [self.saved, "--build-info"])
        self.assertEqual((self.run_dir / "build.json").read_bytes(), self.manifest.read_bytes())
        self.assertEqual(self.writes, [self.root / "build.json", self.manifest, self.run_dir / "build.json"])
        self.binary.unlink()
        for mode in ("calibrate", "trace"):
            self.native.reset_mock()
            self.invoke("--capture", mode)
            self.native.assert_called_once()
            self.assertEqual(self.native.call_args.args[0], [self.saved, "--" + mode])

    def test_record_rejects_debug_or_missing_build_report(self):
        for report in (b"build,debug_assertions=1\n", b"", self.report * 2):
            self.report = report
            with self.subTest(report=report), self.assertRaisesRegex(ValueError, "debug_assertions=0"):
                self.invoke("--record", str(self.run_dir))
            self.assertFalse((self.run_dir / "build.json").exists())

    def test_capture_rechecks_copy_immediately_before_launch(self):
        verify = qualify.verify_record

        def replace(*args):
            record = verify(*args)
            self.saved.write_bytes(b"swapped")
            return record

        self.native.reset_mock()
        with (patch.object(qualify, "verify_record", side_effect=replace),
              self.assertRaisesRegex(ValueError, "binary changed")):
            self.invoke("--capture", "trace")
        self.native.assert_not_called()

    def test_record_rejects_changed_revision_or_tree(self):
        renderer = self.root / json.loads(self.manifest.read_bytes())["renderer_path"]
        self.revision.return_value = "b" * 40
        with self.assertRaisesRegex(ValueError, "build.json"):
            self.invoke("--record", str(self.run_dir))
        self.revision.return_value = "a" * 40
        (renderer / "lib.rs").write_bytes(b"altered")
        with self.assertRaisesRegex(ValueError, "tree changed"):
            self.invoke("--record", str(self.run_dir))
        renderer.parent.rename(self.root / "unreferenced")
        with self.assertRaisesRegex(ValueError, "missing"):
            self.invoke("--record", str(self.run_dir))
        self.assertFalse(renderer.exists())
