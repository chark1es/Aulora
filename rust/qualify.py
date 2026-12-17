"""Build the pinned renderer with a submission hook, leaving Cargo's cache intact."""
import argparse
import difflib
import hashlib
import io
import json
import os
import re
import shutil

# Only the reviewed argument-list calls below start processes.
import subprocess  # nosec B404
import sys
import tarfile
import tempfile
from contextlib import contextmanager
from pathlib import Path

from qualification_inputs import verify_inputs, verify_run
from qualification_compiler import (
    cargo_environment,
    check_release_environment,
    pinned_toolchain,
)

# SHA-256 of the pristine tree, unified diff and published tree, respectively.
EXPECTED = {
    "gpui_platform_apple": (
        "d0e4a5f65b5621e767343b9e37ae59c28c8445f0497021c80fcfd0c31ca6a6d9",
        "b1296b94531a02fd27c07de848ed012f98a3750c5f5e541a8a9ba7c90a67d945",
        "34c00ad6dff8f57378f4de03885cb04ac895bd53f489c84b123fdba4c5b95291"),
    "gpui_platform_apple-cross": (
        "d0e4a5f65b5621e767343b9e37ae59c28c8445f0497021c80fcfd0c31ca6a6d9",
        "435e8881b702a62234e4dc18e3f0dcb62fbeb3cb4a41864f56253bc89894f584",
        "7ebd5ed4a563c6d21c8eb878f290513bc422e5c0f08175986dd1933689efa3fc"),
    "gpui_renderer_d3d11": (
        "1be88427f24d3558dd32a022ed9913ff7d01edde81edd4bb88e0267f70f80613",
        "df3e5635650411b98afc173880d4cf3f092f043fd865fd8982b77311f66ac326",
        "376ff66945d81fa820ba34de5cec7a098737ca8979a0897c69ed8abadc4e0c61"),
    "gpui_renderer_wgpu": (
        "c8ba384ef0db19f92fe8fd2ba5bad878cf9d8f195c9b095922c9a5f3046f2680",
        "3e5d9013f6d5997ebce5abd524ff1217424560d60648fa54daea2be6f3bb59b6",
        "53c1325849b4e658370eca294e498a4c20ec95f71aa9eb3aa5ab719bf3a1aada"),
}


def remove_tree(path):
    try:
        shutil.rmtree(path)
    except OSError as error:
        print(f"Warning: could not remove {path}: {error}", file=sys.stderr)


STAGE_PREFIX = ".aulora-stage-"
LOCK_BUSY = "another qualification run holds target/qualification"


@contextmanager
def windows_lock(path, api):
    # Null security attributes keep the exclusive handle in this process.
    try:
        handle = api.CreateFile(str(path), api.GENERIC_WRITE, 0, api.NULL, 4, 0, api.NULL)  # OPEN_ALWAYS
    except OSError as error:
        if getattr(error, "winerror", None) in (32, 33):
            raise SystemExit(LOCK_BUSY) from None
        raise
    try:
        yield
    finally:
        api.CloseHandle(handle)


@contextmanager
def posix_lock(path):
    import fcntl

    with path.open("a+b") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            raise SystemExit(LOCK_BUSY) from None
        yield


def run_native(command, *, check=True, **options):
    # Fixed tool and calibration arguments are always passed without a shell.
    # nosemgrep: python.lang.security.audit.dangerous-subprocess-use-audit.dangerous-subprocess-use-audit, python.lang.security.audit.dangerous-subprocess-use-tainted-env-args.dangerous-subprocess-use-tainted-env-args
    return subprocess.run(command, check=check, **options)  # nosec B603


def run_cargo(command, *, native_release=False, **options):
    return run_native(command, env=cargo_environment(native_release=native_release), **options)


def real_directory(path):
    return path.is_dir() and not path.is_symlink() and not path.is_junction()


