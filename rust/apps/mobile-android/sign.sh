#!/usr/bin/env bash
# Signs what `build.sh --ship` made. Only this ever sees the owner's key: no compiler, no
# build script and no Gradle plugin runs here.
#
# Usage: apps/mobile-android/sign.sh <folder with aulora-spike.apk and .aab> <output folder>
#   writes Aulora_<RELEASE_VERSION>_android.apk and .aab
#
# From outside, with the same names as in 1.x:
#   ANDROID_KEYSTORE_PATH, ANDROID_KEYSTORE_PASSWORD, ANDROID_KEY_ALIAS and
#   ANDROID_KEY_PASSWORD         the owner's key. Without it, a test key signs
#   AULORA_RELEASE_BUILD=true    refuses to go on without all of them
set -euo pipefail

fail() { echo "sign.sh: $*" >&2; exit 1; }
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
from=$1 to=$2
tools=${ANDROID_HOME:-$HOME/Android/Sdk}/build-tools/37.0.0
name=Aulora_${RELEASE_VERSION:?}_android
# shellcheck source-path=SCRIPTDIR
source "$here/signer.sh"

given=(ANDROID_KEYSTORE_PATH ANDROID_KEYSTORE_PASSWORD ANDROID_KEY_ALIAS ANDROID_KEY_PASSWORD)
missing=()
for one in "${given[@]}"; do [[ -n ${!one:-} ]] || missing+=("$one"); done
if [[ ${#missing[@]} -gt 0 ]]; then
    [[ ${AULORA_RELEASE_BUILD:-} != true && ${#missing[@]} -eq ${#given[@]} ]] ||
        fail "a part of the owner's key is missing: ${missing[*]}"
    export ANDROID_KEYSTORE_PATH=$here/../../target/android-spike/test.keystore
    export ANDROID_KEYSTORE_PASSWORD=android ANDROID_KEY_ALIAS=test ANDROID_KEY_PASSWORD=android
    test_key "$ANDROID_KEYSTORE_PATH"
fi

mkdir -p "$to"
# Without v3 the key could never be changed. Every Android that the app runs on knows it, and
# v1 is for older ones.
"$tools/apksigner" sign --ks "$ANDROID_KEYSTORE_PATH" --ks-key-alias "$ANDROID_KEY_ALIAS" \
    --ks-pass env:ANDROID_KEYSTORE_PASSWORD --key-pass env:ANDROID_KEY_PASSWORD \
    --v1-signing-enabled false --v2-signing-enabled true --v3-signing-enabled true \
    --v4-signing-enabled false --out "$to/$name.apk" "$from/aulora-spike.apk"
# Google Play takes the bundle only from the key that signed the ones before.
jarsigner -keystore "$ANDROID_KEYSTORE_PATH" -storepass:env ANDROID_KEYSTORE_PASSWORD \
    -keypass:env ANDROID_KEY_PASSWORD -signedjar "$to/$name.aab" \
    "$from/aulora-spike.aab" "$ANDROID_KEY_ALIAS" >/dev/null
ls -l "$to"
