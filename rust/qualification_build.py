import hashlib
import io
import json
import os
import sys
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from functools import partial
from pathlib import Path
from unittest.mock import Mock, patch

import qualify
from qualification_compiler import ReleaseCompiler


def cargo_fixture(root):
    (root / "src").mkdir()
    (root / "src/main.rs").write_text("fn main() { gpui::run() }")
    (root / "dep/src").mkdir(parents=True)
    (root / "dep/src/lib.rs").write_text(
        'pub fn run() { println!("build,debug_assertions={}", cfg!(debug_assertions) as u8) }')
    package = '[package]\nname="gpui"\nversion="1.0.0"\nedition="2024"\n'
    (root / "dep/Cargo.toml").write_text(package)
    manifest = root / "Cargo.toml"
    manifest.write_text(package.replace("gpui", "aulora-desktop") +
                        '[dependencies]\ngpui={path="dep"}\n[profile.release]\ndebug-assertions=true\n')
    return ["cargo", "build", "--offline", "--release", "--message-format=json",
            "--manifest-path", str(manifest)]


def selective_shim(root, compiler):
    source = root / "shim.rs"
    source.write_text("""
fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let mut rustc = std::process::Command::new(std::env::var_os("REAL_RUSTC").unwrap());
    rustc.args(&args);
    if args.windows(2).any(|pair| pair == ["--crate-name", "gpui"]) {
        rustc.arg("-Cdebug-assertions=on");
    }
    std::process::exit(rustc.status().unwrap().code().unwrap_or(1));
}
""")
    shim = root / ("shim.exe" if sys.platform == "win32" else "shim")
    qualify.run_native([compiler.path, source, "-o", shim])
    return str(shim)


def artifact(binary, kind="bin", debug=False):
    message = {"reason": "compiler-artifact", "profile": {"debug_assertions": debug},
               "target": {"name": "aulora-desktop", "kind": [kind]},
               "executable": str(binary) if binary else None}
    return (json.dumps(message) + "\n").encode()


