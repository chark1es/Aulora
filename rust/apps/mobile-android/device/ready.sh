#!/usr/bin/env bash
# Waits until Android has really started on the emulator that adb sees. It can say that it
# has before its services answer, or start them anew, so this wants all of them to answer
# twice, five seconds apart, from the same system process.
# Usage: apps/mobile-android/device/ready.sh [<seconds, 600 by default>]
set -euo pipefail

limit=${1:-600}

# Names whatever doesn't answer, and then the process that the services run in.
look() {
    timeout 40 adb shell '
        [ "$(getprop sys.boot_completed)" = 1 ] || echo sys.boot_completed
        wm size 2>/dev/null | grep -q "size:" || echo window
        am get-current-user 2>/dev/null | grep -q "^[0-9]" || echo activity
        pm path android 2>/dev/null | grep -q "^package:" || echo package
        service check input 2>/dev/null | grep -q ": found" || echo input
        echo "process $(pidof system_server)"' 2>/dev/null | tr -d '\r'
}

last=
while ((SECONDS < limit)); do
    now=$(look) || now="adb"
    if [[ $now =~ ^process\ [0-9]+$ ]]; then
        [[ $now != "$last" ]] || exit 0
    fi
    last=$now
    sleep 5
done
missing=$(grep -v '^process' <<<"$last" | paste -sd' ' || true)
echo "ready.sh: Android didn't start within $limit seconds. Without an answer:" \
    "${missing:-none, but its system process keeps restarting}" >&2
exit 1
