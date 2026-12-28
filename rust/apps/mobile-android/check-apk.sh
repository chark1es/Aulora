#!/usr/bin/env bash
# Checks that an APK from build.sh is a signed, shrunk release build in which Rust
# can still find everything it names.
# Usage: apps/mobile-android/check-apk.sh <apk> <its generated keep.pro>
set -euo pipefail

apk=$1 rules=$2
sdk=${ANDROID_HOME:-$HOME/Android/Sdk}
tools=$sdk/build-tools/37.0.0
[[ -d $tools ]] || tools=$sdk/build-tools/36.0.0
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

"$tools/apksigner" verify --verbose --print-certs "$apk" | tee "$work/signature"
grep -q 'Verified using v2 scheme.*: true' "$work/signature"
grep -q 'CN=Aulora spike test key' "$work/signature"
"$tools/zipalign" -c -P 16 4 "$apk"
"$tools/aapt2" dump badging "$apk" >"$work/badging"
if grep application-debuggable "$work/badging"; then
    echo "the APK is debuggable" >&2
    exit 1
fi

(cd "$work" && jar --extract --file "$apk")
"$tools/dexdump" "$work"/classes*.dex >"$work/dex"
sed -n "s/^  Class descriptor  : 'L\(.*\);'/\1/p" "$work/dex" | tr / . | sort >"$work/classes"
missing=0
while read -r class; do
    grep -qxF "$class" "$work/classes" || { echo "shrunk away: $class" >&2; missing=1; }
done < <(sed -n 's/^-keep class \([^ ]*\) .*/\1/p' "$rules")
[[ $missing = 0 ]]
# RecyclerView brings layouts that the app never uses.
count=$(wc -l <"$work/classes")
echo "$count classes left, $(du -b "$apk" | cut -f1) bytes"
if grep -qx 'androidx.recyclerview.widget.StaggeredGridLayoutManager' "$work/classes"; then
    echo "an unused class is still there, so nothing was shrunk" >&2
    exit 1
fi
