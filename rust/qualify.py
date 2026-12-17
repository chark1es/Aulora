"""Build the pinned renderer with a submission hook, leaving Cargo's cache intact."""
import argparse
from contextlib import chdir, contextmanager
import ctypes
import difflib
import errno
import hashlib
import io
import json
import os
from pathlib import Path
import re
import shutil
import signal
# Only the reviewed argument-list calls below start processes.
import subprocess  # nosec B404
import sys
import tarfile
import tempfile
import tomllib

# SHA-256 of unmodified trees and unified diffs, respectively.
EXPECTED = {
    "gpui_platform_apple": (
        "d0e4a5f65b5621e767343b9e37ae59c28c8445f0497021c80fcfd0c31ca6a6d9",
        "b1296b94531a02fd27c07de848ed012f98a3750c5f5e541a8a9ba7c90a67d945"),
    "gpui_platform_apple-cross": (
        "d0e4a5f65b5621e767343b9e37ae59c28c8445f0497021c80fcfd0c31ca6a6d9",
        "435e8881b702a62234e4dc18e3f0dcb62fbeb3cb4a41864f56253bc89894f584"),
    "gpui_renderer_d3d11": (
        "1be88427f24d3558dd32a022ed9913ff7d01edde81edd4bb88e0267f70f80613",
        "df3e5635650411b98afc173880d4cf3f092f043fd865fd8982b77311f66ac326"),
    "gpui_renderer_wgpu": (
        "c8ba384ef0db19f92fe8fd2ba5bad878cf9d8f195c9b095922c9a5f3046f2680",
        "3e5d9013f6d5997ebce5abd524ff1217424560d60648fa54daea2be6f3bb59b6"),
}


def exchange_trees(staged, dest):
    """Return False only when directory exchange is unavailable."""
    if sys.platform == "win32":
        return False
    libc = ctypes.CDLL(None, use_errno=True)
    try:
        if sys.platform == "darwin":
            result = libc.renamex_np(os.fsencode(staged), os.fsencode(dest), 2)  # RENAME_SWAP
        else:
            # AT_FDCWD, RENAME_EXCHANGE
            result = libc.renameat2(-100, os.fsencode(staged), -100, os.fsencode(dest), 2)
    except AttributeError:
        return False
    if result == 0:
        return True
    error = ctypes.get_errno()
    if error in (errno.EINVAL, errno.ENOTSUP, errno.ENOSYS, errno.EXDEV):
        return False
    raise OSError(error, os.strerror(error), dest)


def remove_tree(path):
    try:
        shutil.rmtree(path)
    except OSError as error:
        print(f"Could not remove {path}: {error}", file=sys.stderr)


STAGE_PREFIX = ".aulora-stage-"
BACKUP_PREFIX = ".aulora-old-"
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


def linux_group_members(pgid):
    # Field 22 is the start tick since boot. Split after the final ')' since
    # the executable name may itself contain spaces or parentheses.
    proc = Path("/proc")
    boot = (proc / "sys/kernel/random/boot_id").read_text(encoding="ascii").strip()
    members = {}
    for process in proc.iterdir():
        if not process.name.isdecimal():
            continue
        pid = int(process.name)
        try:
            if os.getpgid(pid) != pgid:
                continue
            fields = (process / "stat").read_bytes().rsplit(b")", 1)[1].split()
        except (FileNotFoundError, ProcessLookupError):
            continue
        if int(fields[2]) == pgid and fields[0] not in (b"Z", b"X"):
            members[pid] = f"{boot}:{int(fields[19])}"
    return members


def group_members(pgid):
    if sys.platform == "linux":
        return linux_group_members(pgid)
    # Include processes without a terminal. Fix the timezone and locale so
    # the same leader always has the same identity across invocations.
    result = run_native(["/bin/ps", "-axww", "-o", "pid=,pgid=,stat=,lstart="],
                        env={"LC_ALL": "C", "TZ": "UTC0"}, capture_output=True)
    members = {}
    for row in result.stdout.decode("ascii").splitlines():
        if not row.strip():
            continue
        pid, group, state, started = row.split(None, 3)
        if int(group) == pgid and not state.startswith("Z"):
            members[int(pid)] = started
    return members


def check_previous_build(record):
    try:
        pgid, started = json.loads(record.read_bytes())
    except FileNotFoundError:
        return
    members = group_members(pgid)
    # The leader can exit before rustc. A *different* live leader proves
    # reuse, since the kernel reserves the PGID while any member survives.
    if members and members.get(pgid, started) == started:
        raise SystemExit(f"previous build is still running (pgid {pgid})")
    record.unlink()


