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

# Android's services run in one process. It is another one after they crashed.
system() { adb shell pidof system_server 2>/dev/null | tr -d '\r' || true; }

# put <apk> [<option of adb install>...] leaves what adb said in `said`.
said=
put() {
    local apk=$1 before status=0
    shift
    before=$(system)
    said=$(adb install -r "$@" "$apk" 2>&1) || status=$?
    echo "run.sh: installing $(basename "$apk") ${*:-streamed} ended with $status." \
        "System process before: ${before:-none}, after: $(system). $said" | tee -a "$out/device.txt"
    return "$status"
}

# explain <name> says what the system went through, once it answers again. Everything is in
# the artifact, and the end of it here.
explain() {
    local log=$out/install-$1-logcat.txt
    # At once, before the next start fills the log.
    adb logcat -b all -d >"$log" 2>&1 || true
    {
        echo "== crash buffer"
        adb logcat -b crash -d 2>&1 | tail -n 120 || true
        echo "== last lines of and about the system process"
        grep -aE 'system_server|Watchdog|FATAL EXCEPTION|PackageManager|PackageInstaller|lowmemorykiller' \
            "$log" | tail -n 60 || true
        "$here/ready.sh" 2>&1 || true
        echo "== what the system wrote down about its own crashes"
        for kind in system_server_crash system_server_watchdog SYSTEM_TOMBSTONE; do
            adb shell dumpsys dropbox --print "$kind" 2>&1 | tail -n 60 || true
        done
    } | tee "$out/install-$1.txt" >&2
}

"$here/ready.sh"
adb shell getprop ro.build.fingerprint | tee "$out/device.txt"
adb shell wm size | tee -a "$out/device.txt"
adb shell df -h /data | tee -a "$out/device.txt"

adb logcat -G 16M
# The tests' package goes first. It is small and has nothing of Firebase or AndroidX in it, so
# it shows whether Android installs anything yet. Just after its start the package service can
# go away, and only then is it tried again, once. Any other reason would only be hidden by
# that.
gone="Broken pipe|DeadObjectException|DeadSystemException|Can't find service: package"
if ! put "$tests"; then
    explain tests
    [[ $said =~ $gone ]] || exit 1
    put "$tests" || { explain tests-again; exit 1; }
fi
# If this fails now, it is most likely the app, and a phone could go through the same. So
# the second way only shows more: the run has failed by then.
if ! put "$app"; then
    problems+=("Android didn't install the app: $said")
    explain app
    put "$app" --no-streaming || { explain app-copied-first; exit 1; }
fi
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
