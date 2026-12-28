#!/usr/bin/env python3
"""Writes the released app's Info.plist from the preview's.

Usage: info.py <Info.plist> <what actool says about the icon> <output> <version> <build number>
       info.py <Push.plist> <the released app's Info.plist> <output>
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
    info["NSCameraUsageDescription"] = "Aulora uses the camera when you take a photo for a message."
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


def push(info, app):
    """The process for pushes. The store wants the same versions as in the app."""
    same = ("CFBundleShortVersionString", "CFBundleVersion", "CFBundleSupportedPlatforms",
            "MinimumOSVersion", "UIDeviceFamily", "UIRequiredDeviceCapabilities")
    tools = {key: value for key, value in app.items() if key.startswith(("DT", "BuildMachine"))}
    return info | tools | {key: app[key] for key in same}


def main():
    if len(sys.argv) == 4:
        source, app, output = map(pathlib.Path, sys.argv[1:])
        info = push(plistlib.loads(source.read_bytes()), plistlib.loads(app.read_bytes()))
        output.write_bytes(plistlib.dumps(info, fmt=plistlib.FMT_BINARY))
        return
    source, icon, output, version, number = sys.argv[1:]
    read = lambda path: plistlib.loads(pathlib.Path(path).read_bytes())
    info = released(read(source), read(icon), version, number) | tools()
    pathlib.Path(output).write_bytes(plistlib.dumps(info, fmt=plistlib.FMT_BINARY))


if __name__ == "__main__":
    main()
