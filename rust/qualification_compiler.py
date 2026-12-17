"""Select and verify the compiler for native release qualification."""
import json
import os
import re
from pathlib import Path
from typing import NamedTuple


class ReleaseCompiler(NamedTuple):
    path: str
    version: str

    @property
    def config(self):
        return [
            "--config", "build.rustc=" + json.dumps(self.path, ensure_ascii=False),
            "--config", "profile.release.debug-assertions=false",
            "--config", 'profile.release.package."*".debug-assertions=false',
            "--config", 'build.rustc-wrapper=""',
            "--config", 'build.rustc-workspace-wrapper=""',
        ]


def pinned_rustc(run_native):
    import tomllib

    toolchain = Path(__file__).with_name("rust-toolchain.toml")
    pin = tomllib.loads(toolchain.read_text(encoding="utf-8"))["toolchain"]["channel"]
    env = release_environment()
    path = run_native(["rustup", "which", "rustc", "--toolchain", pin],
                      env=env, capture_output=True, encoding="utf-8").stdout.strip()
    if not Path(path).is_absolute():
        raise ValueError("rustup did not return an absolute rustc path")
    lines = run_native([path, "-vV"], env=env, capture_output=True, encoding="utf-8").stdout.splitlines()
    if f"release: {pin}" not in lines or not lines[0].startswith(f"rustc {pin} "):
        raise ValueError(f"expected pinned rustc {pin}")
    return ReleaseCompiler(path, lines[0])


def release_environment():
    env = os.environ.copy()
    for key in ("RUSTC", "RUSTC_BOOTSTRAP", "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER",
                "CARGO_BUILD_RUSTC", "CARGO_BUILD_RUSTC_WRAPPER", "CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER"):
        env.pop(key, None)
    for key in list(env):
        if key.startswith("CARGO_PROFILE_RELEASE_PACKAGE_") and key.endswith("_DEBUG_ASSERTIONS"):
            del env[key]
    return env


def check_release_environment():
    profile = "CARGO_PROFILE_RELEASE_DEBUG_ASSERTIONS"
    if os.environ.get(profile, "").strip().lower() == "true":
        raise ValueError(f"unset {profile} for native release qualification")
    for key, value in os.environ.items():
        flags = key in ("RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "CARGO_BUILD_RUSTFLAGS")
        if (flags or re.fullmatch("CARGO_TARGET_.*_RUSTFLAGS", key)) and re.search("debug[-_]assertions", value):
            raise ValueError(f"remove debug-assertions from {key} for native release qualification")
