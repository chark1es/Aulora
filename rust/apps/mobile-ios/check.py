#!/usr/bin/env python3
"""Checks that an .ipa from sign.py can replace 1.x, and has what the store asks for.

Usage: apps/mobile-ios/check.py [--calls] <ipa>
With --calls it has voice calls. One without them must not ask for anything of theirs.
RELEASE_VERSION is what the version has to be, also in what the app tells servers.
With AULORA_RELEASE_BUILD=true it has to be signed for the store too. It names every problem.
"""

import os
import pathlib
import plistlib
import re
import subprocess
import sys
import tempfile

# https://developer.apple.com/documentation/bundleresources/describing-use-of-required-reason-api
REASONS = {
    "NSPrivacyAccessedAPICategoryFileTimestamp": {
        "stat", "fstat", "fstatat", "lstat", "getattrlist", "fgetattrlist", "getattrlistat",
        "getattrlistbulk",
    },
    # Rust's own clock is `clock_gettime`, which isn't in Apple's list.
    "NSPrivacyAccessedAPICategorySystemBootTime": {"mach_absolute_time"},
    "NSPrivacyAccessedAPICategoryDiskSpace": {"statfs", "statvfs", "fstatfs", "fstatvfs"},
    "NSPrivacyAccessedAPICategoryUserDefaults": {"OBJC_CLASS_$_NSUserDefaults"},
}
# What iOS may start the app for. A push without a text takes away what was read elsewhere.
MODES = {"remote-notification"}
CALL_MODES = {"audio"}
RELEASE = os.environ.get("RELEASE_VERSION", "")
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[2] / "crates/media"))
sys.dont_write_bytecode = True
import webrtc_build  # noqa: E402

problems = []


def need(condition, what):
    if not condition:
        problems.append(what)


def run(*command):
    done = subprocess.run(command, capture_output=True, text=True, errors="replace")
    return done.stdout + done.stderr if done.returncode == 0 else ""


def check_info(info, calls):
    need(info["CFBundleIdentifier"] == "dev.spwnd.aulora", "the ID isn't that of 1.x")
    need(info["CFBundleDisplayName"] == "Aulora", "the name isn't Aulora")
    # 1.x counts its runs from 1, and the store takes only what is above.
    need(int(info["CFBundleVersion"]) >= 1_000_000, "the build number isn't above 1.x")
    need(re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", info["CFBundleShortVersionString"]),
         "Apple doesn't take this version")
    need(info["CFBundleShortVersionString"] == RELEASE.split("-")[0],
         f"the store wouldn't call it {RELEASE or 'anything: RELEASE_VERSION is missing'}")
    need(info["UIDeviceFamily"] == [1, 2], "1.x runs on iPhone and iPad, and this doesn't")
    need(info.get("CFBundleIcons", {}).get("CFBundlePrimaryIcon", {}).get("CFBundleIconName"),
         "it doesn't name its icon")
    schemes = [one for kind in info["CFBundleURLTypes"] for one in kind["CFBundleURLSchemes"]]
    need("aulora" in schemes, "it doesn't take links with aulora:")
    # From this SDK on, since April 2026.
    need(int(info["DTSDKName"].removeprefix("iphoneos").split(".")[0]) >= 26,
         "the store wants the SDK of iOS 26 or later")
    for key in ("NSCameraUsageDescription", "NSLocalNetworkUsageDescription",
                "NSPhotoLibraryAddUsageDescription"):
        need(info.get(key), f"iOS would end the app, or say nothing: {key} is missing")
    wanted = MODES | CALL_MODES if calls else MODES
    modes = info.get("UIBackgroundModes", [])
    need(sorted(modes) == sorted(wanted), f"its background modes are {modes}, not {sorted(wanted)}")
    asks = bool(info.get("NSMicrophoneUsageDescription"))
    need(asks == calls, "iOS would end the app in a call" if calls
         else "it asks for the microphone and has no calls")


def check_calls(app, info, calls):
    """Whether libwebrtc is in it, and nothing of what may not be handed out."""
    program = app / info["CFBundleExecutable"]
    has = b"RTCPeerConnectionFactory" in program.read_bytes()
    need(has == calls, "there is no libwebrtc in it" if calls else "libwebrtc is in it")
    try:
        webrtc_build.check_absent(program)
    except webrtc_build.Refused as problem:
        need(False, str(problem))