def publish_group(record, pgid):
    started = group_members(pgid)[pgid]
    with tempfile.TemporaryDirectory(dir=record.parent, prefix=STAGE_PREFIX) as temp:
        pending = Path(temp) / record.name
        pending.write_text(json.dumps([pgid, started]), encoding="ascii")
        pending.replace(record)


def run_build(root, command, *, capture_output=False, timeout=None):
    """Run under the directory lock and return captured stderr, if requested."""
    if sys.platform == "win32":
        from qualification_job import join_build_job
        join_build_job()
        return run_native(command, capture_output=capture_output, timeout=timeout).stderr

    record = root / ".build-pgid"
    launcher = [sys.executable, "-B", Path(__file__).with_name("qualification_child.py")]
    output = subprocess.PIPE if capture_output else None
    # The session leader waits on stdin. A parent killed before publication
    # closes the pipe without authorizing any access to the renderer.
    # nosemgrep: python.lang.security.audit.dangerous-subprocess-use-audit.dangerous-subprocess-use-audit, python.lang.security.audit.dangerous-subprocess-use-tainted-env-args.dangerous-subprocess-use-tainted-env-args
    with subprocess.Popen(launcher + command, start_new_session=True, stdin=subprocess.PIPE,  # nosec B603
                          stdout=output, stderr=output) as child:
        try:
            publish_group(record, child.pid)
            stdout, stderr = child.communicate(b"1", timeout=timeout)
        except BaseException:
            if child.poll() is None:
                os.killpg(child.pid, signal.SIGKILL)
            raise
    check_previous_build(record)
    if child.returncode:
        raise subprocess.CalledProcessError(child.returncode, command, stdout, stderr)
    return stderr


@contextmanager
def qualification_directory(root):
    root.mkdir(parents=True, exist_ok=True)
    lock_path = root / ".lock"
    if sys.platform == "win32":
        import _winapi
        lock = windows_lock(lock_path, _winapi)
    else:
        lock = posix_lock(lock_path)
    with lock:
        if sys.platform != "win32":
            check_previous_build(root / ".build-pgid")
        # TemporaryDirectory and mkdtemp append eight random characters.
        for path in root.iterdir():
            if (re.fullmatch(r"\.aulora-(?:stage|old)-[a-z0-9_]{8}", path.name)
                    and not path.is_symlink() and path.is_dir()):
                remove_tree(path)
        yield


def install_tree(staged, dest):
    """Publish a validated directory from a temporary tree on the same volume."""
    if not dest.exists():
        staged.replace(dest)
        return
    if not dest.is_dir() or dest.is_symlink():
        raise ValueError(f"unexpected renderer destination: {dest}")
    if exchange_trees(staged, dest):
        return

    # If rollback fails, the backup survives until the next sweep.
    # Each build prepares a fresh tree before publishing it.
    directory = Path(tempfile.mkdtemp(dir=dest.parent, prefix=BACKUP_PREFIX))
    backup = directory / dest.name
    dest.rename(backup)
    try:
        staged.replace(dest)
    except BaseException:
        backup.rename(dest)
        directory.rmdir()
        raise
    remove_tree(directory)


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
            install_tree(Path(temp) / stem, root / name)


def tree_hash(root, names):
    digest = hashlib.sha256()
    for name in names:
        for path in sorted((root / name).rglob("*"), key=lambda p: p.as_posix()):
            if path.is_symlink():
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


def verify_record(root, fresh, names, hashes, binary, manifest):
    if tree_hash(root, names) != tree_hash(fresh, names):
        raise ValueError("patched renderer tree changed")
    hashes["executable_sha256"] = hashlib.sha256(binary.read_bytes()).hexdigest()
    if hashes["executable_sha256"] != hashlib.sha256((root / binary.name).read_bytes()).hexdigest():
        raise ValueError("instrumented binary changed")
    if hashes != json.loads((root / "build.json").read_bytes()):
        raise ValueError("build.json differs from recomputed hashes")
    if hashes != json.loads(manifest.read_bytes()):
        raise ValueError("owner's build manifest differs from executable or source revision")
    return json.dumps(hashes, indent=2, sort_keys=True) + "\n"


def run():
    parser = argparse.ArgumentParser()
    parser.add_argument("--target")
    parser.add_argument("--check", action="store_true")
    parser.add_argument("--smoke", action="store_true", help="native debug build and hook exercise")
    parser.add_argument("--record", type=Path, help="verify binary and save build hashes in a run directory")
    parser.add_argument("--manifest", type=Path, help="owner-retained native release manifest outside target/")
    args = parser.parse_args()
    if args.manifest:
        args.manifest = args.manifest.absolute()
    if args.record:
        args.record = args.record.absolute()
    with chdir(Path(__file__).parent):
        run_in_workspace(parser, args)


