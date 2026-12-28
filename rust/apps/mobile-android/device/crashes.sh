#!/usr/bin/env bash
# Says why Android's system process died on the emulator that adb sees. It needs none of
# Android's services, because they may be gone. Everything is in the output directory, and
# the end of it here.
# Usage: apps/mobile-android/device/crashes.sh <output directory> <name>
set -uo pipefail

out=$1 name=$2
mkdir -p "$out"
root() { timeout 30 adb shell "su 0 sh -c '$1'" 2>&1 | tr -d '\r'; }

timeout 60 adb logcat -b all -d >"$out/$name-logcat.txt" 2>&1
{
    echo "== crash buffer"
    timeout 30 adb logcat -b crash -d 2>&1 | tail -n 120
    echo "== last lines of and about the system process"
    grep -aE 'system_server|Watchdog|FATAL|Fatal signal|Zygote|lowmemorykiller|SurfaceFlinger|PackageManager' \
        "$out/$name-logcat.txt" | tail -n 60
    echo "== what the system wrote down about its own crashes, the newest first"
    root 'ls -t /data/system/dropbox | head -n 12'
    root 'cd /data/system/dropbox && f=$(ls -t | grep system_server | head -n 1) && [ "$f" ] &&
        case $f in *.gz) zcat $f ;; *) cat $f ;; esac | head -n 80'
    echo "== the newest native crash"
    root 'cd /data/tombstones && f=$(ls -t | grep -v pb | head -n 1) && [ "$f" ] && head -n 70 $f'
    echo "== memory"
    timeout 30 adb shell head -n 5 /proc/meminfo 2>&1
} | tee "$out/$name.txt" >&2
exit 0