@contextmanager
def qualification_directory(root):
    # The qualification root is a direct child of Cargo's target directory.
    for path in (root.parent, root):
        path.mkdir(parents=True, exist_ok=True)
        if not real_directory(path):
            hint = "; set CARGO_TARGET_DIR to the real path" if path == root.parent else ""
            raise ValueError(f"linked qualification directory: {path}{hint}")
    lock_path = root / ".lock"
    if sys.platform == "win32":
        import _winapi
        lock = windows_lock(lock_path, _winapi)
    else:
        lock = posix_lock(lock_path)
    with lock:
        # TemporaryDirectory and mkdtemp append eight random characters.
        for path in root.iterdir():
            if (re.fullmatch(r"\.aulora-(?:stage|old|target)-[a-z0-9_]{8}", path.name)
                    and real_directory(path)):
                remove_tree(path)
        yield


def verify_tree(path, names, digest):
    if not real_directory(path) or set(path.iterdir()) != {path / name for name in names}:
        raise ValueError(f"missing or unexpected renderer tree: {path}")
    if tree_hash(path, names) != digest:
        raise ValueError(f"patched renderer tree changed: {path}")


def renderer_path(name, digest):
    return Path(f"{name}-{digest}") / name


def publish_tree(root, staged, names, digest):
    # Keep the Apple generator's ../gpui input in the same atomic publication.
    renderer = root / renderer_path(names[-1], digest)
    dest = renderer.parent
    if os.path.lexists(dest):
        verify_tree(dest, names, digest)
    else:
        staged.rename(dest)
    return renderer


def prune(root, manifest):
    keep = {renderer_path(key.removesuffix("-cross"), digest).parent.name
            for key, (_, _, digest) in EXPECTED.items()}
    local = root / "build.json"
    if local.exists():
        # Older build records refer only to fixed names, which we leave alone.
        record = json.loads(local.read_bytes())
        if "renderer_path" in record:
            keep.add(Path(record["renderer_path"]).parent.name)
    if manifest:
        keep.add(Path(json.loads(manifest.read_bytes())["renderer_path"]).parent.name)
    for path in root.iterdir():
        match = re.fullmatch(r"(gpui_platform_apple|gpui_renderer_d3d11|gpui_renderer_wgpu)-([0-9a-f]{64})", path.name)
        if not match or path.name in keep or not real_directory(path):
            continue
        name, digest = match.groups()
        names = ["gpui", name] if name == "gpui_platform_apple" else [name]
        try:
            verify_tree(path, names, digest)
        except ValueError as error:
            print(f"Skipping unverified directory {path}: {error}", file=sys.stderr)
            continue
        shutil.rmtree(path)


def extract(package, lock, root):
    name = package["name"]
    version = package["version"]
    entry, = (p for p in lock["package"] if p["name"] == name
              and p["version"] == version and p["source"] == package["source"])
    source = Path(package["manifest_path"]).parent
    stem = f"{name}-{version}"
    archive = source.parents[2] / "cache" / source.parent.name / (stem + ".crate")
    data = archive.read_bytes()
    if hashlib.sha256(data).hexdigest() != entry["checksum"]:
        raise ValueError(f"{stem} archive differs from Cargo.lock")
    # Verify and unpack the same bytes. Never read the mutable registry/src tree.
    with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as tar:
        # The data filter confines writes to temp, but the crate must stay
        # inside its own directory on both POSIX and Windows.
        has_file = False
        for member in tar:
            parts = member.name.split("/")
            if (parts[0] != stem or len(parts) < 2 or not (member.isfile() or member.isdir())
                    or "\\" in member.name or ":" in member.name
                    or any(part in ("", ".", "..") for part in parts)):
                raise ValueError(f"invalid archive layout for {stem}")
            has_file |= member.isfile()
        if not has_file:
            raise ValueError(f"empty archive for {stem}")
        with tempfile.TemporaryDirectory(dir=root, prefix=STAGE_PREFIX) as temp:
            tar.extractall(temp, filter="data")
            (Path(temp) / stem).rename(root / name)


