#!/usr/bin/env bash
# Checks that an APK from build.sh is a signed, shrunk release build in which Rust
# can still find everything it names. Every failure says which check it was.
# Usage: apps/mobile-android/check-apk.sh <apk> <its generated keep.pro>
set -euo pipefail

fail() {
    echo "check-apk: $*" >&2
    trap - ERR
    exit 1
}
trap 'fail "line $LINENO stopped: $BASH_COMMAND"' ERR

apk=$1 rules=$2
[[ -s $apk ]] || fail "there is no APK at $apk"
[[ -s $rules ]] || fail "there are no keep rules at $rules"
sdk=${ANDROID_HOME:-$HOME/Android/Sdk}
tools=$sdk/build-tools/37.0.0
[[ -d $tools ]] || tools=$sdk/build-tools/36.0.0
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

"$tools/apksigner" verify --verbose --print-certs "$apk" | tee "$work/signature"
# Every Android that the app runs on understands scheme v3, which came with API 28.
# apksigner then never looks at v1 and v2, and reports false for both.
grep -q '^Verified using v3 scheme .*: true$' "$work/signature" ||
    fail "the signature isn't valid under scheme v3"
grep -qx 'Number of signers: 1' "$work/signature" || fail "there isn't exactly one signer"
grep -q 'certificate DN: CN=Aulora spike test key$' "$work/signature" ||
    fail "it isn't signed with the test key"

"$tools/zipalign" -c -P 16 4 "$apk" ||
    fail "the native library isn't aligned to 16 KB pages"
"$tools/aapt2" dump badging "$apk" >"$work/badging"
grep -E "^(package|minSdkVersion|targetSdkVersion|native-code)" "$work/badging"
if grep -q application-debuggable "$work/badging"; then
    fail "it is debuggable"
fi

mkdir "$work/apk"
file=$(realpath "$apk")
(cd "$work/apk" && jar --extract --file "$file")
"$tools/dexdump" "$work"/apk/classes*.dex >"$work/dex"
sed -n "s/^  Class descriptor  : 'L\(.*\);'/\1/p" "$work/dex" | tr / . | sort >"$work/classes"
count=$(wc -l <"$work/classes")
[[ $count -gt 0 ]] || fail "dexdump listed no classes, so its output has another form now"

sed -n 's/^-keep class \([^ ]*\) .*/\1/p' "$rules" >"$work/kept"
[[ -s $work/kept ]] || fail "no class was found in $rules, so the rules have another form now"
missing=$(sort "$work/kept" | comm -23 - "$work/classes")
[[ -z $missing ]] || fail "Rust names these, and the shrinker removed them: ${missing//$'\n'/, }"

echo "$count classes left, all $(wc -l <"$work/kept") that Rust names among them, $(stat -c %s "$apk") bytes"
# RecyclerView brings layouts that the app never uses.
if grep -qx 'androidx.recyclerview.widget.StaggeredGridLayoutManager' "$work/classes"; then
    fail "an unused layout is still there, so nothing was shrunk"
fi
