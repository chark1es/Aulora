#!/usr/bin/env python3
"""Makes an .ipa from what package.sh built. Only this ever uses the owner's identity.

Usage: apps/mobile-ios/sign.py <Aulora.app> <output .ipa>
Without a profile, the .ipa isn't signed, and no phone installs it. With one, it signs for the
store. `scripts/ci/apple-signing.py install` puts both there before, as for 1.x:
  RUNNER_TEMP/aulora-signing/release.mobileprovision   the profile
  APPLE_SIGNING_IDENTITY                               the name of the certificate
AULORA_RELEASE_BUILD=true refuses to go on without them.
"""

import os
import pathlib
import plistlib
import shutil
import subprocess
import sys
import tempfile

ID = "dev.spwnd.aulora"


def entitlements(profile):
    """What the app asks iOS for. The profile has to allow all of it."""
    allowed = profile["Entitlements"]
    app = allowed["application-identifier"]
    if not app.endswith("." + ID):
        sys.exit("sign.py: the profile is for another app")
    wanted = {
        "application-identifier": app,
        "com.apple.developer.team-identifier": allowed["com.apple.developer.team-identifier"],
        "aps-environment": "production",
        "beta-reports-active": True,
        "get-task-allow": False,
        # The app's own group has to be the first, because new items go there.
        "keychain-access-groups": [app],
    }
    for key in ("aps-environment", "beta-reports-active", "get-task-allow"):
        if allowed.get(key) != wanted[key]:
            sys.exit(f"sign.py: the profile isn't one for the store: {key}")
    return wanted


def sign(app, identity, found):
    profile = plistlib.loads(
        subprocess.check_output(["/usr/bin/security", "cms", "-D", "-i", str(found)])
    )
    shutil.copy(found, app / "embedded.mobileprovision")
    with tempfile.TemporaryDirectory() as folder:
        file = pathlib.Path(folder) / "entitlements.plist"
        file.write_bytes(plistlib.dumps(entitlements(profile)))
        subprocess.run(
            ["/usr/bin/codesign", "--force", "--sign", identity, "--entitlements", str(file),
             "--generate-entitlement-der", str(app)],
            check=True,
        )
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