def tree_hash(root, names):
    digest = hashlib.sha256()
    for name in names:
        if not real_directory(root / name):
            raise ValueError(f"missing or linked renderer package: {root / name}")
        for path in sorted((root / name).rglob("*"), key=lambda p: p.as_posix()):
            if path.is_symlink() or path.is_junction():
                raise ValueError("unexpected link in renderer tree")
            if path.is_file():
                digest.update(path.relative_to(root).as_posix().encode() + b"\0")
                digest.update(hashlib.sha256(path.read_bytes()).digest())
    return digest.hexdigest()


def source_revision():
    # Git status uses fixed switches and pathspecs.
    changes = subprocess.check_output(  # nosec B603, B607
        ["git", "status", "--porcelain", "--", ".", ":(exclude)evidence"])
    if changes:
        raise ValueError("commit Rust source changes before qualification")
    # Git resolves only the fixed HEAD commit expression.
    return subprocess.check_output(["git", "rev-parse", "--verify", "HEAD^{commit}"], text=True).strip()  # nosec B603, B607


def external_path(path, target):
    path = path.resolve()
    if path.is_relative_to(target.resolve()):
        raise ValueError("retain the build manifest and run evidence outside target/")
    return path


def executable_hash(path):
    with path.open("rb") as binary:
        return hashlib.file_digest(binary, "sha256").hexdigest()


@contextmanager
def executable_directory(parent):
    tmp = Path(tempfile.mkdtemp(dir=parent, prefix=STAGE_PREFIX))
    try:
        yield tmp
    finally:
        # Windows may still hold the executable open. Retry on the next locked sweep.
        remove_tree(tmp)


def run_saved(saved, digest, flags, **options):
    with executable_directory(saved.parent) as tmp:
        private = tmp / saved.name
        shutil.copy(saved, private)
        if executable_hash(private) != digest:
            raise ValueError("instrumented binary changed")
        return run_native([private, *flags], **options)


def check_build_info(saved, digest):
    result = run_saved(saved, digest, ["--build-info"], capture_output=True, timeout=10)
    if result.stdout.splitlines() != [b"build,debug_assertions=0"]:
        raise ValueError("native release requires build,debug_assertions=0")


def verify_record(root, names, hashes, binary, manifest):
    # Derive the path from fresh, pinned sources. Never follow a path supplied
    # by the manifest. Both records must agree with the entire derived record.
    verify_tree((root / hashes["renderer_path"]).parent, names, hashes["patched_sha256"])
    hashes["executable_sha256"] = executable_hash(binary)
    if hashes != json.loads((root / "build.json").read_bytes()):
        raise ValueError("build.json differs from recomputed hashes")
    if hashes != json.loads(manifest.read_bytes()):
        raise ValueError("owner's build manifest differs from executable or source revision")
    return json.dumps(hashes, indent=2, sort_keys=True) + "\n"


def run():
    minimum = (3, 12, 4) if sys.platform == "win32" else (3, 12)
    if sys.version_info < minimum:
        raise SystemExit(f"qualify.py requires Python {'.'.join(map(str, minimum))} or newer")
    from contextlib import chdir

    parser = argparse.ArgumentParser()
    parser.add_argument("--target")
    parser.add_argument("--check", action="store_true")
    parser.add_argument("--prune", action="store_true", help="remove unused trees only when all builds are idle")
    parser.add_argument("--smoke", action="store_true", help="native debug build and hook exercise")
    action = parser.add_mutually_exclusive_group()
    action.add_argument("--capture", choices=("trace", "calibrate", "dxgi-check"),
                        help="verify and launch the saved native executable")
    action.add_argument("--record", type=Path, help="verify binary and save build hashes in a run directory")
    parser.add_argument("--run", type=Path, help="recorded run directory for --capture")
    parser.add_argument("--manifest", type=Path, help="owner-retained native release manifest outside target/")
    args = parser.parse_args()
    if bool(args.run) != bool(args.capture):
        parser.error("--capture requires --run PATH and only --capture accepts it")
    if args.run:
        args.run = args.run.absolute()
    if args.manifest:
        args.manifest = args.manifest.absolute()
    if args.record:
        args.record = args.record.absolute()
    with chdir(Path(__file__).parent):
        run_in_workspace(parser, args)