class CargoArtifacts(unittest.TestCase):
    def test_wrong_or_missing_compiler_release(self):
        path = str(Path.cwd() / "rustc")
        for report in ("", "rustc 1.0.0\nrelease: 1.0.0", "rustc 1.100.0 (test)\nrelease: 1.99.0"):
            with (self.subTest(report=report),
                  patch.object(qualify, "run_native", side_effect=[Mock(stdout=path), Mock(stdout=report)]),
                  self.assertRaisesRegex(ValueError, "expected pinned rustc")):
                qualify.pinned_rustc(qualify.run_native)

    def test_requires_one_bin_executable(self):
        valid = artifact("app")
        for output in (b"", artifact(None), artifact("app", kind="example"), valid * 2,
                       valid + artifact(None)):
            with (self.subTest(output=output), patch.object(qualify, "run_native", return_value=Mock(stdout=output)),
                  self.assertRaisesRegex(ValueError, "exactly one")):
                qualify.cargo_artifact(["cargo", "build"])

    def test_all_units_require_disabled_assertions(self):
        for debug in (True, None, 0):
            output = artifact("app") + artifact(None, kind="lib", debug=debug)
            with (self.subTest(debug=debug), patch.object(qualify, "run_native", return_value=Mock(stdout=output)),
                  self.assertRaisesRegex(ValueError, "debug_assertions=false")):
                qualify.cargo_artifact(["cargo", "build"], native_release=True)

    def test_external_executable_rejected(self):
        with tempfile.TemporaryDirectory() as d:
            stage = Path(d) / "stage"
            stage.mkdir()
            binary = Path(d) / "app"
            binary.write_bytes(b"stale")
            with (patch.object(qualify, "run_native", return_value=Mock(stdout=artifact(binary))),
                  self.assertRaisesRegex(ValueError, "outside isolated")):
                qualify.copy_release(["cargo", "build"], stage, ReleaseCompiler("rustc", "test"))
            self.assertEqual(set(Path(d).iterdir()), {stage, binary})

    def test_cargo_overrides_and_wrappers(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d).resolve()
            stage = root / "stage"
            stage.mkdir()
            command = cargo_fixture(root)
            config = root / "config.toml"
            settings = ('[profile.release.package."*"]\ndebug-assertions=true\n'
                        '[build]\nrustc-wrapper="missing-wrapper"\nrustc-workspace-wrapper="missing-wrapper"\n'
                        f'build-dir={json.dumps(str(root / "shared"))}\n')
            compiler = qualify.pinned_rustc(qualify.run_native)
            shim = selective_shim(root, compiler)
            env = {"CARGO_HOME": str(root), "RUSTC_WRAPPER": "missing-wrapper",
                   "RUSTC_WORKSPACE_WRAPPER": "missing-wrapper",
                   "CARGO_BUILD_RUSTC_WRAPPER": "missing-wrapper",
                   "CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER": "missing-wrapper",
                   "CARGO_PROFILE_RELEASE_PACKAGE_GPUI_DEBUG_ASSERTIONS": "true"}
            with patch.dict(os.environ, env, REAL_RUSTC=compiler.path):
                self.assertEqual(set(qualify.release_environment()).intersection(env), {"CARGO_HOME"})
                for overrides, extra in (
                    ({"RUSTC": shim}, ""),
                    ({"CARGO_BUILD_RUSTC": shim}, ""),
                    ({}, f"rustc={json.dumps(shim)}\n"),
                ):
                    with self.subTest(overrides=overrides), patch.dict(os.environ, overrides):
                        config.write_text(settings + extra)
                        self.assertTrue(qualify.release_environment().keys().isdisjoint(overrides))
                        saved, digest = qualify.copy_release(command, stage, compiler)
                        qualify.check_build_info(saved, digest)
                        self.assertFalse((root / "shared").exists())
                config.write_text(settings + '[unstable]\nprofile-rustflags=true\n'
                                  '[profile.release.package.gpui]\nrustflags=["-Cdebug-assertions=on"]\n')
                capture = partial(qualify.run_native, stderr=qualify.subprocess.PIPE)
                with (patch.dict(os.environ, RUSTC_BOOTSTRAP="1"), patch.object(qualify, "run_native", capture),
                      self.assertRaises(qualify.subprocess.CalledProcessError) as failure):
                    self.assertNotIn("RUSTC_BOOTSTRAP", qualify.release_environment())
                    qualify.copy_release(command, stage, compiler)
                self.assertIn(b"profile-rustflags", failure.exception.stderr)
                config.write_text(settings + '[profile.release.package.gpui]\ndebug-assertions=true\n')
                with self.assertRaisesRegex(ValueError, "debug_assertions=false for gpui"):
                    qualify.copy_release(command, stage, compiler)
                config.write_text(settings)
                self.check_host_flags(command, stage, compiler)

    def check_host_flags(self, command, stage, compiler):
        host = qualify.run_native([compiler.path, "--print", "host-tuple"], capture_output=True, text=True)
        key = "CARGO_TARGET_" + host.stdout.strip().upper().replace("-", "_") + "_RUSTFLAGS"
        with patch.dict(os.environ, {key: "-Cdebug-assertions=on"}):
            with self.assertRaisesRegex(ValueError, key):
                qualify.check_release_environment()
            saved, digest = qualify.copy_release(command, stage, compiler)
            with self.assertRaisesRegex(ValueError, "debug_assertions=0"):
                qualify.check_build_info(saved, digest)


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
        self.targets = []
        (target / "release").mkdir(parents=True)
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
        self.compiler = ReleaseCompiler(str(directory / "pinned rustc"), "rustc 1.100.0 (test)")
        self.enterContext(patch.object(qualify, "pinned_rustc", return_value=self.compiler))
        self.metadata = self.enterContext(patch.object(qualify.subprocess, "check_output",
                                                       return_value=json.dumps({"target_directory": str(target)})))
        self.enterContext(patch.object(Path, "open", checked_open))
        self.native = self.enterContext(patch.object(qualify, "run_native", side_effect=self.launch))

    def check_locked(self):
        with self.assertRaisesRegex(SystemExit, qualify.LOCK_BUSY), qualify.qualification_directory(self.root):
            self.fail("second run acquired the lock")

    def launch(self, command, **options):
        self.check_locked()
        if command[0] == "cargo":
            self.assertIn("--message-format=json-render-diagnostics", command)
            target = Path(command[command.index("--target-dir") + 1])
            self.assertEqual(target.parent, self.root)
            self.assertEqual(list(target.iterdir()), [])
            self.targets.append(target)
            binary = target / "x86_64-unknown-linux-gnu" / "release" / self.saved.name
            binary.parent.mkdir(parents=True)
            binary.write_bytes(b"release")
            binary.chmod(0o755)
            return Mock(stdout=artifact(None, kind="lib") + artifact(binary) + b'{"reason":"build-finished"}\n')
        private = command[0]
        self.assertNotEqual(private, self.saved)
        self.assertEqual(private.name, self.saved.name)
        self.assertEqual(private.read_bytes(), b"release")
        if sys.platform != "win32":
            self.assertEqual(private.parent.stat().st_mode & 0o777, 0o700)
            self.assertTrue(os.access(private, os.X_OK))
        return Mock(stdout=self.report)

    def invoke(self, *args):
        with patch.object(sys, "argv", ["qualify.py", "--manifest", str(self.manifest), *args]):
            qualify.run()

    def test_copy_mismatch(self):
        with (patch.object(qualify.shutil, "copyfile", side_effect=lambda src, dst, **kw: dst.write_bytes(b"short")),
              self.assertRaisesRegex(ValueError, "binary changed")):
            self.invoke()
        self.assertFalse(self.manifest.exists())
        self.assertFalse((self.root / "build.json").exists())
        self.assertFalse(self.targets[0].exists())

    def test_build_and_record_from_configured_target(self):
        self.invoke()
        record = json.loads(self.manifest.read_bytes())
        renderer = self.root / record["renderer_path"]
        build, info = self.native.call_args_list
        for command in (self.metadata.call_args.args[0], build.args[0]):
            self.assertIn("build.rustc=" + json.dumps(self.compiler.path, ensure_ascii=False), command)
        self.assertEqual(record["rustc_version"], self.compiler.version)
        self.assertIn("paths=" + json.dumps([str(renderer)]), build.args[0])
        self.assertFalse(self.targets[0].exists())
        self.assertFalse(info.args[0][0].parent.exists())
        self.assertEqual(record["source_revision"], "a" * 40)
        self.assertEqual(record["executable_sha256"], hashlib.sha256(b"release").hexdigest())
        self.invoke("--record", str(self.run_dir))
        self.assertEqual(self.native.call_args.args[0][1:], ["--build-info"])
        self.assertEqual((self.run_dir / "build.json").read_bytes(), self.manifest.read_bytes())
        self.assertEqual(self.writes, [self.root / "build.json", self.manifest, self.run_dir / "build.json"])
        for mode in ("calibrate", "trace"):
            self.native.reset_mock()
            self.invoke("--capture", mode)
            self.native.assert_called_once()
            private, flag = self.native.call_args.args[0]
            self.assertEqual(flag, "--" + mode)
            self.assertFalse(private.parent.exists())

    def test_launch_cleanup_preserves_result_and_timeout(self):
        self.invoke()
        digest = qualify.executable_hash(self.saved)
        warning = io.StringIO()
        timeout = qualify.subprocess.TimeoutExpired("app", 10)
        self.native.side_effect = None
        self.native.return_value = Mock(stdout=self.report)
        with patch.object(qualify.shutil, "rmtree", side_effect=PermissionError("locked")), redirect_stderr(warning):
            result = qualify.run_saved(self.saved, digest, [])
            self.assertEqual(result.stdout, self.report)
            self.native.side_effect = timeout
            with (self.assertRaises(qualify.subprocess.TimeoutExpired) as error,
                  qualify.executable_directory(self.root) as staging):
                staged = staging / self.saved.name
                qualify.shutil.copy(self.saved, staged)
                qualify.run_saved(staged, digest, [])
            self.assertIs(error.exception, timeout)
        self.assertEqual(warning.getvalue().count("Warning: could not remove"), 3)
        with qualify.qualification_directory(self.root):
            self.assertFalse(list(self.root.glob(qualify.STAGE_PREFIX + "*")))

    def test_record_rejects_changed_compiler_version(self):
        self.invoke()
        changed = self.compiler._replace(version="rustc 1.100.0 (different build)")
        with patch.object(qualify, "pinned_rustc", return_value=changed), self.assertRaisesRegex(ValueError, "build.json"):
            self.invoke("--record", str(self.run_dir))
        self.assertFalse((self.run_dir / "build.json").exists())

    def test_swap_after_hash_does_not_change_launch(self):
        self.invoke()
        launch = self.launch

        def swap(command, **options):
            self.saved.write_bytes(b"swapped")
            return launch(command, **options)

        self.native.side_effect = swap
        self.invoke("--capture", "trace")
        self.assertEqual(self.saved.read_bytes(), b"swapped")

    def test_record_rejects_debug_or_missing_build_report(self):
        self.invoke()
        for report in (b"build,debug_assertions=1\n", b"", self.report * 2):
            self.report = report
            with self.subTest(report=report), self.assertRaisesRegex(ValueError, "debug_assertions=0"):
                self.invoke("--record", str(self.run_dir))
            self.assertFalse((self.run_dir / "build.json").exists())

    def test_capture_rechecks_copy_immediately_before_launch(self):
        self.invoke()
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
        self.invoke()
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
