#!/usr/bin/env bash
# Waits until Android has really started on the emulator that adb sees. It can say that it
# has before its services answer. On Android 17 they were gone again shortly after they had
# answered twice. So all of them have to answer, from the same process, for a while. If that
# process dies again and again, waiting doesn't help, and this says why it does.
# Usage: apps/mobile-android/device/ready.sh <output directory> [<seconds, 600 by default>]
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
out=$1
limit=${2:-600}
# Once can happen during a start.
most=3
# How long nothing may change.
steady=${READY_STEADY:-30}

# Names whatever doesn't answer, and then the process that the services run in.
look() {
    timeout 60 adb shell '
        [ "$(getprop sys.boot_completed)" = 1 ] || echo sys.boot_completed
        wm size 2>/dev/null | grep -q "size:" || echo window
        am get-current-user 2>/dev/null | grep -q "^[0-9]" || echo activity
        pm path android 2>/dev/null | grep -q "^package:" || echo package
        cmd package list packages 2>/dev/null | grep -q "^package:" || echo "list of packages"
        service check input 2>/dev/null | grep -q ": found" || echo input
        echo "process $(pidof system_server)"' 2>/dev/null | tr -d '\r'
}

last=
since=0
process=
restarts=0
while ((SECONDS < limit)); do
    now=$(look) || now="adb"
    if [[ $now =~ process\ ([0-9]+)$ && ${BASH_REMATCH[1]} != "$process" ]]; then
        [[ -z $process ]] || restarts=$((restarts + 1))
        process=${BASH_REMATCH[1]}
        if ((restarts >= most)); then
            echo "ready.sh: Android's system process started $most times more within" \
                "$SECONDS seconds. This is why:" >&2
            "$here/crashes.sh" "$out" not-ready
            exit 1
        fi
    fi
    if [[ ! $now =~ ^process\ [0-9]+$ || $now != "$last" ]]; then
        [[ ! $last =~ ^process\ [0-9]+$ ]] ||
            echo "ready.sh: after $SECONDS seconds, \"$last\" became \"${now//$'\n'/, }\"" >&2
        since=$SECONDS
    elif ((SECONDS - since >= steady)); then
        # What the package service still has to do. Android 10 has no such command.
        timeout 60 adb shell cmd package wait-for-handler --timeout 50000 >/dev/null 2>&1 || true
        echo "Android is ready after $SECONDS seconds, $now"
        exit 0
    fi
    last=$now
    sleep 5
done
missing=$(grep -v '^process' <<<"$last" | paste -sd' ' || true)
echo "ready.sh: Android didn't start within $limit seconds. Without an answer:" \
    "${missing:-none, but not for long enough}" >&2
"$here/crashes.sh" "$out" not-ready
exit 1