def run_in_workspace(parser, args):
    if args.smoke and (args.target or args.check):
        parser.error("smoke requires a native build")
    existing = args.record or args.capture
    non_release = args.check or args.smoke or args.target
    if args.prune and (non_release or existing):
        parser.error("--prune accepts only an optional --manifest")
    native_release = not (non_release or args.prune)
    if not args.prune and native_release != bool(args.manifest):
        parser.error("--manifest PATH is required only for native release builds, --record and --capture, optional for --prune")
    if existing and not native_release:
        parser.error("--record and --capture only apply to native release builds")
    if native_release:
        check_release_environment()
    toolchain = pinned_toolchain(run_native)
    metadata = json.loads(run_cargo(
        [toolchain.cargo, "metadata", "--format-version=1", "--locked", *(toolchain.config if native_release else [])],
        native_release=native_release, stdout=subprocess.PIPE).stdout)
    root = Path(metadata["target_directory"]) / "qualification"

    # Keep shared outputs locked through the last write. If Python dies during
    # compilation, orphaned Cargo inherits no lock and cannot issue a manifest.
    with qualification_directory(root):
        if args.prune:
            prune(root, args.manifest)
        elif native_release:
            qualify_release(parser, args, metadata, root, toolchain)
        else:
            build(args, metadata, root, None, toolchain)


def qualify_release(parser, args, metadata, root, toolchain):
    manifest = external_path(args.manifest, root.parent)
    commit = verify_inputs()
    if args.record or args.capture:
        directory = external_path(args.record or args.run, root.parent)
        verify_run(directory, commit)
        use_release(metadata, root, manifest, directory, args.capture, toolchain.versions)
        return
    if manifest.exists():
        parser.error("refusing to replace an existing build manifest")
    build(args, metadata, root, manifest, toolchain)


def use_release(metadata, root, manifest, directory, capture, versions):
    revision = source_revision()
    with tempfile.TemporaryDirectory(dir=root, prefix=STAGE_PREFIX) as tmp:
        names, _, hashes = prepare(metadata, Path(tmp), sys.platform, False)
    binary = root / ("aulora-desktop.exe" if sys.platform == "win32" else "aulora-desktop")
    hashes["source_revision"] = revision
    hashes.update(versions)
    record = verify_record(root, names, hashes, binary, manifest)
    digest = hashes["executable_sha256"]
    if capture:
        if (directory / "build.json").read_bytes() != record.encode():
            raise ValueError("run build.json differs from verified build")
        # PresentMon stops on process exit. Only launch the measured process
        # here, after --record has probed the same manifest-bound bytes.
        flags = ["--calibrate", "--dxgi-check"] if capture == "dxgi-check" else ["--" + capture]
        run_saved(binary, digest, flags)
        return
    check_build_info(binary, digest)
    with (directory / "build.json").open("xb") as output:
        output.write(record.encode())
    print(record, end="")


def smoke_passed(log, platform, *, x11=False):
    banner = "X11 debug submission smoke only" in log.splitlines()
    if banner and not (platform == "linux" and x11):
        return False
    # Headless Metal can discard every drawable while still firing the handler.
    feedback = (platform == "win32" or "present," in log
                or (platform == "darwin" and "discard," in log)
                or banner)
    return feedback and "capture-error" not in log and all(
        marker in log for marker in ("capture-start,", "submit,120,", "10s · "))


def smoke_failure(log):
    if len(log) > 3072:
        log = log[:1024] + b"\n...\n" + log[-2048:]
    return RuntimeError("native hook smoke failed: " + log.decode(errors="replace"))


def smoke_test(binary, platform, digest):
    env = os.environ.copy()
    x11 = env.pop("AULORA_X11_SMOKE", None) == "1" and platform == "linux"
    if x11:
        env["AULORA_X11_SMOKE"] = "1"
    try:
        stderr = run_saved(binary, digest, ["--calibrate"], env=env, capture_output=True, timeout=60).stderr
    except (subprocess.CalledProcessError, subprocess.TimeoutExpired) as error:
        raise smoke_failure(error.stderr or b"") from error
    if not smoke_passed(stderr.decode(errors="replace"), platform, x11=x11):
        raise smoke_failure(stderr)
    print("Native calibration hook reached frame 120")