def check_program(app, info):
    program = app / info["CFBundleExecutable"]
    name = program.name
    need(run("lipo", "-archs", str(program)).split() == ["arm64"], f"{name} isn't only for arm64")
    # An app that says another version is told to update for ever.
    need(RELEASE and RELEASE.encode() in program.read_bytes(),
         f"it doesn't tell servers that it is {RELEASE}")
    load = run("otool", "-l", str(program))
    need(re.search(r"platform 2\n\s+minos " + re.escape(info["MinimumOSVersion"]) + r"\n", load),
         f"{name} is for another system than its Info.plist says")
    wanted = {name.removeprefix("_") for name in run("nm", "-u", str(program)).split()}
    need("objc_msgSend" in wanted, "nm lists nothing, so it has another output now")
    own = run("nm", "-U", "-a", str(program)).splitlines()
    need(len(own) < 200, f"{name} still has {len(own)} symbols of its own")
    manifest = plistlib.loads((app / "PrivacyInfo.xcprivacy").read_bytes())
    said = {one["NSPrivacyAccessedAPIType"] for one in manifest["NSPrivacyAccessedAPITypes"]}
    for category, names in REASONS.items():
        used = {name.split("$INODE64")[0] for name in wanted} & names
        need(bool(used) == (category in said),
             f"the privacy manifest {'lacks' if used else 'names'} {category}, and {name} "
             f"calls {', '.join(sorted(used)) or 'nothing of it'}")


def check_push(app, info):
    """The process for pushes. Only a release may lack it, while there is no profile for it."""
    push = app / "PlugIns/AuloraPush.appex"
    if not push.is_dir():
        need(os.environ.get("AULORA_RELEASE_BUILD") == "true", "the process for pushes is missing")
        print("WITHOUT the process for pushes. iOS shows a text without content for each push.")
        return
    own = plistlib.loads((push / "Info.plist").read_bytes())
    need(own["CFBundleIdentifier"] == "dev.spwnd.aulora.notices", "the process for pushes has another ID")
    for key in ("CFBundleVersion", "CFBundleShortVersionString", "MinimumOSVersion"):
        need(own[key] == info[key], f"the process for pushes has another {key} than the app")
    check_program(push, own)


def check_signature(app):
    profile = (app / "embedded.mobileprovision").is_file()
    if os.environ.get("AULORA_RELEASE_BUILD") != "true":
        need(not profile, "a profile got into a build that isn't a release")
        print("NOT signed. No phone installs it.")
        return
    need(profile, "it has no profile")
    need(subprocess.run(["codesign", "--verify", "--strict", str(app)]).returncode == 0,
         "the signature isn't valid")
    text = subprocess.run(["codesign", "-d", "--entitlements", "-", "--xml", str(app)],
                          capture_output=True).stdout
    has = plistlib.loads(text) if text else {}
    need(has.get("aps-environment") == "production", "it can't get notices")
    need(has.get("application-identifier", "").endswith(".dev.spwnd.aulora"), "it is for another app")
    need(has.get("get-task-allow") is False, "it can be debugged")
    print("Signed for the store")


def main():
    calls = sys.argv[1] == "--calls"
    with tempfile.TemporaryDirectory() as folder:
        # Not with Python, which would forget what is a program.
        subprocess.run(["/usr/bin/unzip", "-q", sys.argv[-1], "-d", folder], check=True)
        app = pathlib.Path(folder, "Payload/Aulora.app")
        info = plistlib.loads((app / "Info.plist").read_bytes())
        check_info(info, calls)
        check_program(app, info)
        check_calls(app, info, calls)
        check_push(app, info)
        for file in ("Assets.car", "Legal/LICENSE", "Legal/NOTICE", "dmsans-OFL.txt",
                     "spacegrotesk-OFL.txt", *info["UIAppFonts"]):
            need((app / file).is_file(), f"{file} is missing")
        check_signature(app)
    for problem in problems:
        print(f"check.py: {problem}", file=sys.stderr)
    if problems:
        sys.exit(1)
    print(f"Aulora {info['CFBundleShortVersionString']} ({info['CFBundleVersion']}) can replace 1.x")


if __name__ == "__main__":
    main()
