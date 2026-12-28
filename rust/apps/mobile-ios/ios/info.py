#!/usr/bin/env python3
"""Writes the released app's Info.plist from the preview's.

Usage: info.py <Info.plist> <what actool says about the icon> <output> <version> <build number>
"""

import pathlib
import plistlib
import subprocess
import sys


def ask(*command):
    return subprocess.check_output(command, text=True).strip()


def sdk(what):
    return ask("xcrun", "--sdk", "iphoneos", f"--show-sdk-{what}")


def released(info, icon, version, number):
    info = {**info, **icon}
    info["CFBundleIdentifier"] = "dev.spwnd.aulora"
    info["CFBundleDisplayName"] = info["CFBundleName"] = "Aulora"
    info["CFBundleShortVersionString"] = version
    info["CFBundleVersion"] = number
    info["CFBundleSupportedPlatforms"] = ["iPhoneOS"]
    info["UIRequiredDeviceCapabilities"] = ["arm64"]
    # The same two as in 1.x.
    info["CFBundleURLTypes"] = [{"CFBundleURLSchemes": ["aulora", "dev.spwnd.aulora"]}]
    # What the owner has told Apple about 1.x. See docs/rust-redesign/phone-packages.md.
    info["ITSAppUsesNonExemptEncryption"] = False
    # Calls aren't in this package. Apple asks about whatever is named and not used.
    for key in ("UIBackgroundModes", "NSMicrophoneUsageDescription"):
        info.pop(key, None)
    return info


def tools():
    """What Xcode writes about itself. The store refuses an app that doesn't say it."""
    xcode, build = (line.split()[-1] for line in ask("xcodebuild", "-version").splitlines()[:2])
    major, minor, *_ = *xcode.split("."), "0"
    return {
        "BuildMachineOSBuild": ask("sw_vers", "-buildVersion"),
        "DTCompiler": "com.apple.compilers.llvm.clang.1_0",
        "DTPlatformBuild": sdk("build-version"),
        "DTPlatformName": "iphoneos",
        "DTPlatformVersion": sdk("version"),
        "DTSDKBuild": sdk("build-version"),
        "DTSDKName": "iphoneos" + sdk("version"),
        "DTXcode": f"{major}{minor}0".zfill(4),
        "DTXcodeBuild": build,
    }


def main():
    source, icon, output, version, number = sys.argv[1:]
    read = lambda path: plistlib.loads(pathlib.Path(path).read_bytes())
    info = released(read(source), read(icon), version, number) | tools()
    pathlib.Path(output).write_bytes(plistlib.dumps(info, fmt=plistlib.FMT_BINARY))


if __name__ == "__main__":
    main()