def build(args, metadata, root, manifest, toolchain):
    revision = source_revision() if manifest is not None else None
    platform = args.target or sys.platform
    # Check all crates, patch anchors and digests before publishing any tree.
    with tempfile.TemporaryDirectory(dir=root, prefix=STAGE_PREFIX) as tmp:
        staged = Path(tmp) / "tree"
        staged.mkdir()
        names, features, hashes = prepare(metadata, staged, platform, args.check)
        renderer = publish_tree(root, staged, names, hashes["patched_sha256"])
    print(json.dumps(hashes), flush=True)
    command = [toolchain.cargo, "check" if args.check else "build", "--locked",
               "-p", "aulora-desktop", "--config", "paths=" + json.dumps([str(renderer)])]
    if not args.check and not args.smoke:
        command += ["--release"]
    if args.target:
        command += ["--target", args.target]
    if args.check:
        run_cargo(command + features)
        return
    command += ["--message-format=json-render-diagnostics", *features]
    with executable_directory(root) as tmp:
        if manifest is not None:
            hashes.update(toolchain.versions)
            saved, digest = copy_release(command, tmp, toolchain)
        else:
            saved, digest = copy_artifact(command, tmp)
        hashes["executable_sha256"] = digest
        if args.smoke:
            print(json.dumps(hashes, indent=2, sort_keys=True))
            smoke_test(saved, platform, digest)
            return
        if manifest is not None:
            check_build_info(saved, digest)
        saved.replace(root / saved.name)
    save_build(root, hashes, manifest, revision)


def cargo_artifact(command, *, native_release=False):
    output = run_cargo(command, native_release=native_release, stdout=subprocess.PIPE).stdout
    artifacts = []
    for line in output.splitlines():
        message = json.loads(line)
        if message["reason"] != "compiler-artifact":
            continue
        target = message["target"]
        if native_release and message.get("profile", {}).get("debug_assertions") is not False:
            raise ValueError(f"expected debug_assertions=false for {target['name']}")
        if target["name"] == "aulora-desktop" and target["kind"] == ["bin"]:
            artifacts.append(message)
    if len(artifacts) != 1 or not artifacts[0].get("executable"):
        raise ValueError("expected exactly one aulora-desktop executable from Cargo")
    return Path(artifacts[0]["executable"])


def copy_release(command, staging, toolchain):
    # Cargo can cache intermediate outputs separately from the final binaries.
    target = Path(tempfile.mkdtemp(dir=staging.parent, prefix=".aulora-target-"))
    try:
        options = ["--target-dir", str(target), "--config", "build.build-dir=" + json.dumps(str(target))]
        return copy_artifact(command + toolchain.config + options, staging, target)
    finally:
        remove_tree(target)


def copy_artifact(command, staging, target=None):
    binary = cargo_artifact(command, native_release=target is not None)
    if target is not None and not binary.resolve(strict=True).is_relative_to(target.resolve()):
        raise ValueError("Cargo executable outside isolated target directory")
    saved = staging / binary.name
    shutil.copy(binary, saved)
    digest = executable_hash(saved)
    if executable_hash(binary) != digest:
        raise ValueError("instrumented binary changed during copy")
    return saved, digest


def save_build(root, hashes, manifest, revision):
    if manifest is not None:
        if source_revision() != revision:
            raise ValueError("source revision changed during build")
        hashes["source_revision"] = revision
    record = json.dumps(hashes, indent=2, sort_keys=True) + "\n"
    (root / "build.json").write_bytes(record.encode())
    if manifest is not None:
        with manifest.open("xb") as output:
            output.write(record.encode())
    print(record, end="")