def run_in_workspace(parser, args):
    if args.smoke and (args.target or args.check):
        parser.error("smoke requires a native build")
    native_release = not (args.target or args.check or args.smoke)
    if native_release != bool(args.manifest):
        parser.error("--manifest PATH is required only for native release builds and --record")
    # Cargo metadata uses fixed arguments from the local toolchain.
    metadata = json.loads(subprocess.check_output(  # nosec B603, B607
        ["cargo", "metadata", "--format-version=1", "--locked"]))
    root = Path(metadata["target_directory"]) / "qualification"

    if args.record and not native_release:
        parser.error("--record only applies to native release builds")
    manifest = revision = None
    if native_release:
        manifest = external_path(args.manifest, root.parent)
        if args.record:
            external_path(args.record, root.parent)
        elif manifest.exists():
            parser.error("refusing to replace an existing build manifest")
        revision = source_revision()
    with qualification_directory(root):
        if args.record:
            record_build(metadata, root, manifest, revision, args.record)
        else:
            build(args, metadata, root, manifest, revision)


def record_build(metadata, root, manifest, revision, directory):
    with tempfile.TemporaryDirectory(dir=root, prefix=STAGE_PREFIX) as tmp:
        names, _, _, hashes = prepare(metadata, Path(tmp), sys.platform, False)
        binary = root.parent / "release" / ("aulora-desktop.exe" if sys.platform == "win32" else "aulora-desktop")
        hashes["source_revision"] = revision
        record = verify_record(root, Path(tmp), names, hashes, binary, manifest)
    with (directory / "build.json").open("xb") as output:
        output.write(record.encode())
    print(record, end="")


def smoke_passed(log, platform):
    # Headless Metal can discard every drawable while still firing the handler.
    feedback = (platform == "win32" or "present," in log
                or (platform == "darwin" and "discard," in log)
                or (platform == "linux" and "X11 debug submission smoke only" in log))
    return feedback and "capture-error" not in log and all(
        marker in log for marker in ("capture-start,", "submit,120,", "10s · "))


def smoke_failure(log):
    if len(log) > 3072:
        log = log[:1024] + b"\n...\n" + log[-2048:]
    return RuntimeError("native hook smoke failed: " + log.decode(errors="replace"))


def smoke_test(binary, platform, root):
    try:
        stderr = run_build(root, [binary, "--calibrate"], capture_output=True, timeout=60)
    except (subprocess.CalledProcessError, subprocess.TimeoutExpired) as error:
        raise smoke_failure(error.stderr or b"") from error
    if not smoke_passed(stderr.decode(errors="replace"), platform):
        raise smoke_failure(stderr)
    print("Native calibration hook reached frame 120")


def build(args, metadata, root, manifest, revision):
    platform = args.target or sys.platform
    # Check all crates, patch anchors and digests before publishing any tree.
    staged = Path(tempfile.mkdtemp(dir=root, prefix=STAGE_PREFIX))
    try:
        names, renderer, features, hashes = prepare(metadata, staged, platform, args.check)
        for name in names:
            install_tree(staged / name, root / name)
        renderer = root / renderer.name
    finally:
        # Successful exchanges leave the old renderer inside staging.
        remove_tree(staged)
    print(json.dumps(hashes), flush=True)
    command = ["cargo", "check" if args.check else "build", "--locked",
               "-p", "aulora-desktop", "--config", "paths=" + json.dumps([str(renderer)])]
    if not args.check and not args.smoke:
        command += ["--release"]
    if args.target:
        command += ["--target", args.target]
    run_build(root, command + features)
    if not args.check:
        exe = "aulora-desktop.exe" if platform == "win32" or "windows" in platform else "aulora-desktop"
        profile = "debug" if args.smoke else "release"
        binary = root.parent / (args.target or "") / profile / exe
        hashes["executable_sha256"] = hashlib.sha256(binary.read_bytes()).hexdigest()
        if manifest is not None:
            if source_revision() != revision:
                raise ValueError("source revision changed during build")
            hashes["source_revision"] = revision
        record = json.dumps(hashes, indent=2, sort_keys=True) + "\n"
        print(record, end="")
        if args.smoke:
            smoke_test(binary, platform, root)
        else:
            shutil.copyfile(binary, root / binary.name)
            (root / "build.json").write_bytes(record.encode())
            if manifest is not None:
                with manifest.open("xb") as output:
                    output.write(record.encode())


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
    hashes = {"pristine_sha256": pristine, "patch_sha256": patch.hexdigest()}
    key = renderer.name + ("-cross" if cross else "")
    if (pristine, patch.hexdigest()) != EXPECTED[key]:
        raise ValueError(f"unexpected renderer or patch digest for {key}")
    return names, renderer, features, hashes


if __name__ == "__main__":
    if sys.platform == "win32":
        from qualification_job import join_build_job
        join_build_job()
    run()
