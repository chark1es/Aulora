#!/usr/bin/env bash
# Installs the app on a phone that never had it, and looks whether it starts and shows where to
# enter an address. Nothing goes out if this fails.
# Usage: apps/mobile-android/device/fresh.sh <apk> <output directory>
# RELEASE_VERSION is its version. The app is gone again at the end.
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
apk=$1 out=$2
app=dev.spwnd.aulora
mkdir -p "$out"
fail() {
    echo "fresh.sh: $*" >&2
    adb exec-out screencap -p >"$out/failed-fresh.png" 2>/dev/null || true
    adb logcat -d >"$out/logcat-fresh.txt" 2>/dev/null || true
    exit 1
}
trap 'echo "fresh.sh: line $LINENO stopped: $BASH_COMMAND" >&2' ERR
shows() {
    local page
    adb shell uiautomator dump /sdcard/window.xml >/dev/null 2>&1 || return 1
    page=$(adb shell cat /sdcard/window.xml) || return 1
    [[ $page = *"Server address"* || $page = *"Enter the address of your workspace"* ]]
}

"$here/ready.sh" "$out"
adb shell settings put secure autofill_service null
adb shell input keyevent KEYCODE_WAKEUP
adb shell wm dismiss-keyguard
adb logcat -c
[[ -z $(adb shell pm list packages "$app" | tr -d '\r' | grep -x "package:$app" || true) ]] ||
    fail "the phone has the app already, so this proves nothing"
adb install "$apk"
version=$(adb shell dumpsys package "$app" | tr -d '\r' | sed -n 's/^ *versionName=//p' | sort -u)
[[ $version = "${RELEASE_VERSION:?}" ]] || fail "Android calls it version ${version:-none}"
# Twice, because the first start may leave something that the second one trips over.
for try in first second; do
    adb shell am start -W -a android.intent.action.MAIN -c android.intent.category.LAUNCHER \
        -n "$app/$app.MainActivity"
    end=$((SECONDS + 60))
    until shows; do
        ((SECONDS < end)) || fail "the $try start doesn't show where to enter an address"
        sleep 2
    done
    adb exec-out screencap -p >"$out/0-$try.png"
    adb shell am force-stop "$app"
done
adb logcat -d >"$out/logcat-fresh.txt"
! grep -aE "AndroidRuntime: Process: $app|>>> $app|ANR in $app" "$out/logcat-fresh.txt" ||
    fail "it crashed on the way"
adb uninstall "$app"
echo "THE APP INSTALLS AND STARTS ON A PHONE WITHOUT AULORA"