def enable_runtime_shaders(renderer, edit):
    # GPUI gates its portable header generator on the build host.
    # Cross-check real runtime shader sources without invoking xcrun.
    build = renderer / "build.rs"
    gate = '#[cfg(any(target_os = "macos", target_os = "ios"))]'
    code = build.read_text(encoding="utf-8")
    if code.count(gate) != 2:
        raise RuntimeError("unexpected Apple build script")
    edit(build, code.replace(gate, ""))
    manifest = renderer / "Cargo.toml"
    target = """target.'cfg(any(target_os = "macos", target_os = "ios"))'."""
    edit(manifest, manifest.read_text(encoding="utf-8").replace(
        target + "build-dependencies.", "build-dependencies."))
    return ["--features", "gpui_platform/runtime_shaders"]


def submission_hook(renderer):
    if renderer.name == "gpui_platform_apple":
        src = renderer / "src/metal_renderer.rs"
        anchor = "        if self.presents_with_transaction {"
        hook = """
        unsafe extern "C" { fn aulora_drawable(drawable: *const std::ffi::c_void); }
        let tracked: &ProtocolObject<dyn MTLDrawable> = ProtocolObject::from_ref(&*drawable);
        unsafe { aulora_drawable(std::ptr::from_ref(tracked).cast()); }
"""
        replacement = hook + anchor
    elif renderer.name == "gpui_renderer_d3d11":
        src = renderer / "src/directx_renderer.rs"
        anchor = """        let result = unsafe {
            self.resources
                .as_ref()
                .expect("resources missing")
                .swap_chain
                .Present(0, DXGI_PRESENT(0))
        };"""
        replacement = """
        unsafe extern "C" { fn aulora_present(chain: *mut std::ffi::c_void, phase: u32); }
        let chain = &self.resources.as_ref().expect("resources missing").swap_chain;
        let raw = windows::core::Interface::as_raw(chain);
        let result = unsafe {
            aulora_present(raw, 0);
            let result = chain.Present(0, DXGI_PRESENT(0));
            aulora_present(raw, if result.0 == 0 { 1 } else { 2 });
            result
        };"""
    else:
        src = renderer / "src/wgpu_renderer.rs"
        anchor = "        core.resources.queue.present(frame);"
        replacement = """
        unsafe extern "C" { fn aulora_wayland_submit(); }
        unsafe { aulora_wayland_submit(); }
""" + anchor
    return src, anchor, replacement


def prepare(metadata, root, platform, check):
    import tomllib

    lock = tomllib.loads(Path("Cargo.lock").read_text(encoding="utf-8"))
    if "darwin" in platform:
        names = ["gpui", "gpui_platform_apple"]  # sibling for the shader binding generator
    elif "windows" in platform or platform == "win32":
        names = ["gpui_renderer_d3d11"]
    elif "linux" in platform:
        names = ["gpui_renderer_wgpu"]
    else:
        raise ValueError("unsupported desktop")
    for name in names:
        package, = (p for p in metadata["packages"]
                    if p["name"] == name and p["version"] == "0.3.0")
        extract(package, lock, root)
    renderer = root / names[-1]
    pristine = tree_hash(root, names)
    patch = hashlib.sha256()

    def edit(path, content):
        original = path.read_text(encoding="utf-8")
        name = path.relative_to(root).as_posix()
        diff = difflib.unified_diff(original.splitlines(True), content.splitlines(True),
                                    fromfile=name, tofile=name)
        patch.update("".join(diff).encode())
        path.write_bytes(content.encode())

    cross = renderer.name == "gpui_platform_apple" and check and sys.platform != "darwin"
    features = enable_runtime_shaders(renderer, edit) if cross else []
    src, anchor, replacement = submission_hook(renderer)
    code = src.read_text(encoding="utf-8")
    if code.count(anchor) != 1:
        raise RuntimeError(f"ambiguous submission boundary in {src}")
    edit(src, code.replace(anchor, replacement))
    patched = tree_hash(root, names)
    key = renderer.name + ("-cross" if cross else "")
    if (pristine, patch.hexdigest(), patched) != EXPECTED[key]:
        raise ValueError(f"unexpected renderer or patch digest for {key}")
    hashes = {"pristine_sha256": pristine, "patch_sha256": patch.hexdigest(),
              "patched_sha256": patched, "renderer_path": renderer_path(renderer.name, patched).as_posix()}
    return names, features, hashes


if __name__ == "__main__":
    run()
