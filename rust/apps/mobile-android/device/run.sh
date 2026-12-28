#!/usr/bin/env bash
# Runs the device tests on the emulator that adb sees, against the release APK.
# Usage: apps/mobile-android/device/run.sh <app apk> <device tests apk> <output directory>
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
app=$1 tests=$2 out=$3
package=dev.spwnd.aulora.rustspike
mkdir -p "$out"

adb wait-for-device
# Ten minutes at most.
for _ in {1..300}; do
    booted=$(adb shell getprop sys.boot_completed | tr -d '\r') || booted=
    [[ $booted = 1 ]] && break
    sleep 2
done
[[ $booted = 1 ]] || { echo "Android didn't start" >&2; exit 1; }
adb shell getprop ro.build.fingerprint | tee "$out/device.txt"
adb shell wm size | tee -a "$out/device.txt"

adb install -r "$app"
adb install -r "$tests"
adb push "$here/globals.sh" /data/local/tmp/globals.sh
# Gestures for Back, which is what a new phone has.
adb shell cmd overlay enable com.android.internal.systemui.navbar.gestural || true
adb shell settings put global enable_back_animation 1
adb shell settings put secure show_ime_with_hard_keyboard 1
adb shell settings put system accelerometer_rotation 0
adb shell svc power stayon true
adb shell input keyevent KEYCODE_WAKEUP
adb shell wm dismiss-keyguard
adb shell 'rm -f /data/local/tmp/aulora-failure-*.png'
adb logcat -G 16M
adb logcat -c

status=0
timeout 2400 adb shell am instrument -w "$package.device/.DeviceTests" | tee "$out/report.txt" ||
    status=$?

adb logcat -d >"$out/logcat.txt" || true
adb shell dumpsys gfxinfo "$package" >"$out/gfxinfo.txt" || true
for number in 1 2 3 4 5 6 7 8 9; do
    adb pull "/data/local/tmp/aulora-failure-$number.png" "$out/" 2>/dev/null || break
done
grep -a AuloraEvidence "$out/logcat.txt" || true

grep -q 'ALL .* DEVICE CHECKS PASSED' "$out/report.txt" || status=1
# A crash that a restart hid is still a crash, and so is one in the JNI layer.
if grep -aE "FATAL EXCEPTION|JNI DETECTED ERROR|Fatal signal|ANR in $package" "$out/logcat.txt"; then
    status=1
fi
exit "$status"
