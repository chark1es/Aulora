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
from qualification_compiler import Toolchain, pinned_tool, toolchain_pin


def cargo_fixture(root, cargo):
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
    return [cargo, "build", "--offline", "--release", "--message-format=json",
            "--manifest-path", str(manifest)]


def selective_shim(root, toolchain):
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
    qualify.run_native([toolchain.rustc, source, "-o", shim])
    return str(shim)


def artifact(binary, kind="bin", debug=False):
    message = {"reason": "compiler-artifact", "profile": {"debug_assertions": debug},
               "target": {"name": "aulora-desktop", "kind": [kind]},
               "executable": str(binary) if binary else None}
    return (json.dumps(message) + "\n").encode()


class CargoArtifacts(unittest.TestCase):
    def test_wrong_or_missing_tool_release(self):
        for name in ("rustc", "cargo"):
            path = str(Path.cwd() / name)
            for report in ("", f"{name} 1.0.0 (test)\nrelease: {toolchain_pin()}",
                           f"{name} {toolchain_pin()} (test)\nrelease: 1.99.0"):
                run = Mock(side_effect=[Mock(stdout=path, returncode=0), Mock(stdout=report)])
                with self.subTest(report=report, name=name), self.assertRaisesRegex(ValueError, f"expected pinned {name}"):
                    pinned_tool(run, name)

    def test_missing_rustup_or_toolchain(self):
        with self.assertRaisesRegex(SystemExit, "rustup is required"):
            qualify.pinned_toolchain(Mock(side_effect=FileNotFoundError))
        with self.assertRaisesRegex(SystemExit, f"rustup toolchain install {toolchain_pin()}"):
            qualify.pinned_toolchain(Mock(return_value=Mock(returncode=1)))

    def test_cargo_ignores_toolchain_override(self):
        run = qualify.run_native
        installed = run(["rustup", "toolchain", "list"], capture_output=True, text=True).stdout.splitlines()
        alternatives = (line.split()[0] for line in sorted(installed) if not line.startswith(toolchain_pin()))
        other = next(alternatives, "missing")
        with patch.dict(os.environ, RUSTUP_TOOLCHAIN=other, __CARGO_TEST_OTHER="test"):
            toolchain = qualify.pinned_toolchain(run)
            expected = run(["rustup", "which", "cargo", "--toolchain", toolchain_pin()],
                           capture_output=True, encoding="utf-8")
            self.assertEqual(toolchain.cargo, expected.stdout.strip())
            for release in (False, True):
                env = qualify.cargo_environment(native_release=release)
                self.assertEqual(env["RUSTUP_TOOLCHAIN"], toolchain_pin())
                self.assertNotIn("__CARGO_TEST_OTHER", env)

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
                qualify.copy_release(["cargo", "build"], stage, Toolchain("rustc", "test", "cargo", "test"))
            self.assertEqual(set(Path(d).iterdir()), {stage, binary})

    def test_cargo_rejects_unstable_profile_rustflags(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d).resolve()
            stage = root / "stage"
            stage.mkdir()
            (root / "config.toml").write_text(
                '[unstable]\nprofile-rustflags=true\n'
                '[profile.release.package.gpui]\nrustflags=["-Cdebug-assertions=on"]\n')
            capture = partial(qualify.run_native, stderr=qualify.subprocess.PIPE)
            toolchain = qualify.pinned_toolchain(qualify.run_native)
            command = cargo_fixture(root, toolchain.cargo)
            for key, value in (("RUSTC_BOOTSTRAP", "1"), ("__CARGO_TEST_CHANNEL_OVERRIDE_DO_NOT_USE_THIS", "nightly")):
                with (self.subTest(key=key), patch.dict(os.environ, {key: value}, CARGO_HOME=str(root)),
                      patch.object(qualify, "run_native", capture),
                      self.assertRaises(qualify.subprocess.CalledProcessError) as failure):
                    self.assertNotIn(key, qualify.cargo_environment(native_release=True))
                    qualify.copy_release(command, stage, toolchain)
                self.assertIn(b"profile-rustflags", failure.exception.stderr)

    def test_cargo_overrides_and_wrappers(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d).resolve()
            stage = root / "stage"
            stage.mkdir()
            toolchain = qualify.pinned_toolchain(qualify.run_native)
            command = cargo_fixture(root, toolchain.cargo)
            config = root / "config.toml"
            settings = ('[profile.release.package."*"]\ndebug-assertions=true\n'
                        '[build]\nrustc-wrapper="missing-wrapper"\nrustc-workspace-wrapper="missing-wrapper"\n'
                        f'build-dir={json.dumps(str(root / "shared"))}\n')
            shim = selective_shim(root, toolchain)
            env = {"CARGO_HOME": str(root), "RUSTC_WRAPPER": "missing-wrapper",
                   "RUSTC_WORKSPACE_WRAPPER": "missing-wrapper",
                   "CARGO_BUILD_RUSTC_WRAPPER": "missing-wrapper",
                   "CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER": "missing-wrapper",
                   "CARGO_PROFILE_RELEASE_PACKAGE_GPUI_DEBUG_ASSERTIONS": "true"}
            with patch.dict(os.environ, env, REAL_RUSTC=toolchain.rustc):
                self.assertEqual(set(qualify.cargo_environment(native_release=True)).intersection(env), {"CARGO_HOME"})
                for overrides, extra in (
                    ({"RUSTC": shim}, ""),
                    ({"CARGO_BUILD_RUSTC": shim}, ""),
                    ({}, f"rustc={json.dumps(shim)}\n"),
                ):
                    with self.subTest(overrides=overrides), patch.dict(os.environ, overrides):
                        config.write_text(settings + extra)
                        self.assertTrue(qualify.cargo_environment(native_release=True).keys().isdisjoint(overrides))
                        saved, digest = qualify.copy_release(command, stage, toolchain)
                        qualify.check_build_info(saved, digest)
                        self.assertFalse((root / "shared").exists())
                config.write_text(settings + '[profile.release.package.gpui]\ndebug-assertions=true\n')
                with self.assertRaisesRegex(ValueError, "debug_assertions=false for gpui"):
                    qualify.copy_release(command, stage, toolchain)
                config.write_text(settings)
                self.check_host_flags(command, stage, toolchain)

    def check_host_flags(self, command, stage, toolchain):
        host = qualify.run_native([toolchain.rustc, "--print", "host-tuple"], capture_output=True, text=True)
        key = "CARGO_TARGET_" + host.stdout.strip().upper().replace("-", "_") + "_RUSTFLAGS"
        with patch.dict(os.environ, {key: "-Cdebug-assertions=on"}):
            with self.assertRaisesRegex(ValueError, key):
                qualify.check_release_environment()
            saved, digest = qualify.copy_release(command, stage, toolchain)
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
        self.enterContext(patch.object(qualify, "verify_inputs", return_value="b" * 40))
        (self.run_dir / "commit.txt").write_bytes(b"b" * 40 + b"\n")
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
        self.toolchain = Toolchain(str(directory / "pinned rustc"), "rustc 1.100.0 (test)",
                                   str(directory / "pinned cargo"), "cargo 1.100.0 (test)")
        self.enterContext(patch.object(qualify, "pinned_toolchain", return_value=self.toolchain))
        self.metadata = Mock(return_value=Mock(stdout=json.dumps({"target_directory": str(target)})))
        self.native = Mock(side_effect=self.launch)
        self.enterContext(patch.object(Path, "open", checked_open))
        self.enterContext(patch.object(qualify, "run_native", self.dispatch))

    def dispatch(self, command, **options):
        if command[:2] == [self.toolchain.cargo, "metadata"]:
            return self.metadata(command, **options)
        return self.native(command, **options)

    def check_locked(self):
        with self.assertRaisesRegex(SystemExit, qualify.LOCK_BUSY), qualify.qualification_directory(self.root):
            self.fail("second run acquired the lock")

    def launch(self, command, **options):
        self.check_locked()
        if command[0] == self.toolchain.cargo:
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

    def test_check_uses_pinned_cargo(self):
        self.native.side_effect = None
        with (patch.object(sys, "argv", ["qualify.py", "--check"]),
              patch.dict(os.environ, RUSTUP_TOOLCHAIN="nightly", __CARGO_TEST_OTHER="test")):
            qualify.run()
        for call, action in ((self.metadata.call_args, "metadata"), (self.native.call_args, "check")):
            self.assertEqual(call.args[0][:2], [self.toolchain.cargo, action])
            self.assertEqual(call.kwargs["env"]["RUSTUP_TOOLCHAIN"], toolchain_pin())
            self.assertNotIn("__CARGO_TEST_OTHER", call.kwargs["env"])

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
            self.assertEqual(command[0], self.toolchain.cargo)
            self.assertIn("build.rustc=" + json.dumps(self.toolchain.rustc, ensure_ascii=False), command)
        self.assertEqual(record["cargo_version"], self.toolchain.cargo_version)
        self.assertEqual(record["rustc_version"], self.toolchain.rustc_version)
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
            self.invoke("--run", str(self.run_dir), "--capture", mode)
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

    def test_record_rejects_changed_tool_versions(self):
        self.invoke()
        for name in ("rustc_version", "cargo_version"):
            changed = self.toolchain._replace(**{name: "different build"})
            with (self.subTest(name=name), patch.object(qualify, "pinned_toolchain", return_value=changed),
                  self.assertRaisesRegex(ValueError, "build.json")):
                self.invoke("--record", str(self.run_dir))
            self.assertFalse((self.run_dir / "build.json").exists())

    def test_record_and_capture_require_pinned_commit(self):
        self.invoke()
        path = self.run_dir / "commit.txt"
        good = path.read_bytes()
        path.unlink()
        with self.assertRaisesRegex(ValueError, "inputs commit"):
            self.invoke("--record", str(self.run_dir))
        path.write_bytes(good)
        self.invoke("--record", str(self.run_dir))
        path.write_bytes(b"a" * 40 + b"\n")
        self.native.reset_mock()
        with self.assertRaisesRegex(ValueError, "inputs commit"):
            self.invoke("--run", str(self.run_dir), "--capture", "trace")
        self.native.assert_not_called()

    def test_swap_after_hash_does_not_change_launch(self):
        self.invoke()
        self.invoke("--record", str(self.run_dir))
        launch = self.launch

        def swap(command, **options):
            self.saved.write_bytes(b"swapped")
            return launch(command, **options)

        self.native.side_effect = swap
        self.invoke("--run", str(self.run_dir), "--capture", "trace")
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
        self.invoke("--record", str(self.run_dir))
        verify = qualify.verify_record

        def replace(*args):
            record = verify(*args)
            self.saved.write_bytes(b"swapped")
            return record

        self.native.reset_mock()
        with (patch.object(qualify, "verify_record", side_effect=replace),
              self.assertRaisesRegex(ValueError, "binary changed")):
            self.invoke("--run", str(self.run_dir), "--capture", "trace")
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
