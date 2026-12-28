#!/usr/bin/env bash
# Runs the device tests on the emulator that adb sees, against the release APK.
# Usage: apps/mobile-android/device/run.sh <app apk> <device tests apk> <output directory> [trial|server]
# `server` needs the real server, which server/start.sh puts on its stage first.
set -euo pipefail

problems=()
# Names the command that ended the script before the tests could say anything.
trap 'echo "run.sh: line $LINENO stopped: $BASH_COMMAND" >&2' ERR

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
app=$1 tests=$2 out=$3 suite=${4:-trial}
package=dev.spwnd.aulora.rustspike
for apk in "$app" "$tests"; do
    [[ -s $apk ]] || { echo "run.sh: there is no APK at $apk" >&2; exit 1; }
done
mkdir -p "$out"

# Says what the system went through. Everything is in the artifact, and the end of it here.
explain() {
    adb logcat -b all -d >"$out/install-logcat.txt" 2>&1 || true
    {
        echo "== system process now: $(adb shell pidof system_server 2>&1 || true)"
        echo "== crash buffer"
        adb logcat -b crash -d 2>&1 | tail -n 80 || true
        echo "== what the system wrote down about its own crashes"
        for kind in system_server_crash system_server_watchdog system_server_wtf; do
            adb shell dumpsys dropbox --print "$kind" 2>&1 | tail -n 40 || true
        done
        echo "== last lines of and about the system process"
        grep -aE 'system_server|Watchdog|FATAL EXCEPTION|PackageManager|PackageInstaller|lowmemorykiller' \
            "$out/install-logcat.txt" | tail -n 60 || true
    } | tee "$out/install-problem.txt" >&2
}

# The package service can go away with the system process in the middle of an install. Only
# then is it tried again, once. Any other reason would only be hidden by that.
install() {
    local said
    for try in 1 2; do
        if said=$(adb install -r "$1" 2>&1); then
            echo "$said"
            return 0
        fi
        echo "run.sh: installing $(basename "$1") failed, try $try: $said" >&2
        explain
        [[ $try = 1 && $said =~ (Broken\ pipe|DeadObjectException|DeadSystemException|Can\'t\ find\ service:\ package) ]] || return 1
        echo "run.sh: the package service went away. Trying once more." | tee -a "$out/device.txt" >&2
        "$here/ready.sh"
    done
}

"$here/ready.sh"
adb shell getprop ro.build.fingerprint | tee "$out/device.txt"
adb shell wm size | tee -a "$out/device.txt"
adb shell df -h /data | tee -a "$out/device.txt"

install "$app"
install "$tests"
adb push "$here/settle.sh" /data/local/tmp/settle.sh
# Gestures for Back, which is what a new phone has.
adb shell cmd overlay enable com.android.internal.systemui.navbar.gestural ||
    echo "run.sh: no gesture navigation, so the check of Back will fail" >&2
adb shell settings put global enable_back_animation 1
adb shell settings put secure show_ime_with_hard_keyboard 1
adb shell settings put system accelerometer_rotation 0
adb shell svc power stayon true
# An offer to save a password would cover the app.
adb shell settings put secure autofill_service null
if [[ $suite = server ]]; then
    # The app has to work on a phone without Google's services too.
    adb shell pm disable-user --user 0 com.google.android.gms 2>&1 | tee -a "$out/device.txt" || true
    disabled=$(adb shell pm list packages -d) || disabled=
    [[ $disabled = *com.google.android.gms* ]] ||
        problems+=("Google's services are still on, so this doesn't show that the app works without")
fi
adb shell input keyevent KEYCODE_WAKEUP
adb shell wm dismiss-keyguard
adb shell 'rm -f /data/local/tmp/aulora-*.png'
adb logcat -G 16M
adb logcat -c
# What the checks rely on, for reading a failure. 2 is gesture navigation, and uid 0
# is what counting global references needs.
{
    echo "navigation mode: $(adb shell settings get secure navigation_mode)"
    echo "root: $(adb shell su 0 id 2>&1 | head -n 1 || true)"
} | tee -a "$out/device.txt"

timeout 2400 adb shell am instrument -w -e suite "$suite" "$package.device/.DeviceTests" | tee "$out/report.txt" ||
    problems+=("the tests ended with status $? (124 is the 40-minute limit)")

adb logcat -d >"$out/logcat.txt" || true
adb shell dumpsys gfxinfo "$package" >"$out/gfxinfo.txt" || true
# Every failure, and the keyboard over the app.
mapfile -t pictures < <(adb shell 'ls /data/local/tmp/aulora-*.png 2>/dev/null' | tr -d '\r')
for picture in "${pictures[@]}"; do
    adb pull "$picture" "$out/" || echo "run.sh: couldn't copy $picture" >&2
done
grep -a AuloraEvidence "$out/logcat.txt" || true

grep -q 'ALL .* DEVICE CHECKS PASSED' "$out/report.txt" ||
    problems+=("the report doesn't say that all checks passed")
# A crash that a restart hid is still a crash. Only the app and its tests count:
# the emulator's own apps crash too. A native crash, which includes any misuse of
# JNI that Android detects, names its process between angle brackets.
crashes="AndroidRuntime: Process: $package|>>> $package|ANR in $package"
[[ -s $out/logcat.txt ]] || problems+=("there is no log to look for crashes in")
if grep -aE "$crashes" "$out/logcat.txt"; then
    problems+=("the app or its tests crashed. See logcat.txt")
fi

[[ ${#problems[@]} = 0 ]] && exit 0
printf 'run.sh: %s\n' "${problems[@]}" >&2
exit 1
