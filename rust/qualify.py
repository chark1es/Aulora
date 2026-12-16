"""Build the pinned renderer with a submission hook, leaving Cargo's cache intact."""
import argparse
import difflib
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import sys


def run():
    parser = argparse.ArgumentParser()
    parser.add_argument("--target")
    parser.add_argument("--check", action="store_true")
    parser.add_argument("--smoke", action="store_true", help="native debug build and hook exercise")
    parser.add_argument("--record", type=Path, help="verify binary and save build hashes in a run directory")
    args = parser.parse_args()
    if args.smoke and (args.target or args.check):
        parser.error("smoke requires a native build")
    platform = args.target or sys.platform
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--format-version=1", "--locked"]))
    root = Path(metadata["target_directory"]) / "qualification"

    if args.record:
        if args.target or args.check or args.smoke:
            parser.error("--record only applies to native release builds")
        binary = root.parent / "release" / ("aulora-desktop.exe" if sys.platform == "win32" else "aulora-desktop")
        record = (root / "build.json").read_bytes()
        if json.loads(record)["executable_sha256"] != hashlib.sha256(binary.read_bytes()).hexdigest():
            sys.exit("instrumented binary changed")
        with (args.record / "build.json").open("xb") as output:
            output.write(record)
        print(record.decode(), end="")
        return

    features = []
    pristine = hashlib.sha256()
    patch = hashlib.sha256()

    def edit(path, content):
        original = path.read_text(encoding="utf-8")
        name = path.relative_to(root).as_posix()
        diff = difflib.unified_diff(original.splitlines(True), content.splitlines(True),
                                    fromfile=name, tofile=name)
        patch.update("".join(diff).encode())
        path.write_bytes(content.encode())

    def copy(name):
        package, = (p for p in metadata["packages"]
                    if p["name"] == name and p["version"] == "0.3.0")
        source = Path(package["manifest_path"]).parent
        dest = root / name
        if dest.exists():
            shutil.rmtree(dest)
        shutil.copytree(source, dest)
        for path in sorted(dest.rglob("*"), key=lambda p: p.as_posix()):
            if path.is_file() and path.name != ".cargo-ok":
                pristine.update(path.relative_to(root).as_posix().encode() + b"\0")
                pristine.update(hashlib.sha256(path.read_bytes()).digest())
        return dest

    if "darwin" in platform:
        copy("gpui")  # sibling for the Apple shader binding generator
        renderer = copy("gpui_platform_apple")
        if args.check and sys.platform != "darwin":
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
            features = ["--features", "gpui_platform/runtime_shaders"]
        src = renderer / "src/metal_renderer.rs"
        anchor = "        if self.presents_with_transaction {"
        hook = """
        unsafe extern "C" { fn aulora_drawable(drawable: *const std::ffi::c_void); }
        let tracked: &ProtocolObject<dyn MTLDrawable> = ProtocolObject::from_ref(&*drawable);
        unsafe { aulora_drawable(std::ptr::from_ref(tracked).cast()); }
"""
        replacement = hook + anchor
    elif "windows" in platform or platform == "win32":
        renderer = copy("gpui_renderer_d3d11")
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
    elif "linux" in platform:
        renderer = copy("gpui_renderer_wgpu")
        src = renderer / "src/wgpu_renderer.rs"
        anchor = "        core.resources.queue.present(frame);"
        replacement = """
        unsafe extern "C" { fn aulora_wayland_submit(); }
        unsafe { aulora_wayland_submit(); }
""" + anchor
    else:
        parser.error("unsupported desktop")
    code = src.read_text(encoding="utf-8")
    if code.count(anchor) != 1:
        raise RuntimeError(f"ambiguous submission boundary in {src}")
    edit(src, code.replace(anchor, replacement))
    hashes = {"pristine_sha256": pristine.hexdigest(), "patch_sha256": patch.hexdigest()}
    print(json.dumps(hashes), flush=True)
    command = ["cargo", "check" if args.check else "build", "--locked",
               "-p", "aulora-desktop", "--config", "paths=" + json.dumps([str(renderer)])]
    if not args.check and not args.smoke:
        command += ["--release"]
    if args.target:
        command += ["--target", args.target]
    subprocess.run(command + features, check=True)
    if not args.check:
        exe = "aulora-desktop.exe" if platform == "win32" or "windows" in platform else "aulora-desktop"
        profile = "debug" if args.smoke else "release"
        binary = root.parent / (args.target or "") / profile / exe
        hashes["executable_sha256"] = hashlib.sha256(binary.read_bytes()).hexdigest()
        record = json.dumps(hashes, indent=2) + "\n"
        print(record, end="")
        if args.smoke:
            result = subprocess.run([binary, "--calibrate"], capture_output=True, timeout=60, check=True)
            log = result.stderr.decode(errors="replace")
            if ("capture-error" in log or "submit,120," not in log or "10s · " not in log
                    or (platform != "win32" and "present," not in log)):
                raise RuntimeError("native hook smoke failed: " + log[:1024])
            print("Native calibration hook reached frame 120")
        else:
            (root / "build.json").write_bytes(record.encode())


if __name__ == "__main__":
    run()
