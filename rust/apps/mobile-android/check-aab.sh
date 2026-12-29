#!/usr/bin/env bash
# Checks that a bundle from build.sh is what the store needs: signed, and with the code
# for every ABI, the shrunk classes and the merged manifest.
# Usage: apps/mobile-android/check-aab.sh [--ships] [--calls] <aab> <abi>...
#   Both mean the same as for check-apk.sh, which looks closer: both packages have the same classes.
set -euo pipefail

fail() {
    echo "check-aab: $*" >&2
    exit 1
}
# shellcheck source-path=SCRIPTDIR
source "$(dirname "${BASH_SOURCE[0]}")/signer.sh"
# shellcheck source-path=SCRIPTDIR
source "$(dirname "${BASH_SOURCE[0]}")/asks.sh"
ships='' calls=''
while [[ ${1:-} = --* ]]; do
    case $1 in
    --ships) ships=yes ;;
    --calls) calls=yes ;;
    *) fail "unknown argument $1" ;;
    esac
    shift
done
aab=$1
shift
[[ -s $aab ]] || fail "there is no bundle at $aab"
[[ $# -gt 0 ]] || fail "say which ABIs it is for"

signature=$(LC_ALL=C jarsigner -verify -verbose -certs "$aab") || fail "jarsigner refused it"
grep -qx 'jar verified.' <<<"$signature" || fail "it isn't signed"
fingerprints=$(LC_ALL=C keytool -printcert -jarfile "$aab" | sed -n 's/^.*SHA256: //p' | sort -u)
name_signer check-aab "$fingerprints" || fail "see above"

python3 -B "$(dirname "${BASH_SOURCE[0]}")/check-native.py" ${calls:+--calls} "$aab" "$@" || fail "see above"
# The manifest is in the store's own format, which has every name as plain text. The preview asks
# for everything, as check-apk.sh says.
asks=
if [[ $calls || -z $ships ]]; then asks=yes; fi
manifest=$(unzip -p "$aab" base/manifest/AndroidManifest.xml | LC_ALL=C grep -aoE 'android\.permission\.[A-Z_]+|VoiceService') ||
    fail "its manifest names no permissions, so it is read wrongly"
check_asks check-aab "$asks" <<<"$manifest" || fail "see above"
if [[ $asks ]]; then
    [[ $manifest = *VoiceService* ]] || fail "calls have no service"
else
    [[ $manifest != *VoiceService* ]] || fail "it has a service in the foreground, and no calls"
fi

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
need(not any(f.endswith("/dependencies.pb") for f in files), "it has a list of the libraries for Google")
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
