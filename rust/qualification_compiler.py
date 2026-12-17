"""Select and verify the pinned Rust tools for qualification."""
import json
import os
import re
from functools import cache
from pathlib import Path
from typing import NamedTuple


class Toolchain(NamedTuple):
    rustc: str
    rustc_version: str
    cargo: str
    cargo_version: str

    @property
    def versions(self):
        return {"rustc_version": self.rustc_version, "cargo_version": self.cargo_version}

    @property
    def config(self):
        return [
            "--config", "build.rustc=" + json.dumps(self.rustc, ensure_ascii=False),
            "--config", "profile.release.debug-assertions=false",
            "--config", 'profile.release.package."*".debug-assertions=false',
            "--config", 'build.rustc-wrapper=""',
            "--config", 'build.rustc-workspace-wrapper=""',
        ]


@cache
def toolchain_pin():
    import tomllib

    toolchain = Path(__file__).with_name("rust-toolchain.toml")
    return tomllib.loads(toolchain.read_text(encoding="utf-8"))["toolchain"]["channel"]


def pinned_tool(run_native, name):
    env = cargo_environment(native_release=True)
    env["RUSTUP_AUTO_INSTALL"] = "0"
    pin = env["RUSTUP_TOOLCHAIN"]
    try:
        result = run_native(["rustup", "which", name, "--toolchain", pin], check=False,
                            env=env, capture_output=True, encoding="utf-8")
    except FileNotFoundError:
        raise SystemExit(f"rustup is required to select the pinned toolchain {pin}. Install rustup first.") from None
    if result.returncode:
        raise SystemExit(f"Cannot locate {name} for {pin}. Run `rustup toolchain install {pin}`.")
    path = result.stdout.strip()
    if not Path(path).is_absolute():
        raise ValueError(f"rustup did not return an absolute {name} path")
    lines = run_native([path, "-vV"], env=env, capture_output=True, encoding="utf-8").stdout.splitlines()
    if f"release: {pin}" not in lines or not lines[0].startswith(f"{name} {pin} "):
        raise ValueError(f"expected pinned {name} {pin}")
    return path, lines[0]


def pinned_toolchain(run_native):
    return Toolchain(*pinned_tool(run_native, "rustc"), *pinned_tool(run_native, "cargo"))


def cargo_environment(*, native_release=False):
    env = {key: value for key, value in os.environ.items() if not key.startswith("__CARGO_")}
    env["RUSTUP_TOOLCHAIN"] = toolchain_pin()
    env.pop("RUSTC_BOOTSTRAP", None)
    if not native_release:
        return env
    for key in ("RUSTC", "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER",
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
