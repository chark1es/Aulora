#!/usr/bin/env python3
"""Makes an .ipa from what package.sh built. Only this ever uses the owner's identity.

Usage: apps/mobile-ios/sign.py <Aulora.app> <output .ipa>
Without a profile, the .ipa isn't signed, and no phone installs it. With one, it signs for the
store. `scripts/ci/apple-signing.py install` puts both there before, as for 1.x:
  RUNNER_TEMP/aulora-signing/release.mobileprovision   the profile
  APPLE_SIGNING_IDENTITY                               the name of the certificate
The process for pushes needs a profile of its own, in IOS_NOTICES_PROFILE_BASE64, and both need
the group. While the owner has no such profile, a release goes without that process, and iOS
shows a text without content for each push.
AULORA_RELEASE_BUILD=true refuses to go on without them.
"""

import base64
import os
import pathlib
import plistlib
import shutil
import subprocess
import sys
import tempfile

ID = "dev.spwnd.aulora"
PUSH = ID + ".notices"
GROUP = "group.dev.spwnd.aulora"
GROUPS = "com.apple.security.application-groups"


def read(profile):
    return plistlib.loads(
        subprocess.check_output(["/usr/bin/security", "cms", "-D", "-i", str(profile)])
    )


def entitlements(profile, bundle, group):
    """What a program asks iOS for. The profile has to allow all of it."""
    allowed = profile["Entitlements"]
    app = allowed["application-identifier"]
    if not app.endswith("." + bundle):
        sys.exit(f"sign.py: this profile isn't for {bundle}")
    wanted = {
        "application-identifier": app,
        "com.apple.developer.team-identifier": allowed["com.apple.developer.team-identifier"],
        "beta-reports-active": True,
        "get-task-allow": False,
    }
    if bundle == ID:
        wanted["aps-environment"] = "production"
        # The app's own group has to be the first, because new items go there.
        wanted["keychain-access-groups"] = [app]
    for key in ("aps-environment", "beta-reports-active", "get-task-allow"):
        if key in wanted and allowed.get(key) != wanted[key]:
            sys.exit(f"sign.py: the profile of {bundle} isn't one for the store: {key}")
    if group:
        if GROUP not in allowed.get(GROUPS, []):
            sys.exit(f"sign.py: the profile of {bundle} lacks the group {GROUP}")
        wanted[GROUPS] = [GROUP]
    return wanted


def sign_one(bundle, identity, profile, wanted):
    shutil.copy(profile, bundle / "embedded.mobileprovision")
    with tempfile.TemporaryDirectory() as folder:
        file = pathlib.Path(folder) / "entitlements.plist"
        file.write_bytes(plistlib.dumps(wanted))
        subprocess.run(
            ["/usr/bin/codesign", "--force", "--sign", identity, "--entitlements", str(file),
             "--generate-entitlement-der", str(bundle)],
            check=True,
        )


def sign(app, identity, profile):
    push = app / "PlugIns/AuloraPush.appex"
    given = os.environ.get("IOS_NOTICES_PROFILE_BASE64")
    if given:
        own = profile.with_name("notices.mobileprovision")
        own.write_bytes(base64.b64decode(given, validate=True))
        # What is inside is signed first.
        sign_one(push, identity, own, entitlements(read(own), PUSH, True))
    else:
        print("sign.py: there is no profile for the process for pushes, so it stays out")
        shutil.rmtree(app / "PlugIns")
    sign_one(app, identity, profile, entitlements(read(profile), ID, bool(given)))
    subprocess.run(["/usr/bin/codesign", "--verify", "--strict", "--deep", str(app)], check=True)


def main():
    app, output = (pathlib.Path(one).resolve() for one in sys.argv[1:])
    identity = os.environ.get("APPLE_SIGNING_IDENTITY")
    found = pathlib.Path(os.environ.get("RUNNER_TEMP", "/"), "aulora-signing/release.mobileprovision")
    if identity and found.is_file():
        sign(app, identity, found)
    elif os.environ.get("AULORA_RELEASE_BUILD") == "true":
        sys.exit("sign.py: a release needs the owner's certificate and profile")
    output.parent.mkdir(parents=True, exist_ok=True)
    output.unlink(missing_ok=True)
    with tempfile.TemporaryDirectory() as folder:
        payload = pathlib.Path(folder) / "Payload"
        shutil.copytree(app, payload / "Aulora.app", symlinks=True)
        subprocess.run(["/usr/bin/zip", "-qry", str(output), "Payload"], cwd=folder, check=True)


if __name__ == "__main__":
    main()
