#!/usr/bin/env bash
# Checks that a bundle from build.sh is what the store needs: signed, and with the code
# for every ABI, the shrunk classes and the merged manifest.
# Usage: apps/mobile-android/check-aab.sh [--ships] <aab> <abi>...
set -euo pipefail

fail() {
    echo "check-aab: $*" >&2
    exit 1
}
# shellcheck source-path=SCRIPTDIR
source "$(dirname "${BASH_SOURCE[0]}")/signer.sh"
ships=
if [[ ${1:-} = --ships ]]; then ships=yes; shift; fi
aab=$1
shift
[[ -s $aab ]] || fail "there is no bundle at $aab"
[[ $# -gt 0 ]] || fail "say which ABIs it is for"

signature=$(LC_ALL=C jarsigner -verify -verbose -certs "$aab") || fail "jarsigner refused it"
grep -qx 'jar verified.' <<<"$signature" || fail "it isn't signed"
fingerprints=$(LC_ALL=C keytool -printcert -jarfile "$aab" | sed -n 's/^.*SHA256: //p' | sort -u)
name_signer check-aab "$fingerprints" || fail "see above"

SHIPS=$ships python3 - "$aab" "$@" <<'PYTHON'
import os, sys, zipfile

path, *abis = sys.argv[1:]
bundle = zipfile.ZipFile(path)
files = bundle.namelist()


def need(condition, what):
    if not condition:
        sys.exit(f"check-aab: {what}")


need(any(f.startswith("base/dex/classes") for f in files), "it has no classes")
libraries = [f.split("/") for f in files if f.startswith("base/lib/")]
need({f[2] for f in libraries} == set(abis), f"it has libraries for {sorted({f[2] for f in libraries})}")
for abi in abis:
    need(["base", "lib", abi, "libaulora_mobile_android.so"] in libraries, f"our library lacks {abi}")
need(not any(f.endswith("/dependencies.pb") for f in files), "it has a list of the libraries for Google")
# The manifest is in the store's own format, which has every name as plain text.
manifest = bundle.read("base/manifest/AndroidManifest.xml")
for name in [
    "dev.spwnd.aulora.MainActivity",
    "com.google.firebase.messaging.FirebaseMessagingService",
    "com.google.firebase.provider.FirebaseInitProvider",
]:
    need(name.encode() in manifest, f"the manifest lacks {name}")
if os.environ["SHIPS"]:
    for name in ["dev.spwnd.aulora.preview", "SpikeActivity"]:
        need(name.encode() not in manifest, f"the manifest still names {name}")
print(f"{path}: {', '.join(abis)}, {len(files)} files")
PYTHON
